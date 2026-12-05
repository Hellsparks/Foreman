//! The printer's own web UI (Mainsail / Fluidd) in a Foreman popup window.
//!
//! One frameless window per printer (label `native-ui-<id>`): opening it again
//! focuses the open one. The page is Foreman's own frontend in its native-UI mode
//! (thin title bar from the shared window-chrome module + an iframe of the web UI).
//! Size, position and maximized state are kept per printer in `native-ui.json`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tauri::{Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const FILE: &str = "native-ui.json";
const LABEL_PREFIX: &str = "native-ui-";
const DEFAULT_SIZE: (f64, f64) = (1200.0, 800.0);
const MIN_SIZE: (f64, f64) = (480.0, 320.0);

pub fn path(app_data: &Path) -> PathBuf {
    app_data.join(FILE)
}

/// The window label for one printer: one window per printer.
pub fn label(printer_id: i64) -> String {
    format!("{LABEL_PREFIX}{printer_id}")
}

/// The printer id of a native-UI window label.
pub fn printer_of(label: &str) -> Option<i64> {
    label.strip_prefix(LABEL_PREFIX)?.parse().ok()
}

/// What to open: the frontend passes what the server said in `native_ui`.
#[derive(Debug, Clone, Deserialize)]
pub struct OpenRequest {
    pub printer_id: i64,
    pub printer_name: String,
    /// "Mainsail" / "Fluidd".
    pub kind: String,
    /// The web UI address (http or https).
    pub url: String,
    /// The web UI allows framing. OctoPrint doesn't by default: its window then
    /// loads the web UI itself, with the system title bar.
    #[serde(default = "framed_default")]
    pub frameable: bool,
}

fn framed_default() -> bool {
    true
}

/// Where a window was last, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

pub fn load(file: &Path) -> HashMap<i64, Geometry> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(file: &Path, all: &HashMap<i64, Geometry>) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    std::fs::write(file, json).map_err(|e| e.to_string())
}

/// Only plain web addresses are framed or handed to the browser.
pub fn web_url(url: &str) -> Result<url::Url, String> {
    let u = url::Url::parse(url.trim()).map_err(|e| format!("{url}: {e}"))?;
    match u.scheme() {
        "http" | "https" if u.host_str().is_some() => Ok(u),
        _ => Err(format!("not a web address: {url}")),
    }
}

/// The frontend page for the window: `index.html` in native-UI mode.
pub fn page(req: &OpenRequest) -> Result<String, String> {
    let url = web_url(&req.url)?;
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("window", "native-ui")
        .append_pair("printer", &req.printer_id.to_string())
        .append_pair("name", &req.printer_name)
        .append_pair("kind", &req.kind)
        .append_pair("url", url.as_str())
        .finish();
    Ok(format!("index.html?{q}"))
}

/// Focus the printer's window if it is open, else open it. Returns true when a new
/// window was made.
pub fn open<R: Runtime>(
    app: &tauri::AppHandle<R>,
    req: &OpenRequest,
    saved: Option<Geometry>,
) -> Result<bool, String> {
    let label = label(req.printer_id);
    if let Some(w) = app.get_webview_window(&label) {
        focus(&w);
        return Ok(false);
    }
    let (w, h) = saved
        .map(|g| (f64::from(g.width), f64::from(g.height)))
        .unwrap_or(DEFAULT_SIZE);
    // A web UI that refuses framing (X-Frame-Options) can't sit under Foreman's
    // title bar: the window shows it directly, with the system's title bar.
    let (url, decorated) = if req.frameable {
        (WebviewUrl::App(page(req)?.into()), false)
    } else {
        (WebviewUrl::External(web_url(&req.url)?), true)
    };
    let mut b = WebviewWindowBuilder::new(app, &label, url)
        .title(format!("{} · {}", req.printer_name, req.kind))
        .decorations(decorated)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1);
    if let Some(g) = saved {
        // Physical pixels were saved; the builder takes logical ones at scale 1,
        // which is close enough for a first frame and exact on unscaled screens.
        // (Wayland ignores client positions; the compositor places the window.)
        b = b.position(f64::from(g.x), f64::from(g.y));
    }
    let win = b.inner_size(w, h).build().map_err(|e| e.to_string())?;
    if saved.is_some_and(|g| g.maximized) {
        let _ = win.maximize();
    }
    Ok(true)
}

fn focus<R: Runtime>(w: &WebviewWindow<R>) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
}

/// The window's current geometry, keeping the last restored size while maximized
/// (so un-maximizing next time gives the size the user chose).
pub fn current<R: Runtime>(w: &tauri::Window<R>, previous: Option<Geometry>) -> Option<Geometry> {
    let maximized = w.is_maximized().unwrap_or(false);
    if maximized {
        return previous
            .map(|g| Geometry {
                maximized: true,
                ..g
            })
            .or_else(|| {
                let s = w.inner_size().ok()?;
                Some(Geometry {
                    x: 0,
                    y: 0,
                    width: s.width,
                    height: s.height,
                    maximized: true,
                })
            });
    }
    let pos = w.outer_position().ok()?;
    let size = w.inner_size().ok()?;
    Some(Geometry {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: i64) -> OpenRequest {
        OpenRequest {
            printer_id: id,
            printer_name: "Sim & Co".into(),
            kind: "Mainsail".into(),
            url: "http://10.0.0.11/".into(),
            frameable: true,
        }
    }

    #[test]
    fn labels_are_one_per_printer() {
        assert_eq!(label(7), "native-ui-7");
        assert_eq!(printer_of("native-ui-7"), Some(7));
        assert_eq!(printer_of("main"), None);
        assert_eq!(printer_of("native-ui-x"), None);
    }

    #[test]
    fn page_carries_the_request_encoded() {
        let p = page(&req(7)).expect("page");
        assert!(
            p.starts_with("index.html?window=native-ui&printer=7&"),
            "{p}"
        );
        assert!(p.contains("name=Sim+%26+Co"), "{p}");
        assert!(p.contains("url=http%3A%2F%2F10.0.0.11%2F"), "{p}");
    }

    #[test]
    fn only_web_addresses() {
        assert!(web_url("https://voron.local:8443/").is_ok());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "tauri://localhost",
            "nonsense",
        ] {
            assert!(web_url(bad).is_err(), "{bad}");
            assert!(
                page(&OpenRequest {
                    url: bad.into(),
                    ..req(1)
                })
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn geometry_round_trips() {
        let dir = std::env::temp_dir().join(format!("foreman-native-ui-{}", std::process::id()));
        let file = path(&dir);
        let mut all = HashMap::new();
        all.insert(
            7,
            Geometry {
                x: 10,
                y: 20,
                width: 900,
                height: 600,
                maximized: true,
            },
        );
        save(&file, &all).expect("save");
        assert_eq!(load(&file), all);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load(&file).is_empty());
    }

    #[test]
    fn opening_twice_focuses_the_same_window() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("mock app");
        let h = app.handle();
        assert!(open(h, &req(7), None).expect("first open"));
        assert!(!open(h, &req(7), None).expect("second open"));
        // Another printer gets its own window.
        assert!(open(h, &req(8), None).expect("other printer"));
        let mut labels: Vec<String> = h
            .webview_windows()
            .keys()
            .filter(|l| printer_of(l).is_some())
            .cloned()
            .collect();
        labels.sort();
        assert_eq!(labels, vec!["native-ui-7", "native-ui-8"]);
    }
}
