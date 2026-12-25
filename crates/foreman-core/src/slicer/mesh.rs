//! STL transforms Foreman does before Orca sees a part: lay it on a face (when
//! several parts need different faces, one CLI `--ground-*` flag can't do it) and
//! centre it on a bed (swatches, sliced with `--arrange 0`).

use std::{fs::File, io::BufReader, path::Path};

use stl_io::{Normal, Triangle, Vertex};

use crate::error::AppError;

type V3 = [f64; 3];

/// A triangle soup in f64.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub tris: Vec<[V3; 3]>,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l < 1e-12 {
        [0.0, 0.0, 0.0]
    } else {
        [a[0] / l, a[1] / l, a[2] / l]
    }
}

impl Mesh {
    pub fn read(path: &Path) -> Result<Self, AppError> {
        let f =
            File::open(path).map_err(|e| AppError::Internal(format!("{}: {e}", path.display())))?;
        let m = stl_io::read_stl(&mut BufReader::new(f)).map_err(|e| {
            AppError::InvalidInput(format!("{}: not a readable STL ({e})", path.display()))
        })?;
        let v = |i: usize| -> V3 {
            let p = m.vertices[i].0;
            [p[0] as f64, p[1] as f64, p[2] as f64]
        };
        let tris = m
            .faces
            .iter()
            .filter(|t| t.vertices.iter().all(|&i| i < m.vertices.len()))
            .map(|t| [v(t.vertices[0]), v(t.vertices[1]), v(t.vertices[2])])
            .collect::<Vec<_>>();
        if tris.is_empty() {
            return Err(AppError::InvalidInput(format!(
                "{}: no triangles",
                path.display()
            )));
        }
        Ok(Self { tris })
    }

    /// Binary STL.
    pub fn write(&self, path: &Path) -> Result<(), AppError> {
        let f32v = |p: V3| Vertex::new([p[0] as f32, p[1] as f32, p[2] as f32]);
        let tris: Vec<Triangle> = self
            .tris
            .iter()
            .map(|t| {
                let n = norm(cross(sub(t[1], t[0]), sub(t[2], t[0])));
                Triangle {
                    normal: Normal::new([n[0] as f32, n[1] as f32, n[2] as f32]),
                    vertices: [f32v(t[0]), f32v(t[1]), f32v(t[2])],
                }
            })
            .collect();
        let mut f = File::create(path)
            .map_err(|e| AppError::Internal(format!("{}: {e}", path.display())))?;
        stl_io::write_stl(&mut f, tris.iter())
            .map_err(|e| AppError::Internal(format!("stl write: {e}")))
    }

    /// (min, max) corners.
    pub fn bbox(&self) -> (V3, V3) {
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for t in &self.tris {
            for p in t {
                for i in 0..3 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
        }
        (lo, hi)
    }

    fn map(&mut self, f: impl Fn(V3) -> V3) {
        for t in &mut self.tris {
            for p in t.iter_mut() {
                *p = f(*p);
            }
        }
    }

    /// Rotate so the outward `normal` points down (−Z), then rest on z = 0.
    pub fn ground(&mut self, normal: V3) -> Result<(), AppError> {
        let n = norm(normal);
        if dot(n, n) < 0.5 {
            return Err(AppError::InvalidInput("ground face normal is zero".into()));
        }
        let down = [0.0, 0.0, -1.0];
        let c = dot(n, down);
        let axis = cross(n, down);
        let s = dot(axis, axis).sqrt();
        let rot: [[f64; 3]; 3] = if s < 1e-9 {
            if c > 0.0 {
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            } else {
                // Facing straight up: half a turn about X.
                [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]
            }
        } else {
            // Rodrigues: R = I + [k]x sinθ + [k]x² (1 − cosθ), k = axis / |axis|.
            let k = [axis[0] / s, axis[1] / s, axis[2] / s];
            let (sin, cos) = (s, c);
            let kx = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
            let mut r = [[0.0; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    let kx2: f64 = (0..3).map(|m| kx[i][m] * kx[m][j]).sum();
                    r[i][j] = if i == j { 1.0 } else { 0.0 } + kx[i][j] * sin + kx2 * (1.0 - cos);
                }
            }
            r
        };
        self.map(|p| [dot(rot[0], p), dot(rot[1], p), dot(rot[2], p)]);
        let (lo, _) = self.bbox();
        self.map(|p| [p[0], p[1], p[2] - lo[2]]);
        Ok(())
    }

    /// Move so the XY bounding-box centre is at (cx, cy) and the bottom at z = 0.
    pub fn centre_on(&mut self, cx: f64, cy: f64) {
        let (lo, hi) = self.bbox();
        let (dx, dy) = (cx - (lo[0] + hi[0]) / 2.0, cy - (lo[1] + hi[1]) / 2.0);
        self.map(|p| [p[0] + dx, p[1] + dy, p[2] - lo[2]]);
    }
}

/// The centre of Orca's `printable_area` ("0x0,256x0,256x256,0x256", or a list of
/// those points).
pub fn bed_centre(printable_area: &serde_json::Value) -> Option<(f64, f64)> {
    let pts: Vec<String> = match printable_area {
        serde_json::Value::String(s) => s.split(',').map(str::to_owned).collect(),
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => return None,
    };
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for p in pts {
        let (x, y) = p.trim().split_once('x')?;
        xs.push(x.trim().parse::<f64>().ok()?);
        ys.push(y.trim().parse::<f64>().ok()?);
    }
    let (x0, x1) = (
        xs.iter().cloned().fold(f64::MAX, f64::min),
        xs.iter().cloned().fold(f64::MIN, f64::max),
    );
    let (y0, y1) = (
        ys.iter().cloned().fold(f64::MAX, f64::min),
        ys.iter().cloned().fold(f64::MIN, f64::max),
    );
    (x0 <= x1 && y0 <= y1).then_some(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
}
