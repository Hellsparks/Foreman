//! Print-file facts: `.gcode` (Orca, Prusa, Bambu Studio, Cura), `.bgcode`, `.3mf`.
//!
//! Text G-code is read as a head (header, thumbnails, Bambu config block) plus a tail
//! (footer stats, Orca/Prusa config block). The body is streamed once for filament
//! slots only (colour changes, extrusion per colour, AMS tool changes; see `slots`).

use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use base64::{prelude::BASE64_STANDARD, Engine as _};

use super::slots::{self, BodyScan};
use crate::domain::{FileMeta, PlateSummary, ToolUsage};

const HEAD_BYTES: usize = 1 << 20;
const TAIL_BYTES: usize = 512 << 10;

/// Parse result: facts plus the best thumbnail as PNG bytes.
#[derive(Debug, Default)]
pub struct Parsed {
    pub meta: FileMeta,
    pub thumbnail: Option<Vec<u8>>,
}

/// `gcode` | `bgcode` | `3mf` | `stl` | `other` from the file name.
pub fn format_of(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".gcode") || n.ends_with(".gco") || n.ends_with(".g") {
        "gcode"
    } else if n.ends_with(".bgcode") {
        "bgcode"
    } else if n.ends_with(".3mf") {
        "3mf"
    } else if n.ends_with(".stl") {
        "stl"
    } else {
        "other"
    }
}

/// Parse a file on disk. Never fails: problems end up in `parse_status` / `parse_error`.
pub fn parse_path(path: &Path) -> Parsed {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let format = format_of(name);
    let result = match format {
        "gcode" => parse_gcode_file(path),
        "bgcode" => parse_bgcode_file(path),
        "3mf" => parse_3mf_file(path),
        "stl" => Ok(Parsed {
            meta: FileMeta {
                parse_status: "ok".into(),
                ..Default::default()
            },
            thumbnail: super::stl::render_png(path, 256).ok(),
        }),
        _ => Ok(Parsed {
            meta: FileMeta {
                parse_status: "unsupported".into(),
                ..Default::default()
            },
            thumbnail: None,
        }),
    };
    let mut parsed = result.unwrap_or_else(|e| Parsed {
        meta: FileMeta {
            parse_status: "error".into(),
            parse_error: Some(e),
            ..Default::default()
        },
        thumbnail: None,
    });
    parsed.meta.format = format.into();
    parsed
}

// ---------------------------------------------------------------------------
// Text G-code
// ---------------------------------------------------------------------------

/// Comments from the head and tail of a text G-code (header and config block).
fn scan_head_tail(f: &mut File) -> Result<Scan, String> {
    let len = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    let mut head = vec![0u8; len.min(HEAD_BYTES)];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    let mut scan = Scan::default();
    scan.feed(&String::from_utf8_lossy(&head), false);
    if len > HEAD_BYTES {
        let tail_len = TAIL_BYTES.min(len - HEAD_BYTES);
        f.seek(SeekFrom::Start((len - tail_len) as u64))
            .map_err(|e| e.to_string())?;
        let mut tail = vec![0u8; tail_len];
        f.read_exact(&mut tail).map_err(|e| e.to_string())?;
        scan.feed(&String::from_utf8_lossy(&tail), true);
    }
    Ok(scan)
}

