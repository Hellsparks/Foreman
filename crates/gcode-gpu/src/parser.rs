//! The G-code reader: one pass over the bytes, a [`Move`] per G0–G3.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::feature::Feature;
use crate::number;
use crate::{Move, Toolpath, KIND_TRAVEL};

/// Width when the file names none and it can't be worked out from the extrusion.
const DEFAULT_WIDTH: f64 = 0.45;
const DEFAULT_HEIGHT: f64 = 0.2;
const DEFAULT_FILAMENT: f64 = 1.75;
/// Heights closer than this are one layer.
const LAYER_EPS: f32 = 0.002;

/// Reads a whole G-code file. Never fails: lines it doesn't understand are skipped.
pub fn parse(src: &[u8]) -> Toolpath {
    let mut p = Parser::new();
    let mut pos = 0usize;
    while pos < src.len() {
        let end = src[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(src.len(), |n| pos + n);
        p.line(&src[pos..end], pos as u32);
        pos = end + 1;
    }
    p.finish(src.len() as u64)
}

struct Parser {
    out: Toolpath,
    /// Position in mm.
    x: f64,
    y: f64,
    z: f64,
    e: f64,
    feed: f64,
    absolute: bool,
    absolute_e: bool,
    /// 25.4 after G20.
    unit: f64,
    tool: u8,
    feature: Feature,
    /// From `;WIDTH:` / `; LINE_WIDTH:`; None works it out from E.
    width: Option<f64>,
    /// From `;HEIGHT:` / `; LAYER_HEIGHT:`; None uses the step between layers.
    height: Option<f64>,
    filament: f64,
    /// Height of the last layer that had an extrusion, and of the one below it.
    layer_z: f64,
    below_z: f64,
    feed_min: f64,
    feed_max: f64,
    any_extrusion: bool,
}

impl Parser {
    fn new() -> Parser {
        Parser {
            out: Toolpath::default(),
            x: 0.0,
            y: 0.0,
            z: 0.0,
            e: 0.0,
            feed: 0.0,
            absolute: true,
            absolute_e: true,
            unit: 1.0,
            tool: 0,
            feature: Feature::Unknown,
            width: None,
            height: None,
            filament: DEFAULT_FILAMENT,
            layer_z: 0.0,
            below_z: 0.0,
            feed_min: f64::MAX,
            feed_max: 0.0,
            any_extrusion: false,
        }
    }

    fn line(&mut self, raw: &[u8], file_pos: u32) {
        let line = trim_start(raw);
        match line.first() {
            Some(b';') => self.comment(&line[1..]),
            Some(b'G' | b'g') => self.g(line, file_pos),
            Some(b'M' | b'm') => self.m(line),
            Some(b'T' | b't') => {
                if let Some((n, len)) = number::read(&line[1..]) {
                    if trim_start(&line[1 + len..])
                        .first()
                        .is_none_or(|&b| b == b';')
                        && n >= 0.0
                    {
                        self.tool = (n as u32).min(255) as u8;
                    }
                }
            }
            _ => {}
        }
    }

    fn comment(&mut self, c: &[u8]) {
        let c = trim_start(c);
        // Only the few comments that matter: everything else is skipped quickly.
        let Ok(text) = std::str::from_utf8(c) else {
            return;
        };
        let text = text.trim_end();
        if let Some(rest) = strip(text, "TYPE:").or_else(|| strip(text, "FEATURE:")) {
            self.feature = Feature::from_name(rest);
        } else if let Some(rest) = strip(text, "WIDTH:").or_else(|| strip(text, "LINE_WIDTH:")) {
            self.width = rest
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|w| *w > 0.0 && *w < 5.0);
        } else if let Some(rest) = strip(text, "HEIGHT:").or_else(|| strip(text, "LAYER_HEIGHT:")) {
            self.height = rest
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|h| *h > 0.0 && *h < 5.0);
        } else if let Some(rest) =
            setting(text, "filament_colour").or_else(|| setting(text, "extruder_colour"))
        {
            if self.out.tool_colours.is_empty() || text.starts_with("filament_colour") {
                let colours: Vec<String> = rest.split([';', ',']).filter_map(colour).collect();
                if !colours.is_empty() {
                    self.out.tool_colours = colours;
                }
            }
        } else if let Some(rest) = setting(text, "filament_diameter") {
            if let Some(d) = rest
                .split([';', ','])
                .next()
                .and_then(|d| d.trim().parse::<f64>().ok())
            {
                if d > 0.5 && d < 5.0 {
                    self.filament = d;
                }
            }
        }
    }

    fn m(&mut self, line: &[u8]) {
        match code(&line[1..]) {
            Some(82) => self.absolute_e = true,
            Some(83) => self.absolute_e = false,
            _ => {}
        }
    }

    fn g(&mut self, line: &[u8], file_pos: u32) {
        let Some(n) = code(&line[1..]) else { return };
        match n {
            0..=3 => self.motion(n, line, file_pos),
            20 => self.unit = 25.4,
            21 => self.unit = 1.0,
            28 => {
                let w = Words::read(line);
                if !(w.x.is_some() || w.y.is_some() || w.z.is_some()) {
                    (self.x, self.y, self.z) = (0.0, 0.0, 0.0);
                } else {
                    if w.x.is_some() {
                        self.x = 0.0;
                    }
                    if w.y.is_some() {
                        self.y = 0.0;
                    }
                    if w.z.is_some() {
                        self.z = 0.0;
                    }
                }
            }
            90 => {
                self.absolute = true;
                self.absolute_e = true;
            }
            91 => {
                self.absolute = false;
                self.absolute_e = false;
            }
            92 => {
                let w = Words::read(line);
                if w.x.is_none() && w.y.is_none() && w.z.is_none() && w.e.is_none() {
                    (self.x, self.y, self.z, self.e) = (0.0, 0.0, 0.0, 0.0);
                }
                if let Some(v) = w.x {
                    self.x = v * self.unit;
                }
                if let Some(v) = w.y {
                    self.y = v * self.unit;
                }
                if let Some(v) = w.z {
                    self.z = v * self.unit;
                }
                if let Some(v) = w.e {
                    self.e = v * self.unit;
                }
            }
            _ => {}
        }
    }

    fn motion(&mut self, n: u32, line: &[u8], file_pos: u32) {
        let w = Words::read(line);
        let u = self.unit;
        let axis = |v: Option<f64>, cur: f64, abs: bool| match v {
            Some(v) if abs => v * u,
            Some(v) => cur + v * u,
            None => cur,
        };
        let (x0, y0, z0) = (self.x, self.y, self.z);
        let x1 = axis(w.x, x0, self.absolute);
        let y1 = axis(w.y, y0, self.absolute);
        let z1 = axis(w.z, z0, self.absolute);
        let e1 = axis(w.e, self.e, self.absolute_e);
        let de = e1 - self.e;
        if let Some(f) = w.f {
            if f > 0.0 {
                self.feed = f * u / 60.0;
            }
        }
        (self.x, self.y, self.z, self.e) = (x1, y1, z1, e1);

        // An arc's centre and signed sweep; a full circle starts and ends in one place.
        let (centre, sweep) = if n >= 2 {
            arc(n == 2, (x0, y0), (x1, y1), &w, u).unwrap_or(((0.0, 0.0), 0.0))
        } else {
            ((0.0, 0.0), 0.0)
        };
        let r = ((x0 - centre.0).powi(2) + (y0 - centre.1).powi(2)).sqrt();
        let flat = if sweep == 0.0 {
            ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt()
        } else {
            r * sweep.abs()
        };
        let length = flat.hypot(z1 - z0);
        if length < 1e-6 {
            return;
        }
        let extruding = de > 1e-9 && flat > 1e-6;
        if sweep != 0.0 {
            self.out.arc_lines += 1;
        }
        // Arcs go in pieces of a quarter turn at most.
        let pieces = if sweep == 0.0 {
            1
        } else {
            (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(1.0) as u32
        };

        let (width, height, kind) = if extruding {
            self.layer(z1);
            let height = self.height.unwrap_or_else(|| {
                let step = self.layer_z - self.below_z;
                if step > 0.01 && step < 2.0 {
                    step
                } else {
                    DEFAULT_HEIGHT
                }
            });
            let width = self.width.unwrap_or_else(|| {
                // The filament volume spread over the move as a flat bead.
                let area = PI * (self.filament / 2.0).powi(2);
                let w = de * area / (length.max(1e-6) * height);
                if w.is_finite() && w > 0.05 && w < 3.0 {
                    w
                } else {
                    DEFAULT_WIDTH
                }
            });
            self.feed_min = self.feed_min.min(self.feed);
            self.feed_max = self.feed_max.max(self.feed);
            self.grow([x0, y0, z0], [x1, y1, z1]);
            (width, height, self.feature as u8)
        } else {
            (0.0, 0.0, KIND_TRAVEL | self.feature as u8)
        };

        let base = Move {
            start: [0.0; 3],
            end: [0.0; 3],
            sweep: 0.0,
            file_pos,
            width: (width * 1000.0).round().clamp(0.0, 65535.0) as u16,
            height: (height * 1000.0).round().clamp(0.0, 65535.0) as u16,
            feed: self.feed.round().clamp(0.0, 65535.0) as u16,
            tool: self.tool,
            kind,
        };
        self.out.tools = self.out.tools.max(self.tool.saturating_add(1));
        if sweep == 0.0 {
            self.out.moves.push(Move {
                start: f3([x0, y0, z0]),
                end: f3([x1, y1, z1]),
                ..base
            });
            return;
        }
        // Split the arc at equal angles, Z rising evenly along it.
        let a0 = (y0 - centre.1).atan2(x0 - centre.0);
        let step = sweep / f64::from(pieces);
        let mut from = [x0, y0, z0];
        for k in 1..=pieces {
            let to = if k == pieces {
                [x1, y1, z1]
            } else {
                let a = a0 + step * f64::from(k);
                [
                    centre.0 + r * a.cos(),
                    centre.1 + r * a.sin(),
                    z0 + (z1 - z0) * f64::from(k) / f64::from(pieces),
                ]
            };
            self.out.moves.push(Move {
                start: f3(from),
                end: f3(to),
                sweep: step as f32,
                ..base
            });
            if extruding {
                self.grow_arc_piece(
                    centre,
                    r,
                    a0 + step * f64::from(k - 1),
                    step,
                    from[2],
                    to[2],
                );
            }
            from = to;
        }
    }

    /// Notes a new layer when an extrusion goes to a new height.
    fn layer(&mut self, z: f64) {
        if self.any_extrusion && (z - self.layer_z).abs() <= f64::from(LAYER_EPS) {
            return;
        }
        if self.any_extrusion && z > self.layer_z {
            self.below_z = self.layer_z;
        }
        self.layer_z = z;
        self.out.layers.push(z as f32);
    }

    fn grow(&mut self, a: [f64; 3], b: [f64; 3]) {
        if !self.any_extrusion {
            self.out.min = f3(a);
            self.out.max = f3(a);
            self.any_extrusion = true;
        }
        self.include(a);
        self.include(b);
    }

    fn include(&mut self, p: [f64; 3]) {
        for ((lo, hi), v) in self
            .out
            .min
            .iter_mut()
            .zip(self.out.max.iter_mut())
            .zip(f3(p))
        {
            *lo = lo.min(v);
            *hi = hi.max(v);
        }
    }

    /// Takes in the arc's bulge too (its ends are already in): the quarter-turn
    /// points it passes.
    fn grow_arc_piece(&mut self, c: (f64, f64), r: f64, from: f64, sweep: f64, z0: f64, z1: f64) {
        let (lo, hi) = if sweep > 0.0 {
            (from, from + sweep)
        } else {
            (from + sweep, from)
        };
        let mut q = (lo / FRAC_PI_2).ceil() * FRAC_PI_2;
        while q < hi {
            self.include([c.0 + r * q.cos(), c.1 + r * q.sin(), z0.min(z1)]);
            q += FRAC_PI_2;
        }
    }

    fn finish(mut self, file_size: u64) -> Toolpath {
        let mut layers = std::mem::take(&mut self.out.layers);
        layers.sort_by(f32::total_cmp);
        layers.dedup_by(|a, b| (*a - *b).abs() <= LAYER_EPS);
        self.out.layers = layers;
        self.out.file_size = file_size;
        self.out.feed_range = if self.any_extrusion {
            [
                self.feed_min.round().clamp(0.0, 65535.0) as u16,
                self.feed_max.round().clamp(0.0, 65535.0) as u16,
            ]
        } else {
            [0, 0]
        };
        self.out
    }
}

