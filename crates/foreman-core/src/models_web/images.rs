//! Image proxy for the Models tab (doc 24 decision 5): `/api/models-web/img?u=&w=`.
//!
//! Only the sites' CDN hosts are fetched. Covers are resized at the CDN where it can
//! (MakerWorld's OSS `x-oss-process`, Printables' `thumbs/inside/320x240`): a MakerWorld
//! cover is 3 MB full size and 10 KB at 400 px. Answers are kept on disk, least recently
//! used dropped first once the cache passes its size.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use sha2::{Digest as _, Sha256};

use super::{http::WebClient, WebError};

/// Hosts the proxy fetches from. Anything else is refused.
pub const ALLOWED_HOSTS: &[&str] = &[
    "makerworld.bblmw.com",
    "public-cdn.bblmw.com",
    "public-cdn.bambulab.com",
    "media.printables.com",
];

pub const DEFAULT_MAX_BYTES: u64 = 200 << 20;
/// Largest single image accepted.
const IMAGE_MAX: usize = 20 << 20;

pub struct ImageProxy {
    web: WebClient,
    dir: PathBuf,
    max_bytes: u64,
    /// Tests: extra allowed host (the fake server).
    extra_host: Option<String>,
}

/// A served image.
pub struct Image {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

impl ImageProxy {
    pub fn new(web: WebClient, dir: PathBuf, max_bytes: u64) -> Self {
        Self {
            web,
            dir,
            max_bytes,
            extra_host: None,
        }
    }

    pub fn allow_host_for_tests(mut self, host: &str) -> Self {
        self.extra_host = Some(host.to_owned());
        self
    }

    fn allowed(&self, url: &reqwest::Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        let with_port = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_owned(),
        };
        if self.extra_host.as_deref() == Some(with_port.as_str()) {
            return true;
        }
        url.scheme() == "https" && ALLOWED_HOSTS.contains(&host)
    }

    /// The CDN URL to fetch for `url` at width `w` (None = as given).
    pub fn sized(url: &reqwest::Url, w: Option<u32>) -> String {
        let Some(w) = w.map(|w| w.clamp(64, 1600)) else {
            return url.to_string();
        };
        match url.host_str() {
            Some(h) if h.ends_with("bblmw.com") && url.query().is_none() => {
                format!("{url}?x-oss-process=image/resize,w_{w}/format,webp")
            }
            Some("media.printables.com") if w <= 320 && !url.path().contains("/thumbs/") => {
                let path = url.path();
                match path.rsplit_once('/') {
                    Some((dir, file)) => {
                        format!(
                            "https://media.printables.com{dir}/thumbs/inside/320x240/png/{file}"
                        )
                    }
                    None => url.to_string(),
                }
            }
            _ => url.to_string(),
        }
    }

    fn key(fetch: &str) -> String {
        hex::encode(Sha256::digest(fetch.as_bytes()))
    }

    /// Serve `u` at width `w`, from the disk cache when present.
    pub async fn get(&self, u: &str, w: Option<u32>) -> Result<Image, WebError> {
        let url =
            reqwest::Url::parse(u).map_err(|_| WebError::Invalid("not an image URL".into()))?;
        if !self.allowed(&url) {
            return Err(WebError::Invalid(format!(
                "images are only fetched from the model sites ({})",
                url.host_str().unwrap_or("?")
            )));
        }
        let fetch = Self::sized(&url, w);
        let key = Self::key(&fetch);
        if let Some(img) = self.read_cached(&key) {
            return Ok(img);
        }
        let (bytes, content_type) = self.web.get_bytes(&fetch, IMAGE_MAX).await?;
        let content_type = sniff(&bytes).map_or(content_type, str::to_owned);
        if !content_type.starts_with("image/") {
            return Err(WebError::Invalid("the site did not send an image".into()));
        }
        self.write_cached(&key, &bytes, &content_type);
        Ok(Image {
            bytes,
            content_type,
        })
    }

