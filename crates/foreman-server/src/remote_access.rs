//! Settings → Remote access: what `tailscale status --json` says about this
//! machine, the `tailscale serve` command for this server, and a check that the
//! HTTPS address really leads back here. Foreman never changes Tailscale itself.

use std::{net::IpAddr, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// The first HTTPS request to a ts.net name can wait for the certificate.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TailscaleState {
    /// No `tailscale` command on this machine.
    Missing,
    /// Installed, but switched off or its service isn't running.
    Stopped,
    /// Installed, not signed in.
    NeedsLogin,
    /// Signed in, waiting for an admin to approve the machine.
    NeedsApproval,
    /// Connected.
    Running,
    /// The command ran but its answer couldn't be used.
    Error,
}

/// What `tailscale status --json` told us.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tailscale {
    pub state: TailscaleState,
    /// `machine.tailnet.ts.net`, without the trailing dot.
    pub dns_name: Option<String>,
    /// `tailnet.ts.net`.
    pub tailnet: Option<String>,
    pub magic_dns: bool,
    /// HTTPS certificates are enabled for this machine's name.
    pub https_certs: bool,
    pub detail: Option<String>,
}

impl Tailscale {
    fn bare(state: TailscaleState, detail: Option<String>) -> Self {
        Self {
            state,
            dns_name: None,
            tailnet: None,
            magic_dns: false,
            https_certs: false,
            detail,
        }
    }

    pub fn url(&self) -> Option<String> {
        self.dns_name.as_ref().map(|n| format!("https://{n}"))
    }
}

/// Response of `GET /api/remote-access`.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemoteAccess {
    pub state: TailscaleState,
    pub dns_name: Option<String>,
    pub tailnet: Option<String>,
    pub magic_dns: bool,
    pub https_certs: bool,
    pub detail: Option<String>,
    /// The address the phone would use.
    pub url: Option<String>,
    /// The server's own port.
    pub port: u16,
    pub serve_command: String,
}

/// Response of `POST /api/remote-access/check`.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemoteCheck {
    pub ok: bool,
    pub url: Option<String>,
    pub message: String,
}

impl RemoteCheck {
    fn failed(url: Option<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            url,
            message: message.into(),
        }
    }
}

/// Read the JSON of `tailscale status --json`.
pub fn parse_status(json: &[u8]) -> Tailscale {
    let v: Value = match serde_json::from_slice(json) {
        Ok(v) => v,
        Err(e) => return Tailscale::bare(TailscaleState::Error, Some(e.to_string())),
    };
    let state = match v["BackendState"].as_str() {
        Some("Running") => TailscaleState::Running,
        Some("NeedsLogin") | Some("NoState") => TailscaleState::NeedsLogin,
        Some("NeedsMachineAuth") => TailscaleState::NeedsApproval,
        Some("Stopped") | Some("Starting") => TailscaleState::Stopped,
        other => {
            let detail = format!("unknown state {}", other.unwrap_or("(none)"));
            return Tailscale::bare(TailscaleState::Error, Some(detail));
        }
    };
    let name = |s: &Value| {
        s.as_str()
            .map(|s| s.trim_end_matches('.').to_owned())
            .filter(|s| !s.is_empty())
    };
    let dns_name = name(&v["Self"]["DNSName"]);
    let https_certs = v["CertDomains"].as_array().is_some_and(|domains| {
        domains
            .iter()
            .any(|d| name(d).is_some_and(|d| Some(&d) == dns_name.as_ref()))
    });
    Tailscale {
        state,
        tailnet: name(&v["CurrentTailnet"]["MagicDNSSuffix"])
            .or_else(|| name(&v["MagicDNSSuffix"])),
        magic_dns: v["CurrentTailnet"]["MagicDNSEnabled"]
            .as_bool()
            .unwrap_or(false),
        https_certs,
        dns_name,
        detail: None,
    }
}

/// Where the CLI may be: on PATH, else the installers' usual places.
fn candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("tailscale")];
    if cfg!(windows) {
        out.push(PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe"));
    }
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ));
    }
    out
}

