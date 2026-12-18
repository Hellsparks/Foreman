//! Unit tests for the pure parts of the slicer module. The runner, discovery order,
//! timeout and cancel run against a fake `orca-slicer` script in
//! `tests/slicer_fake_orca.rs`.

use serde_json::json;

use super::{
    discover::read_help,
    mesh::{bed_centre, Mesh},
    output,
    presets::{
        self, nozzle_of, own_copy_of, process_fits, suggest_machine, suggest_machine_by, Overlay,
        PresetEntry, PresetKind, PresetSource, PrinterHints, SuggestedBy,
    },
    settings, Version, MIN_VERSION,
};

const HELP: &str = "Gtk-Message: 01:57:54.059: Failed to load module\nOrcaSlicer-2.5.3:\nUsage: orca-slicer [ OPTIONS ]\n --datadir  x\n --load-settings  --load-filaments --load-filament-ids --clone-objects --arrange option --orient --slice option --outputdir dir --export-3mf --export-statistics --export-settings settings.json --inspect-mesh --ground-face-point X,Y,Z --mstpp time --pipe pipename\n";

#[test]
fn version_from_help_and_order() {
    let p = read_help(HELP).expect("probe");
    assert_eq!(p.version, Version(2, 5, 3));
    assert!(p.missing.is_empty(), "missing {:?}", p.missing);
    assert!(Version(2, 4, 9) < MIN_VERSION);
    assert_eq!(Version::parse("v2.5.0-beta2"), Some(Version(2, 5, 0)));
    assert_eq!(Version::parse("2.6"), Some(Version(2, 6, 0)));
}

#[test]
fn help_without_a_flag_names_it() {
    let help = HELP.replace("--ground-face-point X,Y,Z ", "");
    let p = read_help(&help).expect("probe");
    assert_eq!(p.missing, vec!["--ground-face-point".to_owned()]);
}