/// What a plain G-code file's start and end call, and its `gcode_flavor`: read from
/// its first 1 MiB and last 512 KiB on demand (not stored with the file's meta).
pub fn gcode_commands(path: &Path) -> (Vec<String>, Option<String>) {
    let Ok(mut f) = File::open(path) else {
        return (Vec::new(), None);
    };
    let Ok(len) = f.metadata().map(|m| m.len() as usize) else {
        return (Vec::new(), None);
    };
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut head = vec![0u8; len.min(HEAD_BYTES)];
    if f.read_exact(&mut head).is_err() {
        return (Vec::new(), None);
    }
    chunks.push(head);
    if len > HEAD_BYTES {
        let tail_len = TAIL_BYTES.min(len - HEAD_BYTES);
        let mut tail = vec![0u8; tail_len];
        if f.seek(SeekFrom::Start((len - tail_len) as u64)).is_ok()
            && f.read_exact(&mut tail).is_ok()
        {
            chunks.push(tail);
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut flavor = None;
    for c in &chunks {
        for line in String::from_utf8_lossy(c).lines() {
            if let Some(v) = line.strip_prefix("; gcode_flavor = ") {
                flavor = Some(v.trim().to_owned());
                continue;
            }
            if let Some(cmd) = crate::klipper_macros::command_of(line) {
                if !out.contains(&cmd) {
                    out.push(cmd);
                }
            }
        }
    }
    (out, flavor)
}

/// Where a plain G-code's part sits on the bed: the `EXCLUDE_OBJECT_DEFINE`
/// polygons when the slicer labelled its objects, else the extents of every
/// extruding move. `None` when nothing is printed.
pub fn part_bounds(path: &Path) -> Option<crate::domain::PartBounds> {
    let f = File::open(path).ok()?;
    part_bounds_from(io::BufReader::new(f))
}

pub fn part_bounds_from<R: io::BufRead>(r: R) -> Option<crate::domain::PartBounds> {
    let mut objects = Bounds::default();
    let mut moves = Bounds::default();
    let (mut x, mut y, mut e) = (0.0f64, 0.0f64, 0.0f64);
    let (mut rel_xy, mut rel_e) = (false, false);
    for line in r.lines() {
        let Ok(line) = line else { break };
        let code = line.split(';').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let mut words = code.split_whitespace();
        let Some(cmd) = words.next() else { continue };
        let cmd = cmd.to_ascii_uppercase();
        match cmd.as_str() {
            "EXCLUDE_OBJECT_DEFINE" => {
                if let Some(poly) = code.split("POLYGON=").nth(1) {
                    let nums: Vec<f64> = poly
                        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
                        .filter_map(|n| n.parse().ok())
                        .collect();
                    for [x, y] in nums.as_chunks::<2>().0 {
                        objects.add(*x, *y);
                    }
                }
            }
            "G90" => rel_xy = false,
            "G91" => rel_xy = true,
            "M82" => rel_e = false,
            "M83" => rel_e = true,
            "G92" => {
                for w in words {
                    if let Some(v) = w.strip_prefix(['E', 'e']).and_then(|v| v.parse().ok()) {
                        e = v;
                    }
                }
            }
            "G0" | "G1" | "G2" | "G3" => {
                let (mut nx, mut ny, mut de) = (x, y, 0.0);
                for w in words {
                    let (k, v) = w.split_at(1);
                    let Ok(v) = v.parse::<f64>() else { continue };
                    match k {
                        "X" | "x" => nx = if rel_xy { x + v } else { v },
                        "Y" | "y" => ny = if rel_xy { y + v } else { v },
                        "E" | "e" => {
                            de = if rel_e { v } else { v - e };
                            e = if rel_e { e + v } else { v };
                        }
                        _ => {}
                    }
                }
                if de > 0.0 && cmd != "G0" {
                    moves.add(x, y);
                    moves.add(nx, ny);
                }
                (x, y) = (nx, ny);
            }
            _ => {}
        }
    }
    objects.get().or_else(|| moves.get())
}

#[derive(Default)]
struct Bounds(Option<(f64, f64, f64, f64)>);

impl Bounds {
    fn add(&mut self, x: f64, y: f64) {
        self.0 = Some(match self.0 {
            None => (x, y, x, y),
            Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
        });
    }
    fn get(&self) -> Option<crate::domain::PartBounds> {
        self.0
            .map(|(min_x, min_y, max_x, max_y)| crate::domain::PartBounds {
                min_x,
                min_y,
                max_x,
                max_y,
            })
    }
}

fn parse_gcode_file(path: &Path) -> Result<Parsed, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let scan = scan_head_tail(&mut f)?;
    // Body pass for slots.
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut body = BodyScan::default();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.feed(&buf[..n]);
    }
    body.finish();
    Ok(scan.finish(Some(&body)))
}

/// Head + tail of a non-seekable stream (a G-code inside a 3MF); every byte also
/// goes through `body`.
fn head_tail<R: Read>(mut r: R, body: &mut BodyScan) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut head = Vec::with_capacity(HEAD_BYTES);
    (&mut r).take(HEAD_BYTES as u64).read_to_end(&mut head)?;
    body.feed(&head);
    let mut tail: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.feed(&buf[..n]);
        tail.extend_from_slice(&buf[..n]);
        if tail.len() > 2 * TAIL_BYTES {
            tail.drain(..tail.len() - TAIL_BYTES);
        }
    }
    if tail.len() > TAIL_BYTES {
        tail.drain(..tail.len() - TAIL_BYTES);
    }
    Ok((head, tail))
}

/// Header keys written as `; key: value` (Bambu/Orca header, Cura `;KEY:value`).
const COLON_KEYS: &[&str] = &[
    "total layer number",
    "total filament length [mm]",
    "total filament weight [g]",
    "TIME",
    "Filament used",
    "LAYER_COUNT",
    "TARGET_MACHINE.NAME",
];

#[derive(Default)]
struct Scan {
    slicer: Option<(String, Option<String>)>,
    kv: HashMap<String, String>,
    colon: HashMap<String, String>,
    /// (width, height, png)
    thumbs: Vec<(u32, u32, Vec<u8>)>,
}

