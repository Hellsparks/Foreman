//! Filament identity and usage per printer (doc 11), and the printer host's own
//! spool plugin (OctoPrint-Spoolman and older inventory plugins).
//!
//! - [`FilamentCaps`]: what's loaded (`identity`) and who reports what was used
//!   (`usage`), declared honestly per printer.
//! - [`HostSpoolPlugin`]: what a driver read from the host (plugin kind, its
//!   Spoolman URL, the spool selected per tool). The server decides with
//!   [`classify`] whether that URL is this Foreman's Spoolman API.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::domain::FirmwareKind;

/// What's loaded: how the printer knows which spool sits in a slot (doc 11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FilamentIdentity {
    /// The printer reports a unique spool id (Bambu RFID).
    Rfid,
    /// The printer reports material + colour, no id (Bambu third-party spools).
    Reported,
    /// The printer reports nothing; the spool is assigned in Foreman (or in the
    /// host's own spool selection: Moonraker active spool, OctoPrint-Spoolman).
    Assigned,
    #[default]
    None,
}

/// Who reports how much was used: exactly one reporter per job (doc 11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FilamentUsage {
    /// The host reports usage to this Foreman's Spoolman itself; Foreman never deducts.
    HostLive,
    /// Foreman streams the G-code and counts extrusion.
    ForemanStream,
    /// Foreman deducts the file's per-tool estimate × progress.
    ForemanProgress,
    /// Deduct once at the end.
    EndOnly,
    /// Tracking off.
    #[default]
    None,
}

impl FilamentUsage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HostLive => "host_live",
            Self::ForemanStream => "foreman_stream",
            Self::ForemanProgress => "foreman_progress",
            Self::EndOnly => "end_only",
            Self::None => "none",
        }
    }
}

/// `filament.identity` + `filament.usage` for one printer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FilamentCaps {
    pub identity: FilamentIdentity,
    pub usage: FilamentUsage,
}

/// A spool plugin on the printer host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HostSpoolPluginKind {
    /// mdziekon/octoprint-spoolman: reports usage to a Spoolman server.
    Spoolman,
    /// OllisGit's OctoPrint-SpoolManager: its own inventory.
    SpoolManager,
    /// OctoPrint-FilamentManager: its own inventory.
    FilamentManager,
}

impl HostSpoolPluginKind {
    /// The OctoPrint plugin identifier (its key under `/api/settings` `plugins`).
    pub fn octoprint_key(self) -> &'static str {
        match self {
            Self::Spoolman => "Spoolman",
            Self::SpoolManager => "SpoolManager",
            Self::FilamentManager => "filamentmanager",
        }
    }

    pub fn from_octoprint_key(key: &str) -> Option<Self> {
        [Self::Spoolman, Self::SpoolManager, Self::FilamentManager]
            .into_iter()
            .find(|k| k.octoprint_key().eq_ignore_ascii_case(key))
    }

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Spoolman => "OctoPrint-Spoolman",
            Self::SpoolManager => "OctoPrint-SpoolManager",
            Self::FilamentManager => "OctoPrint-FilamentManager",
        }
    }

    /// Keeps its own inventory that Foreman can't sync.
    pub fn is_legacy(self) -> bool {
        self != Self::Spoolman
    }
}

/// The spool a host plugin has selected for one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ToolSpool {
    pub tool: u32,
    #[ts(type = "number")]
    pub spool_id: i64,
}

/// What a driver read about one spool plugin on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HostSpoolPlugin {
    pub kind: HostSpoolPluginKind,
    /// The Spoolman server it reports to (OctoPrint-Spoolman's `spoolmanUrl`).
    pub url: Option<String>,
    /// Spools selected per tool in the plugin.
    pub selected: Vec<ToolSpool>,
}

/// Where the host's Spoolman plugin reports filament use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum HostSpoolLink {
    /// No OctoPrint-Spoolman plugin.
    NoPlugin,
    /// Installed, but no Spoolman URL set.
    Unset,
    /// Pointed at this Foreman's Spoolman API: the host reports usage (`host_live`).
    Foreman,
    /// Pointed at another Spoolman server.
    Elsewhere { url: String },
}

/// The host's spool plugins, classified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HostSpoolState {
    pub link: HostSpoolLink,
    /// Plugins with their own inventory Foreman can't sync (display names).
    pub legacy: Vec<String>,
}

impl HostSpoolState {
    pub fn reports_to_foreman(&self) -> bool {
        self.link == HostSpoolLink::Foreman
    }
}

/// This Foreman's Spoolman API address: its port and the host names / IPs a
/// printer host may use to reach it.
#[derive(Debug, Clone, Default)]
pub struct OwnSpoolman {
    pub port: u16,
    /// Lower-case host names and IPs of this machine (no loopback: `localhost`
    /// on the printer host means the printer host).
    pub hosts: Vec<String>,
}