#[test]
fn overlay_carries_identity_keys_orca_needs() {
    let mut o = Overlay::new(
        PresetKind::Filament,
        "slice-1 PLA",
        "Bambu PLA Basic @BBL A1",
    );
    o.values.insert("nozzle_temperature".into(), json!(["215"]));
    o.values.insert("name".into(), json!("ignored"));
    let v = o.to_json();
    assert_eq!(v["type"], "filament");
    assert_eq!(v["from"], "User");
    assert_eq!(v["name"], "slice-1 PLA");
    assert_eq!(v["inherits"], "Bambu PLA Basic @BBL A1");
    assert_eq!(v["filament_settings_id"], json!(["slice-1 PLA"]));
    assert!(v["version"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(v["nozzle_temperature"], json!(["215"]));
    let m = Overlay::new(PresetKind::Machine, "a/b:c", "Bambu Lab A1 0.4 nozzle").to_json();
    assert_eq!(m["printer_settings_id"], "a-b-c");
}

#[test]
fn preset_log_lists_system_presets_without_templates() {
    let log = "\
commit_vendor_preset, got preset Bambu Lab A1 0.4 nozzle, filament_id , from /d/system/BBL/machine/Bambu Lab A1 0.4 nozzle.json
commit_vendor_preset, got preset fdm_bbl_3dp_001_common, filament_id , from /d/system/BBL/machine/fdm_bbl_3dp_001_common.json
commit_vendor_preset, got preset 0.20mm Standard @BBL A1, filament_id , from /d/system/BBL/process/0.20mm Standard @BBL A1.json
commit_vendor_preset, got preset Generic PLA @System, filament_id OFDSrzZ8, from C:\\d\\system\\OrcaFilamentLibrary\\filament\\Generic PLA @System.json
select_preset: machine try to select preset 0
commit_vendor_preset, got preset Bambu Lab A1 0.4 nozzle, filament_id , from /d/system/BBL/machine/Bambu Lab A1 0.4 nozzle.json
";
    let list = presets::parse_preset_log(log);
    let names: Vec<(&str, PresetKind, &str)> = list
        .iter()
        .map(|p| (p.name.as_str(), p.kind, p.vendor.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        names,
        vec![
            ("Bambu Lab A1 0.4 nozzle", PresetKind::Machine, "BBL"),
            ("0.20mm Standard @BBL A1", PresetKind::Process, "BBL"),
            (
                "Generic PLA @System",
                PresetKind::Filament,
                "OrcaFilamentLibrary"
            ),
        ]
    );
}

fn machine(name: &str, vendor: &str) -> PresetEntry {
    PresetEntry {
        name: name.into(),
        kind: PresetKind::Machine,
        source: PresetSource::System,
        vendor: Some(vendor.into()),
        inherits: None,
    }
}

#[test]
fn voron_by_name_alias_and_bed_shape() {
    let mut ms = vec![
        machine("MyKlipper 0.4 nozzle", "Custom"),
        machine("MyKlipper 0.6 nozzle", "Custom"),
        machine("Voron 0.1 0.2 nozzle", "Voron"),
        machine("Voron 0.1 0.4 nozzle", "Voron"),
        machine("Voron 0.1 0.6 nozzle", "Voron"),
        machine("Voron 2.4 300 0.4 nozzle", "Voron"),
        machine("Voron 2.4 350 0.4 nozzle", "Voron"),
    ];
    // An imported copy is not picked over Orca's own profile.
    ms.push(PresetEntry {
        source: PresetSource::Imported,
        vendor: None,
        inherits: Some("Voron 0.1 0.4 nozzle".into()),
        ..machine("Voron 0.1 0.4 nozzle - Copy", "")
    });
    let v0 = |name: &str, nozzle: f64| PrinterHints {
        name: name.into(),
        klipper: true,
        nozzle: Some(nozzle),
        ..Default::default()
    };
    // A Voron 0.2 is sliced as a Voron 0.1 (Orca has no 0.2), per nozzle size; the
    // owner's own copy of the 0.4 preset (their start G-code) wins over Orca's.
    for (name, n, want) in [
        ("HellV0", 0.4, "Voron 0.1 0.4 nozzle - Copy"),
        ("HellV0", 0.6, "Voron 0.1 0.6 nozzle"),
        ("V0.2 shop", 0.2, "Voron 0.1 0.2 nozzle"),
        ("my voron 0.2", 0.4, "Voron 0.1 0.4 nozzle - Copy"),
    ] {
        assert_eq!(
            suggest_machine_by(&v0(name, n), &ms),
            Some((want.to_owned(), SuggestedBy::Name)),
            "{name} {n}"
        );
    }
    // Voron 2.4 by its bed size.
    let v24 = PrinterHints {
        bed: Some((300.0, 300.0)),
        ..v0("Voron2.4", 0.4)
    };
    assert_eq!(
        suggest_machine(&v24, &ms).as_deref(),
        Some("Voron 2.4 300 0.4 nozzle")
    );
    // No name: a 120 × 120 CoreXY bed is a V0.
    let by_bed = PrinterHints {
        bed: Some((120.0, 120.0)),
        kinematics: Some("corexy".into()),
        ..v0("6dab73578040", 0.4)
    };
    assert_eq!(
        suggest_machine_by(&by_bed, &ms),
        Some(("Voron 0.1 0.4 nozzle - Copy".to_owned(), SuggestedBy::Bed))
    );
    // A copy named after the preset counts even without `inherits`; another
    // printer's copy ("Voron 0.1 0.4 nozzle2") does not.
    let mut named = ms.clone();
    named.retain(|m| m.source != PresetSource::Imported);
    for n in ["Voron 0.1 0.4 nozzle2", "Voron 0.1 0.4 nozzle (mine)"] {
        named.push(PresetEntry {
            source: PresetSource::Imported,
            ..machine(n, "")
        });
    }
    assert_eq!(
        own_copy_of("Voron 0.1 0.4 nozzle", &named).as_deref(),
        Some("Voron 0.1 0.4 nozzle (mine)")
    );
    // Not a Voron: an Ender 3 V2, a 120 bed that is not CoreXY.
    assert_eq!(
        suggest_machine_by(&v0("Ender 3 V2", 0.4), &ms),
        Some(("MyKlipper 0.4 nozzle".to_owned(), SuggestedBy::Generic))
    );
    let cartesian = PrinterHints {
        kinematics: Some("cartesian".into()),
        ..by_bed.clone()
    };
    assert_eq!(
        suggest_machine_by(&cartesian, &ms).map(|(_, by)| by),
        Some(SuggestedBy::Generic)
    );
    // A Bambu printer never gets a name guess.
    let bambu = PrinterHints {
        bambu: true,
        klipper: false,
        ..v0("A1 V0", 0.4)
    };
    assert_eq!(suggest_machine(&bambu, &ms), None);
}

#[test]
fn machine_suggestion_by_model_nozzle_and_firmware() {
    let ms = vec![
        machine("Bambu Lab A1 mini 0.4 nozzle", "BBL"),
        machine("Bambu Lab A1 0.4 nozzle", "BBL"),
        machine("Bambu Lab A1 0.2 nozzle", "BBL"),
        machine("Bambu Lab P1S 0.4 nozzle", "BBL"),
        machine("MyKlipper 0.4 nozzle", "Custom"),
        machine("Voron 0.1 0.4 nozzle", "Voron"),
    ];
    let a1 = PrinterHints {
        model: Some("A1".into()),
        bambu: true,
        nozzle: Some(0.4),
        ..Default::default()
    };
    assert_eq!(
        suggest_machine(&a1, &ms).as_deref(),
        Some("Bambu Lab A1 0.4 nozzle")
    );
    let a1_02 = PrinterHints {
        nozzle: Some(0.2),
        ..a1.clone()
    };
    assert_eq!(
        suggest_machine(&a1_02, &ms).as_deref(),
        Some("Bambu Lab A1 0.2 nozzle")
    );
    let klipper = PrinterHints {
        klipper: true,
        ..Default::default()
    };
    assert_eq!(
        suggest_machine(&klipper, &ms).as_deref(),
        Some("MyKlipper 0.4 nozzle")
    );
    let by_profile = PrinterHints {
        slicer_profiles: vec!["voron 0.1 0.4 nozzle".into()],
        klipper: true,
        ..Default::default()
    };
    assert_eq!(
        suggest_machine(&by_profile, &ms).as_deref(),
        Some("Voron 0.1 0.4 nozzle")
    );
    assert_eq!(suggest_machine(&PrinterHints::default(), &ms), None);
}

#[test]
fn process_fit_follows_orca_naming() {
    assert!(process_fits(
        "0.20mm Standard @BBL A1",
        "Bambu Lab A1 0.4 nozzle"
    ));
    assert!(!process_fits(
        "0.20mm Standard @BBL A1M",
        "Bambu Lab A1 0.4 nozzle"
    ));
    assert!(!process_fits(
        "0.10mm Standard @BBL A1 0.2 nozzle",
        "Bambu Lab A1 0.4 nozzle"
    ));
    assert!(process_fits(
        "0.10mm Standard @BBL A1 0.2 nozzle",
        "Bambu Lab A1 0.2 nozzle"
    ));
    assert!(process_fits(
        "0.20mm Standard @MyKlipper",
        "MyKlipper 0.4 nozzle"
    ));
    assert!(!process_fits("0.20mm Standard", "MyKlipper 0.4 nozzle"));
    assert_eq!(nozzle_of("Bambu Lab A1 0.6 nozzle"), Some(0.6));
}

#[test]
fn own_presets_fit_by_what_they_are_built_on() {
    use super::presets::{preset_fits, PresetEntry, PresetKind, PresetSource};
    let entry = |kind, name: &str, source, inherits: Option<&str>| PresetEntry {
        name: name.into(),
        kind,
        source,
        vendor: None,
        inherits: inherits.map(Into::into),
    };
    let sys_m = entry(
        PresetKind::Machine,
        "Bambu Lab A1 0.4 nozzle",
        PresetSource::System,
        None,
    );
    let own_m = entry(
        PresetKind::Machine,
        "A1 0.4 - Foreman",
        PresetSource::Imported,
        Some("Bambu Lab A1 0.4 nozzle"),
    );
    let sys_p = entry(
        PresetKind::Process,
        "0.20mm Standard @BBL A1",
        PresetSource::System,
        None,
    );
    let own_p = entry(
        PresetKind::Process,
        "My fine A1",
        PresetSource::Imported,
        Some("0.20mm Standard @BBL A1"),
    );
    let other = entry(
        PresetKind::Process,
        "0.20mm Standard @BBL X1C",
        PresetSource::System,
        None,
    );
    let machines = [&sys_m, &own_m];
    let processes = [&sys_p, &own_p, &other];
    // The owner's "A1 0.4 - Foreman" gets the A1 qualities, their own one too.
    assert!(preset_fits(
        &sys_p,
        "A1 0.4 - Foreman",
        &machines,
        &processes
    ));
    assert!(preset_fits(
        &own_p,
        "A1 0.4 - Foreman",
        &machines,
        &processes
    ));
    assert!(!preset_fits(
        &other,
        "A1 0.4 - Foreman",
        &machines,
        &processes
    ));
    // System presets still fit as before.
    assert!(preset_fits(
        &sys_p,
        "Bambu Lab A1 0.4 nozzle",
        &machines,
        &processes
    ));
}

#[test]
fn result_and_statistics_are_read() {
    let dir = tempfile::tempdir().expect("tmp");
    let r = dir.path().join("result.json");
    std::fs::write(
        &r,
        r#"{"error_string":"Success.","return_code":0,"sliced_plates":[{"id":1,"warning_message":""},{"id":2,"warning_message":"floating"}],
            "warnings":[{"class":"support_needed","message":"Object needs support"},"plain text warning",
              {"class":"config_value_substituted","file":"/j/m.3mf","key":"ensure_vertical_shell_thickness","new_value":"ensure_all","old_value":"enabled"}]}"#,
    )
    .expect("write");
    let res = output::read_result(&r).expect("result");
    assert!(res.ok());
    assert_eq!(res.plates.len(), 2);
    assert_eq!(res.plates[1].warning.as_deref(), Some("floating"));
    assert_eq!(res.warnings[0].class.as_deref(), Some("support_needed"));
    assert!(res.warnings[0].reason.contains("support"));
    assert_eq!(res.warnings[1].message, "plain text warning");
    // An unknown project setting says which one, not "without details".
    assert_eq!(
        res.warnings[2].reason,
        "The project's setting ensure_vertical_shell_thickness = \"enabled\" is unknown to this OrcaSlicer; it used \"ensure_all\" instead."
    );

    std::fs::write(
        dir.path().join("plate_2.statistics.json"),
        r#"{"summary":{"time":900.5,"weight":4.0,"filament_cost":0.1,"layer_count":100,"filaments":[{"id":1,"length":1221.4,"weight":4.0,"cost":0.1}]}}"#,
    )
    .expect("write");
    std::fs::write(dir.path().join("plate_10.statistics.json"), "{}").expect("write");
    let stats = output::read_all_stats(dir.path());
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].index, 2);
    assert_eq!(stats[0].layer_count, 100);
    assert_eq!(stats[0].filaments[0].length_mm, 1221.4);
}

