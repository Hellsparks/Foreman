//! Orca version from the first line of `--help` (`OrcaSlicer-2.5.3:`).

use std::fmt;

/// major.minor.patch; pre-release suffixes ("2.5.0-beta") are dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl Version {
    /// "2.5.3", "2.5", "v2.5.0-beta2" → Version.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let core: String = s
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let mut it = core.split('.').filter(|p| !p.is_empty());
        let major = it.next()?.parse().ok()?;
        let minor = it.next().map_or(Some(0), |p| p.parse().ok())?;
        let patch = it.next().map_or(Some(0), |p| p.parse().ok())?;
        Some(Self(major, minor, patch))
    }
}

/// The version on the first line of Orca's `--help` (`OrcaSlicer-2.5.3:`).
/// Lines before it that aren't Orca's (Gtk messages) are skipped.
pub fn from_help(help: &str) -> Option<Version> {
    help.lines().find_map(|l| {
        let l = l.trim();
        let rest = l
            .strip_prefix("OrcaSlicer-")
            .or_else(|| l.strip_prefix("OrcaSlicer "))?;
        Version::parse(rest.trim_end_matches(':'))
    })
}
