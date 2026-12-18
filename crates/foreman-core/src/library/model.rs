//! Meshes for the Library's 3D view: STL and 3MF (core spec, the production extension
//! Bambu / Orca projects use, their plates and filament colours, PrusaSlicer volumes).
//!
//! [`load`] returns one compact binary blob, so the browser never unzips or parses XML:
//!
//! ```text
//! "FVM2" · u32 LE header length · JSON header ([`Scene`]) · buffers
//! ```
//!
//! Offsets in the header count from the first byte after the header. The buffers are laid
//! out to gzip well, since the blob is cached and sent gzipped ([`load_cached`]):
//!
//! - positions: u16 per coordinate, `origin + q * step` per axis of the mesh; all the low
//!   bytes, then all the high bytes (padded to 4 bytes).
//! - indices: u32, as four byte planes (all byte 0, then byte 1, …).

use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{BufReader, Read, Seek, Write},
    path::Path,
    time::UNIX_EPOCH,
};

use quick_xml::events::{BytesStart, Event};
use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::error::AppError;

/// Largest model file opened for viewing.
const MAX_FILE: u64 = 512 << 20;
/// Largest total of decompressed XML read from one 3MF.
const MAX_XML: u64 = 768 << 20;
/// More triangles than this are refused.
const MAX_TRIANGLES: usize = 8_000_000;
/// More than this are simplified before they are sent.
pub const VIEW_TRIANGLES: usize = 1_000_000;

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::InvalidInput(msg.into())
}

// ── output ─────────────────────────────────────────────────────────────────

#[derive(Debug, Default, Serialize)]
pub struct Scene {
    /// Triangles in the buffers (after simplification).
    pub triangles: usize,
    pub simplified: bool,
    pub plates: Vec<ScenePlate>,
    pub meshes: Vec<SceneMesh>,
    /// Empty for a sliced file with no model inside (G-code only).
    pub parts: Vec<ScenePart>,
}

#[derive(Debug, Serialize)]
pub struct ScenePlate {
    /// 1-based; 0 = objects standing outside every plate.
    pub index: u32,
    pub name: String,
    /// The project's filaments (1-based) its objects and their supports print with, as
    /// the project file sets them (painted colours not counted). Empty = not known.
    pub filaments: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct SceneMesh {
    pub vertices: usize,
    pub positions_at: usize,
    /// Position = `origin + q * step`, per axis.
    pub origin: [f32; 3],
    pub step: [f32; 3],
    pub groups: Vec<SceneGroup>,
}

#[derive(Debug, Serialize)]
pub struct SceneGroup {
    pub indices_at: usize,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct ScenePart {
    pub mesh: usize,
    pub plate: u32,
    pub name: String,
    /// 3MF order: `m00 m01 m02 m10 … m32` (row vectors).
    pub matrix: [f32; 12],
    /// One per mesh group; `None` = the file names no colour.
    pub colours: Vec<Option<String>>,
    /// One per mesh group: the project filament (1-based) it prints with, painted
    /// triangles included; `None` = not a filament (an STL, or a 3MF colour property).
    pub filaments: Vec<Option<u32>>,
}

// ── meshes ─────────────────────────────────────────────────────────────────

/// What colours a triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    /// Nothing of its own: the part's filament, else the object's colour.
    Part,
    /// A filament (1-based): painted, or a PrusaSlicer volume.
    Filament(u32),
    /// A 3MF `basematerials` / `colorgroup` entry.
    Property(u32, u32),
}

#[derive(Debug, Default)]
struct Mesh {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    keys: Vec<Key>,
}

/// Vertex clustering: snap vertices to a grid and drop the triangles that collapse.
fn cluster(mesh: &Mesh, cells: f32) -> Mesh {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in &mesh.vertices {
        for a in 0..3 {
            lo[a] = lo[a].min(v[a]);
            hi[a] = hi[a].max(v[a]);
        }
    }
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0_f32, f32::max);
    let step = (size / cells).max(f32::EPSILON);
    let mut seen: FxHashMap<[i32; 3], u32> = FxHashMap::default();
    let mut out = Mesh::default();
    let remap: Vec<u32> = mesh
        .vertices
        .iter()
        .map(|v| {
            let cell = [0, 1, 2].map(|a| ((v[a] - lo[a]) / step).round() as i32);
            *seen.entry(cell).or_insert_with(|| {
                out.vertices.push(*v);
                (out.vertices.len() - 1) as u32
            })
        })
        .collect();
    for (t, key) in mesh.triangles.iter().zip(&mesh.keys) {
        let [a, b, c] = t.map(|i| remap[i as usize]);
        if a != b && b != c && a != c {
            out.triangles.push([a, b, c]);
            out.keys.push(*key);
        }
    }
    out
}

/// Bring the meshes under `budget` triangles together. True when any was changed.
fn simplify(meshes: &mut [Mesh], budget: usize) -> bool {
    let total: usize = meshes.iter().map(|m| m.triangles.len()).sum();
    if total <= budget {
        return false;
    }
    let ratio = budget as f64 / total as f64;
    for mesh in meshes.iter_mut() {
        let target = (mesh.triangles.len() as f64 * ratio) as usize;
        if mesh.triangles.len() <= 500 {
            continue;
        }
        let mut cells = 640.0;
        let mut out = cluster(mesh, cells);
        while out.triangles.len() > target && cells > 16.0 {
            cells *= 0.7;
            out = cluster(mesh, cells);
        }
        *mesh = out;
    }
    true
}