/// Run `status --json` with the first program that exists.
pub async fn detect_with(programs: &[PathBuf]) -> Tailscale {
    for program in programs {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(["status", "--json"]).kill_on_drop(true);
        // No console window flashing up from the desktop app.
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let out = match tokio::time::timeout(STATUS_TIMEOUT, cmd.output()).await {
            Err(_) => {
                return Tailscale::bare(
                    TailscaleState::Error,
                    Some("`tailscale status` did not answer".into()),
                )
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(Err(e)) => return Tailscale::bare(TailscaleState::Error, Some(e.to_string())),
            Ok(Ok(out)) => out,
        };
        // A signed-out machine may exit non-zero and still print the JSON.
        if !out.stdout.is_empty() {
            return parse_status(&out.stdout);
        }
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Tailscale::bare(
            TailscaleState::Stopped,
            (!stderr.is_empty()).then_some(stderr),
        );
    }
    Tailscale::bare(TailscaleState::Missing, None)
}

pub async fn detect() -> Tailscale {
    detect_with(&candidates()).await
}

/// `tailscale serve` proxies to localhost; a server bound to one address needs
/// that address spelled out.
pub fn serve_command(bound_host: &str, port: u16) -> String {
    match bound_host.parse::<IpAddr>() {
        Ok(ip) if !ip.is_unspecified() && !ip.is_loopback() => {
            let host = match ip {
                IpAddr::V6(v6) => format!("[{v6}]"),
                IpAddr::V4(v4) => v4.to_string(),
            };
            format!("tailscale serve --bg http://{host}:{port}")
        }
        _ => format!("tailscale serve --bg {port}"),
    }
}

pub fn overview(ts: Tailscale, bound_host: &str, port: u16) -> RemoteAccess {
    RemoteAccess {
        url: ts.url(),
        state: ts.state,
        dns_name: ts.dns_name,
        tailnet: ts.tailnet,
        magic_dns: ts.magic_dns,
        https_certs: ts.https_certs,
        detail: ts.detail,
        port,
        serve_command: serve_command(bound_host, port),
    }
}

/// Ask `base` who it is and compare with our own server id.
pub async fn check_url(client: &reqwest::Client, base: &str, server_id: &str) -> RemoteCheck {
    let url = Some(base.to_owned());
    let res = client
        .get(format!("{base}/api/info"))
        .timeout(CHECK_TIMEOUT)
        .send()
        .await;
    let res = match res {
        Ok(r) => r,
        Err(e) => return RemoteCheck::failed(url, explain(&e)),
    };
    let status = res.status();
    if !status.is_success() {
        return RemoteCheck::failed(
            url,
            format!(
                "The address answered {status}. Check that `tailscale serve status` points at this server's port."
            ),
        );
    }
    match res.json::<Value>().await {
        Ok(v) if v["server_id"] == server_id => RemoteCheck {
            ok: true,
            url,
            message: "This Foreman answered over HTTPS.".into(),
        },
        Ok(v) if v["server_id"].is_string() => RemoteCheck::failed(
            url,
            "A different Foreman answered. `tailscale serve` points at another server or port.",
        ),
        _ => RemoteCheck::failed(
            url,
            "Something else answered on that address, not Foreman. Run the serve command from step 3.",
        ),
    }
}

/// A request error in words the owner can act on, with the underlying cause.
fn explain(e: &reqwest::Error) -> String {
    let mut chain = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        chain.push_str(": ");
        chain.push_str(&s.to_string());
        source = s.source();
    }
    let low = chain.to_lowercase();
    let hint = if e.is_timeout() {
        "No answer in 30 s."
    } else if low.contains("dns") || low.contains("lookup") || low.contains("resolve") {
        "This machine can't look up the name. Turn on MagicDNS in the admin console."
    } else if low.contains("certificate") || low.contains("tls") || low.contains("ssl") {
        "The HTTPS certificate failed. Enable HTTPS certificates (step 2)."
    } else if e.is_connect() {
        "Nothing is listening there. Run the serve command (step 3)."
    } else {
        "The request failed."
    };
    format!("{hint} ({chain})")
}

pub async fn check(client: &reqwest::Client, ts: &Tailscale, server_id: &str) -> RemoteCheck {
    if ts.state != TailscaleState::Running {
        return RemoteCheck::failed(None, "Tailscale isn't connected on this machine (step 1).");
    }
    match ts.url() {
        Some(url) => check_url(client, &url, server_id).await,
        None => RemoteCheck::failed(None, "Tailscale reports no name for this machine."),
    }
}

#[cfg(test)]
#[path = "remote_access_tests.rs"]
mod tests;
