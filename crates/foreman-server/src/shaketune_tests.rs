//! Shake&Tune archive against a fake Moonraker: copy once, analyse, note, keep
//! only the newest raw files.

use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use foreman_core::{
    domain::{CreatePrinter, FirmwareKind},
    driver::{PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile, ShakeTuneCaps},
    error::AppError,
    events::PrinterStatus,
    repo,
};
use serde_json::{json, Value};

use crate::{auth_api_tests::app, shaketune};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfakeIEND\xae\x42\x60\x82";
const WRITTEN: f64 = 1_700_000_000.0;

struct Klipper {
    keep_raw: bool,
}

impl Klipper {
    fn caps(&self) -> PrinterCapabilities {
        PrinterCapabilities {
            shaketune: Some(ShakeTuneCaps {
                square_corner_velocity: Some(6.0),
                result_folder: "~/printer_data/config/ShakeTune_results".into(),
                number_of_results_to_keep: 10,
                keep_raw_data: self.keep_raw,
                show_macros_in_webui: true,
                max_freq: 200.0,
                kinematics: Some("corexy".into()),
            }),
            ..Default::default()
        }
    }
}

#[async_trait]
impl PrinterDriver for Klipper {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(self.caps())
    }
    async fn disconnect(&self) -> Result<(), AppError> {
        Ok(())
    }
    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(self.caps())
    }
    async fn send_command(&self, _cmd: PrinterCommand) -> Result<(), AppError> {
        panic!("the archive never sends commands")
    }
    async fn list_files(&self, _p: Option<&str>) -> Result<Vec<PrinterFile>, AppError> {
        Ok(vec![])
    }
    async fn upload_file(&self, _p: &str, _d: Vec<u8>) -> Result<(), AppError> {
        panic!("the archive never writes to the printer")
    }
    async fn delete_file(&self, _p: &str) -> Result<(), AppError> {
        panic!("the archive never deletes on the printer")
    }
    async fn start_print(&self, _p: &str) -> Result<(), AppError> {
        panic!("tests never start a print")
    }
    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Err(AppError::Driver("offline".into()))
    }
}

/// One second of a 50 Hz tone at 3200 Hz, as `.stdata`.
fn stdata() -> Vec<u8> {
    let samples: Vec<[f64; 4]> = (0..3200)
        .map(|i| {
            let t = f64::from(i) / 3200.0;
            let a = (std::f64::consts::TAU * 50.0 * t).sin() * 100.0;
            [t, a, a, a]
        })
        .collect();
    let line = format!("{}\n", json!({"name": "axis_X", "samples": samples}));
    zstd::encode_all(line.as_bytes(), 3).expect("zstd")
}

/// Moonraker with two X shaper results, the older one without raw data.
async fn moonraker() -> String {
    moonraker_in("Ready").await
}

