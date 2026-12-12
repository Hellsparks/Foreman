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

/// Where Moonraker's `[spoolman]` section reports to, against this Foreman.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoonrakerLink {
    /// No `[spoolman]` section, or not connected and not known to be ours: nothing reports.
    Off,
    /// Its server is this Foreman's Spoolman API, connected or not (a link that is down
    /// sends its backlog later). Connected with an unknown address is taken as ours.
    Foreman,
    /// Connected to another Spoolman server.
    Elsewhere,
}

/// Classify Moonraker's spoolman link. `url` is `[spoolman] server:` when read.
pub fn moonraker_link(
    connected: Option<bool>,
    url: Option<&str>,
    own: &OwnSpoolman,
) -> MoonrakerLink {
    let url = url.map(str::trim).filter(|u| !u.is_empty());
    match (connected, url) {
        (Some(true), Some(u)) if !own.is_ours(u) => MoonrakerLink::Elsewhere,
        (Some(true), _) => MoonrakerLink::Foreman,
        // Down, but pointed here (Foreman just restarted): Moonraker keeps counting and
        // sends its backlog when it reconnects, so it is still the reporter.
        (Some(false), Some(u)) if own.is_ours(u) => MoonrakerLink::Foreman,
        _ => MoonrakerLink::Off,
    }
}

/// What the reporter decision looks at: the facts known when a job starts.
#[derive(Debug, Clone)]
pub struct ReporterFacts {
    pub firmware: FirmwareKind,
    /// The printer's own setting (Auto / Moonraker / Foreman).
    pub setting: crate::domain::UsageReporter,
    /// Filament tracking is on (not Off).
    pub tracking: bool,
    /// Moonraker's `[spoolman]` link (Moonraker printers).
    pub moonraker: MoonrakerLink,
    /// OctoPrint-Spoolman against this Foreman (OctoPrint printers).
    pub octoprint: HostSpoolLink,
    /// More than one slot prints: one active spool can't report that.
    pub multi_slot: bool,
    /// Foreman streams this print's G-code itself (Marlin).
    pub streamed_by_foreman: bool,
    /// The printer reports progress while printing.
    pub reports_progress: bool,
}

/// The reporter of one job, decided at job start and stored on the job (doc 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReporterDecision {
    pub usage: FilamentUsage,
    /// The host reports to another Spoolman than Foreman's: raise "Point it at Foreman".
    pub point_at_foreman: bool,
}

/// How a spool's usage is known, for the label next to its weight ("measured by Klipper").
/// `None` when nothing is tracked.
pub fn usage_label(firmware: &FirmwareKind, usage: FilamentUsage) -> Option<&'static str> {
    match usage {
        FilamentUsage::HostLive if *firmware == FirmwareKind::Octoprint => {
            Some("measured by OctoPrint")
        }
        FilamentUsage::HostLive => Some("measured by Klipper"),
        FilamentUsage::ForemanStream => Some("counted while streaming"),
        FilamentUsage::ForemanProgress | FilamentUsage::EndOnly => Some("estimated from progress"),
        FilamentUsage::None => None,
    }
}

