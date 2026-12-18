//! The plain G-code of a Library print file, for the G-code view.

use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
};

use crate::error::AppError;

/// Largest G-code handed to the browser.
pub const MAX_BYTES: u64 = 200 << 20;

#[derive(Debug)]
pub struct PlateGcode {
    pub text: Vec<u8>,
    /// Sliced plates of a 3MF, ascending; empty for G-code and BGCode.
    pub plates: Vec<u32>,
    /// The plate `text` is; None outside a 3MF.
    pub plate: Option<u32>,
}

/// Read `path` as `format` ([`super::parse::format_of`]). `plate` picks a 3MF plate;
/// None takes the first.
pub fn load(path: &Path, format: &str, plate: Option<u32>) -> Result<PlateGcode, AppError> {
    let file = File::open(path).map_err(|e| AppError::Internal(format!("open: {e}")))?;
    match format {
        "gcode" => Ok(PlateGcode {
            text: read_capped(file)?,
            plates: Vec::new(),
            plate: None,
        }),
        "bgcode" => Ok(PlateGcode {
            text: decode_bgcode(file)?,
            plates: Vec::new(),
            plate: None,
        }),
        "3mf" => plate_of_3mf(file, plate),
        _ => Err(AppError::InvalidInput(
            "only G-code files have a G-code view".into(),
        )),
    }
}

fn too_large() -> AppError {
    AppError::InvalidInput(format!(
        "this G-code is over {} MB, too large to draw",
        MAX_BYTES >> 20
    ))
}

fn read_capped(reader: impl Read) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    reader
        .take(MAX_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| AppError::InvalidInput(format!("read: {e}")))?;
    if out.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    Ok(out)
}

fn plate_of_3mf<R: Read + Seek>(reader: R, want: Option<u32>) -> Result<PlateGcode, AppError> {
    let bad = |e: zip::result::ZipError| AppError::InvalidInput(format!("3mf: {e}"));
    let mut zip = zip::ZipArchive::new(reader).map_err(bad)?;
    let mut found: Vec<(u32, String)> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|s| s.into_owned()))
        .filter_map(|n| {
            let index = n
                .strip_prefix("Metadata/plate_")?
                .strip_suffix(".gcode")?
                .parse()
                .ok()?;
            Some((index, n))
        })
        .collect();
    found.sort();
    let (index, name) = match want {
        Some(p) => found.iter().find(|(i, _)| *i == p),
        None => found.first(),
    }
    .ok_or_else(|| AppError::NotFound("this 3MF has no sliced G-code".into()))?;
    let entry = zip.by_name(name).map_err(bad)?;
    Ok(PlateGcode {
        text: read_capped(entry)?,
        plates: found.iter().map(|(i, _)| *i).collect(),
        plate: Some(*index),
    })
}