    fn read_cached(&self, key: &str) -> Option<Image> {
        let path = self.dir.join(key);
        let bytes = std::fs::read(&path).ok()?;
        let content_type = std::fs::read_to_string(self.dir.join(format!("{key}.type"))).ok()?;
        // Touch for LRU.
        let _ = std::fs::File::options()
            .append(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
        Some(Image {
            bytes,
            content_type,
        })
    }

    fn write_cached(&self, key: &str, bytes: &[u8], ctype: &str) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let tmp = self.dir.join(format!("{key}.tmp"));
        if std::fs::write(&tmp, bytes).is_ok()
            && std::fs::write(self.dir.join(format!("{key}.type")), ctype).is_ok()
        {
            let _ = std::fs::rename(&tmp, self.dir.join(key));
        }
        let _ = std::fs::remove_file(&tmp);
        prune(&self.dir, self.max_bytes);
    }
}

/// The type from the first bytes (MakerWorld serves images as octet-stream).
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// Drop least recently used images until the folder is under `max`.
fn prune(dir: &Path, max: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = rd
        .filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.ends_with(".type") && !n.ends_with(".tmp")
        })
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            Some((
                e.path(),
                md.len(),
                md.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max {
        return;
    }
    files.sort_by_key(|f| f.2);
    for (path, size, _) in files {
        if total <= max {
            break;
        }
        let _ = std::fs::remove_file(&path);
        let mut t = path.clone().into_os_string();
        t.push(".type");
        let _ = std::fs::remove_file(PathBuf::from(t));
        total = total.saturating_sub(size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models_web::test_server::FakeSite;

    #[test]
    fn sizes_per_cdn() {
        let mw =
            reqwest::Url::parse("https://makerworld.bblmw.com/makerworld/model/X/design/a.jpg")
                .expect("url");
        assert_eq!(
            ImageProxy::sized(&mw, Some(400)),
            "https://makerworld.bblmw.com/makerworld/model/X/design/a.jpg?x-oss-process=image/resize,w_400/format,webp"
        );
        let pr =
            reqwest::Url::parse("https://media.printables.com/media/prints/1/images/2/hero.png")
                .expect("url");
        assert_eq!(
            ImageProxy::sized(&pr, Some(300)),
            "https://media.printables.com/media/prints/1/images/2/thumbs/inside/320x240/png/hero.png"
        );
        assert_eq!(ImageProxy::sized(&pr, Some(800)), pr.to_string());
        assert_eq!(ImageProxy::sized(&pr, None), pr.to_string());
    }

    #[tokio::test]
    async fn refuses_other_hosts() {
        let dir = tempfile::TempDir::new().expect("tmp");
        let p = ImageProxy::new(
            WebClient::new().expect("client"),
            dir.path().into(),
            1 << 20,
        );
        for bad in [
            "https://evil.example/x.png",
            "http://media.printables.com/x.png",
            "file:///etc/passwd",
            "https://127.0.0.1/x",
        ] {
            assert!(
                matches!(p.get(bad, None).await, Err(WebError::Invalid(_))),
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn caches_and_prunes() {
        let png = b"\x89PNG\r\n\x1a\nrest-of-image".to_vec();
        let site = FakeSite::start_raw(&[
            ("/a.png", 200, png.clone(), "application/octet-stream"),
            ("/b.png", 200, png.clone(), "image/png"),
            ("/page", 200, b"<html>".to_vec(), "text/html"),
        ])
        .await;
        let host = site.base.trim_start_matches("http://").to_owned();
        let dir = tempfile::TempDir::new().expect("tmp");
        // Room for one image only.
        let p = ImageProxy::new(
            WebClient::new().expect("client").without_gap(),
            dir.path().into(),
            30,
        )
        .allow_host_for_tests(&host);
        let a = p
            .get(&format!("{}/a.png", site.base), None)
            .await
            .expect("a");
        assert_eq!(a.content_type, "image/png");
        p.get(&format!("{}/a.png", site.base), None)
            .await
            .expect("a again");
        assert_eq!(site.hits("/a.png"), 1, "second read from disk");
        std::thread::sleep(std::time::Duration::from_millis(20));
        p.get(&format!("{}/b.png", site.base), None)
            .await
            .expect("b");
        let left = std::fs::read_dir(dir.path())
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|e| !e.file_name().to_string_lossy().ends_with(".type"))
            .count();
        assert_eq!(left, 1, "oldest image pruned");
        assert!(p.get(&format!("{}/page", site.base), None).await.is_err());
    }
}