impl Scan {
    /// Feed text; `partial_first` skips the first (possibly cut) line of a tail chunk.
    fn feed(&mut self, text: &str, partial_first: bool) {
        let mut thumb: Option<(u32, u32, String)> = None;
        for (i, raw) in text.lines().enumerate() {
            if partial_first && i == 0 {
                continue;
            }
            let line = raw.trim_end_matches('\r');
            if let Some((w, h, b64)) = thumb.as_mut() {
                if line.starts_with("; thumbnail end") || line.starts_with("; thumbnail_PNG end") {
                    if let Ok(png) = BASE64_STANDARD.decode(b64.as_bytes()) {
                        if png.starts_with(b"\x89PNG") {
                            self.thumbs.push((*w, *h, png));
                        }
                    }
                    thumb = None;
                } else if let Some(data) = line.strip_prefix("; ") {
                    b64.push_str(data.trim());
                }
                continue;
            }
            if let Some(rest) = line
                .strip_prefix("; thumbnail begin ")
                .or_else(|| line.strip_prefix("; thumbnail_PNG begin "))
            {
                let (w, h) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|wh| wh.split_once('x'))
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .unwrap_or((0, 0));
                thumb = Some((w, h, String::new()));
                continue;
            }
            self.line(line);
        }
    }

    fn line(&mut self, line: &str) {
        let Some(body) = line.strip_prefix(';') else {
            return;
        };
        let body = body.trim_start();
        if self.slicer.is_none() {
            if let Some(s) = detect_slicer(body) {
                self.slicer = Some(s);
                return;
            }
        }
        if let Some((k, v)) = body.split_once(" = ") {
            let k = k.trim();
            if !k.is_empty() && k.len() <= 64 {
                self.kv
                    .entry(k.to_owned())
                    .or_insert_with(|| v.trim().to_owned());
            }
            return;
        }
        if let Some((k, v)) = body.split_once(':') {
            let k = k.trim();
            if COLON_KEYS.contains(&k) {
                self.colon
                    .entry(k.to_owned())
                    .or_insert_with(|| v.trim().to_owned());
            }
        }
    }

    fn finish(self, body: Option<&BodyScan>) -> Parsed {
        let mut meta = meta_from_maps(&self.kv, &self.colon);
        let (kind, slots) = slots::build(&meta.tools, body, semm(&self.kv), false, &[]);
        meta.slot_kind = kind;
        meta.slots = slots;
        if let Some((name, version)) = self.slicer {
            meta.slicer = Some(name);
            meta.slicer_version = version;
        }
        let thumbnail = self
            .thumbs
            .into_iter()
            .max_by_key(|(w, h, _)| u64::from(*w) * u64::from(*h))
            .map(|(_, _, png)| png);
        Parsed { meta, thumbnail }
    }
}

/// `generated by OrcaSlicer 2.3.0 on …`, `BambuStudio 02.08.02.61`,
/// `Generated with Cura_SteamEngine 5.7.1`.
fn detect_slicer(body: &str) -> Option<(String, Option<String>)> {
    let lower = body.to_ascii_lowercase();
    let words: Vec<&str> =
        if lower.starts_with("generated by ") || lower.starts_with("generated with ") {
            body.split_whitespace().skip(2).collect()
        } else if body.starts_with("BambuStudio ") {
            body.split_whitespace().collect()
        } else {
            return None;
        };
    let name = (*words.first()?).to_owned();
    let version = words
        .get(1)
        .map(|v| v.split('+').next().unwrap_or(v).to_owned());
    let name = match name.as_str() {
        "Cura_SteamEngine" => "Cura".to_owned(),
        _ => name,
    };
    Some((name, version))
}

// ---------------------------------------------------------------------------
// Slice settings (read on demand, not stored)
// ---------------------------------------------------------------------------

/// The slicer settings a flow estimate needs, from a sliced file's embedded config.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SliceSettings {
    /// Outer wall line width, mm.
    pub outer_wall_line_width: Option<f64>,
    /// Flow ratio (Prusa: extrusion multiplier) of the first filament that prints.
    pub flow_ratio: Option<f64>,
}

/// Read [`SliceSettings`] from a `.gcode`, `.bgcode` or `.3mf` file. Missing values are
/// `None`; only an unreadable file is an error.
pub fn slice_settings(path: &Path) -> Result<SliceSettings, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let kv = match format_of(name) {
        "gcode" => scan_head_tail(&mut File::open(path).map_err(|e| e.to_string())?)?.kv,
        "bgcode" => read_bgcode(path)?.0,
        "3mf" => kv_3mf(path)?,
        _ => HashMap::new(),
    };
    Ok(settings_from_kv(&kv))
}

/// The config of the first sliced plate, else the project settings.
fn kv_3mf(path: &Path) -> Result<HashMap<String, String>, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| format!("3mf: {e}"))?;
    let plate = zip
        .file_names()
        .filter_map(|n| n.ok().map(|s| s.into_owned()))
        .filter_map(|n| plate_number(&n, "Metadata/plate_", ".gcode").map(|i| (i, n)))
        .min();
    if let Some((_, name)) = plate {
        let entry = zip.by_name(&name).map_err(|e| e.to_string())?;
        let (head, tail) = head_tail(entry, &mut BodyScan::default()).map_err(|e| e.to_string())?;
        let mut scan = Scan::default();
        scan.feed(&String::from_utf8_lossy(&head), false);
        if !tail.is_empty() {
            scan.feed(&String::from_utf8_lossy(&tail), true);
        }
        return Ok(scan.kv);
    }
    Ok(
        read_entry(&mut zip, "Metadata/project_settings.config", 8 << 20)
            .map(|json| project_settings_kv(&json))
            .unwrap_or_default(),
    )
}

