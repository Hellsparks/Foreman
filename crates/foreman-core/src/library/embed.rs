//! A preview picture for a slice that came out without one (Orca's command line
//! renders no thumbnails without a screen): written into the file itself, so the
//! Library, Send and the printer's own UI all show it.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use base64::{prelude::BASE64_STANDARD, Engine as _};

/// Width and height of a PNG, from its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}

/// The `; thumbnail begin` block Orca, PrusaSlicer and Moonraker read.
pub fn thumbnail_block(png: &[u8]) -> Option<String> {
    let (w, h) = png_size(png)?;
    let b64 = BASE64_STANDARD.encode(png);
    let mut out = format!(";\n; thumbnail begin {w}x{h} {}\n", b64.len());
    for chunk in b64.as_bytes().chunks(78) {
        out.push_str("; ");
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push('\n');
    }
    out.push_str("; thumbnail end\n;\n\n");
    Some(out)
}

/// Puts `png` at the top of a plain G-code that has no thumbnail yet.
/// Returns whether the file changed.
pub fn add_gcode_thumbnail(path: &Path, png: &[u8]) -> io::Result<bool> {
    let mut head = vec![0u8; 256 << 10];
    let n = File::open(path)?.read(&mut head)?;
    let head = String::from_utf8_lossy(&head[..n]);
    if head.contains("; thumbnail begin") || head.contains("; thumbnail_PNG begin") {
        return Ok(false);
    }
    let Some(block) = thumbnail_block(png) else {
        return Ok(false);
    };
    let tmp = path.with_extension("thumb.tmp");
    {
        let mut out = File::create(&tmp)?;
        out.write_all(block.as_bytes())?;
        io::copy(&mut File::open(path)?, &mut out)?;
        out.flush()?;
    }
    fs::rename(&tmp, path)?;
    Ok(true)
}

/// The plate number of a 3MF's `Metadata/plate_N.png` (not `_small`, `no_light`, …).
fn picture_plate(name: &str) -> Option<u32> {
    name.strip_prefix("Metadata/plate_")?
        .strip_suffix(".png")?
        .parse()
        .ok()
}

/// Each plate's own picture in a 3MF project or sliced 3MF (`Metadata/plate_N.png`).
pub fn plate_pictures(path: &Path) -> HashMap<u32, Vec<u8>> {
    let mut out = HashMap::new();
    let Ok(f) = File::open(path) else {
        return out;
    };
    let Ok(mut zip) = zip::ZipArchive::new(f) else {
        return out;
    };
    for i in 0..zip.len() {
        let Ok(mut e) = zip.by_index(i) else { continue };
        let Some(n) = e.name().ok().and_then(|n| picture_plate(&n)) else {
            continue;
        };
        let mut png = Vec::new();
        if e.read_to_end(&mut png).is_ok() && png_size(&png).is_some() {
            out.insert(n, png);
        }
    }
    out
}

/// Plate `n`'s own picture in a 3MF, if it has one.
pub fn plate_picture(path: &Path, n: u32) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let mut e = zip.by_name(&format!("Metadata/plate_{n}.png")).ok()?;
    let mut png = Vec::new();
    e.read_to_end(&mut png).ok()?;
    png_size(&png).map(|_| png)
}

/// Adds `Metadata/plate_N.png` for each plate G-code of a 3MF that has none.
/// Returns whether the file changed.
pub fn add_3mf_thumbnail(path: &Path, png: &[u8]) -> Result<bool, String> {
    add_3mf_thumbnails(path, &HashMap::new(), Some(png))
}