/// The G-code blocks of a binary G-code as text, followed by the slicer's settings
/// (which the view reads for bed size and filament colours).
fn decode_bgcode(mut file: File) -> Result<Vec<u8>, AppError> {
    use binarygcode::{BlockKind, DeserialisedResult, Deserialiser};

    let bad = |what: &str| AppError::InvalidInput(format!("bgcode: {what}"));
    let mut de = Deserialiser::default();
    let mut buf = vec![0u8; 64 << 10];
    let mut text = Vec::new();
    let mut settings = Vec::new();
    loop {
        loop {
            match de.deserialise().map_err(|e| bad(&format!("{e:?}")))? {
                DeserialisedResult::FileHeader(_) => {}
                DeserialisedResult::MoreBytesRequired(_) => break,
                DeserialisedResult::Block(mut b) => match b.kind {
                    BlockKind::GCode => {
                        // `to_ascii` unwraps on a corrupt block, so look first.
                        b.decompress().map_err(|e| bad(&format!("{e:?}")))?;
                        b.to_ascii(&mut text, false)
                            .map_err(|e| bad(&format!("{e:?}")))?;
                    }
                    BlockKind::SlicerMetadata | BlockKind::PrinterMetadata => {
                        let data = b.decompress().map_err(|e| bad(&format!("{e:?}")))?;
                        for line in String::from_utf8_lossy(&data).lines() {
                            settings.extend_from_slice(format!("; {line}\n").as_bytes());
                        }
                    }
                    _ => {}
                },
            }
            if text.len() as u64 > MAX_BYTES {
                return Err(too_large());
            }
        }
        let n = file
            .read(&mut buf)
            .map_err(|e| bad(&format!("read: {e}")))?;
        if n == 0 {
            break;
        }
        de.digest(&buf[..n]);
    }
    if text.is_empty() {
        return Err(bad("no G-code in the file"));
    }
    text.push(b'\n');
    text.extend_from_slice(&settings);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;

    fn three_mf(entries: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in entries {
            assert!(zip
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .is_ok());
            assert!(zip.write_all(body.as_bytes()).is_ok());
        }
        let mut out = match zip.finish() {
            Ok(c) => c,
            Err(e) => panic!("zip: {e}"),
        };
        out.set_position(0);
        out
    }

    #[test]
    fn picks_a_plate_of_a_3mf() {
        let zip = three_mf(&[
            ("Metadata/plate_2.gcode", "G1 X2"),
            ("Metadata/plate_1.gcode", "G1 X1"),
            ("Metadata/plate_1.gcode.md5", "x"),
        ]);
        let first = plate_of_3mf(zip.clone(), None);
        assert!(matches!(&first, Ok(g) if g.text == b"G1 X1" && g.plates == [1, 2]));
        let second = plate_of_3mf(zip.clone(), Some(2));
        assert!(matches!(&second, Ok(g) if g.text == b"G1 X2" && g.plate == Some(2)));
        assert!(matches!(
            plate_of_3mf(zip, Some(3)),
            Err(AppError::NotFound(_))
        ));
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |crc, b| {
            (0..8).fold(crc ^ u32::from(*b), |c, _| {
                (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())
            })
        })
    }

    /// A file header and uncompressed, checksummed blocks: (type, data); 1 is G-code,
    /// 2 slicer settings. (The reader assumes a checksum, as PrusaSlicer writes one.)
    fn bgcode(blocks: &[(u16, &str)]) -> Vec<u8> {
        let mut out = b"GCDE".to_vec();
        out.extend(1u32.to_le_bytes());
        out.extend(1u16.to_le_bytes()); // CRC32
        for (kind, data) in blocks {
            let start = out.len();
            out.extend(kind.to_le_bytes());
            out.extend(0u16.to_le_bytes()); // not compressed
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(0u16.to_le_bytes()); // plain text
            out.extend(data.as_bytes());
            let crc = crc32(&out[start..]);
            out.extend(crc.to_le_bytes());
        }
        out
    }

    #[test]
    fn decodes_bgcode_blocks_and_keeps_the_settings() {
        let dir = std::env::temp_dir().join(format!("foreman-gcode-{}", std::process::id()));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let path = dir.join("a.bgcode");
        let file = bgcode(&[(2, "bed_shape=0x0,9x0,9x9"), (1, "G1 X1\n"), (1, "G1 X2\n")]);
        assert!(std::fs::write(&path, file).is_ok());
        let read = load(&path, "bgcode", None);
        let _ = std::fs::remove_dir_all(&dir);
        let text = read.map(|g| String::from_utf8_lossy(&g.text).into_owned());
        assert!(
            matches!(&text, Ok(t) if t == "G1 X1\nG1 X2\n\n; bed_shape=0x0,9x0,9x9\n"),
            "{text:?}"
        );
    }

    #[test]
    fn a_project_3mf_has_no_gcode() {
        let zip = three_mf(&[("3D/3dmodel.model", "<model/>")]);
        assert!(matches!(
            plate_of_3mf(zip, None),
            Err(AppError::NotFound(_))
        ));
    }
}