fn settings_from_kv(kv: &HashMap<String, String>) -> SliceSettings {
    // Per-filament lists: take the first filament that extrudes anything.
    let used = kv
        .get("filament used [g]")
        .and_then(|v| {
            split_list(v)
                .iter()
                .position(|g| g.trim().parse::<f64>().is_ok_and(|g| g > 0.0))
        })
        .unwrap_or(0);
    let flow_ratio = ["filament_flow_ratio", "extrusion_multiplier"]
        .iter()
        .find_map(|k| {
            let list = split_list(kv.get(*k)?);
            let v = list.get(used).or_else(|| list.first())?;
            v.trim().parse::<f64>().ok()
        })
        .filter(|v| (0.5..=1.5).contains(v));

    let nozzle = first_number(kv.get("nozzle_diameter"));
    let plausible = |w: &f64| (0.05..=3.0).contains(w);
    // `0` means "use the default line width"; Orca percentages are of the nozzle.
    let orca = ["outer_wall_line_width", "line_width"]
        .iter()
        .find_map(|k| {
            let v = unquote(kv.get(*k)?);
            match v.strip_suffix('%') {
                Some(p) => Some(p.trim().parse::<f64>().ok()? / 100.0 * nozzle?),
                None => v.parse().ok(),
            }
            .filter(plausible)
        })
        .filter(|_| kv.contains_key("outer_wall_line_width"));
    // PrusaSlicer percentages are not of the nozzle: only plain millimetres, else the
    // width it printed in the header (`0.45mm`).
    let prusa = || {
        [
            "external_perimeter_extrusion_width",
            "external perimeters extrusion width",
        ]
        .iter()
        .find_map(|k| {
            let v = unquote(kv.get(*k)?);
            v.trim_end_matches("mm")
                .parse::<f64>()
                .ok()
                .filter(plausible)
        })
    };
    SliceSettings {
        outer_wall_line_width: orca.or_else(prusa),
        flow_ratio,
    }
}

// ---------------------------------------------------------------------------
// Turning key/value maps into FileMeta (shared by G-code, bgcode and 3MF)
// ---------------------------------------------------------------------------

fn unquote(v: &str) -> &str {
    v.trim().trim_matches('"')
}

fn non_empty(v: Option<&String>) -> Option<String> {
    v.map(|s| unquote(s).to_owned()).filter(|s| !s.is_empty())
}

/// `"A";"B"` / `A;B` / `1.2, 3.4` → items.
fn split_list(v: &str) -> Vec<String> {
    let sep = if v.contains(';') { ';' } else { ',' };
    v.split(sep).map(|s| unquote(s).to_owned()).collect()
}

fn first_number(v: Option<&String>) -> Option<f64> {
    v.and_then(|s| split_list(s).first().and_then(|x| x.trim().parse().ok()))
}

/// `1d 2h 3m 4s` → seconds.
pub fn parse_duration(v: &str) -> Option<i64> {
    let mut total = 0i64;
    let mut any = false;
    for tok in v.split_whitespace() {
        let (num, unit) = tok.split_at(tok.find(|c: char| !c.is_ascii_digit())?);
        let n: i64 = num.parse().ok()?;
        total += n * match unit {
            "d" => 86_400,
            "h" => 3_600,
            "m" => 60,
            "s" => 1,
            _ => return None,
        };
        any = true;
    }
    any.then_some(total)
}