/// Quantize to u16 over the mesh's box and append as two byte planes, padded to 4 bytes.
/// Returns `(origin, step)`; the error is at most half a step (about 4 µm on a 500 mm part).
fn write_positions(buffers: &mut Vec<u8>, vertices: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in vertices {
        for a in 0..3 {
            lo[a] = lo[a].min(v[a]);
            hi[a] = hi[a].max(v[a]);
        }
    }
    if vertices.is_empty() {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    let step = [0, 1, 2].map(|a| (hi[a] - lo[a]) / f32::from(u16::MAX));
    let q: Vec<u16> = vertices
        .iter()
        .flat_map(|v| {
            [0, 1, 2].map(|a| {
                if step[a] > 0.0 {
                    ((v[a] - lo[a]) / step[a]).round().clamp(0.0, 65535.0) as u16
                } else {
                    0
                }
            })
        })
        .collect();
    buffers.extend(q.iter().map(|c| *c as u8));
    buffers.extend(q.iter().map(|c| (c >> 8) as u8));
    while !buffers.len().is_multiple_of(4) {
        buffers.push(0);
    }
    (lo, step)
}

fn encode(
    mut meshes: Vec<Mesh>,
    mut parts: Vec<ScenePart>,
    plates: Vec<ScenePlate>,
    part_keys: Vec<PartColour>,
    palette: &Palette,
    budget: usize,
) -> Result<Vec<u8>, AppError> {
    let simplified = simplify(&mut meshes, budget);
    let mut buffers: Vec<u8> = Vec::new();
    let mut scene = Scene {
        simplified,
        plates,
        ..Default::default()
    };
    let mut group_keys: Vec<Vec<Key>> = Vec::new();
    for mesh in &meshes {
        let positions_at = buffers.len();
        let (origin, step) = write_positions(&mut buffers, &mesh.vertices);
        let mut by_key: BTreeMap<Key, Vec<u32>> = BTreeMap::new();
        for (t, key) in mesh.triangles.iter().zip(&mesh.keys) {
            by_key.entry(*key).or_default().extend_from_slice(t);
        }
        let mut groups = Vec::new();
        for indices in by_key.values() {
            groups.push(SceneGroup {
                indices_at: buffers.len(),
                count: indices.len(),
            });
            for byte in 0..4 {
                buffers.extend(indices.iter().map(|i| (i >> (8 * byte)) as u8));
            }
        }
        group_keys.push(by_key.keys().copied().collect());
        scene.triangles += mesh.triangles.len();
        scene.meshes.push(SceneMesh {
            vertices: mesh.vertices.len(),
            positions_at,
            origin,
            step,
            groups,
        });
    }
    for (part, colour) in parts.iter_mut().zip(&part_keys) {
        part.colours = group_keys[part.mesh]
            .iter()
            .map(|k| palette.colour(*k, colour))
            .collect();
        // A file with no filaments of its own (STL, core 3MF) names none.
        part.filaments = group_keys[part.mesh]
            .iter()
            .map(|k| match k {
                _ if palette.filaments.is_empty() => None,
                Key::Filament(n) => Some(*n),
                Key::Part => colour.filament,
                Key::Property(..) => None,
            })
            .collect();
    }
    scene.parts = parts;

    let mut header =
        serde_json::to_vec(&scene).map_err(|e| AppError::Internal(format!("scene: {e}")))?;
    // Pad so the buffers start on a 4-byte boundary.
    while (8 + header.len()) % 4 != 0 {
        header.push(b' ');
    }
    let mut out = Vec::with_capacity(8 + header.len() + buffers.len());
    out.extend_from_slice(b"FVM2");
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&buffers);
    Ok(out)
}

/// The colours a file names.
#[derive(Debug, Default)]
struct Palette {
    filaments: Vec<String>,
    groups: HashMap<u32, Vec<String>>,
}

/// What one part falls back to for triangles with no colour of their own.
#[derive(Debug, Default, Clone, Copy)]
struct PartColour {
    filament: Option<u32>,
    property: Option<(u32, u32)>,
}

impl Palette {
    fn filament(&self, n: u32) -> Option<String> {
        self.filaments.get((n as usize).checked_sub(1)?).cloned()
    }

    fn property(&self, (pid, index): (u32, u32)) -> Option<String> {
        self.groups.get(&pid)?.get(index as usize).cloned()
    }

    fn colour(&self, key: Key, part: &PartColour) -> Option<String> {
        match key {
            Key::Filament(n) => self.filament(n),
            Key::Property(pid, i) => self.property((pid, i)),
            Key::Part => part
                .filament
                .and_then(|n| self.filament(n))
                .or_else(|| part.property.and_then(|p| self.property(p))),
        }
    }
}

/// `#RGB…` → `#rrggbb`; anything else is no colour.
fn hex_colour(s: &str) -> Option<String> {
    let h = s.trim().strip_prefix('#')?;
    let rgb = h.get(..6)?;
    rgb.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| format!("#{}", rgb.to_ascii_lowercase()))
}

// ── loading ────────────────────────────────────────────────────────────────

/// Read `path` (an STL or a 3MF, by `format`) into the viewer blob.
pub fn load(path: &Path, format: &str) -> Result<Vec<u8>, AppError> {
    load_with_budget(path, format, VIEW_TRIANGLES)
}

/// Bumped whenever the blob's layout or contents change, so old cache files are rebuilt.
const CACHE_VERSION: &str = "fvm2b";

/// [`load`], gzipped, from `cache` when the file is unchanged since it was built (same
/// size and modification time); built and stored there otherwise. Library file `id`.
pub fn load_cached(path: &Path, format: &str, cache: &Path, id: i64) -> Result<Vec<u8>, AppError> {
    let meta = std::fs::metadata(path).map_err(|e| AppError::NotFound(format!("file: {e}")))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let name = format!("{id}-{}-{mtime}.{CACHE_VERSION}.gz", meta.len());
    if let Ok(hit) = std::fs::read(cache.join(&name)) {
        return Ok(hit);
    }
    let blob = load(path, format)?;
    let mut gz = flate2::write::GzEncoder::new(
        Vec::with_capacity(blob.len() / 2),
        flate2::Compression::default(),
    );
    let gz = gz
        .write_all(&blob)
        .and_then(|()| gz.finish())
        .map_err(|e| AppError::Internal(format!("3d view gzip: {e}")))?;
    drop_cached(cache, id);
    // Written aside, then renamed: a reader never sees half a file.
    let tmp = cache.join(format!(".{name}.{}", std::process::id()));
    let stored = std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&tmp, &gz))
        .and_then(|()| std::fs::rename(&tmp, cache.join(&name)));
    if let Err(e) = stored {
        let _ = std::fs::remove_file(&tmp);
        tracing::warn!("3d view cache for file {id}: {e}");
    }
    Ok(gz)
}