/// The arc's centre and signed sweep (G2 = clockwise = negative). None when the
/// words don't make an arc; the move is then drawn straight.
fn arc(cw: bool, p: (f64, f64), q: (f64, f64), w: &Words, u: f64) -> Option<((f64, f64), f64)> {
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let centre = if let Some(r) = w.r {
        // R form: of the two circles through both ends, R > 0 takes the shorter arc.
        let r = r * u;
        let d2 = dx * dx + dy * dy;
        if d2 < 1e-12 {
            return None;
        }
        let h2 = r * r - d2 / 4.0;
        let mut h = if h2 > 0.0 { (h2 / d2).sqrt() } else { 0.0 };
        // The short way round has the centre on the left of the chord going
        // counter-clockwise, on the right going clockwise; R < 0 asks for the long way.
        if cw == (r > 0.0) {
            h = -h;
        }
        // Centre = midpoint + h × the chord turned a quarter left.
        (p.0 + dx / 2.0 - dy * h, p.1 + dy / 2.0 + dx * h)
    } else {
        let (i, j) = (w.i.unwrap_or(0.0) * u, w.j.unwrap_or(0.0) * u);
        if i.abs() < 1e-12 && j.abs() < 1e-12 {
            return None;
        }
        (p.0 + i, p.1 + j)
    };
    let a0 = (p.1 - centre.1).atan2(p.0 - centre.0);
    let a1 = (q.1 - centre.1).atan2(q.0 - centre.0);
    let full = dx.abs() < 1e-6 && dy.abs() < 1e-6;
    let mut sweep = a1 - a0;
    if cw {
        if sweep >= 0.0 || full {
            sweep -= TAU;
        }
        if full {
            sweep = -TAU;
        }
    } else {
        if sweep <= 0.0 || full {
            sweep += TAU;
        }
        if full {
            sweep = TAU;
        }
    }
    // A sweep that rounding left at ~0 is a straight move.
    if sweep.abs() < 1e-9 {
        return None;
    }
    Some((centre, sweep))
}