impl OwnSpoolman {
    /// `url` is this Foreman's Spoolman API (same port, one of our hosts).
    pub fn is_ours(&self, url: &str) -> bool {
        let raw = url.trim();
        let with_scheme = if raw.contains("://") {
            raw.to_owned()
        } else {
            format!("http://{raw}")
        };
        let Ok(u) = url::Url::parse(&with_scheme) else {
            return false;
        };
        let Some(host) = u.host_str() else {
            return false;
        };
        let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
        u.port_or_known_default() == Some(self.port)
            && self
                .hosts
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&host) || strip_local(h) == strip_local(&host))
    }

    /// The URL to tell users to point the plugin at (first host).
    pub fn suggested_url(&self) -> String {
        let host = self
            .hosts
            .first()
            .map(String::as_str)
            .unwrap_or("<this host>");
        format!("http://{host}:{}", self.port)
    }
}

/// `name.local` and `name` are the same machine.
fn strip_local(h: &str) -> &str {
    h.strip_suffix(".local").unwrap_or(h)
}

/// Classify the plugins a driver found against this Foreman's Spoolman.
pub fn classify(plugins: &[HostSpoolPlugin], own: &OwnSpoolman) -> HostSpoolState {
    let link = match plugins
        .iter()
        .find(|p| p.kind == HostSpoolPluginKind::Spoolman)
    {
        None => HostSpoolLink::NoPlugin,
        Some(p) => match p.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            None => HostSpoolLink::Unset,
            Some(u) if own.is_ours(u) => HostSpoolLink::Foreman,
            Some(u) => HostSpoolLink::Elsewhere { url: u.to_owned() },
        },
    };
    let legacy = plugins
        .iter()
        .filter(|p| p.kind.is_legacy())
        .map(|p| p.kind.label().to_owned())
        .collect();
    HostSpoolState { link, legacy }
}

/// `filament.identity` / `filament.usage` for a printer (doc 11).
///
/// `host_reports`: the host reports usage to this Foreman's Spoolman itself
/// (Moonraker `[spoolman]` connected, OctoPrint-Spoolman pointed at Foreman).
/// `tracking`: filament tracking is on.
pub fn filament_caps(firmware: &FirmwareKind, host_reports: bool, tracking: bool) -> FilamentCaps {
    let identity = match firmware {
        FirmwareKind::Bambu => FilamentIdentity::Reported,
        _ => FilamentIdentity::Assigned,
    };
    let usage = if !tracking {
        FilamentUsage::None
    } else if host_reports && matches!(firmware, FirmwareKind::Moonraker | FirmwareKind::Octoprint)
    {
        FilamentUsage::HostLive
    } else {
        FilamentUsage::ForemanProgress
    };
    FilamentCaps { identity, usage }
}

/// [`filament_caps`] for a stored printer: a Marlin printer in stream mode is
/// measured by Foreman while it streams (`foreman_stream`); in SD mode the printer
/// runs the file itself (`foreman_progress`).
pub fn printer_filament_caps(
    p: &crate::domain::Printer,
    host_reports: bool,
    tracking: bool,
) -> FilamentCaps {
    let mut caps = filament_caps(&p.firmware, host_reports, tracking);
    if tracking && marlin_streams(p) {
        caps.usage = FilamentUsage::ForemanStream;
    }
    caps
}

