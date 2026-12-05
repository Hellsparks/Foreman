//! A camera set by hand on a printer (`printer.camera_url`): one picture from an
//! HTTP snapshot URL (any `image/*`) or the first frame of an MJPEG stream
//! (`multipart/x-mixed-replace`, as most IP cameras and mjpg-streamer offer).
//! RTSP needs a video decoder (no Rust-only one; no ffmpeg at runtime): refused
//! with a hint to use the camera's snapshot or MJPEG URL.

use std::time::Duration;

use crate::error::AppError;

/// The whole grab, connect to last byte.
const GRAB_TIMEOUT: Duration = Duration::from_secs(6);
/// A snapshot bigger than this is not a camera picture.
const MAX_IMAGE: usize = 12 * 1024 * 1024;
/// Bytes of an MJPEG stream read while looking for one whole frame.
const MAX_STREAM_SCAN: usize = 8 * 1024 * 1024;

/// One picture: its content type and bytes.
#[derive(Debug, Clone)]
pub struct Frame {
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// Taken from an MJPEG stream (not a snapshot URL).
    pub from_stream: bool,
}

/// Why a URL can't be a camera feed, before any request: wrong scheme.
pub fn url_problem(url: &str) -> Option<String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if lower.starts_with("rtsp://") || lower.starts_with("rtsps://") {
        return Some(
            "RTSP video can't be shown here: use the camera's snapshot (JPEG) or MJPEG \
             URL (http://…)"
                .into(),
        );
    }
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Some("Enter an http:// or https:// URL of a snapshot or MJPEG stream".into());
    }
    match url::Url::parse(u) {
        Ok(p) if p.host_str().is_some_and(|h| !h.is_empty()) => None,
        _ => Some("Not a valid URL".into()),
    }
}

/// The first whole JPEG (FF D8 … FF D9) in `buf`, if one has arrived.
pub fn first_jpeg(buf: &[u8]) -> Option<&[u8]> {
    let start = buf.windows(2).position(|w| w == [0xFF, 0xD8])?;
    let end = buf[start + 2..]
        .windows(2)
        .position(|w| w == [0xFF, 0xD9])?;
    Some(&buf[start..start + 2 + end + 2])
}

/// Fetch one picture from `url`.
pub async fn grab_frame(http: &reqwest::Client, url: &str) -> Result<Frame, AppError> {
    if let Some(p) = url_problem(url) {
        return Err(AppError::InvalidInput(p));
    }
    match tokio::time::timeout(GRAB_TIMEOUT, grab(http, url.trim())).await {
        Ok(r) => r,
        Err(_) => Err(AppError::Driver(
            "the camera didn't send a picture within 6 s".into(),
        )),
    }
}

async fn grab(http: &reqwest::Client, url: &str) -> Result<Frame, AppError> {
    let mut resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::Driver(format!("camera not reachable: {e}")))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(AppError::Driver(format!(
            "the camera wants a login (HTTP {}): put it in the URL as http://user:password@…",
            status.as_u16()
        )));
    }
    if !status.is_success() {
        return Err(AppError::Driver(format!(
            "the camera answered HTTP {}",
            status.as_u16()
        )));
    }
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut buf = Vec::new();
    if ctype.starts_with("multipart/") {
        // MJPEG: read until the first whole JPEG frame.
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| AppError::Driver(format!("camera stream: {e}")))?
        {
            buf.extend_from_slice(&chunk);
            if let Some(jpeg) = first_jpeg(&buf) {
                return Ok(Frame {
                    content_type: "image/jpeg".into(),
                    bytes: jpeg.to_vec(),
                    from_stream: true,
                });
            }
            if buf.len() > MAX_STREAM_SCAN {
                break;
            }
        }
        return Err(AppError::Driver(
            "no JPEG frame in the camera's stream".into(),
        ));
    }
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Driver(format!("camera picture: {e}")))?
    {
        buf.extend_from_slice(&chunk);
        if buf.len() > MAX_IMAGE {
            return Err(AppError::Driver("the camera's picture is too big".into()));
        }
    }
    if ctype.starts_with("image/") || first_jpeg(&buf).is_some_and(|j| j.len() == buf.len()) {
        let content_type = if ctype.starts_with("image/") {
            ctype
        } else {
            "image/jpeg".into()
        };
        return Ok(Frame {
            content_type,
            bytes: buf,
            from_stream: false,
        });
    }
    let shown = if ctype.is_empty() {
        "no content type".to_owned()
    } else {
        ctype
    };
    Err(AppError::Driver(format!(
        "not a picture or MJPEG stream ({shown}): use the camera's snapshot or MJPEG URL, not its web page"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn urls() {
        assert!(url_problem("rtsp://10.0.0.5/live").is_some_and(|p| p.contains("RTSP")));
        assert!(url_problem("10.0.0.5/snap.jpg").is_some());
        assert!(url_problem("http://10.0.0.5/snap.jpg").is_none());
        assert!(url_problem("https://u:p@cam.local:8443/stream").is_none());
    }

    #[test]
    fn finds_a_jpeg_frame() {
        let mut b = b"--frame\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
        b.extend_from_slice(&[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9]);
        b.extend_from_slice(b"\r\n--frame\r\n");
        assert_eq!(first_jpeg(&b), Some(&[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9][..]));
        assert_eq!(first_jpeg(&b[..b.len() - 15]), None);
    }

    /// A tiny HTTP server: answers every request with `head` then `body`, and keeps
    /// the connection open afterwards (like a stream).
    async fn serve(head: &'static str, body: Vec<u8>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = l.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let body = body.clone();
                tokio::spawn(async move {
                    let mut req = [0u8; 1024];
                    let _ = s.read(&mut req).await;
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(&body).await;
                    tokio::time::sleep(Duration::from_secs(30)).await;
                });
            }
        });
        format!("http://{addr}/cam")
    }

    #[tokio::test]
    async fn grabs_snapshot_and_stream_frame() {
        let http = reqwest::Client::new();
        let jpeg = vec![0xFF, 0xD8, 9, 9, 0xFF, 0xD9];
        let snap = serve(
            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 6\r\n\r\n",
            jpeg.clone(),
        )
        .await;
        let f = grab_frame(&http, &snap).await.expect("snapshot");
        assert_eq!((f.bytes.clone(), f.from_stream), (jpeg.clone(), false));

        let mut part = b"--b\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
        part.extend_from_slice(&jpeg);
        part.extend_from_slice(b"\r\n");
        let stream = serve(
            "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=b\r\n\r\n",
            part,
        )
        .await;
        let f = grab_frame(&http, &stream).await.expect("stream frame");
        assert_eq!((f.bytes, f.from_stream), (jpeg, true));

        let page = serve(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 6\r\n\r\n",
            b"<html>".to_vec(),
        )
        .await;
        let e = grab_frame(&http, &page).await.expect_err("web page");
        assert!(e.to_string().contains("text/html"), "{e}");
    }
}
