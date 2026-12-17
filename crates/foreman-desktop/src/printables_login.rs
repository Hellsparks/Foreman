//! "Sign in to Printables" in the desktop app (doc 24 W6b).
//!
//! A separate window shows printables.com's own login. The person signs in there
//! themselves and solves any captcha; Foreman automates nothing in that page. Foreman
//! only reads the one cookie printables.com keeps its API sign-in in
//! ([`SIGN_IN_COOKIE`]), and only for printables.com. Then it closes the window. The
//! window is private (incognito): its session is not kept. It gets no Foreman commands:
//! remote pages have no IPC, and its capability file grants nothing.

use std::time::{Duration, Instant};

use foreman_core::models_web::printables::{clean_token, SIGN_IN_COOKIE};
use tauri::{Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "printables-login";
const LOGIN_URL: &str = "https://www.printables.com/login";
/// The only address whose cookies are read.
const COOKIE_URL: &str = "https://www.printables.com/";
const POLL: Duration = Duration::from_secs(1);
/// The window closes by itself if nobody signs in by then.
const WAIT: Duration = Duration::from_secs(15 * 60);

/// Pages the window may load: secure web pages only (the login hops between
/// printables.com, account.prusa3d.com and the captcha provider).
pub fn allowed(url: &url::Url) -> bool {
    url.scheme() == "https" || url.as_str() == "about:blank"
}

/// The sign-in token among printables.com's cookies, once there is a real one (the site
/// may keep a placeholder such as `false` while signed out).
pub fn token_from<'a>(cookies: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<String> {
    cookies
        .into_iter()
        .find(|(name, _)| *name == SIGN_IN_COOKIE)
        .and_then(|(_, v)| clean_token(v))
        .filter(|t| t.len() >= 20)
}

/// Open the window and wait until the person has signed in (the token), closed the
/// window (`None`) or the wait ran out (an error). One window at a time.
pub async fn sign_in<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<Option<String>, String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_focus();
        return Err("The Printables sign-in window is already open.".into());
    }
    let login = url::Url::parse(LOGIN_URL).map_err(|e| e.to_string())?;
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(login))
        .title("Sign in to Printables")
        .inner_size(520.0, 760.0)
        .incognito(true)
        .on_navigation(allowed)
        .build()
        .map_err(|e| e.to_string())?;
    drop(window);
    let cookie_url = url::Url::parse(COOKIE_URL).map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        tokio::time::sleep(POLL).await;
        let Some(w) = app.get_webview_window(LABEL) else {
            return Ok(None);
        };
        // Reading cookies blocks (and deadlocks WebView2 on the main thread).
        let (reader, url) = (w.clone(), cookie_url.clone());
        let cookies = tauri::async_runtime::spawn_blocking(move || reader.cookies_for_url(url))
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        if let Some(token) = token_from(cookies.iter().map(|c| (c.name(), c.value()))) {
            let _ = w.destroy();
            tracing::info!("printables: signed in through the desktop window");
            return Ok(Some(token));
        }
        if started.elapsed() > WAIT {
            let _ = w.destroy();
            return Err("Nobody signed in to Printables within 15 minutes.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secure_pages_load() {
        for ok in [
            "https://www.printables.com/login",
            "https://account.prusa3d.com/login/",
            "about:blank",
        ] {
            assert!(allowed(&url::Url::parse(ok).expect("url")), "{ok}");
        }
        for bad in [
            "http://www.printables.com/",
            "file:///etc/passwd",
            "tauri://localhost",
        ] {
            assert!(!allowed(&url::Url::parse(bad).expect("url")), "{bad}");
        }
    }

    #[test]
    fn only_the_sign_in_cookie_counts() {
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjE3OTc1MzQwMDB9.c2ln";
        let cookie = format!("Bearer%20{jwt}");
        assert_eq!(
            token_from([("other", "x"), (SIGN_IN_COOKIE, cookie.as_str())]).as_deref(),
            Some(jwt)
        );
        assert_eq!(token_from([(SIGN_IN_COOKIE, "false")]), None);
        assert_eq!(token_from([("auth.refresh_token", jwt)]), None);
        assert_eq!(token_from([]), None);
    }
}
