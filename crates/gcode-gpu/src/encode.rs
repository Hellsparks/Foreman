//! The binary layout a renderer uploads as it is (see README.md).

use std::fmt::Write as _;

use crate::feature::Feature;
use crate::{Move, Toolpath};

pub const MAGIC: &[u8; 4] = b"GGPU";
pub const VERSION: u32 = 1;
/// Bytes per move record.
pub const RECORD_BYTES: usize = 40;

/// `GGPU`, version, header length (u32 LE each), the JSON header, zero padding to a
/// multiple of 8, then the records: extrusion lines, extrusion arcs, travels.
pub fn encode(t: &Toolpath) -> Vec<u8> {
    let (mut lines, mut arcs, mut travels) = (Vec::new(), Vec::new(), Vec::new());
    for m in &t.moves {
        if m.is_travel() {
            travels.push(m);
        } else if m.is_arc() {
            arcs.push(m);
        } else {
            lines.push(m);
        }
    }
    let header = header(t, lines.len(), arcs.len(), travels.len());
    let start = (12 + header.len()).div_ceil(8) * 8;
    let mut out = Vec::with_capacity(start + t.moves.len() * RECORD_BYTES);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    out.resize(start, 0);
    for m in lines.iter().chain(&arcs).chain(&travels) {
        record(&mut out, m);
    }
    out
}

fn record(out: &mut Vec<u8>, m: &Move) {
    for v in m
        .start
        .iter()
        .chain(&m.end)
        .chain(std::iter::once(&m.sweep))
    {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&m.file_pos.to_le_bytes());
    out.extend_from_slice(&m.width.to_le_bytes());
    out.extend_from_slice(&m.height.to_le_bytes());
    out.extend_from_slice(&m.feed.to_le_bytes());
    out.push(m.tool);
    out.push(m.kind);
}

fn header(t: &Toolpath, lines: usize, arcs: usize, travels: usize) -> String {
    let num = |v: f32| {
        if v.is_finite() {
            format!("{v}")
        } else {
            "0".into()
        }
    };
    let list = |vs: &[f32]| vs.iter().map(|v| num(*v)).collect::<Vec<_>>().join(",");
    let strings = |vs: &[&str]| {
        vs.iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(",")
    };
    let colours: Vec<&str> = t.tool_colours.iter().map(String::as_str).collect();
    let mut h = String::new();
    let _ = write!(
        h,
        concat!(
            "{{\"version\":{},\"record_bytes\":{},\"lines\":{},\"arcs\":{},\"travels\":{},",
            "\"file_size\":{},\"arc_lines\":{},\"min\":[{}],\"max\":[{}],\"feed_range\":[{},{}],",
            "\"tools\":{},\"tool_colours\":[{}],\"features\":[{}],\"layers\":[{}]}}"
        ),
        VERSION,
        RECORD_BYTES,
        lines,
        arcs,
        travels,
        t.file_size,
        t.arc_lines,
        list(&t.min),
        list(&t.max),
        t.feed_range[0],
        t.feed_range[1],
        t.tools,
        strings(&colours),
        strings(&Feature::NAMES),
        list(&t.layers),
    );
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn layout() {
        let t = parse(
            b"; filament_colour = #ff0000\nG1 Z0.2\nG1 X10 E1 F1200\nG3 X0 Y10 I-5 J5 E2\nG0 X50\n",
        );
        let b = encode(&t);
        assert_eq!(&b[..4], MAGIC);
        let len = u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as usize;
        let header = std::str::from_utf8(&b[12..12 + len]).unwrap_or_default();
        assert!(
            header.contains("\"lines\":1,\"arcs\":2,\"travels\":2"),
            "{header}"
        );
        assert!(
            header.contains("\"tool_colours\":[\"#ff0000\"]"),
            "{header}"
        );
        let start = (12 + len).div_ceil(8) * 8;
        assert_eq!(b.len(), start + 5 * RECORD_BYTES);
        // First record: the line from (0,0,0.2) to (10,0,0.2).
        let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        assert_eq!([f(start), f(start + 12), f(start + 20)], [0.0, 10.0, 0.2]);
        assert_eq!(u16::from_le_bytes([b[start + 36], b[start + 37]]), 20);
    }
}