/// `0x0,120x0,120x120,0x120` → (width, depth).
fn bed_size(v: &str) -> Option<(f64, f64)> {
    let pts: Vec<(f64, f64)> = v
        .split(',')
        .filter_map(|p| {
            let (x, y) = p.trim().split_once('x')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .collect();
    if pts.len() < 3 {
        return None;
    }
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (x, y) in pts {
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    Some((x1 - x0, y1 - y0))
}

/// `#RRGGBB` (drops alpha, upper-case); `None` for empty.
fn colour(v: &str) -> Option<String> {
    let v = unquote(v);
    let hex = v.strip_prefix('#')?;
    (hex.len() >= 6 && hex[..6].chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex[..6].to_ascii_uppercase()))
}

/// Orca Spoolman plugin preset names: `Vendor Name (#ID) - Spoolman`.
pub fn spool_hint(preset: &str) -> Option<i64> {
    let p = preset.trim();
    if !p.to_ascii_lowercase().ends_with("spoolman") {
        return None;
    }
    let start = p.rfind("(#")? + 2;
    let end = start + p[start..].find(')')?;
    p[start..end].parse().ok()
}

fn meta_from_maps(kv: &HashMap<String, String>, colon: &HashMap<String, String>) -> FileMeta {
    let get = |k: &str| kv.get(k);
    let list = |k: &str| get(k).map(|v| split_list(v)).unwrap_or_default();
    let nums =
        |k: &str| -> Vec<Option<f64>> { list(k).iter().map(|x| x.trim().parse().ok()).collect() };

    let materials = list("filament_type");
    let colours = list("filament_colour");
    let presets = list("filament_settings_id");
    let mut grams = nums("filament used [g]");
    let mut mm = nums("filament used [mm]");
    if grams.is_empty() {
        if let Some(g) = colon
            .get("total filament weight [g]")
            .and_then(|v| v.parse().ok())
        {
            grams = vec![Some(g)];
        }
    }
    if mm.is_empty() {
        if let Some(l) = colon
            .get("total filament length [mm]")
            .and_then(|v| v.parse().ok())
        {
            mm = vec![Some(l)];
        } else if let Some(cura) = colon.get("Filament used") {
            // Cura: `4.21871m` or `1.2m, 0.5m`
            mm = cura
                .split(',')
                .map(|m| {
                    m.trim()
                        .trim_end_matches('m')
                        .parse::<f64>()
                        .ok()
                        .map(|x| x * 1000.0)
                })
                .collect();
        }
    }
    let n = [
        materials.len(),
        colours.len(),
        presets.len(),
        grams.len(),
        mm.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    let tools: Vec<ToolUsage> = (0..n)
        .map(|i| {
            let preset = presets.get(i).cloned().filter(|s| !s.is_empty());
            ToolUsage {
                index: i as u32,
                material: materials.get(i).cloned().filter(|s| !s.is_empty()),
                colour: colours.get(i).and_then(|c| colour(c)),
                grams: grams.get(i).copied().flatten(),
                mm: mm.get(i).copied().flatten(),
                spool_id: preset.as_deref().and_then(spool_hint),
                preset,
            }
        })
        .collect();

    let print_time_secs = get("estimated printing time (normal mode)")
        .and_then(|v| parse_duration(v))
        .or_else(|| {
            colon
                .get("TIME")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .map(|s| s as i64)
        });
    let layer_count = get("total layers count")
        .or_else(|| colon.get("total layer number"))
        .or_else(|| colon.get("LAYER_COUNT"))
        .and_then(|v| v.trim().parse().ok());
    let bed = get("printable_area")
        .or_else(|| get("bed_shape"))
        .and_then(|v| bed_size(unquote(v)));
    let suggested_spool_id = used(&tools).find_map(|t| t.spool_id);

    FileMeta {
        parse_status: "ok".into(),
        printer_model: non_empty(get("printer_model"))
            .or_else(|| non_empty(colon.get("TARGET_MACHINE.NAME"))),
        printer_settings_id: non_empty(get("printer_settings_id")),
        nozzle_diameter: first_number(get("nozzle_diameter")),
        gcode_flavor: non_empty(get("gcode_flavor")).map(|v| unquote(&v).to_owned()),
        print_time_secs,
        layer_count,
        bed_width: bed.map(|b| b.0),
        bed_depth: bed.map(|b| b.1),
        filament_settings_id: tools.iter().find_map(|t| t.preset.clone()),
        suggested_spool_id,
        tools,
        ..Default::default()
    }
}

/// `single_extruder_multi_material = 1` (MMU / AMS) in the config block.
fn semm(kv: &HashMap<String, String>) -> bool {
    kv.get("single_extruder_multi_material")
        .is_some_and(|v| unquote(v).trim() == "1")
}

/// Tools that actually print (unknown usage counts as used).
fn used(tools: &[ToolUsage]) -> impl Iterator<Item = &ToolUsage> {
    tools
        .iter()
        .filter(|t| t.grams.map(|g| g > 0.0).unwrap_or(true))
}

// ---------------------------------------------------------------------------
// Binary G-code (pure-Rust `binarygcode` reader; only metadata + thumbnail blocks)
// ---------------------------------------------------------------------------

/// Metadata key/values and thumbnails `(width, height, png)` of a binary G-code.
type BgcodeBlocks = (HashMap<String, String>, Vec<(u32, u32, Vec<u8>)>);

fn read_bgcode(path: &Path) -> Result<BgcodeBlocks, String> {
    use binarygcode::{BlockKind, DeserialisedResult, Deserialiser};

    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut de = Deserialiser::default();
    let mut kv: HashMap<String, String> = HashMap::new();
    let mut thumbs: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    'read: loop {
        loop {
            match de.deserialise().map_err(|e| format!("bgcode: {e:?}"))? {
                DeserialisedResult::FileHeader(_) => {}
                DeserialisedResult::MoreBytesRequired(_) => break,
                DeserialisedResult::Block(b) => {
                    // Metadata and thumbnails come before the first G-code block.
                    if b.kind == BlockKind::GCode {
                        break 'read;
                    }
                    let data = b.decompress().map_err(|e| format!("bgcode block: {e:?}"))?;
                    if b.kind == BlockKind::Thumbnail {
                        let p = &b.parameters;
                        let format = p.get(0..2).map(|x| u16::from_le_bytes([x[0], x[1]]));
                        let w = p.get(2..4).map(|x| u16::from_le_bytes([x[0], x[1]]));
                        let h = p.get(4..6).map(|x| u16::from_le_bytes([x[0], x[1]]));
                        if let (Some(0), Some(w), Some(h)) = (format, w, h) {
                            thumbs.push((u32::from(w), u32::from(h), data.into_vec()));
                        }
                    } else {
                        for line in String::from_utf8_lossy(&data).lines() {
                            let line = line.trim_start_matches(';').trim();
                            if let Some((k, v)) = line.split_once('=') {
                                kv.entry(k.trim().to_owned())
                                    .or_insert_with(|| v.trim().to_owned());
                            }
                        }
                    }
                }
            }
        }
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        de.digest(&buf[..n]);
    }
    Ok((kv, thumbs))
}

fn parse_bgcode_file(path: &Path) -> Result<Parsed, String> {
    let (kv, thumbs) = read_bgcode(path)?;
    let mut meta = meta_from_maps(&kv, &HashMap::new());
    // The body is compressed G-code blocks; slots come from the metadata only.
    let (kind, slots) = slots::build(&meta.tools, None, semm(&kv), false, &[]);
    meta.slot_kind = kind;
    meta.slots = slots;
    if let Some(producer) = kv.get("Producer") {
        let mut parts = producer.split_whitespace();
        meta.slicer = parts.next().map(str::to_owned);
        meta.slicer_version = parts
            .next()
            .map(|v| v.split('+').next().unwrap_or(v).to_owned());
    }
    let thumbnail = thumbs
        .into_iter()
        .max_by_key(|(w, h, _)| u64::from(*w) * u64::from(*h))
        .map(|(_, _, png)| png);
    Ok(Parsed { meta, thumbnail })
}

// ---------------------------------------------------------------------------
// 3MF (zip): slice_info.config, plate G-code, project settings, plate PNGs
// ---------------------------------------------------------------------------

fn read_entry<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let entry = zip.by_name(name).ok()?;
    let mut out = Vec::new();
    entry.take(limit).read_to_end(&mut out).ok()?;
    Some(out)
}

fn parse_3mf_file(path: &Path) -> Result<Parsed, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| format!("3mf: {e}"))?;
    parse_3mf(&mut zip)
}

