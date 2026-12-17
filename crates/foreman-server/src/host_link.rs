//! The printer host's own spool plugin (OctoPrint, doc 11) against this Foreman.
//!
//! - [`state`]: classify what the driver read (`host_spool_plugins`) against this
//!   Foreman's Spoolman API (its port, this machine's addresses).
//! - [`sync_attention`]: the Attention items that follow from it:
//!   - `spoolman_elsewhere`: OctoPrint-Spoolman reports to another Spoolman
//!     (Foreman deducts the estimate meanwhile);
//!   - `spool_plugin_legacy`: an older inventory plugin Foreman can't sync;
//!   - `spoolman_plugin_hint`: one time, dismissible: installing OctoPrint-Spoolman
//!     pointed at Foreman gives exact live tracking. Never raised again once seen.

use foreman_core::{
    domain::FirmwareKind,
    events::{AttentionItemEvent, ServerEvent},
    host_spool::{classify, HostSpoolLink, HostSpoolState, OwnSpoolman},
    repo,
};
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tracing::warn;

use crate::{driver_manager::DriverManager, tracking::Tracking};

pub const KIND_ELSEWHERE: &str = "spoolman_elsewhere";
pub const KIND_LEGACY: &str = "spool_plugin_legacy";
pub const KIND_HINT: &str = "spoolman_plugin_hint";

/// This Foreman's Spoolman API as printer hosts reach it; None while the API
/// isn't listening (then no plugin can report to it).
pub async fn own_spoolman(tracking: &Tracking) -> Option<OwnSpoolman> {
    let sm = tracking.spools()?;
    if !tracking.api_running().await {
        return None;
    }
    Some(own_from(sm))
}

/// This Foreman's Spoolman address: its API port on this machine's LAN addresses
/// and host name.
pub fn own_from(sm: &crate::tracking::Spoolman) -> OwnSpoolman {
    let mut hosts: Vec<String> = crate::net::interface_ips()
        .into_iter()
        .map(|(_, ip)| ip.to_string())
        .collect();
    if let Ok(h) = hostname() {
        hosts.push(format!("{h}.local"));
        hosts.push(h);
    }
    OwnSpoolman {
        port: sm.config.port,
        hosts,
    }
}

fn hostname() -> Result<String, ()> {
    let h = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_owned())
        })
        .unwrap_or_default()
        .to_ascii_lowercase();
    if h.is_empty() {
        Err(())
    } else {
        Ok(h)
    }
}

/// The host's spool plugins, classified; None when the printer isn't an OctoPrint
/// or its plugins are not known yet (never connected).
pub async fn state(
    drivers: &DriverManager,
    tracking: &Tracking,
    printer_id: i64,
) -> Option<HostSpoolState> {
    let caps = drivers.get_capabilities(printer_id).await?;
    let own = own_spoolman(tracking).await.unwrap_or_default();
    Some(classify(&caps.host_spool_plugins, &own))
}

/// What Attention should hold for one printer, given its plugin state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// `spoolman_elsewhere` title, or None to clear it.
    pub elsewhere: Option<String>,
    /// `spool_plugin_legacy` title, or None to clear it.
    pub legacy: Option<String>,
    /// Raise the one-time hint (if it was never raised before).
    pub hint: Option<String>,
}

/// Pure: the Attention items for `printer` with `state`.
pub fn wanted(printer: &str, state: &HostSpoolState, own: &OwnSpoolman) -> Wanted {
    let elsewhere = match &state.link {
        HostSpoolLink::Elsewhere { .. } | HostSpoolLink::Unset => Some(format!(
            "{printer} reports filament to another Spoolman - point it at Foreman ({})",
            own.suggested_url()
        )),
        _ => None,
    };
    let legacy = (!state.legacy.is_empty()).then(|| {
        format!(
            "{printer}: {} keeps its own spool inventory that Foreman can't sync",
            state.legacy.join(" and ")
        )
    });
    let hint = (state.link == HostSpoolLink::NoPlugin).then(|| {
        format!(
            "{printer}: install OctoPrint-Spoolman pointed at Foreman ({}) for exact live filament tracking",
            own.suggested_url()
        )
    });
    Wanted {
        elsewhere,
        legacy,
        hint,
    }
}

async fn raise(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    kind: &str,
    title: &str,
) {
    match repo::attention::raise(pool, Some(printer_id), kind, title, None).await {
        Ok(None) => {}
        Ok(Some(r)) => {
            let _ = bus.send(ServerEvent::attention_raised(
                r.created,
                AttentionItemEvent {
                    id: r.item.id,
                    printer_id: Some(printer_id),
                    kind: kind.to_owned(),
                    title: r.item.title,
                    body: r.item.body,
                },
            ));
        }
        Err(e) => warn!(printer_id, kind, "raise attention: {e}"),
    }
}

