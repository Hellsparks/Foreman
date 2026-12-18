//! The slicer runner and discovery against a fake `orca-slicer` (a shell script
//! that answers `--help`, writes canned outputs, fails or hangs). Unix only: the
//! fake is a `sh` script.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use foreman_core::slicer::{
    datadir::DataDir,
    discover::{discover, Env, LaunchKind},
    Ground, LocalCli, SliceProgress, SliceSpec, SlicerBackend,
};
use tokio_util::sync::CancellationToken;

const FLAGS: &str = "--datadir --load-settings --load-filaments --load-filament-ids \
--clone-objects --arrange --orient --slice --outputdir --export-3mf --export-statistics \
--export-settings --inspect-mesh --ground-face-point --mstpp --pipe";

/// A fake Orca: `--help` prints `version`; otherwise the mode in `./fake-mode`
/// (ok | fail | hang) decides. It records its arguments in `./args.txt`.
fn fake_orca(dir: &Path, name: &str, version: &str) -> PathBuf {
    let script = format!(
        r#"#!/bin/sh
for a in "$@"; do
  if [ "$a" = "--help" ]; then printf 'OrcaSlicer-{version}:\nUsage: orca-slicer\n {FLAGS}\n'; exit 0; fi
done
printf '%s\n' "$@" > args.txt
mode=ok; [ -f fake-mode ] && mode=$(cat fake-mode)
out=""; name=""; pipe=""; settings=""; inspect=""
while [ $# -gt 0 ]; do
  case "$1" in
    --outputdir) out="$2"; shift;;
    --export-3mf) name="$2"; shift;;
    --pipe) pipe="$2"; shift;;
    --export-settings) settings="$2"; shift;;
    --inspect-mesh) inspect=1;;
  esac
  shift
done
if [ "$mode" = hang ]; then sleep 30; exit 0; fi
if [ -n "$inspect" ]; then echo 'Gtk-Message: noise'; echo '{{"objects":[{{"name":"cube","plane_count":6}}]}}'; exit 0; fi
if [ -n "$settings" ]; then echo '{{"layer_height":"0.2","printer_model":"Bambu Lab A1"}}' > "$settings"; exit 0; fi
if [ "$mode" = fail ]; then
  echo '{{"return_code":-5,"error_string":"Preset was not found in the loaded bundle"}}' > "$out/result.json"; exit 251
fi
if [ -n "$pipe" ]; then
  printf '{{"message":"Slicing begins","plate_count":1,"plate_index":1,"plate_percent":4,"total_percent":6}}\n' > "$pipe"
  printf '{{"message":"All done, Success","plate_count":1,"plate_index":0,"plate_percent":100,"total_percent":100}}\n' > "$pipe"
fi
echo '{{"return_code":0,"error_string":"Success.","sliced_plates":[{{"id":1,"warning_message":""}}],"warnings":[]}}' > "$out/result.json"
echo '{{"summary":{{"time":1176.4,"weight":3.7,"filament_cost":0.06,"layer_count":100,"filaments":[{{"id":1,"length":1221.4,"weight":3.7,"cost":0.06}}]}}}}' > "$out/plate_1.statistics.json"
echo '; G-code' > "$out/plate_1.gcode"
echo 'PK' > "$out/$name"
exit 0
"#
    );
    let p = dir.join(name);
    std::fs::write(&p, script).expect("write fake");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    p
}

async fn cli(dir: &Path) -> LocalCli {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("mkdir");
    fake_orca(&bin, "orca-slicer", "2.5.3");
    let env = Env {
        path: Some(bin.into_os_string()),
        home: Some(dir.join("home")),
        ..Default::default()
    };
    let (found, info) = discover(&env).await;
    let (launcher, _) = found.expect("fake orca found");
    LocalCli::new(launcher, info, DataDir::new(dir.join("orca")))
}

fn spec(dir: &Path, job: &str) -> SliceSpec {
    let job_dir = dir.join(job);
    std::fs::create_dir_all(&job_dir).expect("mkdir");
    SliceSpec {
        job_dir,
        models: vec![dir.join("cube.stl"), dir.join("swatch.stl")],
        machine: dir.join("m.json"),
        process: dir.join("p.json"),
        filaments: vec![dir.join("f1.json"), dir.join("f2.json")],
        filament_of: vec![1, 2],
        copies: vec![3, 1],
        arrange: true,
        orient: false,
        align_to_y: Some(false),
        ground: Some(Ground::Point {
            point: [5.0, 10.0, 40.0],
        }),
        output_name: "out.gcode.3mf".into(),
        plate: 0,
        timeout: Duration::from_secs(20),
    }
}