fn plate_number(name: &str, prefix: &str, suffix: &str) -> Option<u32> {
    name.strip_prefix(prefix)?
        .strip_suffix(suffix)?
        .parse()
        .ok()
}

pub(crate) fn parse_3mf<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Result<Parsed, String> {
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|s| s.into_owned()))
        .collect();

    let slice_info = read_entry(zip, "Metadata/slice_info.config", 4 << 20)
        .map(|b| parse_slice_info(&String::from_utf8_lossy(&b)))
        .unwrap_or_default();

    // File-level facts from the first sliced plate's G-code, else the project settings.
    let mut plate_gcodes: Vec<(u32, &String)> = names
        .iter()
        .filter_map(|n| plate_number(n, "Metadata/plate_", ".gcode").map(|i| (i, n)))
        .collect();
    plate_gcodes.sort();
    let mut body = BodyScan::default();
    let mut semm_3mf = false;
    let mut meta = if let Some((_, name)) = plate_gcodes.first() {
        let entry = zip.by_name(name).map_err(|e| e.to_string())?;
        let (head, tail) = head_tail(entry, &mut body).map_err(|e| e.to_string())?;
        body.finish();
        let mut scan = Scan::default();
        scan.feed(&String::from_utf8_lossy(&head), false);
        if !tail.is_empty() {
            scan.feed(&String::from_utf8_lossy(&tail), true);
        }
        semm_3mf = semm(&scan.kv);
        scan.finish(Some(&body)).meta
    } else if let Some(json) = read_entry(zip, "Metadata/project_settings.config", 8 << 20) {
        meta_from_project_settings(&json)
    } else {
        FileMeta {
            parse_status: "ok".into(),
            ..Default::default()
        }
    };

    // The bed the slice was made for (Bambu / Orca `curr_bed_type`).
    if let Some(json) = read_entry(zip, "Metadata/project_settings.config", 8 << 20) {
        meta.bed_type = serde_json::from_slice::<serde_json::Value>(&json)
            .ok()
            .and_then(|v| v.get("curr_bed_type")?.as_str().map(str::to_owned))
            .filter(|s| !s.is_empty());
    }

    if meta.slicer.is_none() {
        if let Some(model) = read_entry(zip, "3D/3dmodel.model", 64 << 10) {
            if let Some((name, version)) = application(&String::from_utf8_lossy(&model)) {
                meta.slicer = Some(name);
                meta.slicer_version = version;
            }
        }
    }

    // slice_info.config is authoritative for Bambu/Orca plates.
    if let Some(first) = slice_info.plates.first() {
        meta.printer_model_id = slice_info.printer_model_id.clone();
        meta.nozzle_diameter = meta.nozzle_diameter.or(slice_info.nozzle);
        meta.print_time_secs = first.print_time_secs.or(meta.print_time_secs);
        if !first.tools.is_empty() {
            // Keep preset names from the G-code, usage from slice_info.
            let presets: Vec<Option<String>> =
                meta.tools.iter().map(|t| t.preset.clone()).collect();
            meta.tools = first
                .tools
                .iter()
                .map(|t| {
                    let preset = presets.get(t.index as usize).cloned().flatten();
                    ToolUsage {
                        spool_id: preset.as_deref().and_then(spool_hint),
                        preset,
                        ..t.clone()
                    }
                })
                .collect();
            meta.suggested_spool_id = used(&meta.tools).find_map(|t| t.spool_id);
        }
        meta.plates = slice_info.plates.clone();
    }
    // Slots from the final tools (slice_info wins); body scan when a plate G-code exists.
    let (kind, slots) = slots::build(
        &meta.tools,
        (!plate_gcodes.is_empty()).then_some(&body),
        semm_3mf,
        !slice_info.plates.is_empty(),
        slice_info.trays.first().map(Vec::as_slice).unwrap_or(&[]),
    );
    meta.slot_kind = kind;
    meta.slots = slots;
    if meta.slicer.is_none() && slice_info.client_version.is_some() {
        meta.slicer = Some("BambuStudio".into());
    }
    if meta.slicer_version.is_none() {
        meta.slicer_version = slice_info.client_version.clone();
    }

    let thumbnail = pick_3mf_thumbnail(zip, &names);
    Ok(Parsed { meta, thumbnail })
}

