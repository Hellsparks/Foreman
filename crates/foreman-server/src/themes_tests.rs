//! Saved skins: CRUD, validation, CSS checks, ids.

use axum::http::StatusCode;
use serde_json::json;

use crate::{
    api::themes::{check_css, slug, valid_id, validate},
    spools_tests::{call, login},
};

#[test]
fn ids_and_slugs() {
    assert_eq!(slug("Orca-style (dark)"), "orca-style-dark");
    assert_eq!(slug("  ***  "), "skin");
    assert_eq!(slug("Øvre del"), "vre-del");
    assert!(slug(&"x".repeat(200)).len() <= 48);
    assert!(valid_id("orca-style-2"));
    assert!(!valid_id(""));
    assert!(!valid_id("-x"));
    assert!(!valid_id("../secret"));
    assert!(!valid_id("A"));
    assert!(!valid_id("a.json"));
}

#[test]
fn css_may_not_reach_other_hosts() {
    assert!(check_css(".x { color: var(--fw-text); }").is_ok());
    assert!(check_css("@font-face { src: url(/theme/fonts/a.woff2) } a { color: red }").is_ok());
    assert!(check_css(".x { background: url(\"data:image/svg+xml;utf8,<svg/>\") }").is_ok());
    assert!(check_css("@import url(/x.css);").is_err());
    assert!(check_css(".x { background: url(https://evil.example/p.png) }").is_err());
    assert!(check_css(".x { background: url( 'HTTP://evil.example/p.png') }").is_err());
    assert!(check_css(".x { background: url(//evil.example/p.png) }").is_err());
    assert!(check_css(&"a".repeat(1024 * 1024 + 1)).is_err());
}

#[test]
fn shape() {
    assert!(validate(&json!({ "name": "A", "tokens": {} })).is_ok());
    assert!(
        validate(&json!({ "name": "A", "tokens": {}, "light": {}, "dark": {}, "css": "" })).is_ok()
    );
    assert!(validate(&json!([])).is_err());
    assert!(validate(&json!({ "tokens": {} })).is_err());
    assert!(validate(&json!({ "name": " ", "tokens": {} })).is_err());
    assert!(validate(&json!({ "name": "A" })).is_err());
    assert!(validate(&json!({ "name": "A", "tokens": {}, "script": "x" })).is_err());
    assert!(validate(&json!({ "name": "A", "tokens": {}, "dark": [] })).is_err());
    assert!(validate(&json!({ "name": "A", "tokens": {}, "css": 3 })).is_err());
}

#[tokio::test]
async fn save_list_replace_delete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (app, _) = crate::auth_api_tests::app(&dir, true).await;
    let auth = login(&app).await;

    let (s, v) = call(&app, "GET", "/api/themes", &auth, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!([]));

    let skin = json!({ "name": " Orca-style ", "tokens": { "--fw-radius": "4px" }, "css": ".x{}" });
    let (s, v) = call(&app, "POST", "/api/themes", &auth, Some(skin.clone())).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["id"], "orca-style");
    assert_eq!(v["theme"]["name"], "Orca-style");
    assert!(dir.path().join("themes/orca-style.json").is_file());

    // Same name again: a second id, not an overwrite.
    let (s, v) = call(&app, "POST", "/api/themes", &auth, Some(skin)).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["id"], "orca-style-2");

    let (s, v) = call(
        &app,
        "POST",
        "/api/themes",
        &auth,
        Some(json!({ "name": "Bad", "tokens": {}, "css": "@import url(x)" })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().expect("error").contains("@import"));

    let (s, v) = call(
        &app,
        "PUT",
        "/api/themes/orca-style-2",
        &auth,
        Some(json!({ "name": "Another", "tokens": {} })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["theme"]["name"], "Another");

    let (_, v) = call(&app, "GET", "/api/themes", &auth, None).await;
    let names: Vec<&str> = v
        .as_array()
        .expect("list")
        .iter()
        .map(|s| s["theme"]["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Another", "Orca-style"]);

    let (s, _) = call(
        &app,
        "PUT",
        "/api/themes/nope",
        &auth,
        Some(json!({ "name": "X", "tokens": {} })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "DELETE", "/api/themes/..%2Fforeman", &auth, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, _) = call(&app, "DELETE", "/api/themes/orca-style", &auth, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = call(&app, "DELETE", "/api/themes/orca-style", &auth, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Needs sign-in.
    let (s, _) = call(&app, "GET", "/api/themes", "", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn files_that_are_not_skins_are_skipped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (app, _) = crate::auth_api_tests::app(&dir, true).await;
    let auth = login(&app).await;
    std::fs::create_dir_all(dir.path().join("themes")).expect("mkdir");
    std::fs::write(dir.path().join("themes/broken.json"), b"{ nope").expect("write");
    std::fs::write(
        dir.path().join("themes/Upper.json"),
        br#"{"name":"U","tokens":{}}"#,
    )
    .expect("write");
    std::fs::write(
        dir.path().join("themes/ok.json"),
        br#"{"name":"Ok","tokens":{}}"#,
    )
    .expect("write");
    let (_, v) = call(&app, "GET", "/api/themes", &auth, None).await;
    assert_eq!(
        v,
        json!([{ "id": "ok", "theme": { "name": "Ok", "tokens": {} } }])
    );
}
