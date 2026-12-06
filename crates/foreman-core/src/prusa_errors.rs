//! Prusa error and dialog codes (Buddy firmware: MINI, MK4, MK3.5, XL, Core One…).
//!
//! A Prusa printer sends some dialogs over Connect as a code only, with no title
//! or text (MK4-emu, 2026-12-06: `13805`, buttons Change / Ok / Abort). The text
//! comes from Prusa's own list, vendored with attribution in
//! `assets/prusa-error-codes/` (GPL v3, see its NOTICE.md) and compiled in.
//!
//! Codes are `XXYZZ`: `XX` the printer, `Y` the category, `ZZ` the error. The list
//! stores `XX` literally and names the firmware flavours an entry applies to.

use std::sync::OnceLock;

use yaml_rust2::{Yaml, YamlLoader};

const YAML: &str = include_str!("../assets/prusa-error-codes/buddy-error-codes.yaml");

/// Printer prefix (decimal of upstream's `prusaerrors/shared/codes.py` `Printer`
/// ids) → the firmware flavour the YAML's `printers` lists use. MK4 firmware also
/// runs on the MK4S, MK3.9 and MK3.9S; MK3.5 firmware on the MK3.5S.
const PRINTER_FLAVOURS: &[(&str, &str)] = &[
    ("12", "MINI"),
    ("13", "MK4"),
    ("16", "iX"),
    ("17", "XL"),
    ("21", "MK4"),
    ("23", "MK3.5"),
    ("26", "MK4"),
    ("27", "MK4"),
    ("28", "MK3.5"),
    ("31", "COREONE"),
    ("35", "COREONEL"),
    ("36", "COREONE_INDX"),
    ("37", "COREONEL_INDX"),
];

/// What Prusa's list says about a code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrusaError {
    /// Prusa's identifier, e.g. `PRINT_PREVIEW_WRONG_FILAMENT`.
    pub id: String,
    pub title: String,
    /// printf placeholders (`%d`, `%.3f`) are shown as "…": the values aren't sent.
    pub text: String,
}

#[derive(Debug)]
struct Entry {
    /// The `YZZ` part.
    suffix: String,
    /// Empty: every Buddy printer.
    printers: Vec<String>,
    deprecated: bool,
    error: PrusaError,
}

fn entries() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| parse(YAML))
}

fn parse(src: &str) -> Vec<Entry> {
    let docs = match YamlLoader::load_from_str(src) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("prusa error codes: unreadable list: {e}");
            return vec![];
        }
    };
    let Some(list) = docs.first().and_then(|d| d["Errors"].as_vec()) else {
        return vec![];
    };
    list.iter()
        .filter_map(|e| {
            let s = |k: &str| e[k].as_str().map(str::to_owned);
            let code = s("code")?;
            let suffix = code.strip_prefix("XX")?.to_owned();
            Some(Entry {
                suffix,
                printers: e["printers"]
                    .as_vec()
                    .map(|v| {
                        v.iter()
                            .filter_map(Yaml::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                deprecated: e["deprecated"].as_bool().unwrap_or(false),
                error: PrusaError {
                    id: s("id").unwrap_or_default(),
                    title: s("title").unwrap_or_default(),
                    text: placeholders(&s("text").unwrap_or_default()),
                },
            })
        })
        .collect()
}

/// `%d`, `%.3f`, `%c`… → "…".
fn placeholders(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = String::new();
        while let Some(&n) = chars.peek() {
            if n.is_ascii_digit() || n == '.' || n == 'l' || n == '-' {
                spec.push(n);
                chars.next();
            } else {
                break;
            }
        }
        match chars.peek() {
            Some(&k) if "diufcsxX".contains(k) => {
                chars.next();
                out.push('…');
            }
            Some('%') => {
                chars.next();
                out.push('%');
            }
            _ => {
                out.push('%');
                out.push_str(&spec);
            }
        }
    }
    out
}

/// Prusa's title and text for a 5-digit code (`"13805"`), for the printer the
/// prefix names. None when the code is malformed or not in the list for it.
pub fn lookup(code: &str) -> Option<PrusaError> {
    let code = code.trim();
    if code.len() != 5 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (prefix, suffix) = code.split_at(2);
    let flavour = PRINTER_FLAVOURS
        .iter()
        .find(|(p, _)| *p == prefix)
        .map(|(_, f)| *f);
    let fits = |e: &&Entry| {
        e.suffix == suffix
            && (e.printers.is_empty() || flavour.is_some_and(|f| e.printers.iter().any(|p| p == f)))
    };
    // A current entry before a deprecated one; one naming this printer before a
    // general one.
    entries()
        .iter()
        .filter(fits)
        .min_by_key(|e| (e.deprecated, e.printers.is_empty()))
        .map(|e| e.error.clone())
}

/// Prusa's help page for a code.
pub fn help_url(code: &str) -> String {
    format!("https://help.prusa3d.com/en/{}", code.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_of_the_vendored_list_parses() {
        let n = YAML.matches("\n  - code:").count();
        assert!(n > 200, "{n}");
        assert_eq!(entries().len(), n);
        assert!(entries().iter().all(|e| e.suffix.len() == 3));
    }

    #[test]
    fn wrong_filament_on_mk4_and_mini() {
        let e = lookup("13805").expect("13805");
        assert_eq!(e.id, "PRINT_PREVIEW_WRONG_FILAMENT");
        assert_eq!(e.title, "Warning");
        assert_eq!(
            e.text,
            "A filament specified in the G-code is either not loaded or wrong type."
        );
        // The MINI has its own wording for the same dialog.
        assert_eq!(
            lookup("12805").map(|e| e.text),
            Some("This G-code was set up for another filament type.".to_owned())
        );
        // MK4S (26) runs MK4 firmware.
        assert_eq!(lookup("26805"), lookup("13805"));
    }

    #[test]
    fn unknown_or_malformed_codes_have_no_text() {
        assert_eq!(lookup("13999"), None);
        assert_eq!(lookup("1380"), None);
        assert_eq!(lookup("13a05"), None);
        assert_eq!(lookup(""), None);
        // An entry for other printers only doesn't apply (XX103 is XL only).
        assert_eq!(lookup("13103"), None);
        assert!(lookup("17103").is_some());
    }

    #[test]
    fn printf_placeholders_become_ellipses() {
        assert_eq!(
            placeholders("Dock %d off by %.3f mm (100%%)"),
            "Dock … off by … mm (100%)"
        );
        assert_eq!(placeholders("50% done"), "50% done");
        assert!(lookup("17103").is_some_and(|e| !e.text.contains('%')));
    }

    #[test]
    fn help_link() {
        assert_eq!(help_url("13805"), "https://help.prusa3d.com/en/13805");
    }
}