#[test]
fn stdout_json_skips_gtk_noise() {
    let v = output::json_in_stdout("Gtk-Message: x\n{\"objects\":[]}\n").expect("json");
    assert!(v["objects"].is_array());
}

fn cube(size: f64) -> Mesh {
    let s = size;
    let p = |x: f64, y: f64, z: f64| [x * s, y * s, z * s];
    // Only the bottom and top faces matter for these checks.
    Mesh {
        tris: vec![
            [p(0., 0., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.)],
            [p(0., 0., 0.), p(0., 0., 2.), p(0., 1., 0.)],
        ],
    }
}

#[test]
fn ground_turns_the_chosen_face_down() {
    // A 1×1×2 shape: lay it on its +X side.
    let mut m = cube(10.0);
    m.ground([1.0, 0.0, 0.0]).expect("ground");
    let (lo, hi) = m.bbox();
    assert!(lo[2].abs() < 1e-9, "rests on z=0: {lo:?}");
    // The 20 mm Z extent is now horizontal; height is the old X extent (10).
    assert!(
        (hi[2] - lo[2] - 10.0).abs() < 1e-9,
        "height {}",
        hi[2] - lo[2]
    );
    // Facing straight up → upside down.
    let mut up = cube(10.0);
    up.ground([0.0, 0.0, 1.0]).expect("ground");
    let (lo, hi) = up.bbox();
    assert!((hi[2] - lo[2] - 20.0).abs() < 1e-9);
    assert!(m.ground([0.0, 0.0, 0.0]).is_err());
}

