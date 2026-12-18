//! Slices with the OrcaSlicer installed on this machine (however it is installed).
//! Skipped unless `FOREMAN_REAL_ORCA=1`. Run:
//! `FOREMAN_REAL_ORCA=1 cargo test -p foreman-core --test slicer_real_orca -- --nocapture`
//! (fish: `env FOREMAN_REAL_ORCA=1 cargo test …`). Touches no printer.

use std::{path::PathBuf, time::Duration};

use foreman_core::slicer::{
    datadir::{owner_orca_dirs, DataDir, FOREMAN_USER},
    discover::{discover, Env},
    mesh::Mesh,
    presets::{Overlay, PresetKind},
    Ground, LocalCli, SliceSpec, SlicerBackend,
};
use tokio_util::sync::CancellationToken;

fn enabled() -> bool {
    std::env::var("FOREMAN_REAL_ORCA").is_ok_and(|v| v == "1")
}

/// Scratch under the repo's `.dev-logs/scratch` (a Flatpak Orca can't see /tmp).
fn scratch() -> tempfile::TempDir {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.dev-logs/scratch");
    std::fs::create_dir_all(&base).expect("scratch");
    let base = std::fs::canonicalize(&base).expect("canonical");
    tempfile::Builder::new()
        .prefix("real-orca-")
        .tempdir_in(base)
        .expect("tmp")
}

/// A closed box, `w`×`d`×`h` mm.
fn box_mesh(w: f64, d: f64, h: f64) -> Mesh {
    let p = |x: f64, y: f64, z: f64| [x * w, y * d, z * h];
    let quad = |a: [f64; 3], b: [f64; 3], c: [f64; 3], e: [f64; 3]| [[a, b, c], [a, c, e]];
    let mut tris = Vec::new();
    tris.extend(quad(
        p(0., 0., 0.),
        p(0., 1., 0.),
        p(1., 1., 0.),
        p(1., 0., 0.),
    ));
    tris.extend(quad(
        p(0., 0., 1.),
        p(1., 0., 1.),
        p(1., 1., 1.),
        p(0., 1., 1.),
    ));
    tris.extend(quad(
        p(0., 0., 0.),
        p(1., 0., 0.),
        p(1., 0., 1.),
        p(0., 0., 1.),
    ));
    tris.extend(quad(
        p(0., 1., 0.),
        p(0., 1., 1.),
        p(1., 1., 1.),
        p(1., 1., 0.),
    ));
    tris.extend(quad(
        p(0., 0., 0.),
        p(0., 0., 1.),
        p(0., 1., 1.),
        p(0., 1., 0.),
    ));
    tris.extend(quad(
        p(1., 0., 0.),
        p(1., 1., 0.),
        p(1., 1., 1.),
        p(1., 0., 1.),
    ));
    Mesh { tris }
}

#[tokio::test]
async fn slices_a_cube_for_the_a1_and_klipper_generic() {
    if !enabled() {
        eprintln!("skipped: set FOREMAN_REAL_ORCA=1");
        return;
    }
    let (found, info) = discover(&Env::system(None)).await;
    let (launcher, probe) = found.unwrap_or_else(|| panic!("no Orca: {info:?}"));
    eprintln!("using {} ({})", launcher.describe(), probe.version);

    let dir = scratch();
    let dd = DataDir::new(dir.path().join("orca"));
    let mut sources = launcher.profile_dirs();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    sources.extend(
        owner_orca_dirs(home.as_deref())
            .into_iter()
            .map(|d| d.join("system")),
    );
    dd.prepare(&probe.version.to_string(), &sources)
        .expect("datadir");
    let cli = LocalCli::new(launcher, info, dd.clone());

    let job = dir.path().join("presets");
    std::fs::create_dir_all(&job).expect("mkdir");
    let list = cli.system_presets(&job).await.expect("presets");
    assert!(list
        .iter()
        .any(|p| p.kind == PresetKind::Machine && p.name == "Bambu Lab A1 0.4 nozzle"));
    assert!(list
        .iter()
        .any(|p| p.kind == PresetKind::Process && p.name == "0.20mm Standard @MyKlipper"));
    eprintln!("{} system presets", list.len());

    let cube = dir.path().join("cube.stl");
    box_mesh(20.0, 20.0, 20.0).write(&cube).expect("cube");
    let l = dir.path().join("l.stl");
    box_mesh(60.0, 20.0, 10.0).write(&l).expect("bar");

    for (tag, m, p, f) in [
        (
            "a1",
            "Bambu Lab A1 0.4 nozzle",
            "0.20mm Standard @BBL A1",
            "Bambu PLA Basic @BBL A1",
        ),
        (
            "klipper",
            "MyKlipper 0.4 nozzle",
            "0.20mm Standard @MyKlipper",
            "Generic PLA @System",
        ),
    ] {
        let mo = Overlay::new(PresetKind::Machine, &format!("t-{tag}-m"), m)
            .write(&dd, FOREMAN_USER)
            .expect("m");
        let po = Overlay::new(PresetKind::Process, &format!("t-{tag}-p"), p)
            .write(&dd, FOREMAN_USER)
            .expect("p");
        let mut fo = Overlay::new(PresetKind::Filament, &format!("t-{tag}-f"), f);
        fo.values.insert(
            "default_filament_colour".into(),
            serde_json::json!(["#26A69A"]),
        );
        let fo = fo.write(&dd, FOREMAN_USER).expect("f");

        let job = dir.path().join(format!("job-{tag}"));
        std::fs::create_dir_all(&job).expect("mkdir");
        let merged = cli
            .export_settings(&job, &mo, &po, std::slice::from_ref(&fo))
            .await
            .expect("settings");
        assert!(merged.contains_key("layer_height"));
        eprintln!("{tag}: printer_model {:?}", merged.get("printer_model"));

        let spec = SliceSpec {
            job_dir: job.clone(),
            models: vec![cube.clone(), l.clone()],
            machine: mo,
            process: po,
            filaments: vec![fo],
            filament_of: vec![],
            copies: vec![3, 1],
            arrange: true,
            orient: false,
            align_to_y: Some(false),
            ground: Some(Ground::Largest),
            output_name: format!("{tag}.gcode.3mf"),
            plate: 0,
            timeout: Duration::from_secs(300),
        };
        let progress = std::sync::Mutex::new(Vec::new());
        let out = cli
            .slice(
                &spec,
                &|p| progress.lock().expect("lock").push(p),
                CancellationToken::new(),
            )
            .await
            .expect("slice");
        assert!(out.result.ok(), "{:?}", out.result);
        assert!(out.three_mf.is_file());
        assert_eq!(out.plates.len(), 1, "{:?}", out.plates);
        assert!(out.plates[0].weight_g > 1.0);
        let got = std::mem::take(&mut *progress.lock().expect("lock"));
        eprintln!(
            "{tag}: {} plates, {:.0} s, {:.1} g, {} progress messages",
            out.plates.len(),
            out.plates[0].time_secs,
            out.plates[0].weight_g,
            got.len()
        );
        if cfg!(target_os = "linux") {
            assert!(got.iter().any(|p| p.percent >= 90), "{got:?}");
        }
        let inspect = cli.inspect_mesh(&job, &l).await.expect("inspect");
        assert!(inspect["objects"][0]["planes"].is_array());
    }
}