/// The words of a G0–G3/G28/G92 line that matter.
#[derive(Default)]
struct Words {
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    e: Option<f64>,
    f: Option<f64>,
    i: Option<f64>,
    j: Option<f64>,
    r: Option<f64>,
}

impl Words {
    fn read(line: &[u8]) -> Words {
        let mut w = Words::default();
        // Skip the command (`G1`) itself.
        let mut i = 1;
        while line
            .get(i)
            .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
        {
            i += 1;
        }
        while i < line.len() {
            let b = line[i];
            if b == b';' {
                break;
            }
            let letter = b.to_ascii_uppercase();
            if letter.is_ascii_alphabetic() {
                if let Some((v, n)) = number::read(&line[i + 1..]) {
                    match letter {
                        b'X' => w.x = Some(v),
                        b'Y' => w.y = Some(v),
                        b'Z' => w.z = Some(v),
                        b'E' => w.e = Some(v),
                        b'F' => w.f = Some(v),
                        b'I' => w.i = Some(v),
                        b'J' => w.j = Some(v),
                        b'R' => w.r = Some(v),
                        _ => {}
                    }
                    i += 1 + n;
                    continue;
                }
                // A bare axis letter (`G28 X`) still names the axis.
                match letter {
                    b'X' => w.x = Some(0.0),
                    b'Y' => w.y = Some(0.0),
                    b'Z' => w.z = Some(0.0),
                    _ => {}
                }
            }
            i += 1;
        }
        w
    }
}