/// [`add_3mf_thumbnail`] with each plate's own picture from `pictures` (plate → PNG),
/// `fallback` for a plate that has none there.
pub fn add_3mf_thumbnails(
    path: &Path,
    pictures: &HashMap<u32, Vec<u8>>,
    fallback: Option<&[u8]>,
) -> Result<bool, String> {
    let names: Vec<String> = {
        let f = File::open(path).map_err(|e| e.to_string())?;
        let zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        (0..zip.len())
            .filter_map(|i| {
                zip.name_for_index(i)
                    .and_then(|n| n.ok())
                    .map(|n| n.to_string())
            })
            .collect()
    };
    let wanted: Vec<(String, &[u8])> = names
        .iter()
        .filter_map(|n| {
            let i: u32 = n
                .strip_prefix("Metadata/plate_")?
                .strip_suffix(".gcode")?
                .parse()
                .ok()?;
            let png = pictures.get(&i).map(Vec::as_slice).or(fallback)?;
            Some((format!("Metadata/plate_{i}.png"), png))
        })
        .filter(|(p, _)| !names.contains(p))
        .collect();
    if wanted.is_empty() {
        return Ok(false);
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new_append(f).map_err(|e| e.to_string())?;
    for (name, png) in &wanted {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        zip.write_all(png).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(true)
}

/// `#0a2989` / `0A2989FF` → `#0A2989`; `None` for anything else.
fn hex6(c: &str) -> Option<String> {
    let h = c.trim().trim_start_matches('#');
    let h = h.get(..6)?;
    h.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| format!("#{}", h.to_ascii_uppercase()))
}

/// `slice_info.config` with filament `id` (1-based) given `colour`.
fn recolour_slice_info(xml: &str, id: usize, colour: &str) -> String {
    let open = format!("<filament id=\"{id}\"");
    let Some(start) = xml.find(&open) else {
        return xml.to_owned();
    };
    let end = xml[start..].find('>').map_or(xml.len(), |e| start + e);
    let tag = &xml[start..end];
    let Some(c) = tag.find("color=\"") else {
        return xml.to_owned();
    };
    let v0 = start + c + "color=\"".len();
    let Some(v1) = xml[v0..end].find('"').map(|e| v0 + e) else {
        return xml.to_owned();
    };
    format!("{}{colour}{}", &xml[..v0], &xml[v1..])
}

/// Writes each filament's colour into a sliced `.gcode.3mf` (`filament_colour` in
/// `Metadata/project_settings.config`, `color` in `Metadata/slice_info.config`): Orca's
/// command line keeps its default colour there, and a Bambu printer and Send match
/// slots by it. `None` (or an unreadable colour) leaves that filament as it is.
/// Returns whether anything changed.
pub fn set_3mf_filament_colours(path: &Path, colours: &[Option<String>]) -> Result<bool, String> {
    let colours: Vec<Option<String>> = colours
        .iter()
        .map(|c| c.as_deref().and_then(hex6))
        .collect();
    if colours.iter().all(Option::is_none) {
        return Ok(false);
    }
    let err = |e: zip::result::ZipError| e.to_string();
    let mut src =
        zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(err)?;
    let tmp = path.with_extension("recolour.tmp");
    let mut out = zip::ZipWriter::new(File::create(&tmp).map_err(|e| e.to_string())?);
    let mut changed = false;
    for i in 0..src.len() {
        let mut f = src.by_index(i).map_err(err)?;
        let name = f.name().map_err(err)?.to_string();
        if name == "Metadata/project_settings.config" || name == "Metadata/slice_info.config" {
            let mut text = String::new();
            f.read_to_string(&mut text).map_err(|e| e.to_string())?;
            let new = if name.ends_with("project_settings.config") {
                let mut v: serde_json::Value =
                    serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if let Some(arr) = v.get_mut("filament_colour").and_then(|a| a.as_array_mut()) {
                    for (j, c) in colours.iter().enumerate() {
                        if let (Some(c), Some(slot)) = (c, arr.get_mut(j)) {
                            *slot = serde_json::Value::String(c.clone());
                        }
                    }
                }
                serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
            } else {
                colours
                    .iter()
                    .enumerate()
                    .fold(text.clone(), |x, (j, c)| match c {
                        Some(c) => recolour_slice_info(&x, j + 1, c),
                        None => x,
                    })
            };
            changed |= new != text;
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            out.start_file(name.as_str(), opts).map_err(err)?;
            out.write_all(new.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            drop(f);
            let raw = src.by_index_raw(i).map_err(err)?;
            out.raw_copy_file(raw).map_err(err)?;
        }
    }
    out.finish().map_err(err)?;
    if changed {
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    } else {
        let _ = fs::remove_file(&tmp);
    }
    Ok(changed)
}

/// Per-filament settings that newer Bambu Studio (2.6+) saves as one plain string while
/// OrcaSlicer 2.5.3 reads them as a list per filament: `"filament_notes": ""` becomes an
/// empty list there, and Orca aborts (`vector::front()` on an empty list) as soon as a
/// filament preset is loaded over the project.
const PER_FILAMENT_STRINGS: &[&str] = &["filament_notes"];

/// Makes a Bambu project 3MF readable for OrcaSlicer (the slice job's own copy, never the
/// Library's file): each key in [`PER_FILAMENT_STRINGS`] saved as a plain string becomes a
/// list with that string once per filament. Returns whether anything changed.
pub fn fix_project_for_orca(path: &Path) -> Result<bool, String> {
    let err = |e: zip::result::ZipError| e.to_string();
    let mut src =
        zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(err)?;
    let name = "Metadata/project_settings.config";
    let text = match src.by_name(name) {
        Ok(mut f) => {
            let mut t = String::new();
            f.read_to_string(&mut t).map_err(|e| e.to_string())?;
            t
        }
        Err(zip::result::ZipError::FileNotFound) => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    let mut v: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    let filaments = v
        .get("filament_settings_id")
        .and_then(|a| a.as_array())
        .map_or(1, |a| a.len().max(1));
    let Some(obj) = v.as_object_mut() else {
        return Ok(false);
    };
    let mut changed = false;
    for key in PER_FILAMENT_STRINGS {
        if let Some(serde_json::Value::String(s)) = obj.get(*key) {
            let list = vec![serde_json::Value::String(s.clone()); filaments];
            obj.insert((*key).to_string(), serde_json::Value::Array(list));
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    let new = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("orcafix.tmp");
    let mut out = zip::ZipWriter::new(File::create(&tmp).map_err(|e| e.to_string())?);
    for i in 0..src.len() {
        let raw = src.by_index_raw(i).map_err(err)?;
        if raw.name().map_err(err)? == name {
            drop(raw);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            out.start_file(name, opts).map_err(err)?;
            out.write_all(new.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            out.raw_copy_file(raw).map_err(err)?;
        }
    }
    out.finish().map_err(err)?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slice_gets_its_spools_colour() {
        let dir = std::env::temp_dir().join(format!("foreman-recolour-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("a.gcode.3mf");
        {
            let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("Metadata/project_settings.config", o).unwrap();
            z.write_all(br##"{"filament_colour":["#F2754E","#F2754E"],"other":1}"##)
                .unwrap();
            z.start_file("Metadata/slice_info.config", o).unwrap();
            z.write_all(br##"<plate><filament id="1" type="PLA" color="#F2754E" used_g="6"/><filament id="2" type="PLA" color="#F2754E"/></plate>"##).unwrap();
            z.start_file("Metadata/plate_1.gcode", o).unwrap();
            z.write_all(b"G28\n").unwrap();
            z.finish().unwrap();
        }
        assert!(set_3mf_filament_colours(&p, &[Some("0a2989".into()), None]).unwrap());
        let mut z = zip::ZipArchive::new(File::open(&p).unwrap()).unwrap();
        let mut read = |n: &str| {
            let mut s = String::new();
            z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let ps: serde_json::Value =
            serde_json::from_str(&read("Metadata/project_settings.config")).unwrap();
        assert_eq!(
            ps["filament_colour"],
            serde_json::json!(["#0A2989", "#F2754E"])
        );
        assert_eq!(ps["other"], 1);
        let si = read("Metadata/slice_info.config");
        assert!(
            si.contains(r##"<filament id="1" type="PLA" color="#0A2989" used_g="6"/>"##),
            "{si}"
        );
        assert!(
            si.contains(r##"<filament id="2" type="PLA" color="#F2754E"/>"##),
            "{si}"
        );
        assert_eq!(read("Metadata/plate_1.gcode"), "G28\n");
        // Nothing to write: unchanged.
        assert!(!set_3mf_filament_colours(&p, &[None]).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bambu_2_6_project_gets_per_filament_lists() {
        let dir = std::env::temp_dir().join(format!("foreman-orcafix-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("project.3mf");
        {
            let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("Metadata/project_settings.config", o).unwrap();
            // As Bambu Studio 2.6 / 2.9 saves it (MakerWorld projects).
            z.write_all(br#"{"filament_settings_id":["Bambu PLA Matte @BBL A1","Bambu PLA Basic @BBL A1"],"filament_notes":"","filament_map_mode":"Auto For Flush","wall_loops":"4"}"#)
                .unwrap();
            z.start_file("3D/3dmodel.model", o).unwrap();
            z.write_all(b"<model/>").unwrap();
            z.finish().unwrap();
        }
        assert!(fix_project_for_orca(&p).unwrap());
        let mut z = zip::ZipArchive::new(File::open(&p).unwrap()).unwrap();
        let mut read = |n: &str| {
            let mut s = String::new();
            z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let ps: serde_json::Value =
            serde_json::from_str(&read("Metadata/project_settings.config")).unwrap();
        assert_eq!(ps["filament_notes"], serde_json::json!(["", ""]));
        // A real single-value setting stays as it is.
        assert_eq!(ps["filament_map_mode"], "Auto For Flush");
        assert_eq!(ps["wall_loops"], "4");
        assert_eq!(read("3D/3dmodel.model"), "<model/>");
        // Already lists: left alone.
        assert!(!fix_project_for_orca(&p).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    fn tiny_png() -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut w) = enc.write_header() {
                let _ = w.write_image_data(&[200u8; 16]);
            }
        }
        buf
    }

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_gcode_without_a_picture_gets_one_the_parser_reads() {
        let d = dir();
        let p = d.path().join("cube.gcode");
        fs::write(&p, "; generated by OrcaSlicer\nG28\nG1 X10 Y10 E1\n").unwrap();
        let png = tiny_png();
        assert!(add_gcode_thumbnail(&p, &png).unwrap());
        let parsed = crate::library::parse::parse_path(&p);
        assert_eq!(parsed.thumbnail.as_deref(), Some(&png[..]));
        assert!(fs::read_to_string(&p).unwrap().ends_with("G1 X10 Y10 E1\n"));
        // Already has one: left alone.
        assert!(!add_gcode_thumbnail(&p, &png).unwrap());
    }

    #[test]
    fn a_3mf_without_plate_pictures_gets_them() {
        let d = dir();
        let p = d.path().join("cube.gcode.3mf");
        {
            let mut zip = zip::ZipWriter::new(File::create(&p).unwrap());
            zip.start_file(
                "Metadata/plate_1.gcode",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(b"G28\n").unwrap();
            zip.finish().unwrap();
        }
        let png = tiny_png();
        assert!(add_3mf_thumbnail(&p, &png).unwrap());
        let mut zip = zip::ZipArchive::new(File::open(&p).unwrap()).unwrap();
        let mut got = Vec::new();
        zip.by_name("Metadata/plate_1.png")
            .unwrap()
            .read_to_end(&mut got)
            .unwrap();
        assert_eq!(got, png);
        assert!(!add_3mf_thumbnail(&p, &png).unwrap());
    }

    #[test]
    fn each_plate_gets_its_own_picture() {
        let d = dir();
        let p = d.path().join("frog.gcode.3mf");
        {
            let mut zip = zip::ZipWriter::new(File::create(&p).unwrap());
            for n in [1, 2, 5] {
                zip.start_file(
                    format!("Metadata/plate_{n}.gcode"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
                zip.write_all(b"G28\n").unwrap();
            }
            zip.finish().unwrap();
        }
        let (one, two, other) = (tiny_png(), [tiny_png(), vec![0]].concat(), tiny_png());
        let pictures = HashMap::from([(1, one.clone()), (2, two.clone())]);
        assert!(add_3mf_thumbnails(&p, &pictures, Some(&other)).unwrap());
        let got = plate_pictures(&p);
        assert_eq!(got.len(), 3);
        assert_eq!(got[&1], one);
        assert_eq!(got[&2], two, "plate 2 shows plate 2, not plate 1");
        assert_eq!(
            got[&5], other,
            "a plate with no picture of its own: the fallback"
        );
        assert_eq!(plate_picture(&p, 2), Some(two));
        assert_eq!(plate_picture(&p, 3), None);
        assert_eq!(picture_plate("Metadata/plate_2_small.png"), None);
        assert_eq!(picture_plate("Metadata/plate_no_light_2.png"), None);
    }
}