#[tokio::test]
async fn discovery_takes_the_first_usable_orca_in_order() {
    let dir = tempfile::tempdir().expect("tmp");
    let old = fake_orca(dir.path(), "old-orca", "2.3.1");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("mkdir");
    fake_orca(&bin, "orca-slicer", "2.5.3");
    let apps = dir.path().join("home/Applications");
    std::fs::create_dir_all(&apps).expect("mkdir");
    fake_orca(&apps, "OrcaSlicer_Linux_V2.6.0.AppImage", "2.6.0");
    let env = Env {
        override_path: Some(old.clone()),
        path: Some(bin.clone().into_os_string()),
        home: Some(dir.path().join("home")),
        ..Default::default()
    };
    let (found, info) = discover(&env).await;
    let (l, probe) = found.expect("found");
    // The override is too old; PATH comes next and wins over the AppImage.
    assert_eq!(l.kind, LaunchKind::Path);
    assert_eq!(probe.version.to_string(), "2.5.3");
    assert!(info.found);
    assert_eq!(info.candidates[0].kind, LaunchKind::Override);
    assert!(
        info.candidates[0].outcome.contains("older than 2.5.0"),
        "{:?}",
        info.candidates
    );
    assert_eq!(info.candidates[1].outcome, "OK");

    // Nothing usable: not found, with the reason and every candidate.
    let env = Env {
        override_path: Some(old),
        home: Some(dir.path().join("nohome")),
        ..Default::default()
    };
    let (found, info) = discover(&env).await;
    assert!(found.is_none());
    assert!(!info.found);
    assert!(info.reason.as_deref().is_some_and(|r| r.contains("2.5.0")));

    // Only the AppImage left.
    let env = Env {
        home: Some(dir.path().join("home")),
        ..Default::default()
    };
    let (found, _) = discover(&env).await;
    assert_eq!(found.expect("appimage").0.kind, LaunchKind::AppImage);
}

#[tokio::test]
async fn a_slice_runs_with_the_right_arguments_and_reads_the_outputs() {
    let dir = tempfile::tempdir().expect("tmp");
    let c = cli(dir.path()).await;
    let s = spec(dir.path(), "job1");
    let seen: Arc<Mutex<Vec<SliceProgress>>> = Arc::default();
    let seen2 = Arc::clone(&seen);
    let cb = move |p: SliceProgress| seen2.lock().expect("lock").push(p);
    let out = c
        .slice(&s, &cb, CancellationToken::new())
        .await
        .expect("slice");
    assert!(out.result.ok());
    assert_eq!(out.plates.len(), 1);
    assert_eq!(out.plates[0].layer_count, 100);
    assert!(out.three_mf.ends_with("out/out.gcode.3mf"));
    assert_eq!(out.gcode.len(), 1);

    let args = std::fs::read_to_string(s.job_dir.join("args.txt")).expect("args");
    let args: Vec<&str> = args.lines().collect();
    let after = |flag: &str| {
        args.iter()
            .position(|a| *a == flag)
            .and_then(|i| args.get(i + 1))
            .copied()
            .unwrap_or_default()
    };
    assert!(after("--datadir").ends_with("orca"));
    assert!(
        after("--load-settings").ends_with("m.json;".to_owned().as_str())
            || after("--load-settings").contains("m.json;")
    );
    assert_eq!(after("--load-filament-ids"), "1,2");
    assert_eq!(after("--clone-objects"), "3,1");
    assert_eq!(after("--ground-face-point"), "5,10,40");
    assert!(args.contains(&"--align-to-y-axis=0"));
    assert!(!args.contains(&"--repetitions"));
    // Ground runs before arrange (transforms run in command-line order).
    let pos = |f: &str| args.iter().position(|a| *a == f).unwrap_or(usize::MAX);
    assert!(pos("--ground-face-point") < pos("--arrange"));
    assert!(args.last().is_some_and(|a| a.ends_with("swatch.stl")));

    if cfg!(target_os = "linux") {
        let seen = seen.lock().expect("lock");
        assert!(
            seen.iter()
                .any(|p| p.message == "Slicing begins" && p.percent == 6),
            "progress {seen:?}"
        );
    }
}

#[tokio::test]
async fn orca_errors_are_reported_from_result_json() {
    let dir = tempfile::tempdir().expect("tmp");
    let c = cli(dir.path()).await;
    let s = spec(dir.path(), "job-fail");
    std::fs::write(s.job_dir.join("fake-mode"), "fail").expect("mode");
    let err = c
        .slice(&s, &|_| {}, CancellationToken::new())
        .await
        .expect_err("fails");
    let msg = err.to_string();
    assert!(msg.contains("Preset was not found"), "{msg}");
    assert!(msg.contains("-5"), "{msg}");
}

#[tokio::test]
async fn a_hung_slice_times_out_and_cancel_stops_it() {
    let dir = tempfile::tempdir().expect("tmp");
    let c = cli(dir.path()).await;
    let mut s = spec(dir.path(), "job-hang");
    std::fs::write(s.job_dir.join("fake-mode"), "hang").expect("mode");
    s.timeout = Duration::from_millis(400);
    let t = std::time::Instant::now();
    let err = c
        .slice(&s, &|_| {}, CancellationToken::new())
        .await
        .expect_err("timeout");
    assert!(err.to_string().contains("longer than"), "{err}");
    assert!(t.elapsed() < Duration::from_secs(10));

    let mut s = spec(dir.path(), "job-cancel");
    std::fs::write(s.job_dir.join("fake-mode"), "hang").expect("mode");
    s.timeout = Duration::from_secs(60);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        c2.cancel();
    });
    let t = std::time::Instant::now();
    let err = c.slice(&s, &|_| {}, cancel).await.expect_err("cancelled");
    assert!(err.to_string().contains("cancelled"), "{err}");
    assert!(t.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn settings_and_inspect_read_orca_output() {
    let dir = tempfile::tempdir().expect("tmp");
    let c = cli(dir.path()).await;
    let job = dir.path().join("job-x");
    std::fs::create_dir_all(&job).expect("mkdir");
    let m = c
        .export_settings(
            &job,
            &dir.path().join("m.json"),
            &dir.path().join("p.json"),
            &[],
        )
        .await
        .expect("settings");
    assert_eq!(m["printer_model"], "Bambu Lab A1");
    let v = c
        .inspect_mesh(&job, &dir.path().join("cube.stl"))
        .await
        .expect("inspect");
    assert_eq!(v["objects"][0]["plane_count"], 6);
}
