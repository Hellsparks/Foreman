//! Calibration test models: the Calistar (XY) and Calitower Z (Z) STL files,
//! compiled into the binary, plus uniform scaling.
//!
//! Provenance and licence: `assets/calistar/NOTICE.md`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::AppError;

pub const MIN_PERCENT: f64 = 50.0;
pub const MAX_PERCENT: f64 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CalAxis {
    /// Calistar: X/Y dimensions and XY skew.
    Xy,
    /// Calitower Z: Z dimension (no skew).
    Z,
}

struct Asset {
    id: &'static str,
    axis: CalAxis,
    /// `stiff` / `flex` for Calitower Z.
    variant: Option<&'static str>,
    /// Nominal measuring width (height for Z), mm.
    width: u32,
    /// Measure points per axis.
    points: u32,
    stl: &'static [u8],
}

macro_rules! asset {
    ($dir:literal, $id:literal, $axis:ident, $variant:expr, $width:literal, $points:literal) => {
        Asset {
            id: $id,
            axis: CalAxis::$axis,
            variant: $variant,
            width: $width,
            points: $points,
            stl: include_bytes!(concat!("../assets/calistar/stl/", $dir, "/", $id, ".stl")),
        }
    };
}

#[rustfmt::skip]
const ASSETS: &[Asset] = &[
    asset!("calistar", "calistar_80x2", Xy, None, 80, 2),
    asset!("calistar", "calistar_100x2", Xy, None, 100, 2),
    asset!("calistar", "calistar_120x2", Xy, None, 120, 2),
    asset!("calistar", "calistar_120x3", Xy, None, 120, 3),
    asset!("calistar", "calistar_140x4", Xy, None, 140, 4),
    asset!("calistar", "calistar_150x3", Xy, None, 150, 3),
    asset!("calistar", "calistar_150x5", Xy, None, 150, 5),
    asset!("calistar", "calistar_180x4", Xy, None, 180, 4),
    asset!("calistar", "calistar_180x5", Xy, None, 180, 5),
    asset!("calitower_z", "calitower_z_stiff_120x3", Z, Some("stiff"), 120, 3),
    asset!("calitower_z", "calitower_z_flex_120x3", Z, Some("flex"), 120, 3),
];

/// One selectable preset, at 100 %.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct CalModel {
    pub id: String,
    pub axis: CalAxis,
    pub label: String,
    /// `stiff` (PLA, PETG, ABS…) or `flex` (TPU…) for Calitower Z.
    pub variant: Option<String>,
    /// Nominal measuring width (XY) or height (Z), mm.
    pub width_mm: u32,
    pub points: u32,
    /// Upstream file name.
    pub file: String,
    /// Bounding box X, Y, Z of the model as printed, mm.
    pub size_mm: [f64; 3],
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct CalCatalogue {
    pub models: Vec<CalModel>,
    pub min_percent: f64,
    pub max_percent: f64,
}

/// A scaled copy of a catalogue model.
#[derive(Debug, Clone)]
pub struct ScaledStl {
    /// e.g. `calistar_120x3_150pct.stl`.
    pub file_name: String,
    /// The percentage actually applied (after clamping).
    pub percent: f64,
    /// Bounding box X, Y, Z of `data`, mm.
    pub size_mm: [f64; 3],
    /// Binary STL.
    pub data: Vec<u8>,
}

/// Clamp to [`MIN_PERCENT`]..=[`MAX_PERCENT`], rounded to 0.1 %.
pub fn clamp_percent(percent: f64) -> Result<f64, AppError> {
    if !percent.is_finite() {
        return Err(AppError::InvalidInput("scale must be a number".into()));
    }
    Ok((percent.clamp(MIN_PERCENT, MAX_PERCENT) * 10.0).round() / 10.0)
}

/// The asset's mesh in print orientation, as `stl_io` triangles.
fn mesh(asset: &Asset, factor: f32) -> Result<Vec<stl_io::Triangle>, AppError> {
    let mesh = stl_io::read_stl(&mut std::io::Cursor::new(asset.stl))
        .map_err(|e| AppError::Internal(format!("{}.stl: {e}", asset.id)))?;
    // Calitower Z is exported lying down (height along +Y): turn it +90° about X.
    let turn = |v: [f32; 3]| match asset.axis {
        CalAxis::Xy => v,
        CalAxis::Z => [v[0], -v[2], v[1]],
    };
    mesh.faces
        .iter()
        .map(|f| {
            let mut vertices = [stl_io::Vertex::new([0.0; 3]); 3];
            for (out, &i) in vertices.iter_mut().zip(&f.vertices) {
                let v = mesh.vertices.get(i).ok_or_else(|| {
                    AppError::Internal(format!("{}.stl: bad vertex index", asset.id))
                })?;
                *out = stl_io::Vertex::new(turn(v.0).map(|c| c * factor));
            }
            Ok(stl_io::Triangle {
                // A uniform scale keeps unit normals; only the turn applies.
                normal: stl_io::Normal::new(turn(f.normal.0)),
                vertices,
            })
        })
        .collect()
}

fn bounds(triangles: &[stl_io::Triangle]) -> [f64; 3] {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in triangles.iter().flat_map(|t| &t.vertices) {
        for k in 0..3 {
            lo[k] = lo[k].min(v.0[k]);
            hi[k] = hi[k].max(v.0[k]);
        }
    }
    std::array::from_fn(|k| (f64::from(hi[k] - lo[k]) * 1000.0).round() / 1000.0)
}