#[test]
fn centre_on_bed_and_stl_round_trip() {
    let mut m = cube(10.0);
    let (cx, cy) = bed_centre(&json!(["0x0", "256x0", "256x256", "0x256"])).expect("bed");
    assert_eq!((cx, cy), (128.0, 128.0));
    assert_eq!(
        bed_centre(&json!("0x0,250x0,250x250,0x250")),
        Some((125.0, 125.0))
    );
    m.centre_on(cx, cy);
    let (lo, hi) = m.bbox();
    assert!(((lo[0] + hi[0]) / 2.0 - 128.0).abs() < 1e-9);
    assert!(((lo[1] + hi[1]) / 2.0 - 128.0).abs() < 1e-9);
    let dir = tempfile::tempdir().expect("tmp");
    let p = dir.path().join("c.stl");
    m.write(&p).expect("write");
    let back = Mesh::read(&p).expect("read");
    assert_eq!(back.tris.len(), m.tris.len());
    let (lo2, _) = back.bbox();
    assert!((lo2[0] - lo[0]).abs() < 1e-3);
}

#[test]
fn overrides_go_to_the_preset_that_holds_them() {
    let mut o = serde_json::Map::new();
    o.insert("layer_height".into(), json!(0.16));
    o.insert("nozzle_temperature".into(), json!(215));
    o.insert("printable_height".into(), json!("200"));
    let split = settings::split_overrides(&o).expect("split");
    let get = |k: PresetKind| {
        split
            .iter()
            .find(|(kind, _)| *kind == k)
            .map(|(_, m)| m.clone())
    };
    assert_eq!(
        get(PresetKind::Process).expect("process")["layer_height"],
        "0.16"
    );
    // Per-extruder filament key → a list.
    assert_eq!(
        get(PresetKind::Filament).expect("filament")["nozzle_temperature"],
        json!(["215"])
    );
    assert_eq!(
        get(PresetKind::Machine).expect("machine")["printable_height"],
        "200"
    );
    let mut bad = serde_json::Map::new();
    bad.insert("inherits".into(), json!("x"));
    assert!(settings::split_overrides(&bad).is_err());
    let mut unknown = serde_json::Map::new();
    unknown.insert("no_such_key".into(), json!(1));
    assert!(settings::split_overrides(&unknown).is_err());
}

