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
    assert_eq!(
        t.url_on(443).as_deref(),
        Some("https://farm.tail1234.ts.net")
    );
    assert_eq!(
        t.url_on(8443).as_deref(),
        Some("https://farm.tail1234.ts.net:8443")
    );
}

#[test]
fn certificates_off_and_signed_out() {
    let no_certs = parse_status(
        br#"{"BackendState":"Running","Self":{"DNSName":"farm.tail1234.ts.net."},"CertDomains":null}"#,
    );
    assert!(!no_certs.https_certs && !no_certs.magic_dns);
    let out = parse_status(br#"{"BackendState":"NeedsLogin","Self":{"DNSName":""}}"#);
    assert_eq!(out.state, TailscaleState::NeedsLogin);
    assert_eq!(out.url_on(443), None);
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
    assert_eq!(
        serve_command("0.0.0.0", 9090, 443),
        "tailscale serve --bg 9090"
    );
    assert_eq!(
        serve_command("127.0.0.1", 8123, 443),
        "tailscale serve --bg 8123"
    );
    assert_eq!(serve_command("::", 9090, 443), "tailscale serve --bg 9090");
    assert_eq!(
        serve_command("10.0.0.20", 9090, 443),
        "tailscale serve --bg http://10.0.0.20:9090"
    );
}

#[test]
fn serve_command_names_any_port_but_443() {
    assert_eq!(
        serve_command("0.0.0.0", 9090, 8443),
        "tailscale serve --bg --https=8443 9090"
    );
    assert_eq!(
        serve_command("10.0.0.20", 9090, 10000),
        "tailscale serve --bg --https=10000 http://10.0.0.20:9090"
    );
}

/// What `tailscale serve status --json` printed on the owner's machine with
/// another app (a local service on port 7766) on 443.
const OTHER_APP_ON_443: &str = r#"{
  "TCP": { "443": { "HTTPS": true } },
  "Web": {
    "farm.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:7766" } } }
  }
}"#;

fn serving(json: &str) -> Vec<ServeEntry> {
    parse_serve(json.as_bytes()).expect("serve status")
}

#[test]
fn reads_what_is_published() {
    assert_eq!(
        serving(OTHER_APP_ON_443),
        vec![ServeEntry {
            port: 443,
            path: "/".into(),
            target: "http://127.0.0.1:7766".into()
        }]
    );
    assert!(serving("{}").is_empty());
    assert!(serving("").is_empty());
    assert_eq!(parse_serve(b"not json"), None);
    // A raw TCP forward and a session that stays in the foreground count too.
    let more = serving(
        r#"{
          "TCP": { "5432": { "TCPForward": "127.0.0.1:5432" } },
          "Foreground": { "abc": { "Web": { "farm.tail1234.ts.net:10000": {
            "Handlers": { "/docs": { "Path": "/srv/docs" } } } } } }
        }"#,
    );
    let at: Vec<(u16, &str)> = more.iter().map(|e| (e.port, e.path.as_str())).collect();
    assert_eq!(at, [(5432, ""), (10000, "/docs")]);
}

#[test]
fn free_443_is_used() {
    let p = plan(Some(&serving("{}")), "0.0.0.0", 9090);
    assert_eq!(
        (p.https_port, p.published, p.note),
        (Some(443), false, None)
    );
}

#[test]
fn another_app_on_443_is_never_replaced() {
    let others = serving(OTHER_APP_ON_443);
    let p = plan(Some(&others), "0.0.0.0", 9090);
    assert_eq!(p.https_port, Some(8443));
    assert!(!p.published);
    let note = p.note.expect("note");
    assert!(
        note.contains("http://127.0.0.1:7766") && note.contains("443"),
        "{note}"
    );

    let ts = parse_status(RUNNING.as_bytes());
    let o = overview(ts, Some(others), "0.0.0.0", 9090);
    assert_eq!(
        o.serve_command.as_deref(),
        Some("tailscale serve --bg --https=8443 9090")
    );
    assert_eq!(o.url.as_deref(), Some("https://farm.tail1234.ts.net:8443"));
    assert_eq!(o.serving.len(), 1);
}