fn pick_3mf_thumbnail<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    names: &[String],
) -> Option<Vec<u8>> {
    let mut plates: Vec<(u32, &String)> = names
        .iter()
        .filter_map(|n| plate_number(n, "Metadata/plate_", ".png").map(|i| (i, n)))
        .collect();
    plates.sort();
    let fixed = [
        "Metadata/thumbnail.png",
        "Auxiliaries/.thumbnails/thumbnail_middle.png",
        "Auxiliaries/.thumbnails/thumbnail_3mf.png",
        "Thumbnails/thumbnail.png",
    ];
    let candidates: Vec<String> = plates
        .into_iter()
        .map(|(_, n)| n.clone())
        .chain(fixed.iter().map(|s| (*s).to_owned()))
        .collect();
    candidates
        .iter()
        .find_map(|n| read_entry(zip, n, 16 << 20).filter(|b| b.starts_with(b"\x89PNG")))
}

/// `<metadata name="Application">BambuStudio-02.08.02.61</metadata>`
fn application(model_xml: &str) -> Option<(String, Option<String>)> {
    let start = model_xml.find("name=\"Application\"")?;
    let rest = &model_xml[start..];
    let open = rest.find('>')? + 1;
    let close = rest[open..].find('<')? + open;
    let app = rest[open..close].trim();
    match app.split_once('-') {
        Some((name, version)) => Some((name.to_owned(), Some(version.to_owned()))),
        None => Some((app.to_owned(), None)),
    }
}

/// Bambu/Orca `Metadata/project_settings.config` (JSON) for unsliced projects.
fn meta_from_project_settings(json: &[u8]) -> FileMeta {
    meta_from_maps(&project_settings_kv(json), &HashMap::new())
}

fn project_settings_kv(json: &[u8]) -> HashMap<String, String> {
    let mut kv = HashMap::new();
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else {
        return kv;
    };
    for key in [
        "outer_wall_line_width",
        "line_width",
        "filament_flow_ratio",
        "printer_model",
        "printer_settings_id",
        "nozzle_diameter",
        "printable_area",
        "filament_type",
        "filament_colour",
        "filament_settings_id",
    ] {
        let joined = match v.get(key) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(a)) => {
                let items: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
                // printable_area points are comma-joined; the other lists are per filament.
                items.join(if key == "printable_area" { "," } else { ";" })
            }
            _ => continue,
        };
        kv.insert(key.to_owned(), joined);
    }
    kv
}

#[derive(Debug, Default)]
struct SliceInfo {
    /// Per plate: (filament id 0-based, `tray_info_idx`).
    trays: Vec<Vec<(u32, String)>>,
    client_version: Option<String>,
    printer_model_id: Option<String>,
    nozzle: Option<f64>,
    plates: Vec<PlateSummary>,
}

fn attrs(e: &quick_xml::events::BytesStart<'_>) -> HashMap<String, String> {
    e.attributes()
        .flatten()
        .map(|a| (a.key.as_ref().to_owned(), a.value.as_ref().to_owned()))
        .collect()
}