#[test]
fn schema_is_bundled_and_sane() {
    let s = settings::schema();
    assert!(s.settings.len() > 500, "{} settings", s.settings.len());
    let lh = settings::def("layer_height").expect("layer_height");
    assert_eq!(lh.preset, PresetKind::Process);
    assert_eq!(lh.label.as_deref(), Some("Layer height"));
    let pat = settings::def("sparse_infill_pattern").expect("pattern");
    assert!(pat.enum_values.iter().any(|v| v == "gyroid"));
    assert_eq!(
        settings::def("nozzle_temperature").map(|d| d.preset),
        Some(PresetKind::Filament)
    );
}

#[test]
fn imports_complete_presets_and_sort_by_kind() {
    let dir = tempfile::tempdir().expect("tmp");
    let dd = super::datadir::DataDir::new(dir.path().join("orca"));
    // The owner's Orca layout: user/<account>/<kind>/…, filament in a subfolder.
    let orca = dir.path().join("owner");
    let m = orca.join("user/123/machine");
    let f = orca.join("user/123/filament/base");
    std::fs::create_dir_all(&m).expect("mkdir");
    std::fs::create_dir_all(&f).expect("mkdir");
    std::fs::write(
        m.join("A1 0.4 - Foreman.json"),
        r#"{"from":"User","inherits":"Bambu Lab A1 0.4 nozzle","name":"A1 0.4 - Foreman","version":"2.8.0.16"}"#,
    )
    .expect("write");
    std::fs::write(f.join("PLA.json"), r#"{"name":"My PLA","inherits":""}"#).expect("write");
    std::fs::write(f.join("broken.json"), "not json").expect("write");
    let r = presets::import_owner_presets(&dd, &orca);
    assert_eq!(r.imported.len(), 2, "{r:?}");
    assert_eq!(r.skipped.len(), 1);
    let a1: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            dd.user_dir("default", PresetKind::Machine)
                .join("A1 0.4 - Foreman.json"),
        )
        .expect("read"),
    )
    .expect("json");
    assert_eq!(a1["type"], "machine");
    assert_eq!(a1["printer_settings_id"], "A1 0.4 - Foreman");
    assert_eq!(a1["version"], "2.8.0.16");
    let listed = presets::list_user(&dd);
    assert_eq!(listed.len(), 2);

    // A zip bundle: kind from the folder when `type` is absent.
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        use std::io::Write as _;
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("process/Fine.json", o).expect("zip");
        z.write_all(br#"{"name":"Fine","inherits":"0.20mm Standard @BBL A1"}"#)
            .expect("zip");
        z.start_file("bundle_structure.json", o).expect("zip");
        z.write_all(b"{}").expect("zip");
        z.finish().expect("zip");
    }
    let r = presets::import_bundle(&dd, "x.orca_printer", buf.get_ref()).expect("bundle");
    assert_eq!(r.imported.len(), 1);
    assert_eq!(r.imported[0].kind, PresetKind::Process);
    assert!(presets::import_bundle(&dd, "x.json", b"nope").is_err());
    // No `type`, no folder: the kind comes from the settings it holds.
    let r = presets::import_bundle(
        &dd,
        "pla.json",
        br#"{"name":"Check PLA","inherits":"Generic PLA @System","nozzle_temperature":["212"]}"#,
    )
    .expect("json");
    assert_eq!(r.imported[0].kind, PresetKind::Filament);
}