/// Forget the cached views of Library file `id`.
pub fn drop_cached(cache: &Path, id: i64) {
    let prefix = format!("{id}-");
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn load_with_budget(path: &Path, format: &str, budget: usize) -> Result<Vec<u8>, AppError> {
    let size = std::fs::metadata(path)
        .map_err(|e| AppError::NotFound(format!("file: {e}")))?
        .len();
    if size > MAX_FILE {
        return Err(invalid("This file is too large to show in 3D"));
    }
    match format {
        "stl" => load_stl(path, budget),
        "3mf" => load_3mf(path, budget),
        _ => Err(invalid("Only STL and 3MF files have a 3D view")),
    }
}

/// A binary STL whose size matches its triangle count, its shared vertices merged.
/// `None` for anything else (ASCII, odd sizes), which `stl_io` reads instead.
fn read_binary_stl(data: &[u8]) -> Option<Result<Mesh, AppError>> {
    let count = u32::from_le_bytes(data.get(80..84)?.try_into().ok()?) as usize;
    if data.len() != 84 + count.checked_mul(50)? {
        return None;
    }
    if count > MAX_TRIANGLES {
        return Some(Err(invalid(
            "This model has too many triangles to show in 3D",
        )));
    }
    let mut seen: FxHashMap<[u32; 3], u32> =
        FxHashMap::with_capacity_and_hasher(count / 2 + 16, Default::default());
    let mut mesh = Mesh {
        vertices: Vec::with_capacity(count / 2 + 16),
        triangles: Vec::with_capacity(count),
        keys: vec![Key::Part; count],
    };
    for record in data[84..].as_chunks::<50>().0 {
        let mut t = [0u32; 3];
        for (corner, slot) in t.iter_mut().enumerate() {
            let at = 12 + corner * 12;
            let v = [0, 1, 2].map(|a| {
                let b = &record[at + a * 4..at + a * 4 + 4];
                // + 0.0 folds -0.0 into 0.0, so both are one vertex.
                f32::from_le_bytes([b[0], b[1], b[2], b[3]]) + 0.0
            });
            let next = mesh.vertices.len() as u32;
            *slot = *seen.entry(v.map(f32::to_bits)).or_insert_with(|| {
                mesh.vertices.push(v);
                next
            });
        }
        mesh.triangles.push(t);
    }
    Some(Ok(mesh))
}

fn load_stl(path: &Path, budget: usize) -> Result<Vec<u8>, AppError> {
    let data = std::fs::read(path).map_err(|e| AppError::NotFound(format!("file: {e}")))?;
    let mesh = match read_binary_stl(&data) {
        Some(mesh) => mesh?,
        None => {
            let stl = stl_io::read_stl(&mut std::io::Cursor::new(&data))
                .map_err(|e| invalid(format!("Not a readable STL: {e}")))?;
            if stl.faces.len() > MAX_TRIANGLES {
                return Err(invalid("This model has too many triangles to show in 3D"));
            }
            Mesh {
                vertices: stl.vertices.iter().map(|v| v.0).collect(),
                triangles: stl
                    .faces
                    .iter()
                    .map(|f| f.vertices.map(|i| i as u32))
                    .collect(),
                keys: vec![Key::Part; stl.faces.len()],
            }
        }
    };
    drop(data);
    if mesh.triangles.is_empty() {
        return Err(invalid("This STL has no triangles"));
    }
    let part = ScenePart {
        mesh: 0,
        plate: 1,
        name: String::new(),
        matrix: IDENTITY,
        colours: Vec::new(),
        filaments: Vec::new(),
    };
    encode(
        vec![mesh],
        vec![part],
        vec![ScenePlate {
            index: 1,
            name: String::new(),
            filaments: Vec::new(),
        }],
        vec![PartColour::default()],
        &Palette::default(),
        budget,
    )
}

// ── 3MF ────────────────────────────────────────────────────────────────────

const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
const ROOT_MODEL: &str = "3D/3dmodel.model";

/// Row-vector product: `a` applied first, then `b`.
fn compose(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    let mut out = [0.0; 12];
    for row in 0..4 {
        for col in 0..3 {
            let mut v = (0..3).map(|k| a[row * 3 + k] * b[k * 3 + col]).sum::<f32>();
            if row == 3 {
                v += b[9 + col];
            }
            out[row * 3 + col] = v;
        }
    }
    out
}

fn transform(s: &str) -> [f32; 12] {
    let v: Vec<f32> = s
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    <[f32; 12]>::try_from(v.as_slice()).unwrap_or(IDENTITY)
}

/// The filament most of a painted triangle shows (0 = not painted). The string is the
/// Bambu / Prusa split tree, one hex digit per node, read from its end.
fn paint_filament(code: &str) -> u32 {
    fn node(digits: &mut impl Iterator<Item = u32>, weight: f64, sums: &mut [f64; 19], depth: u8) {
        let Some(d) = digits.next() else { return };
        let split = d & 3;
        if split == 0 {
            let mut state = d >> 2;
            if state == 3 {
                state = 3 + digits.next().unwrap_or(0);
            }
            sums[state as usize] += weight;
        } else if depth < 24 {
            let children = split + 1;
            for _ in 0..children {
                node(digits, weight / f64::from(children), sums, depth + 1);
            }
        }
    }
    let mut sums = [0.0; 19];
    let mut digits = code.chars().rev().filter_map(|c| c.to_digit(16));
    node(&mut digits, 1.0, &mut sums, 0);
    let mut best = 0;
    for (i, v) in sums.iter().enumerate() {
        if *v > sums[best] {
            best = i;
        }
    }
    best as u32
}

struct Component {
    path: Option<String>,
    object: u32,
    transform: [f32; 12],
}

#[derive(Default)]
struct Object {
    mesh: Mesh,
    components: Vec<Component>,
    property: Option<(u32, u32)>,
    name: String,
}

#[derive(Default)]
struct Model {
    /// Millimetres per model unit.
    scale: f32,
    objects: HashMap<u32, Object>,
    items: Vec<Component>,
    groups: HashMap<u32, Vec<String>>,
}

/// Attribute `name`, any namespace prefix.
/// An attribute's value with XML entities resolved ("Grip &amp; Trigger" → "Grip & Trigger").
fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        (a.key.local_name().as_ref() == name).then(|| {
            a.normalized_value(quick_xml::XmlVersion::default())
                .map(|v| v.into_owned())
                .unwrap_or_else(|_| a.value.to_string())
        })
    })
}

fn num<T: std::str::FromStr>(e: &BytesStart<'_>, name: &str) -> Option<T> {
    attr(e, name)?.trim().parse().ok()
}