/// The number right after a command letter (`1` of `G1`, `92` of `G92`), whole
/// numbers only: `G29.1` and `G1X5` both still work.
fn code(s: &[u8]) -> Option<u32> {
    let mut n: u32 = 0;
    let mut digits = 0;
    for &b in s {
        if !b.is_ascii_digit() {
            if b == b'.' && digits > 0 {
                // G29.1 and such: not one we handle.
                return None;
            }
            break;
        }
        n = n.saturating_mul(10).saturating_add(u32::from(b - b'0'));
        digits += 1;
    }
    (digits > 0).then_some(n)
}

fn trim_start(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|b| b.is_ascii_whitespace()).count();
    &s[n..]
}

/// `rest` of a `KEY:rest` comment, the key matched whole and case-sensitive.
fn strip<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.strip_prefix(key)
}

/// The value of a slicer setting comment, `key = value`.
fn setting<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(key)?.trim_start();
    Some(rest.strip_prefix('=')?.trim())
}

/// `#rgb`/`#rrggbb`/`#rrggbbaa` as `#rrggbb`.
fn colour(s: &str) -> Option<String> {
    let hex = s.trim().trim_matches('"').strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let full = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex[..6].to_string(),
        _ => return None,
    };
    Some(format!("#{}", full.to_ascii_lowercase()))
}

