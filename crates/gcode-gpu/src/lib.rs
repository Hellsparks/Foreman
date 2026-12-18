//! G-code to a compact toolpath a GPU draws as it is.
//!
//! [`parse`] reads a whole G-code file once and keeps one [`Move`] per G0–G3 move.
//! An arc stays one move (start, end and the signed angle it sweeps), so a file
//! sliced with arc fitting stays as small as its G-code. [`encode`] lays the moves
//! out as fixed 40-byte records in three blocks (extrusion lines, extrusion arcs,
//! travels) after a small JSON header, so a browser can hand each block to WebGL
//! without touching it. The format is in `README.md`.

mod encode;
mod feature;
mod number;
mod parser;

pub use encode::{encode, MAGIC, RECORD_BYTES, VERSION};
pub use feature::Feature;
pub use parser::parse;

/// Bit in [`Move::kind`] for a move that doesn't extrude.
pub const KIND_TRAVEL: u8 = 0x10;
/// Low four bits of [`Move::kind`]: the [`Feature`].
pub const KIND_FEATURE: u8 = 0x0f;

/// One G0–G3 move.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Move {
    /// Nozzle position before the move, in mm (Z is the nozzle height).
    pub start: [f32; 3],
    /// Nozzle position after it.
    pub end: [f32; 3],
    /// For an arc, the angle it sweeps around its centre in the XY plane, in
    /// radians: positive counter-clockwise (G3), negative clockwise (G2). Zero for a
    /// straight move. Never more than a quarter turn: longer arcs are split, so the
    /// centre always follows from start, end and sweep.
    pub sweep: f32,
    /// Byte offset in the file where the move's line starts. A printer that has read
    /// past it has printed the move.
    pub file_pos: u32,
    /// Extrusion width in µm (0 for a travel).
    pub width: u16,
    /// Layer height in µm (0 for a travel).
    pub height: u16,
    /// Feed rate in mm/s.
    pub feed: u16,
    /// Tool (extruder or filament slot) the move prints with.
    pub tool: u8,
    /// [`Feature`] in the low four bits, [`KIND_TRAVEL`] for a travel.
    pub kind: u8,
}

impl Move {
    pub fn is_travel(&self) -> bool {
        self.kind & KIND_TRAVEL != 0
    }

    pub fn is_arc(&self) -> bool {
        self.sweep != 0.0
    }
}

/// A parsed file.
#[derive(Clone, Debug, Default)]
pub struct Toolpath {
    /// Every move, in file order.
    pub moves: Vec<Move>,
    /// Heights that have extrusions on them, lowest first.
    pub layers: Vec<f32>,
    /// Box around every extrusion (all zero when there is none).
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Slowest and fastest extrusion, in mm/s.
    pub feed_range: [u16; 2],
    /// Filament colours from the slicer's settings block, as `#rrggbb`, by tool.
    pub tool_colours: Vec<String>,
    /// Highest tool number used, plus one.
    pub tools: u8,
    /// Size of the file, in bytes.
    pub file_size: u64,
    /// G2/G3 lines read (before long ones were split).
    pub arc_lines: u32,
}
