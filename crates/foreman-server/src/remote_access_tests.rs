//! Remote access: status parsing from a mocked `tailscale`, the serve command,
//! and the reachability check against a local stand-in server.

use axum::{routing::get, Json, Router};
use serde_json::json;

use super::*;

const RUNNING: &str = r#"{
  "BackendState": "Running",
  "Self": { "DNSName": "farm.tail1234.ts.net." },
  "MagicDNSSuffix": "tail1234.ts.net",
  "CurrentTailnet": { "MagicDNSSuffix": "tail1234.ts.net", "MagicDNSEnabled": true },
  "CertDomains": ["farm.tail1234.ts.net"]
}"#;

#[test]
fn running_machine_gives_name_and_url() {
    let t = parse_status(RUNNING.as_bytes());
    assert_eq!(t.state, TailscaleState::Running);
    assert_eq!(t.dns_name.as_deref(), Some("farm.tail1234.ts.net"));
    assert_eq!(t.tailnet.as_deref(), Some("tail1234.ts.net"));
    assert!(t.magic_dns && t.https_certs);
    assert_eq!(t.url().as_deref(), Some("https://farm.tail1234.ts.net"));
}

#[test]
fn certificates_off_and_signed_out() {
    let no_certs = parse_status(
        br#"{"BackendState":"Running","Self":{"DNSName":"farm.tail1234.ts.net."},"CertDomains":null}"#,
    );
    assert!(!no_certs.https_certs && !no_certs.magic_dns);
    let out = parse_status(br#"{"BackendState":"NeedsLogin","Self":{"DNSName":""}}"#);
    assert_eq!(out.state, TailscaleState::NeedsLogin);
    assert_eq!(out.url(), None);
    assert_eq!(parse_status(b"not json").state, TailscaleState::Error);
}

#[tokio::test]
async fn missing_command_is_not_an_error() {
    let t = detect_with(&[PathBuf::from("/nonexistent/tailscale")]).await;
    assert_eq!(t.state, TailscaleState::Missing);
}

/// A fake `tailscale` on disk: the first program that exists is the one asked.
#[cfg(unix)]
#[tokio::test]
async fn reads_the_command_output() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let script = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    };
    let ok = script("ok", &format!("cat <<'END'\n{RUNNING}\nEND"));
    let t = detect_with(&[dir.path().join("absent"), ok]).await;
    assert_eq!(t.state, TailscaleState::Running);

    let down = script("down", "echo 'failed to connect to tailscaled' >&2; exit 1");
    let t = detect_with(&[down]).await;
    assert_eq!(t.state, TailscaleState::Stopped);
    assert_eq!(t.detail.as_deref(), Some("failed to connect to tailscaled"));
}

#[test]
fn serve_command_uses_the_real_port() {
    assert_eq!(serve_command("0.0.0.0", 9090), "tailscale serve --bg 9090");
    assert_eq!(
        serve_command("127.0.0.1", 8123),
        "tailscale serve --bg 8123"
    );
    assert_eq!(serve_command("::", 9090), "tailscale serve --bg 9090");
    assert_eq!(
        serve_command("10.0.0.20", 9090),
        "tailscale serve --bg http://10.0.0.20:9090"
    );
}

async fn stand_in(body: serde_json::Value) -> String {
    let app = Router::new().route(
        "/api/info",
        get(move || {
            let body = body.clone();
            async move { Json(body) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn check_tells_this_server_from_others() {
    let client = reqwest::Client::new();
    let mine = stand_in(json!({ "server_id": "me" })).await;
    assert!(check_url(&client, &mine, "me").await.ok);

    let other = stand_in(json!({ "server_id": "them" })).await;
    let res = check_url(&client, &other, "me").await;
    assert!(!res.ok && res.message.contains("different Foreman"));

    let not_foreman = stand_in(json!({ "hello": 1 })).await;
    let res = check_url(&client, &not_foreman, "me").await;
    assert!(!res.ok && res.message.contains("Something else"));

    let res = check_url(&client, "http://127.0.0.1:1", "me").await;
    assert!(!res.ok, "{}", res.message);
}

#[tokio::test]
async fn check_needs_a_connected_tailscale() {
    let out = parse_status(br#"{"BackendState":"NeedsLogin"}"#);
    let res = check(&reqwest::Client::new(), &out, "me").await;
    assert!(!res.ok && res.url.is_none());
}