async fn clear(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    kind: &str,
) {
    match repo::attention::clear_open(pool, Some(printer_id), kind).await {
        Ok(Some(id)) => {
            let _ = bus.send(ServerEvent::AttentionCleared {
                item_id: id,
                printer_id: Some(printer_id),
            });
        }
        Ok(None) => {}
        Err(e) => warn!(printer_id, kind, "clear attention: {e}"),
    }
}

/// Bring one OctoPrint printer's plugin Attention items up to date.
pub async fn sync_attention(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    drivers: &DriverManager,
    tracking: &Tracking,
    printer_id: i64,
) {
    let Ok(printer) = repo::printer::get(pool, printer_id).await else {
        return;
    };
    if printer.firmware != FirmwareKind::Octoprint || !tracking.mode().tracks_spools() {
        return;
    }
    let Some(st) = state(drivers, tracking, printer_id).await else {
        return;
    };
    let own = own_spoolman(tracking).await.unwrap_or_default();
    let w = wanted(&printer.name, &st, &own);
    match &w.elsewhere {
        Some(t) => raise(pool, bus, printer_id, KIND_ELSEWHERE, t).await,
        None => clear(pool, bus, printer_id, KIND_ELSEWHERE).await,
    }
    match &w.legacy {
        Some(t) => raise(pool, bus, printer_id, KIND_LEGACY, t).await,
        None => clear(pool, bus, printer_id, KIND_LEGACY).await,
    }
    match &w.hint {
        Some(t) => {
            if !repo::attention::ever_raised(pool, printer_id, KIND_HINT)
                .await
                .unwrap_or(true)
            {
                raise(pool, bus, printer_id, KIND_HINT, t).await;
            }
        }
        // Installed now: the hint has done its job.
        None => clear(pool, bus, printer_id, KIND_HINT).await,
    }
}

/// Keep the plugin Attention items current: when an OctoPrint printer comes online
/// and every minute (its plugin settings change in OctoPrint).
pub fn spawn(
    pool: SqlitePool,
    bus: std::sync::Arc<broadcast::Sender<ServerEvent>>,
    drivers: std::sync::Arc<DriverManager>,
    tracking: std::sync::Arc<Tracking>,
) {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            let only = tokio::select! {
                _ = every.tick() => None,
                ev = rx.recv() => match ev {
                    Ok(ServerEvent::PrinterConnection { printer_id, event })
                        if event.kind == foreman_core::events::ConnectionEventKind::Online =>
                    {
                        // Give the driver a moment to read the plugins.
                        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                        Some(printer_id)
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                    _ => continue,
                },
            };
            let ids: Vec<i64> = match only {
                Some(id) => vec![id],
                None => repo::printer::list(&pool)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.firmware == FirmwareKind::Octoprint)
                    .map(|p| p.id)
                    .collect(),
            };
            for id in ids {
                sync_attention(&pool, &bus, &drivers, &tracking, id).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own() -> OwnSpoolman {
        OwnSpoolman {
            port: 7912,
            hosts: vec!["10.0.0.5".into()],
        }
    }

    #[test]
    fn attention_per_plugin_state() {
        let none = HostSpoolState {
            link: HostSpoolLink::NoPlugin,
            legacy: vec![],
        };
        let w = wanted("Octo", &none, &own());
        assert_eq!(w.elsewhere, None);
        assert_eq!(w.legacy, None);
        assert!(w.hint.is_some_and(|h| h.contains("http://10.0.0.5:7912")));

        let ours = HostSpoolState {
            link: HostSpoolLink::Foreman,
            legacy: vec![],
        };
        assert_eq!(
            wanted("Octo", &ours, &own()),
            Wanted {
                elsewhere: None,
                legacy: None,
                hint: None
            }
        );

        let other = HostSpoolState {
            link: HostSpoolLink::Elsewhere {
                url: "http://10.0.0.9:7912".into(),
            },
            legacy: vec!["OctoPrint-SpoolManager".into()],
        };
        let w = wanted("Octo", &other, &own());
        assert_eq!(
            w.elsewhere.as_deref(),
            Some("Octo reports filament to another Spoolman - point it at Foreman (http://10.0.0.5:7912)")
        );
        assert!(w
            .legacy
            .is_some_and(|l| l.contains("OctoPrint-SpoolManager")));
        assert_eq!(w.hint, None);
    }
}