fn parse_model(xml: &str, triangles: &mut usize) -> Result<Model, AppError> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut model = Model {
        scale: 1.0,
        ..Default::default()
    };
    let mut object: Option<(u32, Object)> = None;
    let mut group: Option<u32> = None;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| invalid(format!("3mf: {e}")))?;
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "model" => {
                    model.scale = match attr(&e, "unit").as_deref() {
                        Some("micron") => 0.001,
                        Some("centimeter") => 10.0,
                        Some("inch") => 25.4,
                        Some("foot") => 304.8,
                        Some("meter") => 1000.0,
                        _ => 1.0,
                    };
                }
                "object" => {
                    if let Some(id) = num(&e, "id") {
                        let o = Object {
                            property: num(&e, "pid").map(|p| (p, num(&e, "pindex").unwrap_or(0))),
                            name: attr(&e, "name").unwrap_or_default(),
                            ..Default::default()
                        };
                        object = Some((id, o));
                    }
                }
                "vertex" => {
                    if let Some((_, o)) = object.as_mut() {
                        let mut v = [0.0_f32; 3];
                        for a in e.attributes().flatten() {
                            let axis = match a.key.as_ref() {
                                "x" => 0,
                                "y" => 1,
                                "z" => 2,
                                _ => continue,
                            };
                            v[axis] = a.value.trim().parse().unwrap_or(0.0);
                        }
                        o.mesh.vertices.push(v);
                    }
                }
                "triangle" => {
                    if let Some((_, o)) = object.as_mut() {
                        let mut t = [u32::MAX; 3];
                        let (mut pid, mut p1, mut paint) = (None, None, 0);
                        for a in e.attributes().flatten() {
                            match a.key.local_name().as_ref() {
                                "v1" => t[0] = a.value.parse().unwrap_or(u32::MAX),
                                "v2" => t[1] = a.value.parse().unwrap_or(u32::MAX),
                                "v3" => t[2] = a.value.parse().unwrap_or(u32::MAX),
                                "pid" => pid = a.value.parse::<u32>().ok(),
                                "p1" => p1 = a.value.parse::<u32>().ok(),
                                "paint_color" | "mmu_segmentation" => {
                                    paint = paint_filament(&a.value)
                                }
                                _ => {}
                            }
                        }
                        if t.iter().any(|i| *i as usize >= o.mesh.vertices.len()) {
                            return Err(invalid("3mf: a triangle points at a missing vertex"));
                        }
                        let key = match (paint, pid.or(o.property.map(|p| p.0)), p1) {
                            (n, _, _) if n > 0 => Key::Filament(n),
                            (_, Some(pid), Some(i)) => Key::Property(pid, i),
                            _ => Key::Part,
                        };
                        o.mesh.triangles.push(t);
                        o.mesh.keys.push(key);
                        *triangles += 1;
                        if *triangles > MAX_TRIANGLES {
                            return Err(invalid("This model has too many triangles to show in 3D"));
                        }
                    }
                }
                "component" => {
                    if let (Some((_, o)), Some(id)) = (object.as_mut(), num(&e, "objectid")) {
                        o.components.push(Component {
                            path: attr(&e, "path"),
                            object: id,
                            transform: attr(&e, "transform").map_or(IDENTITY, |s| transform(&s)),
                        });
                    }
                }
                "item" => {
                    if let Some(id) = num(&e, "objectid") {
                        model.items.push(Component {
                            path: attr(&e, "path"),
                            object: id,
                            transform: attr(&e, "transform").map_or(IDENTITY, |s| transform(&s)),
                        });
                    }
                }
                "basematerials" | "colorgroup" => group = num(&e, "id"),
                "base" | "color" => {
                    if let Some(id) = group {
                        let c = attr(&e, "displaycolor")
                            .or_else(|| attr(&e, "color"))
                            .and_then(|s| hex_colour(&s));
                        model
                            .groups
                            .entry(id)
                            .or_default()
                            .push(c.unwrap_or_default());
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "object" => {
                    if let Some((id, o)) = object.take() {
                        model.objects.insert(id, o);
                    }
                }
                "basematerials" | "colorgroup" => group = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(model)
}

/// Per-object settings from `model_settings.config` (Bambu / Orca) or
/// `Slic3r_PE_model.config` (PrusaSlicer).
#[derive(Default)]
struct ObjectConfig {
    name: String,
    filament: Option<u32>,
    /// Bambu part id (= component object id) → (filament, printable geometry).
    parts: HashMap<u32, (Option<u32>, bool)>,
    /// PrusaSlicer volumes: first and last triangle, filament, printable geometry.
    volumes: Vec<(usize, usize, Option<u32>, bool)>,
    /// The object's own support settings (else the project's): on, support filament,
    /// interface filament (0 = whatever the object prints with).
    support: Option<bool>,
    support_filament: Option<u32>,
    interface_filament: Option<u32>,
}

/// The project's support settings (`Metadata/project_settings.config`).
#[derive(Default, Clone, Copy)]
struct SupportDefaults {
    on: bool,
    filament: u32,
    interface: u32,
}

impl ObjectConfig {
    /// The filaments this object prints with (1-based): its own, its parts' and volumes',
    /// and its support's when support is on. Painted colours are not counted.
    fn filaments(&self, d: SupportDefaults) -> Vec<u32> {
        let own = self.filament.unwrap_or(1);
        let mut out = vec![own];
        out.extend(self.parts.values().filter_map(|p| p.0));
        out.extend(self.volumes.iter().filter_map(|v| v.2));
        if self.support.unwrap_or(d.on) {
            for f in [
                self.support_filament.unwrap_or(d.filament),
                self.interface_filament.unwrap_or(d.interface),
            ] {
                out.push(if f == 0 { own } else { f });
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[derive(Default)]
struct PlateConfig {
    index: u32,
    name: String,
    /// (object id, instance number).
    instances: Vec<(u32, u32)>,
}

#[derive(Default)]
struct Config {
    objects: HashMap<u32, ObjectConfig>,
    plates: Vec<PlateConfig>,
}

fn parse_config(xml: &str, config: &mut Config) {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut object: Option<u32> = None;
    let mut part: Option<u32> = None;
    let mut volume = false;
    let mut plate: Option<PlateConfig> = None;
    let mut instance: Option<(u32, u32)> = None;
    // A broken settings file only costs names, plates and colours.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "object" => object = num(&e, "id"),
                "part" => {
                    part = num(&e, "id");
                    let solid = attr(&e, "subtype").is_none_or(|s| s == "normal_part");
                    if let (Some(o), Some(p)) = (object, part) {
                        config
                            .objects
                            .entry(o)
                            .or_default()
                            .parts
                            .insert(p, (None, solid));
                    }
                }
                "volume" => {
                    if let (Some(o), Some(first), Some(last)) =
                        (object, num(&e, "firstid"), num(&e, "lastid"))
                    {
                        volume = true;
                        config
                            .objects
                            .entry(o)
                            .or_default()
                            .volumes
                            .push((first, last, None, true));
                    }
                }
                "plate" => plate = Some(PlateConfig::default()),
                "model_instance" => instance = Some((0, 0)),
                "metadata" => {
                    let (Some(key), value) =
                        (attr(&e, "key"), attr(&e, "value").unwrap_or_default())
                    else {
                        continue;
                    };
                    let number = value.parse::<u32>().ok();
                    if let Some(i) = instance.as_mut() {
                        match key.as_str() {
                            "object_id" => i.0 = number.unwrap_or(0),
                            "instance_id" => i.1 = number.unwrap_or(0),
                            _ => {}
                        }
                    } else if let Some(p) = plate.as_mut() {
                        match key.as_str() {
                            "plater_id" => p.index = number.unwrap_or(0),
                            "plater_name" => p.name = value,
                            _ => {}
                        }
                    } else if let Some(o) = object {
                        let o = config.objects.entry(o).or_default();
                        let filament = number.filter(|n| *n > 0);
                        if volume {
                            if let Some(v) = o.volumes.last_mut() {
                                match key.as_str() {
                                    "extruder" => v.2 = filament,
                                    "volume_type" => v.3 = value == "ModelPart",
                                    _ => {}
                                }
                            }
                        } else if let Some(p) = part {
                            if key == "extruder" {
                                if let Some(p) = o.parts.get_mut(&p) {
                                    p.0 = filament;
                                }
                            }
                        } else {
                            match key.as_str() {
                                "extruder" => o.filament = filament,
                                "name" => o.name = value,
                                "enable_support" => o.support = Some(value == "1"),
                                "support_filament" => o.support_filament = number,
                                "support_interface_filament" => o.interface_filament = number,
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "object" => object = None,
                "part" => part = None,
                "volume" => volume = false,
                "plate" => config.plates.extend(plate.take()),
                "model_instance" => {
                    if let (Some(p), Some(i)) = (plate.as_mut(), instance.take()) {
                        p.instances.push(i);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
}

/// Filament colours, first filament first.
fn filament_colours<R: Read + Seek>(pkg: &mut Package<R>) -> Vec<String> {
    let list = |v: &[serde_json::Value]| -> Vec<String> {
        v.iter()
            .map(|c| c.as_str().and_then(hex_colour).unwrap_or_default())
            .collect()
    };
    if let Ok(Some(json)) = pkg.text("Metadata/project_settings.config") {
        if let Some(v) = serde_json::from_str::<serde_json::Value>(&json)
            .ok()
            .and_then(|v| v.get("filament_colour")?.as_array().map(|a| list(a)))
        {
            return v;
        }
    }
    if let Ok(Some(ini)) = pkg.text("Metadata/Slic3r_PE.config") {
        for key in ["; extruder_colour = ", "; filament_colour = "] {
            let found: Option<Vec<String>> = ini.lines().find_map(|l| {
                let v = l.strip_prefix(key)?;
                Some(
                    v.split(';')
                        .map(|c| hex_colour(c).unwrap_or_default())
                        .collect(),
                )
            });
            if let Some(v) = found.filter(|v| v.iter().any(|c| !c.is_empty())) {
                return v;
            }
        }
    }
    Vec::new()
}

struct Package<R: Read + Seek> {
    zip: zip::ZipArchive<R>,
    budget: u64,
}

impl<R: Read + Seek> Package<R> {
    /// An entry as text, within the XML budget. `None`: no such entry.
    fn text(&mut self, name: &str) -> Result<Option<String>, AppError> {
        let entry = match self.zip.by_name(name) {
            Ok(e) => e,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(e) => return Err(invalid(format!("3mf: {e}"))),
        };
        let mut out = String::new();
        entry
            .take(self.budget + 1)
            .read_to_string(&mut out)
            .map_err(|e| invalid(format!("3mf: {name}: {e}")))?;
        self.budget = self
            .budget
            .checked_sub(out.len() as u64)
            .ok_or_else(|| invalid("This file is too large to show in 3D"))?;
        Ok(Some(out))
    }
}

/// Walks the build items down to meshes.
struct Builder<R: Read + Seek> {
    pkg: Package<R>,
    models: HashMap<String, Model>,
    triangles: usize,
    meshes: Vec<Mesh>,
    mesh_ids: HashMap<(String, u32, Option<usize>), usize>,
    parts: Vec<ScenePart>,
    colours: Vec<PartColour>,
}

/// What stays the same while one build item is walked.
struct Item<'a> {
    plate: u32,
    config: Option<&'a ObjectConfig>,
}

impl<R: Read + Seek> Builder<R> {
    fn model(&mut self, path: &str) -> Result<(), AppError> {
        if !self.models.contains_key(path) {
            let xml = self
                .pkg
                .text(path)?
                .ok_or_else(|| invalid(format!("3mf: {path} is missing")))?;
            let model = parse_model(&xml, &mut self.triangles)?;
            self.models.insert(path.to_owned(), model);
        }
        Ok(())
    }

    fn mesh(&mut self, path: &str, id: u32, volume: Option<usize>, mesh: Mesh) -> usize {
        let meshes = &mut self.meshes;
        *self
            .mesh_ids
            .entry((path.to_owned(), id, volume))
            .or_insert_with(|| {
                meshes.push(mesh);
                meshes.len() - 1
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        item: &Item<'_>,
        path: &str,
        id: u32,
        matrix: [f32; 12],
        part_id: Option<u32>,
        inherited: Option<(u32, u32)>,
        depth: u8,
    ) -> Result<(), AppError> {
        if depth > 8 || self.parts.len() > 4096 {
            return Err(invalid("3mf: objects are nested too deeply"));
        }
        self.model(path)?;
        let Some(object) = self.models.get(path).and_then(|m| m.objects.get(&id)) else {
            return Ok(());
        };
        let property = object.property.or(inherited);
        let name = item
            .config
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| object.name.clone());

        let children: Vec<(String, u32, [f32; 12])> = object
            .components
            .iter()
            .map(|c| {
                let p = c
                    .path
                    .as_deref()
                    .map_or(path, |p| p.trim_start_matches('/'));
                (p.to_owned(), c.object, compose(&c.transform, &matrix))
            })
            .collect();

        if !object.mesh.triangles.is_empty() {
            let part = part_id.and_then(|p| item.config?.parts.get(&p).copied());
            let filament = part
                .and_then(|p| p.0)
                .or_else(|| item.config.and_then(|c| c.filament));
            // Modifiers, blockers and cut-outs are not printed.
            if part.is_none_or(|p| p.1) {
                let volumes = item.config.map(|c| c.volumes.clone()).unwrap_or_default();
                let mut slices: Vec<(Option<usize>, Mesh, Option<u32>)> = Vec::new();
                let whole = &object.mesh;
                if volumes.is_empty() {
                    let mesh = Mesh {
                        vertices: whole.vertices.clone(),
                        triangles: whole.triangles.clone(),
                        keys: whole.keys.clone(),
                    };
                    slices.push((None, mesh, filament));
                } else {
                    for (n, (first, last, own, solid)) in volumes.iter().enumerate() {
                        let end = (last + 1).min(whole.triangles.len());
                        if !solid || *first >= end {
                            continue;
                        }
                        let mesh = Mesh {
                            vertices: whole.vertices.clone(),
                            triangles: whole.triangles[*first..end].to_vec(),
                            keys: whole.keys[*first..end].to_vec(),
                        };
                        slices.push((Some(n), mesh, own.or(filament)));
                    }
                }
                for (volume, mesh, filament) in slices {
                    let mesh = self.mesh(path, id, volume, mesh);
                    self.parts.push(ScenePart {
                        mesh,
                        plate: item.plate,
                        name: name.clone(),
                        matrix,
                        colours: Vec::new(),
                        filaments: Vec::new(),
                    });
                    self.colours.push(PartColour {
                        // Core 3MF files have no filaments: their own colour shows.
                        filament: filament.or((property.is_none()).then_some(1)),
                        property,
                    });
                }
            }
        }
        for (child_path, child, child_matrix) in children {
            // The part id is the component's object id, one level below the item.
            let part = part_id.or(Some(child));
            self.walk(
                item,
                &child_path,
                child,
                child_matrix,
                part,
                property,
                depth + 1,
            )?;
        }
        Ok(())
    }
}

/// A 3MF walked down to its printed parts (modifiers and cut-outs left out).
struct Walked {
    meshes: Vec<Mesh>,
    parts: Vec<ScenePart>,
    colours: Vec<PartColour>,
    config: Config,
    palette: Palette,
    support: SupportDefaults,
}

fn load_3mf(path: &Path, budget: usize) -> Result<Vec<u8>, AppError> {
    let Walked {
        meshes,
        parts,
        colours,
        config,
        palette,
        support,
    } = walk_3mf(path)?;
    let mut plates: Vec<ScenePlate> = config
        .plates
        .iter()
        .map(|p| {
            let mut filaments: Vec<u32> = p
                .instances
                .iter()
                .flat_map(|(id, _)| {
                    config
                        .objects
                        .get(id)
                        .map_or(vec![1], |o| o.filaments(support))
                })
                .collect();
            filaments.sort_unstable();
            filaments.dedup();
            ScenePlate {
                index: p.index,
                name: p.name.clone(),
                filaments,
            }
        })
        .collect();
    plates.sort_by_key(|p| p.index);
    if plates.is_empty() {
        plates.push(ScenePlate {
            index: 1,
            name: String::new(),
            filaments: Vec::new(),
        });
    } else if parts.iter().any(|p| p.plate == 0) {
        plates.push(ScenePlate {
            index: 0,
            name: String::new(),
            filaments: Vec::new(),
        });
    }
    encode(meshes, parts, plates, colours, &palette, budget)
}

/// One triangle, three corners in millimetres.
pub type Triangle = [[f64; 3]; 3];

/// The plates of a 3MF project that have parts on them (1-based, sorted).
pub fn project_plates(path: &Path) -> Result<Vec<u32>, AppError> {
    let w = walk_3mf(path)?;
    let mut plates: Vec<u32> = w.parts.iter().map(|p| p.plate).filter(|p| *p > 0).collect();
    plates.sort_unstable();
    plates.dedup();
    Ok(plates)
}

/// The printed geometry of one plate of a 3MF (default: the first plate with parts), in
/// millimetres, every part placed as the project lays it out, with the plates that have
/// parts. Only geometry: the project's settings, painting and modifiers are left behind.
pub fn plate_triangles(
    path: &Path,
    plate: Option<u32>,
) -> Result<(Vec<Triangle>, Vec<u32>), AppError> {
    let w = walk_3mf(path)?;
    let mut plates: Vec<u32> = w.parts.iter().map(|p| p.plate).collect();
    plates.sort_unstable();
    plates.dedup();
    let want = match plate {
        Some(p) if plates.contains(&p) => p,
        Some(p) => return Err(invalid(format!("This 3MF has no parts on plate {p}."))),
        // As the Slicer's preview: plate 1, else the lowest.
        None if plates.contains(&1) => 1,
        None => *plates
            .first()
            .ok_or_else(|| invalid("This 3MF has no printable parts."))?,
    };
    let place = |m: &[f32; 12], v: [f32; 3]| -> [f64; 3] {
        let mut out = [0.0; 3];
        for (col, o) in out.iter_mut().enumerate() {
            *o = f64::from(v[0] * m[col] + v[1] * m[3 + col] + v[2] * m[6 + col] + m[9 + col]);
        }
        out
    };
    let mut tris = Vec::new();
    for part in w.parts.iter().filter(|p| p.plate == want) {
        let Some(mesh) = w.meshes.get(part.mesh) else {
            continue;
        };
        for t in &mesh.triangles {
            let v = |i: u32| mesh.vertices.get(i as usize).copied();
            if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                tris.push([
                    place(&part.matrix, a),
                    place(&part.matrix, b),
                    place(&part.matrix, c),
                ]);
            }
        }
    }
    if tris.is_empty() {
        return Err(invalid("This 3MF has no printable parts."));
    }
    Ok((tris, plates))
}

fn walk_3mf(path: &Path) -> Result<Walked, AppError> {
    let file = File::open(path).map_err(|e| AppError::NotFound(format!("file: {e}")))?;
    let zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|e| invalid(format!("Not a readable 3MF: {e}")))?;
    let mut pkg = Package {
        zip,
        budget: MAX_XML,
    };

    let mut config = Config::default();
    for name in [
        "Metadata/model_settings.config",
        "Metadata/Slic3r_PE_model.config",
    ] {
        if let Some(xml) = pkg.text(name)? {
            parse_config(&xml, &mut config);
        }
    }
    let filaments = filament_colours(&mut pkg);
    let support = support_defaults(&mut pkg);

    let mut builder = Builder {
        pkg,
        models: HashMap::new(),
        triangles: 0,
        meshes: Vec::new(),
        mesh_ids: HashMap::new(),
        parts: Vec::new(),
        colours: Vec::new(),
    };
    builder.model(ROOT_MODEL)?;
    let (scale, items, groups) = match builder.models.get(ROOT_MODEL) {
        Some(m) => (
            m.scale,
            m.items
                .iter()
                .map(|i| {
                    let p = i
                        .path
                        .as_deref()
                        .map_or(ROOT_MODEL, |p| p.trim_start_matches('/'));
                    (p.to_owned(), i.object, i.transform)
                })
                .collect::<Vec<_>>(),
            m.groups.clone(),
        ),
        None => (1.0, Vec::new(), HashMap::new()),
    };
    let palette = Palette { filaments, groups };

    let unit = [
        scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0,
    ];
    let mut seen: HashMap<u32, u32> = HashMap::new();
    for (model_path, id, matrix) in items {
        let count = seen.entry(id).or_insert(0);
        let instance = *count;
        *count += 1;
        let plate = if config.plates.is_empty() {
            1
        } else {
            config
                .plates
                .iter()
                .find(|p| p.instances.contains(&(id, instance)))
                .map_or(0, |p| p.index)
        };
        let item = Item {
            plate,
            config: config.objects.get(&id),
        };
        builder.walk(
            &item,
            &model_path,
            id,
            compose(&matrix, &unit),
            None,
            None,
            0,
        )?;
    }

    Ok(Walked {
        meshes: builder.meshes,
        parts: builder.parts,
        colours: builder.colours,
        config,
        palette,
        support,
    })
}

/// The project's support settings; none = support off, filaments "as the object".
fn support_defaults<R: Read + Seek>(pkg: &mut Package<R>) -> SupportDefaults {
    let Ok(Some(json)) = pkg.text("Metadata/project_settings.config") else {
        return SupportDefaults::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else {
        return SupportDefaults::default();
    };
    let num = |k: &str| {
        v.get(k)
            .and_then(|x| {
                x.as_str()
                    .and_then(|s| s.parse().ok())
                    .or_else(|| x.as_u64().and_then(|n| u32::try_from(n).ok()))
            })
            .unwrap_or(0)
    };
    SupportDefaults {
        on: num("enable_support") == 1,
        filament: num("support_filament"),
        interface: num("support_interface_filament"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::Value;

    use super::*;

    fn header(blob: &[u8]) -> Value {
        assert_eq!(&blob[..4], b"FVM2");
        let len = u32::from_le_bytes(blob[4..8].try_into().unwrap()) as usize;
        assert_eq!((8 + len) % 4, 0);
        serde_json::from_slice(&blob[8..8 + len]).unwrap()
    }

    /// Mesh `m`'s positions and its groups' indices, decoded as the browser does.
    fn decode(blob: &[u8], m: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>) {
        let h = header(blob);
        let base = 8 + u32::from_le_bytes(blob[4..8].try_into().unwrap()) as usize;
        let mesh = &h["meshes"][m];
        let n = mesh["vertices"].as_u64().unwrap() as usize * 3;
        let at = base + mesh["positions_at"].as_u64().unwrap() as usize;
        let f = |v: &Value, a: usize| v[a].as_f64().unwrap() as f32;
        let positions = (0..n / 3)
            .map(|v| {
                [0, 1, 2].map(|a| {
                    let i = v * 3 + a;
                    let q = u16::from(blob[at + i]) | u16::from(blob[at + n + i]) << 8;
                    f(&mesh["origin"], a) + f32::from(q) * f(&mesh["step"], a)
                })
            })
            .collect();
        let groups = mesh["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                let count = g["count"].as_u64().unwrap() as usize;
                let at = base + g["indices_at"].as_u64().unwrap() as usize;
                (0..count)
                    .map(|i| {
                        (0..4)
                            .map(|b| u32::from(blob[at + b * count + i]) << (8 * b))
                            .sum()
                    })
                    .collect()
            })
            .collect();
        (positions, groups)
    }

    fn binary_stl(triangles: &[[[f32; 3]; 3]]) -> Vec<u8> {
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(triangles.len() as u32).to_le_bytes());
        for t in triangles {
            out.extend_from_slice(&[0u8; 12]);
            for c in t.iter().flatten() {
                out.extend_from_slice(&c.to_le_bytes());
            }
            out.extend_from_slice(&[0u8; 2]);
        }
        out
    }

    #[test]
    fn a_binary_stl_shares_its_vertices_and_survives_the_packing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.stl");
        let (a, b, c, d) = (
            [0.0, 0.0, 0.0],
            [120.5, -0.0, 0.0],
            [0.0, 80.25, 3.0],
            [-10.0, 0.0, 42.125],
        );
        // -0.0 and 0.0 are one vertex.
        let tris = [[a, c, b], [a, b, d], [a, d, c], [[120.5, 0.0, 0.0], c, d]];
        std::fs::write(&path, binary_stl(&tris)).unwrap();
        let blob = load(&path, "stl").unwrap();
        let h = header(&blob);
        assert_eq!(h["triangles"], 4);
        assert_eq!(h["meshes"][0]["vertices"], 4);
        let (positions, groups) = decode(&blob, 0);
        assert_eq!(groups.len(), 1);
        let step = h["meshes"][0]["step"].as_array().unwrap();
        for (t, want) in groups[0].chunks(3).zip(&tris) {
            for (i, v) in t.iter().zip(want) {
                for a in 0..3 {
                    let err = (positions[*i as usize][a] - v[a]).abs();
                    assert!(err <= step[a].as_f64().unwrap() as f32, "{err} on axis {a}");
                }
            }
        }
    }

    #[test]
    fn the_cache_is_used_until_the_file_changes() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let path = dir.path().join("t.stl");
        let one = [[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]];
        std::fs::write(&path, binary_stl(&one)).unwrap();

        let gunzip = |gz: &[u8]| {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(gz)
                .read_to_end(&mut out)
                .unwrap();
            out
        };
        let first = load_cached(&path, "stl", &cache, 7).unwrap();
        assert_eq!(gunzip(&first), load(&path, "stl").unwrap());
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
        // A hit is served from the cache file, whatever is in it.
        let entry = std::fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(&entry, b"cached").unwrap();
        assert_eq!(load_cached(&path, "stl", &cache, 7).unwrap(), b"cached");

        // A changed file is read again, and its old view dropped.
        let two = [one[0], [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]];
        std::fs::write(&path, binary_stl(&two)).unwrap();
        let again = gunzip(&load_cached(&path, "stl", &cache, 7).unwrap());
        assert_eq!(header(&again)["triangles"], 2);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
        drop_cached(&cache, 7);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
    }

    fn zip_of(dir: &Path, entries: &[(&str, &str)]) -> std::path::PathBuf {
        let path = dir.join("t.3mf");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, body) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    /// One tetrahedron, its last face painted with filament 3.
    const TETRA: &str = r#"<model unit="millimeter"><resources><object id="1"><mesh>
        <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/>
          <vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
        <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/>
          <triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3" paint_color="0C"/></triangles>
        </mesh></object></resources></model>"#;

    #[test]
    fn bambu_project_has_plates_and_filament_colours() {
        let dir = tempfile::tempdir().unwrap();
        let root = r#"<model unit="millimeter" xmlns:p="x"><resources>
            <object id="2"><components><component p:path="/3D/Objects/a.model" objectid="1"
              transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object></resources>
            <build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 100 0 0"/>
              <item objectid="2" transform="1 0 0 0 1 0 0 0 1 400 0 0"/></build></model>"#;
        let settings = r#"<config><object id="2"><metadata key="name" value="Knob"/>
              <metadata key="extruder" value="2"/><metadata key="enable_support" value="1"/>
              <metadata key="support_interface_filament" value="3"/></object>
            <plate><metadata key="plater_id" value="1"/><model_instance>
              <metadata key="object_id" value="2"/><metadata key="instance_id" value="0"/></model_instance></plate>
            <plate><metadata key="plater_id" value="2"/><metadata key="plater_name" value="Lid &amp; Hinge"/><model_instance>
              <metadata key="object_id" value="2"/><metadata key="instance_id" value="1"/></model_instance></plate>
            </config>"#;
        let path = zip_of(
            dir.path(),
            &[
                (ROOT_MODEL, root),
                ("3D/Objects/a.model", TETRA),
                ("Metadata/model_settings.config", settings),
                (
                    "Metadata/project_settings.config",
                    r##"{"filament_colour":["#FF0000","#00FF00","#0000FFAA"]}"##,
                ),
            ],
        );
        let h = header(&load(&path, "3mf").unwrap());
        assert_eq!(h["plates"].as_array().unwrap().len(), 2);
        assert_eq!(h["plates"][1]["name"], "Lid & Hinge", "entities resolved");
        // The object prints with filament 2, its support interface with 3; support
        // itself is "as the object" (0).
        assert_eq!(h["plates"][0]["filaments"], serde_json::json!([2, 3]));
        assert_eq!(h["meshes"].as_array().unwrap().len(), 1, "instances share");
        assert_eq!(h["triangles"], 4);
        let parts = h["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["plate"], 1);
        assert_eq!(parts[1]["plate"], 2);
        assert_eq!(parts[0]["name"], "Knob");
        assert_eq!(parts[0]["matrix"][9], 105.0);
        // Groups: the unpainted faces take the object's filament, the painted one its own.
        assert_eq!(
            parts[0]["colours"],
            serde_json::json!(["#00ff00", "#0000ff"])
        );
        // …and the filaments they print with, for the Slicer to colour by slot.
        assert_eq!(parts[0]["filaments"], serde_json::json!([2, 3]));
    }

    #[test]
    fn a_plate_gives_its_placed_geometry_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = r#"<model unit="millimeter" xmlns:p="x"><resources>
            <object id="2"><components><component p:path="/3D/Objects/a.model" objectid="1"
              transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object></resources>
            <build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 100 0 0"/>
              <item objectid="2" transform="1 0 0 0 1 0 0 0 1 400 0 0"/></build></model>"#;
        let settings = r#"<config><object id="2"><metadata key="name" value="Knob"/></object>
            <plate><metadata key="plater_id" value="1"/><model_instance>
              <metadata key="object_id" value="2"/><metadata key="instance_id" value="0"/></model_instance></plate>
            <plate><metadata key="plater_id" value="2"/><model_instance>
              <metadata key="object_id" value="2"/><metadata key="instance_id" value="1"/></model_instance></plate>
            </config>"#;
        let path = zip_of(
            dir.path(),
            &[
                (ROOT_MODEL, root),
                ("3D/Objects/a.model", TETRA),
                ("Metadata/model_settings.config", settings),
            ],
        );
        // Default: plate 1, the tetrahedron moved by component (5) and item (100).
        let (tris, plates) = plate_triangles(&path, None).unwrap();
        assert_eq!(plates, vec![1, 2]);
        assert_eq!(tris.len(), 4);
        let min_x = tris.iter().flatten().map(|v| v[0]).fold(f64::MAX, f64::min);
        assert_eq!(min_x, 105.0);
        // Plate 2 holds the other copy.
        let (tris2, _) = plate_triangles(&path, Some(2)).unwrap();
        let min_x2 = tris2
            .iter()
            .flatten()
            .map(|v| v[0])
            .fold(f64::MAX, f64::min);
        assert_eq!(min_x2, 405.0);
        // A plate with nothing on it is an error, not an empty file.
        assert!(plate_triangles(&path, Some(7)).is_err());
    }

    #[test]
    fn core_3mf_colours_and_units() {
        let dir = tempfile::tempdir().unwrap();
        let model = TETRA
            .replace("millimeter", "inch")
            .replace(" paint_color=\"0C\"", "")
            .replace(r#"<object id="1">"#, r##"<basematerials id="5"><base name="a" displaycolor="#123456"/></basematerials><object id="1" pid="5" pindex="0">"##)
            .replace("</resources>", r#"</resources><build><item objectid="1"/></build>"#);
        let path = zip_of(dir.path(), &[(ROOT_MODEL, &model)]);
        let h = header(&load(&path, "3mf").unwrap());
        assert_eq!(h["parts"][0]["colours"], serde_json::json!(["#123456"]));
        assert_eq!(h["parts"][0]["matrix"][0].as_f64(), Some(25.4));
    }

    #[test]
    fn a_sliced_file_without_a_model_has_no_parts() {
        let dir = tempfile::tempdir().unwrap();
        let path = zip_of(
            dir.path(),
            &[(ROOT_MODEL, "<model><resources/><build/></model>")],
        );
        let h = header(&load(&path, "3mf").unwrap());
        assert_eq!(h["parts"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn paint_codes() {
        assert_eq!(paint_filament("4"), 1);
        assert_eq!(paint_filament("8"), 2);
        assert_eq!(paint_filament("0C"), 3);
        assert_eq!(paint_filament("1C"), 4);
        // Split in two: both halves filament 2.
        assert_eq!(paint_filament("881"), 2);
    }

    #[test]
    fn a_big_stl_is_simplified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("grid.stl");
        let n = 60;
        let mut stl = String::from("solid g\n");
        for x in 0..n {
            for y in 0..n {
                for t in [[(0, 0), (1, 0), (1, 1)], [(0, 0), (1, 1), (0, 1)]] {
                    stl.push_str("facet normal 0 0 1\nouter loop\n");
                    for (dx, dy) in t {
                        stl.push_str(&format!("vertex {} {} 0\n", x + dx, y + dy));
                    }
                    stl.push_str("endloop\nendfacet\n");
                }
            }
        }
        stl.push_str("endsolid g\n");
        std::fs::write(&path, stl).unwrap();

        let full = header(&load(&path, "stl").unwrap());
        assert_eq!(full["triangles"], 7200);
        assert_eq!(full["simplified"], false);
        let small = header(&load_with_budget(&path, "stl", 2000).unwrap());
        assert_eq!(small["simplified"], true);
        assert!(small["triangles"].as_u64().unwrap() <= 2000);
        assert!(small["triangles"].as_u64().unwrap() > 0);
    }

    #[test]
    fn other_formats_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.gcode");
        std::fs::write(&path, "G28\n").unwrap();
        assert!(matches!(
            load(&path, "gcode"),
            Err(AppError::InvalidInput(_))
        ));
    }
}