#[test]
fn skips_every_port_in_use() {
    let both = serving(
        r#"{ "Web": {
          "farm.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:7766" } } },
          "farm.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:3000" } } } } }"#,
    );
    assert_eq!(plan(Some(&both), "0.0.0.0", 9090).https_port, Some(10000));

    let all = serving(
        r#"{ "Web": {
          "farm.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:1" } } },
          "farm.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:2" } } },
          "farm.tail1234.ts.net:10000": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:3" } } } } }"#,
    );
    let p = plan(Some(&all), "0.0.0.0", 9090);
    assert_eq!(p.https_port, None);
    let o = overview(parse_status(RUNNING.as_bytes()), Some(all), "0.0.0.0", 9090);
    assert!(o.serve_command.is_none() && o.url.is_none() && o.port_note.is_some());
}

#[test]
fn an_already_published_foreman_is_shown_not_republished() {
    let mine = serving(
        r#"{ "Web": {
          "farm.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:7766" } } },
          "farm.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:9090" } } } } }"#,
    );
    let p = plan(Some(&mine), "0.0.0.0", 9090);
    assert_eq!((p.https_port, p.published), (Some(8443), true));
    let o = overview(
        parse_status(RUNNING.as_bytes()),
        Some(mine),
        "0.0.0.0",
        9090,
    );
    assert!(o.published && o.serve_command.is_none());
    assert_eq!(o.url.as_deref(), Some("https://farm.tail1234.ts.net:8443"));
    // Another Foreman's port, or a sub-path, isn't this one.
    let not_mine = serving(
        r#"{ "Web": { "farm.tail1234.ts.net:443": { "Handlers": {
          "/": { "Proxy": "http://127.0.0.1:9191" }, "/x": { "Proxy": "http://127.0.0.1:9090" } } } } }"#,
    );
    assert!(!plan(Some(&not_mine), "0.0.0.0", 9090).published);
}

#[test]
fn an_unreadable_config_picks_the_port_that_replaces_nothing() {
    let p = plan(None, "0.0.0.0", 9090);
    assert_eq!(p.https_port, Some(8443));
    assert!(p.note.is_some_and(|n| n.contains("Couldn't read")));
    // Before Tailscale is connected: the same port, and no scary note.
    let o = overview(
        parse_status(br#"{"BackendState":"Stopped"}"#),
        None,
        "0.0.0.0",
        9090,
    );
    assert_eq!(o.https_port, Some(8443));
    assert!(o.port_note.is_none());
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
    let res = check(&reqwest::Client::new(), &out, None, "0.0.0.0", 9090, "me").await;
    assert!(!res.ok && res.url.is_none());
}

#[tokio::test]
async fn check_has_nowhere_to_look_when_every_port_is_taken() {
    let all = serving(
        r#"{ "Web": {
          "farm.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:1" } } },
          "farm.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:2" } } },
          "farm.tail1234.ts.net:10000": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:3" } } } } }"#,
    );
    let ts = parse_status(RUNNING.as_bytes());
    let res = check(
        &reqwest::Client::new(),
        &ts,
        Some(&all),
        "0.0.0.0",
        9090,
        "me",
    )
    .await;
    assert!(!res.ok && res.message.contains("No free HTTPS port"));
}

/// A fake `tailscale` that answers `serve status --json`.
#[cfg(unix)]
#[tokio::test]
async fn reads_serve_status_from_the_command() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let script = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    };
    let ok = script(
        "ok",
        &format!("[ \"$1 $2\" = \"serve status\" ] && cat <<'END'\n{OTHER_APP_ON_443}\nEND"),
    );
    let got = serve_status_with(&[dir.path().join("absent"), ok]).await;
    assert_eq!(got.map(|v| v.len()), Some(1));

    let denied = script("denied", "echo 'access denied' >&2; exit 1");
    assert_eq!(serve_status_with(&[denied]).await, None);
}