#[test]
fn datadir_copies_bundles_once_per_version_and_never_the_owner_conf() {
    let dir = tempfile::tempdir().expect("tmp");
    let src = dir.path().join("profiles");
    std::fs::create_dir_all(&src).expect("mkdir");
    std::fs::write(src.join("BBL.opc"), b"ZCRO").expect("write");
    std::fs::write(src.join("BBL.json"), b"{}").expect("write");
    let dd = super::datadir::DataDir::new(dir.path().join("orca"));
    let empty = dir.path().join("nothing");
    assert!(dd.prepare("2.5.3", std::slice::from_ref(&empty)).is_err());
    assert_eq!(
        dd.prepare("2.5.3", &[empty, src.clone()]).expect("prep"),
        Some(src.clone())
    );
    assert!(dd.system_dir().join("BBL.opc").is_file());
    assert!(!dd.system_dir().join("BBL.json").exists());
    let one = std::slice::from_ref(&src);
    assert_eq!(dd.prepare("2.5.3", one).expect("prep"), None);
    assert_eq!(dd.prepare("2.5.4", one).expect("prep"), Some(src));
    let conf = std::fs::read_to_string(dd.root().join("OrcaSlicer.conf")).expect("conf");
    assert!(!conf.contains("access_code"));
}

#[test]
fn overlay_on_a_user_preset_inherits_its_system_parent() {
    let dir = tempfile::tempdir().expect("tmp");
    let dd = super::datadir::DataDir::new(dir.path().join("orca"));
    for (file, body) in [
        (
            "a.json",
            r#"{"name":"Base Mine","inherits":"Generic PLA @System","nozzle_temperature":["210"],"filament_flow_ratio":["0.95"]}"#,
        ),
        (
            "b.json",
            r#"{"name":"Child Mine","inherits":"Base Mine","nozzle_temperature":["220"]}"#,
        ),
    ] {
        presets::import_bundle(&dd, file, body.as_bytes()).expect("import");
    }
    let o = Overlay::on(&dd, PresetKind::Filament, "slice-x", "Child Mine");
    assert_eq!(o.inherits, "Generic PLA @System");
    assert_eq!(o.values["nozzle_temperature"], json!(["220"]));
    assert_eq!(o.values["filament_flow_ratio"], json!(["0.95"]));
    assert!(!o.values.contains_key("name"));
    let sys = Overlay::on(
        &dd,
        PresetKind::Filament,
        "slice-y",
        "Bambu PLA Basic @BBL A1",
    );
    assert_eq!(sys.inherits, "Bambu PLA Basic @BBL A1");
    assert!(sys.values.is_empty());
}