fn label(a: &Asset) -> String {
    match a.variant {
        None => format!("Calistar {} mm · {} points", a.width, a.points),
        Some(v) => format!("Calitower Z {} mm · {} points · {v}", a.width, a.points),
    }
}

/// Every bundled model.
pub fn catalogue() -> Result<CalCatalogue, AppError> {
    let models = ASSETS
        .iter()
        .map(|a| {
            Ok(CalModel {
                id: a.id.to_owned(),
                axis: a.axis,
                label: label(a),
                variant: a.variant.map(str::to_owned),
                width_mm: a.width,
                points: a.points,
                file: format!("{}.stl", a.id),
                size_mm: bounds(&mesh(a, 1.0)?),
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(CalCatalogue {
        models,
        min_percent: MIN_PERCENT,
        max_percent: MAX_PERCENT,
    })
}

/// Scale model `id` uniformly by `percent` (clamped) and write it as binary STL.
pub fn scaled_stl(id: &str, percent: f64) -> Result<ScaledStl, AppError> {
    let asset = ASSETS
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| AppError::NotFound(format!("calibration model {id}")))?;
    let percent = clamp_percent(percent)?;
    let triangles = mesh(asset, (percent / 100.0) as f32)?;
    let mut data = Vec::new();
    stl_io::write_stl(&mut data, triangles.iter())
        .map_err(|e| AppError::Internal(format!("write stl: {e}")))?;
    Ok(ScaledStl {
        file_name: format!("{}_{percent}pct.stl", asset.id),
        percent,
        size_mm: bounds(&triangles),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Bounding box measured from the written file, not from our own numbers.
    fn file_size(data: &[u8]) -> [f64; 3] {
        let m = stl_io::read_stl(&mut std::io::Cursor::new(data)).expect("stl");
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for v in &m.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.0[k]);
                hi[k] = hi[k].max(v.0[k]);
            }
        }
        std::array::from_fn(|k| f64::from(hi[k] - lo[k]))
    }

    fn close(got: [f64; 3], want: [f64; 3]) {
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 0.002, "{got:?} != {want:?}");
        }
    }

    /// Footprint at 100 %: a Calistar is 8 mm wider than its measuring width and
    /// 4 mm tall; a Calitower Z stands 144 mm tall.
    fn expected(m: &CalModel) -> [f64; 3] {
        match m.axis {
            CalAxis::Xy => {
                let w = f64::from(m.width_mm) + 8.0;
                [w, w, 4.0]
            }
            CalAxis::Z => [43.002, 37.241, 144.0],
        }
    }

    #[test]
    fn catalogue_lists_every_bundled_file() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/calistar/stl");
        let mut on_disk = BTreeSet::new();
        for dir in std::fs::read_dir(&root).expect("stl dir") {
            for f in std::fs::read_dir(dir.expect("entry").path()).expect("model dir") {
                on_disk.insert(f.expect("file").file_name().to_string_lossy().into_owned());
            }
        }
        let cat = catalogue().expect("catalogue");
        let listed: BTreeSet<String> = cat.models.iter().map(|m| m.file.clone()).collect();
        assert_eq!(listed, on_disk);
        assert_eq!(listed.len(), cat.models.len(), "duplicate entry");
        assert_eq!(cat.models.len(), 11);
    }

    #[test]
    fn labels_match_file_names_and_sizes() {
        for m in catalogue().expect("catalogue").models {
            assert!(
                m.id.ends_with(&format!("_{}x{}", m.width_mm, m.points)),
                "{}",
                m.id
            );
            close(m.size_mm, expected(&m));
        }
    }

    #[test]
    fn scaled_bounding_box_matches_request() {
        for m in catalogue().expect("catalogue").models {
            for pct in [50.0, 87.5, 100.0, 150.0, 200.0] {
                let s = scaled_stl(&m.id, pct).expect("scale");
                let want = expected(&m).map(|c| c * pct / 100.0);
                close(file_size(&s.data), want);
                close(s.size_mm, want);
            }
        }
    }

    #[test]
    fn calitower_stands_on_its_base() {
        let s = scaled_stl("calitower_z_stiff_120x3", 100.0).expect("scale");
        let m = stl_io::read_stl(&mut std::io::Cursor::new(&s.data)).expect("stl");
        let low = m.vertices.iter().map(|v| v.0[2]).fold(f32::MAX, f32::min);
        assert!(low.abs() < 0.001, "base at z = {low}");
    }

    #[test]
    fn percent_is_clamped_and_named() {
        let s = scaled_stl("calistar_120x3", 5000.0).expect("scale");
        assert_eq!(s.percent, MAX_PERCENT);
        assert_eq!(s.file_name, "calistar_120x3_200pct.stl");
        close(s.size_mm, [256.0, 256.0, 8.0]);
        assert_eq!(clamp_percent(-3.0).expect("clamp"), MIN_PERCENT);
        assert_eq!(
            scaled_stl("calistar_120x3", 87.54)
                .expect("scale")
                .file_name,
            "calistar_120x3_87.5pct.stl"
        );
        assert!(clamp_percent(f64::NAN).is_err());
        assert!(matches!(
            scaled_stl("../secrets", 100.0),
            Err(AppError::NotFound(_))
        ));
    }
}
