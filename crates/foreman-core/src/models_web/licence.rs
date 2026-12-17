//! Licence codes → name, one-line summary and what they allow (doc 24 decision 8).
//!
//! Licence is data, not a popup: the card shows the code, the detail shows this, the
//! Library file keeps it. What the uploader declared is what we show; the site page is
//! the authority (the UI says so).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelLicence")]
pub struct Licence {
    /// Normalised code: `CC0`, `CC-BY`, `CC-BY-NC-SA`, `SDFL`, or the site's text.
    pub code: String,
    pub name: String,
    /// One plain-English line.
    pub summary: String,
    /// `None` = unknown licence: the UI says "check the site".
    pub share: Option<bool>,
    pub remix: Option<bool>,
    pub commercial: Option<bool>,
    pub attribution: Option<bool>,
    pub url: Option<String>,
}

impl Licence {
    /// Non-commercial (W9 warns when such a file goes into a Project or an order).
    pub fn is_non_commercial(&self) -> bool {
        self.commercial == Some(false)
    }
}

/// Map whatever a site calls a licence to a [`Licence`].
///
/// MakerWorld: `CC0`, `BY`, `BY-SA`, `BY-ND`, `BY-NC`, `BY-NC-SA`, `BY-NC-ND`,
/// `Standard Digital File License`. Printables abbreviations: `CC-BY-SA`, `CC0`,
/// `CC-BY-NC-SA`, `GNU-GPL`, … Anything else is kept verbatim with unknown flags.
pub fn lookup(raw: &str) -> Option<Licence> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let up = raw.to_ascii_uppercase().replace([' ', '_'], "-");
    if up.contains("STANDARD-DIGITAL-FILE") || up == "SDFL" {
        return Some(Licence {
            code: "SDFL".into(),
            name: "Standard Digital File License".into(),
            summary: "Personal use only: no sharing, no remixes, no selling prints.".into(),
            share: Some(false),
            remix: Some(false),
            commercial: Some(false),
            attribution: None,
            // MakerWorld sends the full text with the model (`licenseDescriptionInfo`).
            url: None,
        });
    }
    let cc = up
        .trim_start_matches("CREATIVE-COMMONS-")
        .trim_start_matches("CC-")
        .trim_start_matches("CC");
    let cc = cc.trim_start_matches('-');
    if up == "CC0" || up.starts_with("CC0") || up.contains("PUBLIC-DOMAIN") || cc == "0" {
        return Some(Licence {
            code: "CC0".into(),
            name: "CC0 (public domain)".into(),
            summary: "No rights reserved: use it for anything.".into(),
            share: Some(true),
            remix: Some(true),
            commercial: Some(true),
            attribution: Some(false),
            url: Some("https://creativecommons.org/publicdomain/zero/1.0/".into()),
        });
    }
    let parts: Vec<&str> = cc.split('-').filter(|p| !p.is_empty()).collect();
    if parts.first() == Some(&"BY")
        && parts
            .iter()
            .all(|p| ["BY", "NC", "SA", "ND", "4.0", "3.0"].contains(p))
    {
        let nc = parts.contains(&"NC");
        let nd = parts.contains(&"ND");
        let sa = parts.contains(&"SA");
        let mut words = vec!["Attribution"];
        if nc {
            words.push("NonCommercial");
        }
        if sa {
            words.push("ShareAlike");
        }
        if nd {
            words.push("NoDerivatives");
        }
        let code = {
            let mut c = String::from("CC-BY");
            if nc {
                c.push_str("-NC");
            }
            if sa {
                c.push_str("-SA");
            }
            if nd {
                c.push_str("-ND");
            }
            c
        };
        let mut summary = String::from("Credit the designer");
        summary.push_str(if nc {
            "; no commercial use"
        } else {
            "; commercial use OK"
        });
        if nd {
            summary.push_str("; no remixes");
        } else if sa {
            summary.push_str("; remixes under the same licence");
        }
        summary.push('.');
        let slug = code.trim_start_matches("CC-").to_ascii_lowercase();
        return Some(Licence {
            name: format!("CC {}", words.join("-")),
            summary,
            share: Some(true),
            remix: Some(!nd),
            commercial: Some(!nc),
            attribution: Some(true),
            url: Some(format!("https://creativecommons.org/licenses/{slug}/4.0/")),
            code,
        });
    }
    if up.contains("GPL") {
        return Some(Licence {
            code: raw.into(),
            name: raw.into(),
            summary: "Open licence: share and remix under the same terms.".into(),
            share: Some(true),
            remix: Some(true),
            commercial: Some(true),
            attribution: Some(true),
            url: None,
        });
    }
    Some(Licence {
        code: raw.into(),
        name: raw.into(),
        summary: "Check the licence on the site.".into(),
        share: None,
        remix: None,
        commercial: None,
        attribution: None,
        url: None,
    })
}

/// "Commercial use OK" filter shortcut (W2), as MakerWorld licence filter values.
pub const MAKERWORLD_COMMERCIAL_OK: [&str; 4] = ["CC0", "BY", "BY-SA", "BY-ND"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makerworld_codes() {
        let l = lookup("BY-NC-SA").expect("licence");
        assert_eq!(l.code, "CC-BY-NC-SA");
        assert_eq!(l.commercial, Some(false));
        assert_eq!(l.remix, Some(true));
        assert!(l.is_non_commercial());
        assert_eq!(
            l.url.as_deref(),
            Some("https://creativecommons.org/licenses/by-nc-sa/4.0/")
        );
        let s = lookup("Standard Digital File License").expect("sdfl");
        assert_eq!((s.code.as_str(), s.share), ("SDFL", Some(false)));
        assert_eq!(lookup("CC0").map(|l| l.commercial), Some(Some(true)));
        assert_eq!(lookup("BY-ND").map(|l| l.remix), Some(Some(false)));
    }

    #[test]
    fn printables_codes() {
        assert_eq!(lookup("CC-BY-SA").map(|l| l.code), Some("CC-BY-SA".into()));
        assert_eq!(
            lookup("CC-BY-NC-ND").map(|l| l.commercial),
            Some(Some(false))
        );
        assert_eq!(lookup("cc0").map(|l| l.code), Some("CC0".into()));
        let odd = lookup("Some Custom Licence").expect("kept");
        assert_eq!(
            (odd.code.as_str(), odd.commercial),
            ("Some Custom Licence", None)
        );
        assert!(lookup("  ").is_none());
    }
}
