//! Settings → Remote access: what `tailscale status --json` says about this
//! machine, what `tailscale serve status --json` already publishes, the
//! `tailscale serve` command for this server on an HTTPS port nothing else
//! uses, and a check that the address really leads back here. Foreman only
//! reads from Tailscale and never changes it: `tailscale serve --bg 9090` on its
//! own takes over `/` on port 443 and would replace any app already there.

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

    /// The address on one HTTPS port; 443 is the one with no `:port`.
    pub fn url_on(&self, https_port: u16) -> Option<String> {
        self.dns_name.as_ref().map(|n| match https_port {
            443 => format!("https://{n}"),
            p => format!("https://{n}:{p}"),
        })
    }
}

/// One thing Tailscale Serve publishes on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServeEntry {
    /// The HTTPS port it answers on.
    pub port: u16,
    pub path: String,
    /// Where it leads, as Tailscale reports it: `http://127.0.0.1:7766`.
    pub target: String,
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
    /// The address the phone would use, on the port Foreman gets.
    pub url: Option<String>,
    /// The server's own port.
    pub port: u16,
    /// The HTTPS port Foreman is, or would be, published on; none when 443, 8443
    /// and 10000 are all taken.
    pub https_port: Option<u16>,
    /// Foreman is already published, so there is nothing to run.
    pub published: bool,
    /// Everything Tailscale Serve already publishes on this machine.
    pub serving: Vec<ServeEntry>,
    /// Why Foreman got that port, when it isn't 443.
    pub port_note: Option<String>,
    /// What to run; none when Foreman is published already or no port is free.
    pub serve_command: Option<String>,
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

/// The HTTPS ports Tailscale Serve can listen on, nicest address first.
const HTTPS_PORTS: [u16; 3] = [443, 8443, 10000];
/// Used while what is already published can't be read: it never replaces anything.
const SAFE_PORT: u16 = 8443;

/// Read `tailscale serve status --json`: every web handler and raw TCP forward,
/// including the ones of a foreground session. `None` if it isn't JSON.
pub fn parse_serve(json: &[u8]) -> Option<Vec<ServeEntry>> {
    if json.iter().all(u8::is_ascii_whitespace) {
        return Some(Vec::new());
    }
    let v: Value = serde_json::from_slice(json).ok()?;
    let mut configs = vec![&v];
    if let Some(sessions) = v["Foreground"].as_object() {
        configs.extend(sessions.values());
    }
    let mut out = Vec::new();
    for c in configs {
        for (host, web) in c["Web"].as_object().into_iter().flatten() {
            let Some(port) = host
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse::<u16>().ok())
            else {
                continue;
            };
            for (path, handler) in web["Handlers"].as_object().into_iter().flatten() {
                let target = if let Some(p) = handler["Proxy"].as_str() {
                    p.to_owned()
                } else if let Some(p) = handler["Path"].as_str() {
                    format!("files in {p}")
                } else {
                    "a fixed text".to_owned()
                };
                out.push(ServeEntry {
                    port,
                    path: path.clone(),
                    target,
                });
            }
        }
        for (port, tcp) in c["TCP"].as_object().into_iter().flatten() {
            if let (Ok(port), Some(to)) = (port.parse::<u16>(), tcp["TCPForward"].as_str()) {
                out.push(ServeEntry {
                    port,
                    path: String::new(),
                    target: format!("tcp://{to}"),
                });
            }
        }
    }
    out.sort_by(|a, b| (a.port, &a.path).cmp(&(b.port, &b.path)));
    Some(out)
}

/// Run `serve status --json` with the first program that exists. `None` when it
/// can't be read (older Tailscale, not allowed, no answer).
pub async fn serve_status_with(programs: &[PathBuf]) -> Option<Vec<ServeEntry>> {
    for program in programs {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(["serve", "status", "--json"]).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        match tokio::time::timeout(STATUS_TIMEOUT, cmd.output()).await {
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(Ok(out)) if out.status.success() => return parse_serve(&out.stdout),
            _ => return None,
        }
    }
    None
}

pub async fn serve_status() -> Option<Vec<ServeEntry>> {
    serve_status_with(&candidates()).await
}

/// Does a published target lead to this Foreman: `http://127.0.0.1:9090` and the like.
fn leads_here(target: &str, bound_host: &str, port: u16) -> bool {
    let rest = target.split_once("://").map_or(target, |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or_default();
    let Some((host, p)) = authority.rsplit_once(':') else {
        return false;
    };
    let host = host.trim_matches(['[', ']']);
    p.parse::<u16>().is_ok_and(|n| n == port)
        && (matches!(host, "127.0.0.1" | "localhost" | "::1")
            || host == bound_host.trim_matches(['[', ']']))
}

/// Where Foreman goes on the HTTPS side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServePlan {
    pub https_port: Option<u16>,
    /// Foreman is published there already.
    pub published: bool,
    pub note: Option<String>,
}