fn f3(p: [f64; 3]) -> [f32; 3] {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn run(text: &str) -> Toolpath {
        parse(text.as_bytes())
    }

    #[test]
    fn straight_moves_extrusions_and_travels() {
        let t = run("G90\nM82\nG1 Z0.2 F600\nG1 X10 Y0 E1 F1800\nG0 X20 Y5\nG1 X20 Y15 E2\n");
        // Z-only lift is a travel too.
        assert_eq!(t.moves.len(), 4);
        let m = t.moves[1];
        assert!(!m.is_travel() && !m.is_arc());
        assert_eq!(m.start, [0.0, 0.0, 0.2]);
        assert_eq!(m.end, [10.0, 0.0, 0.2]);
        assert_eq!(m.feed, 30);
        assert!(t.moves[2].is_travel());
        assert_eq!(t.layers, vec![0.2]);
        assert_eq!(t.min, [0.0, 0.0, 0.2]);
        assert_eq!(t.max, [20.0, 15.0, 0.2]);
    }

    #[test]
    fn file_positions_are_line_starts() {
        let text = "G1 Z0.2\nG1 X5 E1\n";
        let t = run(text);
        assert_eq!(t.moves[1].file_pos, 8);
        assert_eq!(t.file_size, text.len() as u64);
    }

    #[test]
    fn relative_moves_and_relative_e() {
        let t = run("G91\nG1 Z0.3\nG1 X5 E0.5\nG1 X5 E0.5\nG1 X5 E-1\n");
        assert_eq!(t.moves.len(), 4);
        assert_eq!(t.moves[2].end, [10.0, 0.0, 0.3]);
        assert!(!t.moves[2].is_travel());
        // The retracting move is a travel.
        assert!(t.moves[3].is_travel());
    }

    #[test]
    fn m83_with_absolute_xyz() {
        let t = run("G90\nM83\nG1 Z0.2\nG1 X5 E0.4\nG1 X10 E0.4\n");
        assert!(!t.moves[2].is_travel());
    }

    #[test]
    fn g92_resets_e() {
        let t = run("G1 Z0.2\nG1 X5 E10\nG92 E0\nG1 X10 E0.5\n");
        assert!(!t.moves[2].is_travel());
    }

    #[test]
    fn quarter_arc_ij_counter_clockwise() {
        // From (10,0) around the origin to (0,10).
        let t = run("G1 X10 Y0 Z0.2\nG3 X0 Y10 I-10 J0 E1\n");
        let a = t.moves[1];
        assert!(a.is_arc() && !a.is_travel());
        assert!(close(a.sweep, std::f32::consts::FRAC_PI_2));
        assert_eq!(a.end, [0.0, 10.0, 0.2]);
        // No quarter-turn point strictly inside (0°, 90°): the box is the ends.
        assert!(close(t.max[0], 10.0) && close(t.max[1], 10.0));
        assert_eq!(t.arc_lines, 1);
    }

    #[test]
    fn half_arc_clockwise_is_split_and_bulge_counts() {
        // (10,0) clockwise around the origin to (-10,0): through (0,-10).
        let t = run("G1 X10 Y0 Z0.2\nG2 X-10 Y0 I-10 J0 E1\n");
        let pieces: Vec<_> = t.moves.iter().filter(|m| m.is_arc()).collect();
        assert_eq!(pieces.len(), 2);
        for p in &pieces {
            assert!(close(p.sweep, -std::f32::consts::FRAC_PI_2));
        }
        assert!(close(pieces[0].end[0], 0.0) && close(pieces[0].end[1], -10.0));
        assert!(close(t.min[1], -10.0));
    }

    #[test]
    fn full_circle_is_four_quarters() {
        let t = run("G1 X10 Y0 Z0.2\nG3 X10 Y0 I-10 J0 E3\n");
        let pieces: Vec<_> = t.moves.iter().filter(|m| m.is_arc()).collect();
        assert_eq!(pieces.len(), 4);
        let total: f32 = pieces.iter().map(|m| m.sweep).sum();
        assert!(close(total, std::f32::consts::TAU));
        assert!(close(t.min[0], -10.0) && close(t.min[1], -10.0) && close(t.max[1], 10.0));
    }

    #[test]
    fn r_form_takes_the_short_way_for_positive_r() {
        // (0,0) to (10,0), R5: a half circle; G2 clockwise goes over the top (y > 0).
        let t = run("G1 Z0.2\nG2 X10 Y0 R5 E1\n");
        let pieces: Vec<_> = t.moves.iter().filter(|m| m.is_arc()).collect();
        assert_eq!(pieces.len(), 2);
        assert!(
            close(pieces[0].end[0], 5.0) && close(pieces[0].end[1], 5.0),
            "{:?}",
            pieces[0].end
        );
        // R larger: the short way is a shallow arc, under a quarter turn.
        let t = run("G1 Z0.2\nG3 X10 Y0 R10 E1\n");
        let a = t.moves[1];
        assert!(a.sweep > 0.0 && a.sweep < 1.1, "{}", a.sweep);
    }

    #[test]
    fn helix_arc_rises_evenly() {
        let t = run("G1 X10 Y0 Z1\nG3 X-10 Y0 Z2 I-10 J0\n");
        let pieces: Vec<_> = t.moves.iter().filter(|m| m.is_arc()).collect();
        assert_eq!(pieces.len(), 2);
        assert!(close(pieces[0].end[2], 1.5));
        assert!(pieces[0].is_travel());
    }

    #[test]
    fn features_widths_heights_and_tools() {
        let t = run(concat!(
            "; FEATURE: Outer wall\n; LINE_WIDTH: 0.42\n; LAYER_HEIGHT: 0.16\n",
            "G1 Z0.2\nG1 X5 E1\nT1\n;TYPE:Sparse infill\n;WIDTH:0.5\nG1 X10 E2\n",
            "; filament_colour = #FF0000;#00ff00\n"
        ));
        let (a, b) = (t.moves[1], t.moves[2]);
        assert_eq!(
            (a.width, a.height, a.kind, a.tool),
            (420, 160, Feature::OuterWall as u8, 0)
        );
        assert_eq!(
            (b.width, b.kind, b.tool),
            (500, Feature::SparseInfill as u8, 1)
        );
        assert_eq!(t.tools, 2);
        assert_eq!(t.tool_colours, vec!["#ff0000", "#00ff00"]);
    }

    #[test]
    fn width_from_extrusion_when_unnamed() {
        // 10 mm at 0.2 mm layers; E for a 0.4 mm bead: 0.4 × 0.2 × 10 / (π × 0.875²).
        let e = 0.4 * 0.2 * 10.0 / (PI * 0.875 * 0.875);
        let t = run(&format!("G1 Z0.2\nG1 X10 E{e:.6}\n"));
        assert_eq!(t.moves[1].width, 400);
    }

    #[test]
    fn inches_and_odd_lines() {
        let t =
            run("G20\nG1 Z0.01\nG1 X1 E0.1\nEXCLUDE_OBJECT_START NAME=a\nG29.1\nM107\nG1X2E0.2\n");
        assert!(close(t.moves[1].end[0], 25.4));
        assert!(close(t.moves[2].end[0], 50.8));
    }

    #[test]
    fn layers_are_sorted_and_unique() {
        let t = run("G1 Z0.2\nG1 X5 E1\nG1 Z0.6\nG1 Z0.4\nG1 X0 E2\nG1 Z0.2\nG1 X5 E3\n");
        assert_eq!(t.layers, vec![0.2, 0.4]);
    }
}
