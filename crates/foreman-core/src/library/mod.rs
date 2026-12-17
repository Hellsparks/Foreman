//! Library: file store, print-file parser and thumbnails (task 3.1).

pub mod embed;
pub mod gcode;
pub mod model;
pub mod parse;
pub mod slots;
pub mod stl;
pub mod store;
pub mod swatches;

pub use parse::{format_of, parse_path, Parsed};
pub use store::LibraryStore;
