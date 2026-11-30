//! Calistar XY calibration test models, compiled into the binary.
//!
//! Provenance and licence: `assets/calistar/NOTICE.md`. Sizes are discrete (no
//! scaling, docs/08); width and measure-point count come from the file name
//! `calistar_{width}x{points}.stl`.

use serde::Serialize;
use ts_rs::TS;

use crate::error::AppError;

macro_rules! asset {
    ($id:literal) => {
        (
            $id,
            include_bytes!(concat!("../assets/calistar/stl/calistar/", $id, ".stl")).as_slice(),
        )
    };
}

/// (id = file stem, STL bytes).
const ASSETS: &[(&str, &[u8])] = &[
    asset!("calistar_80x2"),
    asset!("calistar_100x2"),
    asset!("calistar_120x2"),
    asset!("calistar_120x3"),
    asset!("calistar_140x4"),
    asset!("calistar_150x3"),
    asset!("calistar_150x5"),
    asset!("calistar_180x4"),
    asset!("calistar_180x5"),
];

/// One bundled star size.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct CalModel {
    /// File stem, e.g. `calistar_120x3`.
    pub id: String,
    pub label: String,
    /// Nominal measuring width, mm.
    pub width_mm: u32,
    /// Measurement points per axis.
    pub points: u32,
    /// Bundled file name.
    pub file: String,
    /// Bounding box X, Y, Z of the STL, mm (the star is wider than its nominal width).
    pub size_mm: [f64; 3],
}

/// `calistar_{width}x{points}` → (width, points).
pub fn parse_name(stem: &str) -> Option<(u32, u32)> {
    let (w, p) = stem.strip_prefix("calistar_")?.split_once('x')?;
    Some((w.parse().ok()?, p.parse().ok()?))
}

fn bounds(stl: &[u8]) -> Result<[f64; 3], AppError> {
    let mesh = stl_io::read_stl(&mut std::io::Cursor::new(stl))
        .map_err(|e| AppError::Internal(format!("calistar stl: {e}")))?;
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in &mesh.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v.0[k]);
            hi[k] = hi[k].max(v.0[k]);
        }
    }
    Ok(std::array::from_fn(|k| {
        (f64::from(hi[k] - lo[k]) * 1000.0).round() / 1000.0
    }))
}

fn model(id: &str, stl: &[u8]) -> Result<CalModel, AppError> {
    let (width_mm, points) = parse_name(id)
        .ok_or_else(|| AppError::Internal(format!("calistar: bad file name {id}")))?;
    Ok(CalModel {
        id: id.to_owned(),
        label: format!("{width_mm} mm · {points} points"),
        width_mm,
        points,
        file: format!("{id}.stl"),
        size_mm: bounds(stl)?,
    })
}

/// Every bundled size, smallest first.
pub fn catalogue() -> Result<Vec<CalModel>, AppError> {
    ASSETS.iter().map(|(id, stl)| model(id, stl)).collect()
}

/// One model and its STL bytes.
pub fn get(id: &str) -> Result<(CalModel, &'static [u8]), AppError> {
    let (id, stl) = ASSETS
        .iter()
        .find(|(a, _)| *a == id)
        .ok_or_else(|| AppError::NotFound(format!("calibration model {id}")))?;
    Ok((model(id, stl)?, stl))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn catalogue_lists_every_bundled_file() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/calistar/stl/calistar");
        let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
            .expect("stl dir")
            .map(|f| f.expect("file").file_name().to_string_lossy().into_owned())
            .collect();
        let cat = catalogue().expect("catalogue");
        let listed: BTreeSet<String> = cat.iter().map(|m| m.file.clone()).collect();
        assert_eq!(listed, on_disk);
        assert_eq!(cat.len(), 9);
        // Bundled bytes are the files on disk.
        for m in &cat {
            let (_, stl) = get(&m.id).expect("get");
            assert_eq!(stl, std::fs::read(dir.join(&m.file)).expect("read"));
        }
    }

    #[test]
    fn width_and_points_come_from_the_name() {
        let got: Vec<(u32, u32)> = catalogue()
            .expect("catalogue")
            .iter()
            .map(|m| (m.width_mm, m.points))
            .collect();
        assert_eq!(
            got,
            [
                (80, 2),
                (100, 2),
                (120, 2),
                (120, 3),
                (140, 4),
                (150, 3),
                (150, 5),
                (180, 4),
                (180, 5)
            ]
        );
        for m in catalogue().expect("catalogue") {
            assert_eq!(m.label, format!("{} mm · {} points", m.width_mm, m.points));
            // Upstream geometry: 8 mm wider than the nominal width, 4 mm tall.
            let w = f64::from(m.width_mm) + 8.0;
            assert_eq!(m.size_mm, [w, w, 4.0], "{}", m.id);
        }
        assert_eq!(parse_name("calistar_120x3"), Some((120, 3)));
        assert_eq!(parse_name("calitower_z_stiff_120x3"), None);
        assert_eq!(parse_name("calistar_120"), None);
        assert!(matches!(get("../x"), Err(AppError::NotFound(_))));
    }
}