fn parse_slice_info(xml: &str) -> SliceInfo {
    use quick_xml::events::Event;
    let mut info = SliceInfo::default();
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut plate: Option<PlateSummary> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == "plate" => {
                plate = Some(PlateSummary::default());
                info.trays.push(vec![]);
            }
            Ok(Event::End(e)) if e.name().as_ref() == "plate" => {
                if let Some(p) = plate.take() {
                    info.plates.push(p);
                }
            }
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                let a = attrs(&e);
                match (e.name().as_ref(), plate.as_mut()) {
                    ("header_item", _)
                        if a.get("key").map(String::as_str) == Some("X-BBL-Client-Version") =>
                    {
                        info.client_version = a.get("value").cloned();
                    }
                    ("metadata", Some(p)) => {
                        let value = a.get("value").cloned().unwrap_or_default();
                        match a.get("key").map(String::as_str) {
                            Some("index") => p.index = value.parse().unwrap_or(0),
                            Some("prediction") => p.print_time_secs = value.parse().ok(),
                            Some("weight") => p.weight_g = value.parse().ok(),
                            Some("printer_model_id") if info.printer_model_id.is_none() => {
                                info.printer_model_id = Some(value).filter(|v| !v.is_empty());
                            }
                            Some("nozzle_diameters") if info.nozzle.is_none() => {
                                info.nozzle =
                                    value.split(',').next().and_then(|v| v.trim().parse().ok());
                            }
                            _ => {}
                        }
                    }
                    ("filament", Some(p)) => {
                        let id: u32 = a.get("id").and_then(|v| v.parse().ok()).unwrap_or(1);
                        if let (Some(t), Some(trays)) = (
                            a.get("tray_info_idx").filter(|v| !v.is_empty()),
                            info.trays.last_mut(),
                        ) {
                            trays.push((id.saturating_sub(1), t.clone()));
                        }
                        p.tools.push(ToolUsage {
                            index: id.saturating_sub(1),
                            material: a.get("type").cloned().filter(|v| !v.is_empty()),
                            colour: a.get("color").and_then(|c| colour(c)),
                            grams: a.get("used_g").and_then(|v| v.parse().ok()),
                            mm: a
                                .get("used_m")
                                .and_then(|v| v.parse::<f64>().ok())
                                .map(|m| m * 1000.0),
                            ..Default::default()
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_settings_from_the_config_block() {
        let read = |text: &str| {
            let mut scan = Scan::default();
            scan.feed(text, false);
            settings_from_kv(&scan.kv)
        };
        let orca = read(
            "; filament used [g] = 0.00, 12.5\n; filament_flow_ratio = 0.95,0.98\n\
             ; nozzle_diameter = 0.4\n; outer_wall_line_width = 0.42\n; line_width = 0.45\n",
        );
        assert_eq!(orca.outer_wall_line_width, Some(0.42));
        assert_eq!(orca.flow_ratio, Some(0.98));
        let percent = read("; nozzle_diameter = 0.4\n; outer_wall_line_width = 105%\n");
        assert!((percent.outer_wall_line_width.unwrap_or(0.0) - 0.42).abs() < 1e-9);
        let auto = read("; outer_wall_line_width = 0\n; line_width = 0.45\n");
        assert_eq!(auto.outer_wall_line_width, Some(0.45));
        let prusa = read(
            "; external perimeters extrusion width = 0.45mm\n; extrusion_multiplier = 1\n\
             ; external_perimeter_extrusion_width = 0\n",
        );
        assert_eq!(prusa.outer_wall_line_width, Some(0.45));
        assert_eq!(prusa.flow_ratio, Some(1.0));
        assert_eq!(
            read("G1 X0\n; line_width = 0.4\n"),
            SliceSettings::default()
        );
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("12m 37s"), Some(757));
        assert_eq!(parse_duration("1d 2h 3m 4s"), Some(93_784));
        assert_eq!(parse_duration("2h"), Some(7200));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("soon"), None);
    }

    #[test]
    fn spool_hints() {
        assert_eq!(
            spool_hint("Polymaker PolyLite PLA Grey (#12) - Spoolman"),
            Some(12)
        );
        assert_eq!(
            spool_hint("\"eSun PETG (#7) - Spoolman\""),
            None,
            "caller unquotes"
        );
        assert_eq!(
            spool_hint("Generic PLA (#12)"),
            None,
            "needs the Spoolman suffix"
        );
        assert_eq!(spool_hint("Generic ASA"), None);
    }

    #[test]
    fn formats() {
        assert_eq!(format_of("a.GCODE"), "gcode");
        assert_eq!(format_of("Cube.gcode.3mf"), "3mf");
        assert_eq!(format_of("x.bgcode"), "bgcode");
        assert_eq!(format_of("x.stl"), "stl");
        assert_eq!(format_of("readme.txt"), "other");
    }

    #[test]
    fn helpers() {
        assert_eq!(bed_size("0x0,120x0,120x120,0x120"), Some((120.0, 120.0)));
        assert_eq!(colour("#26a69aff").as_deref(), Some("#26A69A"));
        assert_eq!(colour("\"\""), None);
        assert_eq!(split_list("\"A\";\"B\""), vec!["A", "B"]);
        assert_eq!(split_list("1.2, 3.4"), vec!["1.2", "3.4"]);
    }
}

#[cfg(test)]
mod part_tests {
    use super::part_bounds_from;

    #[test]
    fn the_part_comes_from_its_labelled_objects() {
        let g = "EXCLUDE_OBJECT_DEFINE NAME=a CENTER=125,125 POLYGON=[[100,110],[150,110],[150,140],[100,140]]\n\
                 G1 X0 Y0 E5\n";
        let b = part_bounds_from(g.as_bytes()).unwrap();
        assert_eq!(
            (b.min_x, b.min_y, b.max_x, b.max_y),
            (100.0, 110.0, 150.0, 140.0)
        );
        assert_eq!(b.center(), (125.0, 125.0));
        assert!(!b.fits(120.0, 120.0));
        assert!(b.fits(250.0, 250.0));
    }

    #[test]
    fn without_labels_the_extruding_moves_count_travel_does_not() {
        let g = "G90\nM83\nG0 X5 Y5\nG1 X200 Y200 F9000\nG1 X20 Y30\nG1 X40 Y30 E1.2 ; wall\n\
                 G1 X40 Y60 E0.8\nG1 E-0.8\nG1 X100 Y100\n";
        let b = part_bounds_from(g.as_bytes()).unwrap();
        assert_eq!(
            (b.min_x, b.min_y, b.max_x, b.max_y),
            (20.0, 30.0, 40.0, 60.0)
        );
        assert_eq!((b.width(), b.depth()), (20.0, 30.0));
        assert!(part_bounds_from("G28\nG1 X10 Y10\n".as_bytes()).is_none());
    }
}
