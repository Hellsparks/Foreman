//! Which filaments a print holds swatches of.
//!
//! A swatch STL is named `swatch-fil<id>-….stl`. A sliced plate of several keeps only
//! one of those names in its file name, but the slicer labels every object, so the
//! rest are read from those labels (and from `slice_info.config` in a Bambu 3MF).

use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

use quick_xml::events::Event;

use super::gcode;
use crate::error::AppError;

/// Marks a name as a swatch of one filament: `swatch-fil12-…`.
pub const SWATCH_TAG: &str = "swatch-fil";

/// Most G-code read while looking for labels.
const MAX_BYTES: u64 = 200 << 20;

/// The filament a file or object is a swatch of, from its name (folders are ignored,
/// `_` may stand for `-`). `None` for every other name.
pub fn swatch_filament_of(name: &str) -> Option<i64> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.to_ascii_lowercase().replace('_', "-");
    let (_, rest) = base.split_once(SWATCH_TAG)?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (digits, tail) = rest.split_at(end);
    if tail.starts_with(char::is_alphanumeric) {
        return None;
    }
    digits.parse().ok().filter(|id| *id > 0)
}

/// The object name a G-code line declares: Klipper / Orca / PrusaSlicer exclude-object
/// labels, `M486 A<name>`, Cura `;MESH:`.
fn labelled_object(line: &str) -> Option<&str> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("EXCLUDE_OBJECT_DEFINE ") {
        return rest.split_once("NAME=")?.1.split_whitespace().next();
    }
    if let Some(rest) = line.strip_prefix("M486 ") {
        return rest.split_once('A').map(|(_, name)| name);
    }
    line.strip_prefix("; printing object ")
        .or_else(|| line.strip_prefix(";MESH:"))
}

fn scan_gcode(reader: impl Read, found: &mut BTreeSet<i64>) -> Result<(), AppError> {
    let mut reader = BufReader::new(reader.take(MAX_BYTES));
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| AppError::InvalidInput(format!("read: {e}")))?;
        if n == 0 {
            return Ok(());
        }
        // Only label lines are decoded; the body is nearly all moves.
        if !matches!(line.first(), Some(b';' | b'E' | b'M' | b' ')) {
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        found.extend(labelled_object(&text).and_then(swatch_filament_of));
    }
}

/// Objects of `slice_info.config` that were not skipped.
fn scan_slice_info(xml: &str, found: &mut BTreeSet<i64>) {
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == "object" => {
                let mut name = None;
                let mut skipped = false;
                for a in e.attributes().flatten() {
                    match a.key.as_ref() {
                        "name" => name = swatch_filament_of(a.value.as_ref()),
                        "skipped" => skipped = a.value.as_ref() == "true",
                        _ => {}
                    }
                }
                found.extend(name.filter(|_| !skipped));
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// A 3MF's swatches, when it has one sliced plate. With several, which one printed is
/// not known here, so none is claimed.
fn scan_3mf(file: File, found: &mut BTreeSet<i64>) -> Result<(), AppError> {
    let bad = |e: zip::result::ZipError| AppError::InvalidInput(format!("3mf: {e}"));
    let mut zip = zip::ZipArchive::new(file).map_err(bad)?;
    let plates: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|s| s.into_owned()))
        .filter(|n| {
            n.strip_prefix("Metadata/plate_")
                .and_then(|n| n.strip_suffix(".gcode"))
                .is_some_and(|n| n.parse::<u32>().is_ok())
        })
        .collect();
    let [plate] = plates.as_slice() else {
        return Ok(());
    };
    scan_gcode(zip.by_name(plate).map_err(bad)?, found)?;
    if let Ok(entry) = zip.by_name("Metadata/slice_info.config") {
        let mut xml = String::new();
        if entry.take(4 << 20).read_to_string(&mut xml).is_ok() {
            scan_slice_info(&xml, found);
        }
    }
    Ok(())
}

/// Filament ids of every swatch labelled in a print file, ascending. `format` is
/// [`super::parse::format_of`]; other formats have none.
pub fn swatches_in(path: &Path, format: &str) -> Result<Vec<i64>, AppError> {
    let mut found = BTreeSet::new();
    let open = || File::open(path).map_err(|e| AppError::Internal(format!("open: {e}")));
    match format {
        "gcode" => scan_gcode(open()?, &mut found)?,
        "bgcode" => scan_gcode(gcode::load(path, format, None)?.text.as_slice(), &mut found)?,
        "3mf" => scan_3mf(open()?, &mut found)?,
        _ => {}
    }
    Ok(found.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn in_file(format: &str, bytes: &[u8]) -> Vec<i64> {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("plate");
        std::fs::write(&path, bytes).expect("write");
        swatches_in(&path, format).expect("scan")
    }

    fn three_mf(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .expect("entry");
            zip.write_all(body.as_bytes()).expect("body");
        }
        zip.finish().expect("zip").into_inner()
    }

    #[test]
    fn every_labelled_swatch_of_a_plate_is_found_once() {
        let gcode = "; thumbnail begin 32x32 10\n\
            EXCLUDE_OBJECT_DEFINE NAME=swatch_fil12_pla_teal_stl_id_0_copy_0 CENTER=1,1\n\
            ; printing object swatch-fil7-PLA Matte Black.stl id:1 copy 0\r\n\
            G1 X1 Y1 E0.1\n\
            ; printing object swatch-fil7-PLA Matte Black.stl id:1 copy 1\n\
            M486 S0 A\"swatch-fil3-petg.stl\"\n\
            ;MESH:swatch-fil44-asa.stl\n\
            ; printing object Benchy.stl id:2 copy 0\n";
        assert_eq!(in_file("gcode", gcode.as_bytes()), [3, 7, 12, 44]);
    }

    #[test]
    fn only_object_labels_count() {
        let gcode = "; output_filename_format = swatch-fil5-x.gcode\n\
            M117 swatch-fil6\n\
            ; printing object swatches.stl id:0 copy 0\n";
        assert!(in_file("gcode", gcode.as_bytes()).is_empty());
        assert!(in_file("stl", b"; printing object swatch-fil5\n").is_empty());
    }

    #[test]
    fn a_one_plate_3mf_reads_its_objects_but_not_skipped_ones() {
        let info = r#"<config><plate>
            <metadata key="index" value="1"/>
            <object identify_id="1" name="swatch-fil12-teal.stl" skipped="false" />
            <object identify_id="2" name="swatch-fil7-black.stl" />
            <object identify_id="3" name="swatch-fil9-red.stl" skipped="true" />
        </plate></config>"#;
        let zip = three_mf(&[
            ("Metadata/plate_1.gcode", "G1 X1\n"),
            ("Metadata/slice_info.config", info),
        ]);
        assert_eq!(in_file("3mf", &zip), [7, 12]);
    }

    #[test]
    fn a_3mf_of_several_plates_claims_none() {
        let zip = three_mf(&[
            (
                "Metadata/plate_1.gcode",
                "; printing object swatch-fil1-a.stl\n",
            ),
            (
                "Metadata/plate_2.gcode",
                "; printing object swatch-fil2-b.stl\n",
            ),
        ]);
        assert!(in_file("3mf", &zip).is_empty());
    }
}