/// One reporter per job; the host reports itself (`host_live`) only when it reports to
/// this Foreman, and then Foreman never deducts.
pub fn decide_reporter(f: &ReporterFacts) -> ReporterDecision {
    use crate::domain::UsageReporter as Setting;
    let counted = |point_at_foreman: bool| ReporterDecision {
        usage: if f.streamed_by_foreman {
            FilamentUsage::ForemanStream
        } else if f.reports_progress {
            FilamentUsage::ForemanProgress
        } else {
            FilamentUsage::EndOnly
        },
        point_at_foreman,
    };
    if !f.tracking {
        return ReporterDecision {
            usage: FilamentUsage::None,
            point_at_foreman: false,
        };
    }
    // OctoPrint-Spoolman pointed here reports whatever Foreman's setting says, so it stays
    // the one reporter. (A Moonraker's active spool is taken for the print instead.)
    let plugin_reports =
        f.firmware == FirmwareKind::Octoprint && f.octoprint == HostSpoolLink::Foreman;
    if f.setting == Setting::Foreman && !plugin_reports {
        return counted(false);
    }
    match f.firmware {
        FirmwareKind::Moonraker => match f.moonraker {
            MoonrakerLink::Foreman if !f.multi_slot => ReporterDecision {
                usage: FilamentUsage::HostLive,
                point_at_foreman: false,
            },
            // One active spool can't report a multi-slot job: Foreman deducts per slot.
            MoonrakerLink::Foreman => counted(false),
            MoonrakerLink::Elsewhere => counted(true),
            // Owner forced "Moonraker reports": believe it, though nothing says it does.
            MoonrakerLink::Off if f.setting == Setting::Moonraker => ReporterDecision {
                usage: FilamentUsage::HostLive,
                point_at_foreman: false,
            },
            MoonrakerLink::Off => counted(false),
        },
        FirmwareKind::Octoprint => match f.octoprint {
            HostSpoolLink::Foreman => ReporterDecision {
                usage: FilamentUsage::HostLive,
                point_at_foreman: false,
            },
            HostSpoolLink::Elsewhere { .. } | HostSpoolLink::Unset => counted(true),
            HostSpoolLink::NoPlugin => counted(false),
        },
        // PrusaLink, Bambu, Duet, Marlin: nothing reports spool use, Foreman counts.
        FirmwareKind::Prusalink
        | FirmwareKind::Bambu
        | FirmwareKind::Duet
        | FirmwareKind::MarlinTcp => counted(false),
    }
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

    // ---- the reporter decision: every driver / plugin combination ----

    use crate::domain::UsageReporter as Setting;

    fn facts(firmware: FirmwareKind) -> ReporterFacts {
        ReporterFacts {
            firmware,
            setting: Setting::Auto,
            tracking: true,
            moonraker: MoonrakerLink::Off,
            octoprint: HostSpoolLink::NoPlugin,
            multi_slot: false,
            streamed_by_foreman: false,
            reports_progress: true,
        }
    }

    fn d(f: &ReporterFacts) -> (FilamentUsage, bool) {
        let r = decide_reporter(f);
        (r.usage, r.point_at_foreman)
    }

    #[test]
    fn moonraker_links() {
        let o = own();
        assert_eq!(moonraker_link(None, None, &o), MoonrakerLink::Off);
        // Down but pointed here: Moonraker sends its backlog on reconnect, so Foreman
        // must not deduct too.
        assert_eq!(
            moonraker_link(Some(false), Some("http://10.0.0.5:7912"), &o),
            MoonrakerLink::Foreman
        );
        assert_eq!(
            moonraker_link(Some(false), Some("http://10.0.0.9:7912"), &o),
            MoonrakerLink::Off
        );
        assert_eq!(moonraker_link(Some(false), None, &o), MoonrakerLink::Off);
        assert_eq!(
            moonraker_link(Some(true), Some("http://10.0.0.5:7912"), &o),
            MoonrakerLink::Foreman
        );
        assert_eq!(
            moonraker_link(Some(true), Some("forge.local:7912"), &o),
            MoonrakerLink::Foreman
        );
        assert_eq!(
            moonraker_link(Some(true), Some("http://10.0.0.9:7912"), &o),
            MoonrakerLink::Elsewhere
        );
        assert_eq!(
            moonraker_link(Some(true), Some("http://10.0.0.5:7913"), &o),
            MoonrakerLink::Elsewhere
        );
        // Connected, address unknown: taken as ours (as before).
        assert_eq!(moonraker_link(Some(true), None, &o), MoonrakerLink::Foreman);
    }

    #[test]
    fn klipper_with_moonraker_spoolman_pointed_at_foreman_reports_live() {
        let f = ReporterFacts {
            moonraker: MoonrakerLink::Foreman,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&f), (FilamentUsage::HostLive, false));
    }

    #[test]
    fn klipper_with_moonraker_spoolman_elsewhere_is_counted_and_asks_to_point_it_here() {
        let f = ReporterFacts {
            moonraker: MoonrakerLink::Elsewhere,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&f), (FilamentUsage::ForemanProgress, true));
    }

    #[test]
    fn klipper_without_moonraker_spoolman_is_counted_from_progress() {
        assert_eq!(
            d(&facts(FirmwareKind::Moonraker)),
            (FilamentUsage::ForemanProgress, false)
        );
    }

    #[test]
    fn klipper_multi_slot_is_counted_even_with_the_link() {
        let f = ReporterFacts {
            moonraker: MoonrakerLink::Foreman,
            multi_slot: true,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&f), (FilamentUsage::ForemanProgress, false));
    }

    #[test]
    fn the_printer_setting_can_force_either_side() {
        let forced_foreman = ReporterFacts {
            setting: Setting::Foreman,
            moonraker: MoonrakerLink::Foreman,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&forced_foreman), (FilamentUsage::ForemanProgress, false));
        let forced_host = ReporterFacts {
            setting: Setting::Moonraker,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&forced_host), (FilamentUsage::HostLive, false));
        // …but not into a Spoolman that Foreman doesn't see.
        let elsewhere = ReporterFacts {
            setting: Setting::Moonraker,
            moonraker: MoonrakerLink::Elsewhere,
            ..facts(FirmwareKind::Moonraker)
        };
        assert_eq!(d(&elsewhere), (FilamentUsage::ForemanProgress, true));
    }

    #[test]
    fn octoprint_plugin_cases() {
        let with = |link| ReporterFacts {
            octoprint: link,
            ..facts(FirmwareKind::Octoprint)
        };
        assert_eq!(
            d(&with(HostSpoolLink::Foreman)),
            (FilamentUsage::HostLive, false)
        );
        // "Foreman" can't silence the plugin: it stays the one reporter.
        assert_eq!(
            d(&ReporterFacts {
                setting: Setting::Foreman,
                ..with(HostSpoolLink::Foreman)
            }),
            (FilamentUsage::HostLive, false)
        );
        assert_eq!(
            d(&with(HostSpoolLink::NoPlugin)),
            (FilamentUsage::ForemanProgress, false)
        );
        assert_eq!(
            d(&with(HostSpoolLink::Unset)),
            (FilamentUsage::ForemanProgress, true)
        );
        assert_eq!(
            d(&with(HostSpoolLink::Elsewhere {
                url: "http://other:7912".into()
            })),
            (FilamentUsage::ForemanProgress, true)
        );
    }

    #[test]
    fn printers_that_know_nothing_about_spools_are_counted_by_foreman() {
        for fw in [
            FirmwareKind::Prusalink,
            FirmwareKind::Bambu,
            FirmwareKind::Duet,
        ] {
            assert_eq!(
                d(&facts(fw.clone())),
                (FilamentUsage::ForemanProgress, false),
                "{fw:?}"
            );
        }
    }

    #[test]
    fn marlin_streamed_by_foreman_is_counted_from_the_stream_else_from_progress() {
        let streamed = ReporterFacts {
            streamed_by_foreman: true,
            ..facts(FirmwareKind::MarlinTcp)
        };
        assert_eq!(d(&streamed), (FilamentUsage::ForemanStream, false));
        // From the printer's SD card: progress only.
        assert_eq!(
            d(&facts(FirmwareKind::MarlinTcp)),
            (FilamentUsage::ForemanProgress, false)
        );
    }

    #[test]
    fn a_printer_that_reports_no_progress_is_end_only() {
        let f = ReporterFacts {
            reports_progress: false,
            ..facts(FirmwareKind::Prusalink)
        };
        assert_eq!(d(&f), (FilamentUsage::EndOnly, false));
    }

    #[test]
    fn tracking_off_is_none_for_everyone() {
        for fw in [
            FirmwareKind::Moonraker,
            FirmwareKind::Octoprint,
            FirmwareKind::Bambu,
            FirmwareKind::Duet,
            FirmwareKind::Prusalink,
            FirmwareKind::MarlinTcp,
        ] {
            let f = ReporterFacts {
                tracking: false,
                moonraker: MoonrakerLink::Foreman,
                octoprint: HostSpoolLink::Foreman,
                streamed_by_foreman: true,
                ..facts(fw.clone())
            };
            assert_eq!(d(&f), (FilamentUsage::None, false), "{fw:?}");
        }
    }

    #[test]
    fn usage_labels_say_how_the_use_is_known() {
        let l = usage_label;
        assert_eq!(
            l(&FirmwareKind::Moonraker, FilamentUsage::HostLive),
            Some("measured by Klipper")
        );
        assert_eq!(
            l(&FirmwareKind::Octoprint, FilamentUsage::HostLive),
            Some("measured by OctoPrint")
        );
        assert_eq!(
            l(&FirmwareKind::MarlinTcp, FilamentUsage::ForemanStream),
            Some("counted while streaming")
        );
        assert_eq!(
            l(&FirmwareKind::Prusalink, FilamentUsage::ForemanProgress),
            Some("estimated from progress")
        );
        assert_eq!(
            l(&FirmwareKind::Duet, FilamentUsage::EndOnly),
            Some("estimated from progress")
        );
        assert_eq!(l(&FirmwareKind::Bambu, FilamentUsage::None), None);
    }

    #[test]
    fn host_live_is_the_only_reporter_where_foreman_never_deducts() {
        // Every decision except host_live is one Foreman deducts for.
        let mut hosts = 0;
        for fw in [FirmwareKind::Moonraker, FirmwareKind::Octoprint] {
            let f = ReporterFacts {
                moonraker: MoonrakerLink::Foreman,
                octoprint: HostSpoolLink::Foreman,
                ..facts(fw)
            };
            assert_eq!(decide_reporter(&f).usage, FilamentUsage::HostLive);
            hosts += 1;
        }
        assert_eq!(hosts, 2);
    }
}
