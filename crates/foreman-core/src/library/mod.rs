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

/// A Library thumbnail URL for plate `plate` of a multi-plate file (that plate's own
/// picture); plate 1 / none is the file's own thumbnail as it is.
pub fn plate_thumb_url(url: Option<String>, plate: Option<u32>) -> Option<String> {
    match plate.filter(|n| *n > 1) {
        Some(n) => url.map(|u| format!("{u}{}plate={n}", if u.contains('?') { '&' } else { '?' })),
        None => url,
    }
}

#[cfg(test)]
mod tests {
    use super::plate_thumb_url;

    #[test]
    fn a_plate_thumbnail_asks_for_that_plate() {
        let u = || Some("/api/library/files/7/thumb?v=ab".to_owned());
        assert_eq!(
            plate_thumb_url(u(), Some(3)).as_deref(),
            Some("/api/library/files/7/thumb?v=ab&plate=3")
        );
        assert_eq!(plate_thumb_url(u(), Some(1)), u());
        assert_eq!(plate_thumb_url(u(), None), u());
        assert_eq!(plate_thumb_url(None, Some(3)), None);
    }
}