async fn moonraker_in(idle: &'static str) -> String {
    async fn directory(
        Query(q): Query<std::collections::HashMap<String, String>>,
    ) -> Result<Json<Value>, StatusCode> {
        if q.get("path").map(String::as_str) != Some("config/ShakeTune_results/input_shaper") {
            return Err(StatusCode::NOT_FOUND);
        }
        let file = |name: &str, modified: f64| json!({"filename": name, "modified": modified});
        Ok(Json(json!({"result": {"files": [
            file("inputshaper_20231114_1_X.png", WRITTEN),
            file("inputshaper_20231114_1_X.stdata", WRITTEN),
            file("inputshaper_20231101_1_X.png", WRITTEN - 1000.0),
        ]}})))
    }
    async fn file(Path(path): Path<String>) -> Vec<u8> {
        if path.ends_with(".png") {
            PNG.to_vec()
        } else {
            stdata()
        }
    }
    let router = Router::new()
        .route(
            "/server/files/roots",
            get(|| async { Json(json!({"result": [{"name": "config", "path": "/home/pi/printer_data/config"}]})) }),
        )
        .route(
            "/printer/objects/query",
            get(move || async move {
                Json(json!({"result": {"status": {"idle_timeout": {"state": idle}}}}))
            }),
        )
        .route("/server/files/directory", get(directory))
        .route("/server/files/{*path}", get(file))
        .route(
            "/server/gcode_store",
            get(|| async {
                Json(json!({"result": {"gcode_store": [
                    {"message": "AXES_SHAPER_CALIBRATION AXIS=X", "time": WRITTEN - 100.0, "type": "command"},
                    {"message": "// Recommended filters:", "time": WRITTEN - 1.0, "type": "response"},
                    {"message": "//     -> Best shaper: MZV @ 50.0 Hz (with a damping ratio of 0.060)", "time": WRITTEN - 1.0, "type": "response"},
                ]}}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

#[tokio::test]
async fn copies_nothing_while_the_printer_is_busy() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (_router, state) = app(&dir, true).await;
    let pool = state.foreman_db.pool.clone();
    let printer = repo::printer::create(
        &pool,
        CreatePrinter {
            name: "Voron".into(),
            firmware: FirmwareKind::Moonraker,
            primary_url: Some(moonraker_in("Printing").await),
            ..serde_json::from_value(json!({"name": "x", "firmware": "moonraker"})).expect("create")
        },
    )
    .await
    .expect("printer");
    let driver = Arc::new(Klipper { keep_raw: true });
    let caps = driver.caps();
    state
        .driver_manager
        .insert_test_driver(printer.id, driver, caps, None)
        .await;

    let report = shaketune::scan(&state, printer.id).await.expect("scan");
    assert!(report.deferred && report.added == 0);
    assert!(repo::shaketune::list(&pool, None, None)
        .await
        .expect("runs")
        .is_empty());
}

#[tokio::test]
async fn copies_each_result_once_and_keeps_the_newest_raw_files() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (_router, state) = app(&dir, true).await;
    let pool = state.foreman_db.pool.clone();
    let printer = repo::printer::create(
        &pool,
        CreatePrinter {
            name: "Voron".into(),
            firmware: FirmwareKind::Moonraker,
            primary_url: Some(moonraker().await),
            ..serde_json::from_value(json!({"name": "x", "firmware": "moonraker"})).expect("create")
        },
    )
    .await
    .expect("printer");
    let driver = Arc::new(Klipper { keep_raw: false });
    let caps = driver.caps();
    state
        .driver_manager
        .insert_test_driver(printer.id, driver, caps, None)
        .await;

    let first = shaketune::scan(&state, printer.id).await.expect("scan");
    assert_eq!((first.added, first.on_printer, first.with_raw), (2, 2, 1));
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    let again = shaketune::scan(&state, printer.id).await.expect("rescan");
    assert_eq!((again.added, again.on_printer), (0, 2));

    let runs = repo::shaketune::list(&pool, Some(printer.id), None)
        .await
        .expect("runs");
    assert_eq!(runs.len(), 2);
    let newest = &runs[0];
    assert!(newest.has_raw && newest.has_graph);
    assert_eq!(newest.source, "imported");
    assert_eq!(newest.console.recommendations[0].shaper, "MZV");
    assert_eq!(
        newest.params.command.as_deref(),
        Some("AXES_SHAPER_CALIBRATION AXIS=X")
    );
    let peak = newest.metrics.peak_hz.expect("peak");
    assert!((peak - 50.0).abs() < 2.0, "{peak}");
    assert!(repo::shaketune::curves(&pool, newest.id)
        .await
        .expect("curves")
        .is_some());
    // Older than the console history reaches: nothing is invented.
    assert!(runs[1].console.is_empty() && !runs[1].has_raw);

    // One notice about raw data, however often it is scanned.
    let notices = repo::attention::list_active(&pool)
        .await
        .expect("attention");
    assert_eq!(
        notices.iter().filter(|a| a.kind == "shaketune_raw").count(),
        1
    );

    shaketune::set_keep_raw_runs(&state, 0)
        .await
        .expect("prune");
    let kept = repo::shaketune::get(&pool, newest.id).await.expect("run");
    assert!(!kept.has_raw && kept.has_graph && kept.has_curves);
    assert!(!runs[1].has_curves);

    // Comparing needs curves and one kind; trends come oldest first.
    let compare = |ids: String| {
        crate::api::shaketune::compare(
            State(state.clone()),
            Query(crate::api::shaketune::CompareQuery { ids }),
        )
    };
    assert!(compare(newest.id.to_string()).await.is_err());
    assert!(compare(format!("{},{}", newest.id, runs[1].id))
        .await
        .is_err());
    let twice = compare(format!("{0},{0}", newest.id))
        .await
        .map_err(|_| "compare")
        .expect("compare");
    assert_eq!(twice.0.len(), 2);
    let trends = crate::api::shaketune::trends(
        State(state.clone()),
        Query(crate::api::shaketune::TrendsQuery {
            printer: printer.id,
        }),
    )
    .await
    .map_err(|_| "trends")
    .expect("trends");
    assert!(trends.0.runs[0].ran_at < trends.0.runs[1].ran_at);
    assert!(repo::shaketune::curves(&pool, newest.id)
        .await
        .expect("curves")
        .is_some());
}
