//! `GET /api/search` (command palette) through the REST API.

use foreman_core::domain::FirmwareKind;
use serde_json::Value;

use crate::spools_tests::{add_printer, add_spool, call, setup};

fn kinds(b: &Value) -> Vec<(String, String)> {
    b["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|h| {
            (
                h["kind"].as_str().unwrap_or("").to_string(),
                h["title"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn search_spans_kinds_and_links_each_hit() {
    let (_dir, app, state, auth) = setup().await;
    let hell = add_printer(&state, "HellV0", FirmwareKind::Moonraker).await;
    add_printer(&state, "Bambu X1", FirmwareKind::Bambu).await;
    let sm = state.tracking.spools().expect("spoolman");
    let petg = add_spool(sm, "PETG", "FF0000", 640.0).await;
    add_spool(sm, "PLA", "000000", 1000.0).await;
    let tmp = state.library.tmp_dir().join("hell_bracket.gcode");
    std::fs::write(&tmp, b"x").expect("seed");
    let file = state
        .library
        .add_file("", "hell_bracket.gcode", &tmp)
        .await
        .expect("add");

    // "hell": the printer and the file, nothing else.
    let (st, b) = call(&app, "GET", "/api/search?q=hell", &auth, None).await;
    assert_eq!(st, 200, "{b}");
    let k = kinds(&b);
    assert!(k.contains(&("printer".into(), "HellV0".into())), "{k:?}");
    assert!(
        k.contains(&("file".into(), "hell_bracket.gcode".into())),
        "{k:?}"
    );
    assert!(!k.iter().any(|(kind, _)| kind == "spool"), "{k:?}");
    let hit = |kind: &str| {
        b["hits"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["kind"] == kind))
            .cloned()
            .expect("hit")
    };
    assert_eq!(hit("printer")["href"], format!("/printer/{hell}"));
    assert_eq!(hit("file")["href"], format!("/library?file={}", file.id));
    // Grouped in kind order: printers before files.
    let pos = |kind: &str| k.iter().position(|(x, _)| x == kind).expect("kind");
    assert!(pos("printer") < pos("file"));

    // Spools by material and by #id; the spool hit carries its colour and link.
    let (_, b) = call(&app, "GET", "/api/search?q=petg", &auth, None).await;
    let spool = b["hits"]
        .as_array()
        .and_then(|a| a.iter().find(|h| h["kind"] == "spool"))
        .cloned()
        .expect("spool");
    assert_eq!(spool["id"], petg);
    assert_eq!(spool["href"], format!("/filament?spool={petg}"));
    assert_eq!(spool["colours"][0], "FF0000");
    assert!(
        spool["subtitle"].as_str().unwrap_or("").contains("640 g"),
        "{spool}"
    );
    let (_, b) = call(
        &app,
        "GET",
        &format!("/api/search?q=%23{petg}"),
        &auth,
        None,
    )
    .await;
    assert!(
        kinds(&b)
            .iter()
            .any(|(kind, t)| kind == "spool" && t.starts_with(&format!("#{petg} "))),
        "{b}"
    );
    // "#1" puts spool 1 before spools 10, 11… that also start with "#1".
    for _ in 0..10 {
        add_spool(sm, "ASA", "0000FF", 500.0).await;
    }
    let (_, b) = call(&app, "GET", "/api/search?q=%231", &auth, None).await;
    let first = b["hits"]
        .as_array()
        .and_then(|a| a.iter().find(|h| h["kind"] == "spool"))
        .cloned()
        .expect("spool");
    assert_eq!(first["id"], 1, "{b}");
    // The filament of that spool shows up too, linked to the Filaments tab.
    let (_, b) = call(&app, "GET", "/api/search?q=petg%20test", &auth, None).await;
    let fil = b["hits"]
        .as_array()
        .and_then(|a| a.iter().find(|h| h["kind"] == "filament"))
        .cloned()
        .expect("filament");
    assert!(
        fil["href"]
            .as_str()
            .unwrap_or("")
            .starts_with("/filament?tab=filaments&filament="),
        "{fil}"
    );

    // Every word must match; an empty query returns nothing.
    let (_, b) = call(
        &app,
        "GET",
        "/api/search?q=petg%20nothinglikethis",
        &auth,
        None,
    )
    .await;
    assert!(b["hits"].as_array().expect("hits").is_empty(), "{b}");
    let (_, b) = call(&app, "GET", "/api/search?q=%20", &auth, None).await;
    assert!(b["hits"].as_array().expect("hits").is_empty(), "{b}");
    assert!(
        b["unavailable"].as_array().expect("unavailable").is_empty(),
        "{b}"
    );

    // Per-kind limit.
    for n in 0..4 {
        add_spool(sm, "PETG", "00FF00", 100.0 + f64::from(n)).await;
    }
    let (_, b) = call(&app, "GET", "/api/search?q=petg&limit=2", &auth, None).await;
    assert_eq!(
        kinds(&b).iter().filter(|(kind, _)| kind == "spool").count(),
        2,
        "{b}"
    );

    // Signed out: refused.
    let (st, _) = call(&app, "GET", "/api/search?q=hell", "", None).await;
    assert_eq!(st, 401);
}
