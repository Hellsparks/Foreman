//! One `.gcode.3mf` out of several one-plate slices of the same project: when OrcaSlicer
//! refuses a plate in an every-plate run (code -62: filaments too far apart in
//! temperature), the plates are sliced one by one and the ones that worked are put back
//! together, as if every-plate had sliced just those.
//!
//! The first file is the base (model, settings, thumbnails); each other file adds its
//! plate's own entries (`Metadata/plate_N.gcode`, its md5, JSON and pictures) and its
//! `<plate>` in `Metadata/slice_info.config`.

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const SLICE_INFO: &str = "Metadata/slice_info.config";

/// The plate a per-plate entry belongs to (`Metadata/plate_2.gcode`,
/// `Metadata/plate_no_light_2.png`, `Metadata/top_2.png`, `Metadata/pick_2.png`).
pub fn entry_plate(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("Metadata/")?;
    let rest = ["plate_no_light_", "plate_", "top_", "pick_"]
        .iter()
        .find_map(|p| rest.strip_prefix(p))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let after = rest.get(digits.len()..)?;
    if digits.is_empty() || !(after.starts_with('.') || after.starts_with('_')) {
        return None;
    }
    digits.parse().ok()
}

/// The `<plate>…</plate>` blocks of a `slice_info.config`, in file order.
pub fn plate_blocks(xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(s) = xml[at..].find("<plate>").map(|i| at + i) {
        let Some(e) = xml[s..].find("</plate>").map(|i| s + i + "</plate>".len()) else {
            break;
        };
        out.push(&xml[s..e]);
        at = e;
    }
    out
}

/// `base`'s `slice_info.config` with its plates replaced by `plates` (already in order).
pub fn with_plates(base: &str, plates: &[&str]) -> String {
    let head_end = base
        .find("<plate>")
        .or_else(|| base.rfind("</config>"))
        .unwrap_or(base.len());
    let mut out = base[..head_end].trim_end().to_owned();
    for p in plates {
        out.push_str("\n  ");
        out.push_str(p.trim());
    }
    out.push_str("\n</config>\n");
    out
}

fn read_text(z: &mut zip::ZipArchive<File>, name: &str) -> Result<String, String> {
    let mut f = z.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut s = String::new();
    f.read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Writes `dest` from one-plate slices, `(plate, file)` in plate order.
pub fn merge_plates(parts: &[(u32, PathBuf)], dest: &Path) -> Result<(), String> {
    let err = |e: zip::result::ZipError| e.to_string();
    let open = |p: &Path| -> Result<zip::ZipArchive<File>, String> {
        zip::ZipArchive::new(File::open(p).map_err(|e| format!("{}: {e}", p.display()))?)
            .map_err(err)
    };
    let Some((_, base_path)) = parts.first() else {
        return Err("no plate was sliced".into());
    };
    let mut infos = Vec::new();
    for (_, p) in parts {
        infos.push(read_text(&mut open(p)?, SLICE_INFO)?);
    }
    let blocks: Vec<&str> = infos.iter().flat_map(|x| plate_blocks(x)).collect();
    let slice_info = with_plates(&infos[0], &blocks);

    let tmp = dest.with_extension("merge.tmp");
    let mut out = zip::ZipWriter::new(File::create(&tmp).map_err(|e| e.to_string())?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut base = open(base_path)?;
    for i in 0..base.len() {
        let raw = base.by_index_raw(i).map_err(err)?;
        if raw.name().map_err(err)? == SLICE_INFO {
            continue;
        }
        out.raw_copy_file(raw).map_err(err)?;
    }
    out.start_file(SLICE_INFO, opts).map_err(err)?;
    out.write_all(slice_info.as_bytes())
        .map_err(|e| e.to_string())?;
    for (plate, p) in parts.iter().skip(1) {
        let mut z = open(p)?;
        for i in 0..z.len() {
            let raw = z.by_index_raw(i).map_err(err)?;
            let name = raw.name().map_err(err)?.into_owned();
            if entry_plate(&name) == Some(*plate) {
                out.raw_copy_file(raw).map_err(err)?;
            }
        }
    }
    out.finish().map_err(err)?;
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_plate_entries_are_told_apart() {
        assert_eq!(entry_plate("Metadata/plate_2.gcode"), Some(2));
        assert_eq!(entry_plate("Metadata/plate_12.gcode.md5"), Some(12));
        assert_eq!(entry_plate("Metadata/plate_2_small.png"), Some(2));
        assert_eq!(entry_plate("Metadata/plate_no_light_3.png"), Some(3));
        assert_eq!(entry_plate("Metadata/top_7.png"), Some(7));
        assert_eq!(entry_plate("Metadata/pick_1.png"), Some(1));
        assert_eq!(entry_plate("Metadata/plate_2.json"), Some(2));
        assert_eq!(entry_plate("Metadata/slice_info.config"), None);
        assert_eq!(entry_plate("Metadata/model_settings.config"), None);
        assert_eq!(entry_plate("Auxiliaries/plate_2.png"), None);
        assert_eq!(entry_plate("Metadata/plate_x.png"), None);
    }

    #[test]
    fn slice_info_gets_every_plate() {
        let a = "<?xml?>\n<config>\n  <header>h</header>\n  <plate>\n    <metadata key=\"index\" value=\"1\"/>\n  </plate>\n</config>\n";
        let b = "<?xml?>\n<config>\n  <header>h</header>\n  <plate>\n    <metadata key=\"index\" value=\"5\"/>\n  </plate>\n</config>\n";
        let blocks: Vec<&str> = [a, b].iter().flat_map(|x| plate_blocks(x)).collect();
        let m = with_plates(a, &blocks);
        assert_eq!(plate_blocks(&m).len(), 2);
        assert!(m.contains("value=\"5\""));
        assert!(m.starts_with("<?xml?>\n<config>\n  <header>h</header>"));
        assert!(m.trim_end().ends_with("</config>"));
    }

    fn zip_of(path: &Path, files: &[(&str, &str)]) {
        let mut z = zip::ZipWriter::new(File::create(path).unwrap());
        for (n, t) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn plates_merge_into_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let info = |n: u32| {
            format!(
                "<config><header/><plate><metadata key=\"index\" value=\"{n}\"/></plate></config>"
            )
        };
        let one = dir.path().join("1.gcode.3mf");
        let five = dir.path().join("5.gcode.3mf");
        zip_of(
            &one,
            &[
                ("3D/3dmodel.model", "m"),
                ("Metadata/plate_1.gcode", "G1"),
                ("Metadata/slice_info.config", &info(1)),
            ],
        );
        zip_of(
            &five,
            &[
                ("3D/3dmodel.model", "m"),
                ("Metadata/plate_5.gcode", "G5"),
                ("Metadata/top_5.png", "p"),
                ("Metadata/slice_info.config", &info(5)),
            ],
        );
        let dest = dir.path().join("all.gcode.3mf");
        merge_plates(&[(1, one), (5, five)], &dest).unwrap();
        let mut z = zip::ZipArchive::new(File::open(&dest).unwrap()).unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        for n in [
            "3D/3dmodel.model",
            "Metadata/plate_1.gcode",
            "Metadata/plate_5.gcode",
            "Metadata/top_5.png",
        ] {
            assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
        }
        assert_eq!(
            names.iter().filter(|n| *n == "3D/3dmodel.model").count(),
            1,
            "the model once"
        );
        let info = read_text(&mut z, SLICE_INFO).unwrap();
        assert_eq!(plate_blocks(&info).len(), 2);
    }
}