#[test]
fn nozzle_siblings_and_family() {
    let ms = vec![
        machine("Bambu Lab A1 0.2 nozzle", "BBL"),
        machine("Bambu Lab A1 0.4 nozzle", "BBL"),
        machine("Bambu Lab A1 0.6 nozzle", "BBL"),
        machine("Bambu Lab A1 0.8 nozzle", "BBL"),
        machine("Bambu Lab A1 mini 0.6 nozzle", "BBL"),
        machine("Voron 0.1 0.4 nozzle", "Voron"),
    ];
    assert_eq!(
        presets::nozzle_sibling("Bambu Lab A1 0.4 nozzle", 0.6, &ms).as_deref(),
        Some("Bambu Lab A1 0.6 nozzle")
    );
    // Same nozzle: itself; a size Orca lacks: none; the mini is another machine.
    assert_eq!(
        presets::nozzle_sibling("Bambu Lab A1 0.4 nozzle", 0.4, &ms).as_deref(),
        Some("Bambu Lab A1 0.4 nozzle")
    );
    assert_eq!(
        presets::nozzle_sibling("Bambu Lab A1 0.4 nozzle", 1.0, &ms),
        None
    );
    assert_eq!(
        presets::nozzle_family("Bambu Lab A1 0.4 nozzle", &ms),
        vec![0.2, 0.4, 0.6, 0.8]
    );
    // "Voron 0.1": the model number is not the nozzle.
    assert_eq!(
        presets::nozzle_family("Voron 0.1 0.4 nozzle", &ms),
        vec![0.4]
    );
    assert_eq!(presets::nozzle_family("My printer", &ms), Vec::<f64>::new());
}

fn spec_with(models: &[&str]) -> super::SliceSpec {
    use std::path::PathBuf;
    super::SliceSpec {
        job_dir: PathBuf::from("/j"),
        models: models.iter().map(PathBuf::from).collect(),
        machine: PathBuf::from("/m.json"),
        process: PathBuf::from("/p.json"),
        filaments: vec![],
        filament_of: vec![],
        copies: vec![1],
        arrange: true,
        orient: false,
        align_to_y: None,
        ground: None,
        output_name: "out.gcode.3mf".into(),
        plate: 0,
        timeout: std::time::Duration::from_secs(60),
    }
}

#[test]
fn every_plate_or_one_plate_is_sliced() {
    let slice_of = |plate: u32| {
        let mut spec = spec_with(&["/j/m.3mf"]);
        spec.plate = plate;
        let args: Vec<String> = super::run::slice_args(&spec, std::path::Path::new("/o"), None)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let i = args.iter().position(|a| a == "--slice").expect("--slice");
        args[i + 1].clone()
    };
    assert_eq!(slice_of(0), "0");
    assert_eq!(slice_of(3), "3");
}

#[test]
fn a_3mf_project_keeps_its_own_filament_per_object() {
    let ids = |models: &[&str]| {
        let mut spec = spec_with(models);
        spec.filaments = vec!["/f1.json".into(), "/f2.json".into()];
        spec.filament_of = vec![1; models.len()];
        super::run::slice_args(&spec, std::path::Path::new("/o"), None)
            .iter()
            .any(|a| a == "--load-filament-ids")
    };
    // Ids per loaded model would be refused (code -2): the project has more objects.
    assert!(!ids(&["/j/models/01-Bolt.3mf"]));
    assert!(ids(&["/j/models/01-a.stl", "/j/models/02-b.stl"]));
    assert!(ids(&["/j/models/01-a.stl", "/j/models/02-b.3mf"]));
}

#[test]
fn a_3mf_may_come_from_a_newer_bambu_studio() {
    let has = |models: &[&str]| {
        super::run::slice_args(&spec_with(models), std::path::Path::new("/o"), None)
            .iter()
            .any(|a| a == "--allow-newer-file")
    };
    assert!(has(&["/j/models/01-Reindeer.3mf"]));
    assert!(has(&["/j/models/01-a.stl", "/j/models/02-b.3MF"]));
    assert!(!has(&["/j/models/01-a.stl"]));
    // The flag goes before the model paths (Orca reads options first).
    let args = super::run::slice_args(&spec_with(&["/j/m.3mf"]), std::path::Path::new("/o"), None);
    assert_eq!(
        args.last().map(|a| a.to_string_lossy().into_owned()),
        Some("/j/m.3mf".into())
    );

    assert!(super::run::newer_file_in_log(
        "[info] Version Check: File Version 2.6.0.51 not supported by current cli version 2.5.3\n"
    ));
    assert!(!super::run::newer_file_in_log("[info] Version Check: ok\n"));

    // The project's own saved version, as the MakerWorld files carry it.
    assert!(super::run::newer_than("02.06.00.51", "2.5.3"));
    assert!(super::run::newer_than("02.09.01.70", "2.5.3"));
    assert!(!super::run::newer_than("02.05.00.66", "2.5.3"));
    assert!(!super::run::newer_than("01.10.02.76", "2.5.3"));
    assert!(!super::run::newer_than("", "2.5.3"));
    assert!(!super::run::newer_than("02.06.00.51", ""));
}