/// Pick the HTTPS port: the one Foreman already has, else the first of 443,
/// 8443 and 10000 that nothing uses. `serving` is `None` when unreadable.
pub fn plan(serving: Option<&[ServeEntry]>, bound_host: &str, port: u16) -> ServePlan {
    let Some(serving) = serving else {
        return ServePlan {
            https_port: Some(SAFE_PORT),
            published: false,
            note: Some(format!(
                "Couldn't read what Tailscale Serve already publishes, so Foreman gets port {SAFE_PORT}, which never replaces anything on 443."
            )),
        };
    };
    if let Some(e) = serving
        .iter()
        .find(|e| e.path == "/" && leads_here(&e.target, bound_host, port))
    {
        return ServePlan {
            https_port: Some(e.port),
            published: true,
            note: None,
        };
    }
    let used = |p: u16| serving.iter().any(|e| e.port == p);
    let Some(free) = HTTPS_PORTS.into_iter().find(|p| !used(*p)) else {
        return ServePlan {
            https_port: None,
            published: false,
            note: Some(
                "Ports 443, 8443 and 10000 all carry something already, and a new serve command would replace it. Turn one off first, for example `tailscale serve --https=8443 off`.".into(),
            ),
        };
    };
    let note = serving.iter().find(|e| e.port == HTTPS_PORTS[0]).map(|e| {
        format!(
            "Port 443 already serves {} ({}). Foreman gets port {free} so that stays as it is.",
            e.path, e.target
        )
    });
    ServePlan {
        https_port: Some(free),
        published: false,
        note: note.filter(|_| free != HTTPS_PORTS[0]),
    }
}

/// `tailscale serve` proxies to localhost; a server bound to one address needs
/// that address spelled out. A port other than 443 is named, so it can't
/// replace what is on 443.
pub fn serve_command(bound_host: &str, port: u16, https_port: u16) -> String {
    let base = match https_port {
        443 => "tailscale serve --bg".to_owned(),
        p => format!("tailscale serve --bg --https={p}"),
    };
    match bound_host.parse::<IpAddr>() {
        Ok(ip) if !ip.is_unspecified() && !ip.is_loopback() => {
            let host = match ip {
                IpAddr::V6(v6) => format!("[{v6}]"),
                IpAddr::V4(v4) => v4.to_string(),
            };
            format!("{base} http://{host}:{port}")
        }
        _ => format!("{base} {port}"),
    }
}

pub fn overview(
    ts: Tailscale,
    serving: Option<Vec<ServeEntry>>,
    bound_host: &str,
    port: u16,
) -> RemoteAccess {
    // Until Tailscale is connected nothing can be read, and nothing is replaced either.
    let connected = ts.state == TailscaleState::Running;
    let plan = if connected {
        plan(serving.as_deref(), bound_host, port)
    } else {
        ServePlan {
            https_port: Some(SAFE_PORT),
            published: false,
            note: None,
        }
    };
    RemoteAccess {
        url: plan.https_port.and_then(|p| ts.url_on(p)),
        state: ts.state,
        dns_name: ts.dns_name,
        tailnet: ts.tailnet,
        magic_dns: ts.magic_dns,
        https_certs: ts.https_certs,
        detail: ts.detail,
        port,
        https_port: plan.https_port,
        published: plan.published,
        serving: serving.unwrap_or_default(),
        port_note: plan.note,
        serve_command: plan
            .https_port
            .filter(|_| !plan.published)
            .map(|p| serve_command(bound_host, port, p)),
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

pub async fn check(
    client: &reqwest::Client,
    ts: &Tailscale,
    serving: Option<&[ServeEntry]>,
    bound_host: &str,
    port: u16,
    server_id: &str,
) -> RemoteCheck {
    if ts.state != TailscaleState::Running {
        return RemoteCheck::failed(None, "Tailscale isn't connected on this machine (step 1).");
    }
    let Some(https_port) = plan(serving, bound_host, port).https_port else {
        return RemoteCheck::failed(
            None,
            "No free HTTPS port: 443, 8443 and 10000 are all in use (step 3).",
        );
    };
    match ts.url_on(https_port) {
        Some(url) => check_url(client, &url, server_id).await,
        None => RemoteCheck::failed(None, "Tailscale reports no name for this machine."),
    }
}

#[cfg(test)]
#[path = "remote_access_tests.rs"]
mod tests;