/// A Marlin (TCP) printer set to stream (the default when unset).
pub fn marlin_streams(p: &crate::domain::Printer) -> bool {
    p.firmware == FirmwareKind::MarlinTcp
        && p.marlin.as_ref().map(|m| m.print_mode).unwrap_or_default()
            == crate::domain::MarlinPrintMode::Stream
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own() -> OwnSpoolman {
        OwnSpoolman {
            port: 7912,
            hosts: vec!["10.0.0.5".into(), "forge".into(), "forge.local".into()],
        }
    }

    fn spoolman(url: Option<&str>) -> HostSpoolPlugin {
        HostSpoolPlugin {
            kind: HostSpoolPluginKind::Spoolman,
            url: url.map(str::to_owned),
            selected: vec![ToolSpool {
                tool: 0,
                spool_id: 3,
            }],
        }
    }

    #[test]
    fn no_plugin() {
        let s = classify(&[], &own());
        assert_eq!(s.link, HostSpoolLink::NoPlugin);
        assert!(s.legacy.is_empty());
        assert!(!s.reports_to_foreman());
    }

    #[test]
    fn pointed_at_foreman() {
        for url in [
            "http://10.0.0.5:7912",
            "http://10.0.0.5:7912/",
            "http://FORGE:7912",
            "http://forge.local:7912",
            "10.0.0.5:7912",
        ] {
            let s = classify(&[spoolman(Some(url))], &own());
            assert_eq!(s.link, HostSpoolLink::Foreman, "{url}");
            assert!(s.reports_to_foreman());
        }
    }

    #[test]
    fn pointed_elsewhere() {
        for url in [
            "http://10.0.0.9:7912",
            "http://10.0.0.5:7913",
            "http://localhost:7912",
            "http://10.0.0.5",
        ] {
            let s = classify(&[spoolman(Some(url))], &own());
            assert_eq!(
                s.link,
                HostSpoolLink::Elsewhere { url: url.into() },
                "{url}"
            );
        }
        assert_eq!(
            classify(&[spoolman(Some("  "))], &own()).link,
            HostSpoolLink::Unset
        );
        assert_eq!(
            classify(&[spoolman(None)], &own()).link,
            HostSpoolLink::Unset
        );
    }

    #[test]
    fn old_plugins_are_legacy() {
        let plugins = [
            HostSpoolPlugin {
                kind: HostSpoolPluginKind::SpoolManager,
                url: None,
                selected: vec![],
            },
            HostSpoolPlugin {
                kind: HostSpoolPluginKind::FilamentManager,
                url: None,
                selected: vec![],
            },
        ];
        let s = classify(&plugins, &own());
        assert_eq!(s.link, HostSpoolLink::NoPlugin);
        assert_eq!(
            s.legacy,
            ["OctoPrint-SpoolManager", "OctoPrint-FilamentManager"]
        );
        // Both at once: the live link still counts, the old one still warns.
        let mut both = plugins.to_vec();
        both.push(spoolman(Some("http://10.0.0.5:7912")));
        let s = classify(&both, &own());
        assert_eq!(s.link, HostSpoolLink::Foreman);
        assert_eq!(s.legacy.len(), 2);
    }

    #[test]
    fn plugin_keys_round_trip() {
        for k in [
            HostSpoolPluginKind::Spoolman,
            HostSpoolPluginKind::SpoolManager,
            HostSpoolPluginKind::FilamentManager,
        ] {
            assert_eq!(
                HostSpoolPluginKind::from_octoprint_key(k.octoprint_key()),
                Some(k)
            );
        }
        assert_eq!(
            HostSpoolPluginKind::from_octoprint_key("virtual_printer"),
            None
        );
    }

    #[test]
    fn marlin_caps_follow_the_print_mode() {
        let printer = |marlin: serde_json::Value| -> crate::domain::Printer {
            serde_json::from_value(serde_json::json!({
                "id": 1, "name": "Ender", "firmware": "marlin_tcp",
                "primary_url": "10.0.0.11:8099", "api_key": null, "serial_number": null,
                "access_code": null, "marlin": marlin, "tls_fingerprint": null, "tags": [],
                "hardened_nozzle": false, "slicer_profiles": [], "sort_order": 0,
                "fail_after_checks": 3, "return_after_secs": 60, "plate_clear": true,
                "auto_start_from_queue": false, "usage_reporter": "auto",
                "bambu_account_id": null,
                "created_at": "2026-12-05T00:00:00Z", "updated_at": "2026-12-05T00:00:00Z"
            }))
            .expect("printer")
        };
        let stream = printer(serde_json::json!({
            "bed_x": 220.0, "bed_y": 220.0, "nozzle_diameter": 0.4, "print_mode": "stream"
        }));
        assert_eq!(
            printer_filament_caps(&stream, false, true),
            FilamentCaps {
                identity: FilamentIdentity::Assigned,
                usage: FilamentUsage::ForemanStream
            }
        );
        // Tracking off wins.
        assert_eq!(
            printer_filament_caps(&stream, false, false).usage,
            FilamentUsage::None
        );
        // No settings stored: streams (the default).
        assert!(marlin_streams(&printer(serde_json::Value::Null)));
        let sd = printer(serde_json::json!({
            "bed_x": 220.0, "bed_y": 220.0, "nozzle_diameter": 0.4, "print_mode": "sd"
        }));
        assert_eq!(
            printer_filament_caps(&sd, false, true),
            FilamentCaps {
                identity: FilamentIdentity::Assigned,
                usage: FilamentUsage::ForemanProgress
            }
        );
    }

    #[test]
    fn caps_per_printer() {
        let oc = FirmwareKind::Octoprint;
        assert_eq!(
            filament_caps(&oc, true, true),
            FilamentCaps {
                identity: FilamentIdentity::Assigned,
                usage: FilamentUsage::HostLive
            }
        );
        assert_eq!(
            filament_caps(&oc, false, true),
            FilamentCaps {
                identity: FilamentIdentity::Assigned,
                usage: FilamentUsage::ForemanProgress
            }
        );
        assert_eq!(filament_caps(&oc, true, false).usage, FilamentUsage::None);
        assert_eq!(
            filament_caps(&FirmwareKind::Bambu, true, true),
            FilamentCaps {
                identity: FilamentIdentity::Reported,
                usage: FilamentUsage::ForemanProgress
            }
        );
        assert_eq!(
            filament_caps(&FirmwareKind::Moonraker, true, true).usage,
            FilamentUsage::HostLive
        );
    }

    #[test]
    fn suggested_url_names_this_host() {
        assert_eq!(own().suggested_url(), "http://10.0.0.5:7912");
    }
}
