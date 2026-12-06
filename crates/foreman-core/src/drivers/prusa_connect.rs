//! Foreman Connect: Foreman as the "Prusa Connect" server of a Prusa printer
//! (Prusa-Firmware-Buddy `src/connect/`), so a PrusaLink printer gets what its
//! local API lacks: G-code (jog, home, temperatures, fans, extrude, console),
//! live telemetry and answers to the dialogs on its screen. Nothing of Prusa's
//! runs in between: the printer's `[service::connect]` host points at Foreman.
//!
//! The protocol, as the firmware speaks it:
//! - Registration: `POST /p/register` (JSON `sn`, `fingerprint`, `printer_type`,
//!   `firmware`) → `200` with a `Code` header the printer shows on its screen;
//!   it then polls `GET /p/register` (header `Code`) → `202` until paired, then
//!   `200` with a `Token` header. A token can also come in the printer's
//!   `prusa_printer_settings.ini` (Foreman writes it).
//! - Every later request carries `Fingerprint` and `Token` headers.
//! - Websocket firmware (MINI, MK3.5, MK4, XL, CORE One): `GET /p/ws`, subprotocol
//!   `prusa-connect`. The printer sends telemetry and events as JSON text frames
//!   (an event has an `"event"` field). The server sends a command as one frame:
//!   a type byte (`J` JSON, `G` G-code), the command id as 8 hex digits, the body.
//! - HTTP firmware: `POST /p/telemetry` and `POST /p/events`; the answer is `204`,
//!   or `200` with a `Command-Id` header and a JSON (`application/json`) or G-code
//!   (`text/x.gcode`) body.
//! - Commands run one at a time (a second one is `REJECTED` "Processing other
//!   command"). G-code: `ACCEPTED`, runs in the background, then `FINISHED` (or
//!   `FAILED`). Pause / resume / stop / dialog answers: `FINISHED` or `REJECTED`.
//!   A command is at most 512 bytes with its header: longer G-code is split.
//! - JSON commands: `{"command": "PAUSE_PRINT" | "RESUME_PRINT" | "STOP_PRINT" |
//!   "DIALOG_ACTION" | …, "kwargs": {…}}`; `DIALOG_ACTION` takes `dialog_id` and
//!   `button` (a button name the printer sent).

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex as AsyncMutex};

use crate::{error::AppError, events::PrinterDialog, events::TempReading};

/// Largest command body the printer takes (512-byte buffer, 9-byte header).
pub const MAX_COMMAND_BYTES: usize = 500;
/// How long a command may wait to be accepted.
pub const ACCEPT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a running G-code (homing, heating) holds the queue at most.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(600);
/// An HTTP-mode printer is live while it posted within this (it posts at least
/// every 5 s, 15 s with a websocket).
pub const LIVE_WITHIN: Duration = Duration::from_secs(25);
/// A registration code waits this long to be paired.
pub const PAIR_WITHIN: Duration = Duration::from_secs(15 * 60);
/// Connect tokens are at most 20 characters (firmware `CONNECT_TOKEN_LEN`).
pub const TOKEN_LEN: usize = 20;

/// A command for the printer.
#[derive(Debug, Clone, PartialEq)]
pub enum Outbound {
    Json(Value),
    Gcode(String),
}

impl Outbound {
    fn type_byte(&self) -> u8 {
        match self {
            Outbound::Json(_) => b'J',
            Outbound::Gcode(_) => b'G',
        }
    }
    pub fn body(&self) -> Vec<u8> {
        match self {
            Outbound::Json(v) => v.to_string().into_bytes(),
            Outbound::Gcode(g) => g.as_bytes().to_vec(),
        }
    }
    pub fn content_type(&self) -> &'static str {
        match self {
            Outbound::Json(_) => "application/json",
            Outbound::Gcode(_) => "text/x.gcode",
        }
    }
    /// The websocket frame: type byte, id as 8 hex digits, body.
    pub fn ws_frame(&self, id: u32) -> Vec<u8> {
        let mut f = Vec::with_capacity(9 + MAX_COMMAND_BYTES);
        f.push(self.type_byte());
        f.extend_from_slice(format!("{id:08X}").as_bytes());
        f.extend_from_slice(&self.body());
        f
    }
}

/// `DIALOG_ACTION`: press `button` on dialog `dialog_id`.
pub fn dialog_action(dialog_id: u32, button: &str) -> Outbound {
    Outbound::Json(serde_json::json!({
        "command": "DIALOG_ACTION",
        "kwargs": { "dialog_id": dialog_id, "button": button },
    }))
}

/// G-code lines → commands of at most [`MAX_COMMAND_BYTES`] (whole lines each).
pub fn gcode_chunks(lines: &[String]) -> Result<Vec<Outbound>, AppError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for l in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        if l.len() + 1 > MAX_COMMAND_BYTES {
            return Err(AppError::InvalidInput(format!(
                "G-code line too long for the printer ({} bytes)",
                l.len()
            )));
        }
        if !cur.is_empty() && cur.len() + l.len() + 1 > MAX_COMMAND_BYTES {
            out.push(Outbound::Gcode(std::mem::take(&mut cur)));
        }
        cur.push_str(l);
        cur.push('\n');
    }
    if !cur.is_empty() {
        out.push(Outbound::Gcode(cur));
    }
    if out.is_empty() {
        return Err(AppError::InvalidInput("no G-code to send".into()));
    }
    Ok(out)
}

/// What the printer last told Foreman over Connect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConnectView {
    /// `IDLE`, `BUSY`, `PRINTING`, `PAUSED`, `FINISHED`, `STOPPED`, `READY`,
    /// `ERROR`, `ATTENTION`, `UNKNOWN`.
    pub state: String,
    pub nozzle: Option<TempReading>,
    pub bed: Option<TempReading>,
    /// When a temperature or target last came in. The printer sends full telemetry
    /// only now and then (MK4-emu: nothing for over a minute after a target
    /// change), so a reading older than the PrusaLink poll must not hide it.
    pub temps_at: Option<Instant>,
    pub axis: [Option<f64>; 3],
    pub print_fan_rpm: Option<f64>,
    pub progress: Option<f64>,
    pub job_id: Option<i64>,
    pub dialog: Option<PrinterDialog>,
    /// The dialog last shown, in case a message without its id came in between.
    last_dialog: Option<PrinterDialog>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub printer_type: Option<String>,
    /// The printer's PrusaLink password, sent in its INFO event.
    pub prusalink_password: Option<String>,
}

/// A temperature reading from a message's `actual` and `target` fields, either of
/// which may be missing: the missing half comes from `prev` (a target with no
/// reading yet has an unknown actual, so it waits for one). None when neither came.
fn reading(
    prev: Option<&TempReading>,
    actual: Option<f64>,
    target: Option<f64>,
) -> Option<TempReading> {
    match (actual, target, prev) {
        (None, None, _) | (None, Some(_), None) => None,
        (Some(actual), target, prev) => Some(TempReading {
            actual,
            target: target.or(prev.map(|p| p.target)).unwrap_or(0.0),
        }),
        (None, Some(target), Some(p)) => Some(TempReading {
            actual: p.actual,
            target,
        }),
    }
}

impl ConnectView {
    /// Merge a message (telemetry, or an event: it has `"event"`).
    pub fn apply(&mut self, v: &Value) {
        let f = |p: &str| v.pointer(p).and_then(Value::as_f64);
        // A target that is sent counts, null meaning off (0); only a missing one is "not sent".
        let tg = |x: Option<&Value>| x.map(|t| t.as_f64().unwrap_or(0.0));
        if let Some(s) = v.get("state").and_then(Value::as_str) {
            self.state = s.to_ascii_uppercase();
        }
        // Telemetry: temperatures, positions, progress. A target may come without
        // its temperature (and the other way round): keep the half not sent.
        if let Some(b) = reading(
            self.bed.as_ref(),
            f("/temp_bed"),
            tg(v.pointer("/target_bed")),
        ) {
            self.bed = Some(b);
            self.temps_at = Some(Instant::now());
        }
        // Top-level nozzle fields (MK4 websocket telemetry); `tools` below wins.
        if let Some(n) = reading(
            self.nozzle.as_ref(),
            f("/temp_nozzle"),
            tg(v.pointer("/target_nozzle")),
        ) {
            self.nozzle = Some(n);
            self.temps_at = Some(Instant::now());
        }
        if let Some(tools) = v.get("tools").and_then(Value::as_object) {
            // The active print head, else tool "0".
            let head = tools
                .values()
                .find(|t| {
                    t.get("active").and_then(Value::as_bool) == Some(true)
                        && t.get("nozzle_temp").is_some()
                })
                .or_else(|| tools.get("0"));
            if let Some(h) = head {
                let g = |k: &str| h.get(k).and_then(Value::as_f64);
                if let Some(n) = reading(
                    self.nozzle.as_ref(),
                    g("nozzle_temp"),
                    tg(h.get("nozzle_target_temp")),
                ) {
                    self.nozzle = Some(n);
                    self.temps_at = Some(Instant::now());
                }
                self.print_fan_rpm = h.get("print_fan_rpm").and_then(Value::as_f64);
            }
        }
        for (i, k) in ["/axis_x", "/axis_y", "/axis_z"].iter().enumerate() {
            if let Some(a) = f(k) {
                self.axis[i] = Some(a);
            }
        }
        if v.get("event").is_none() {
            self.job_id = v.get("job_id").and_then(Value::as_i64);
            self.progress = f("/progress").map(|p| (p / 100.0).clamp(0.0, 1.0));
        }
        // A dialog: its id on every message; text and buttons on events.
        // A dialog that goes and comes back with the same id keeps its text and buttons.
        match v.get("dialog_id").and_then(Value::as_u64) {
            None => {
                if v.get("state").is_some() {
                    if let Some(d) = self.dialog.take() {
                        self.last_dialog = Some(d);
                    }
                }
            }
            Some(id) => {
                let id = id as u32;
                if self.dialog.as_ref().is_none_or(|d| d.id != id) {
                    self.dialog = match self.last_dialog.take() {
                        Some(last) if last.id == id => Some(last),
                        _ => Some(PrinterDialog {
                            id,
                            ..Default::default()
                        }),
                    };
                }
                let data = v.get("data").filter(|_| v.get("event").is_some());
                if let (Some(d), Some(data)) = (self.dialog.as_mut(), data) {
                    let s = |k: &str| {
                        data.get(k)
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    };
                    if let Some(b) = data.get("buttons").and_then(Value::as_array) {
                        d.buttons = b
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect();
                        d.code = s("code");
                        d.title = s("title");
                        d.text = s("text");
                        d.describe();
                    }
                }
            }
        }
        if v.get("event").and_then(Value::as_str) == Some("INFO") {
            let d = v.get("data").unwrap_or(&Value::Null);
            let s = |k: &str| {
                d.get(k)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            self.serial = s("sn").or(self.serial.take());
            self.firmware = s("firmware").or(self.firmware.take());
            self.printer_type = s("printer_type").or(self.printer_type.take());
            self.prusalink_password = s("api_key").or(self.prusalink_password.take());
        }
    }
}

/// How the printer talks to Foreman.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    Websocket,
    Http,
}

/// Where a running command is.
struct Waiter {
    accepted: Option<oneshot::Sender<Result<(), String>>>,
    done: Option<oneshot::Sender<Result<(), String>>>,
}

#[derive(Default)]
struct Session {
    view: ConnectView,
    last_seen: Option<Instant>,
    mode: Option<LinkMode>,
    /// Frames to the printer's websocket.
    ws: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// HTTP mode: commands handed out with the next POST answer.
    http_queue: VecDeque<(u32, Outbound)>,
    waiters: HashMap<u32, Waiter>,
}

/// A printer asking to be paired (`POST /p/register`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Registration {
    pub code: String,
    pub serial: Option<String>,
    pub printer_type: Option<String>,
    pub firmware: Option<String>,
    #[serde(skip)]
    pub fingerprint: Option<String>,
    #[serde(skip)]
    pub at: Option<Instant>,
    /// Set once paired: handed out on the printer's next poll.
    #[serde(skip)]
    pub token: Option<String>,
}

/// Link state for the UI.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct LinkInfo {
    pub live: bool,
    pub mode: Option<LinkMode>,
    pub last_seen_secs: Option<u64>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
}

/// All Connect sessions of this server.
pub struct ConnectHub {
    sessions: std::sync::Mutex<HashMap<i64, Session>>,
    /// One command at a time per printer.
    queues: std::sync::Mutex<HashMap<i64, Arc<AsyncMutex<()>>>>,
    registrations: std::sync::Mutex<Vec<Registration>>,
    next_id: AtomicU32,
    /// A printer's view changed (its id): drivers re-publish.
    changed: broadcast::Sender<i64>,
}

impl Default for ConnectHub {
    fn default() -> Self {
        Self::new()
    }
}

/// A random string of `len` characters from `alphabet` (at most 256 symbols; the
/// tiny modulo bias is fine for pairing codes and tokens of this length).
fn random_string(len: usize, alphabet: &[u8]) -> Result<String, AppError> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| AppError::Internal(format!("getrandom: {e}")))?;
    Ok(bytes
        .iter()
        .map(|b| alphabet[*b as usize % alphabet.len()] as char)
        .collect())
}

/// A new Connect token (letters and digits, [`TOKEN_LEN`] long).
pub fn new_token() -> Result<String, AppError> {
    random_string(
        TOKEN_LEN,
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
    )
}

impl ConnectHub {
    pub fn new() -> Self {
        Self {
            sessions: Default::default(),
            queues: Default::default(),
            registrations: Default::default(),
            next_id: AtomicU32::new(1),
            changed: broadcast::channel(64).0,
        }
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<i64, Session>> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Changes of any printer's view (its id).
    pub fn subscribe(&self) -> broadcast::Receiver<i64> {
        self.changed.subscribe()
    }

    /// A message from the printer (telemetry or event).
    pub fn on_message(&self, printer_id: i64, mode: LinkMode, v: &Value) {
        let before;
        {
            let mut all = self.sessions();
            let s = all.entry(printer_id).or_default();
            s.last_seen = Some(Instant::now());
            s.mode = Some(mode);
            before = s.view.clone();
            s.view.apply(v);
            if let (Some(ev), Some(id)) = (
                v.get("event").and_then(Value::as_str),
                v.get("command_id").and_then(Value::as_u64),
            ) {
                let id = id as u32;
                let reason = || {
                    v.get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("refused by the printer")
                        .to_owned()
                };
                if let Some(w) = s.waiters.get_mut(&id) {
                    match ev {
                        "ACCEPTED" => {
                            if let Some(a) = w.accepted.take() {
                                let _ = a.send(Ok(()));
                            }
                        }
                        "FINISHED" | "REJECTED" | "FAILED" => {
                            let r = if ev == "FINISHED" {
                                Ok(())
                            } else {
                                Err(reason())
                            };
                            if let Some(a) = w.accepted.take() {
                                let _ = a.send(r.clone());
                            }
                            if let Some(d) = w.done.take() {
                                let _ = d.send(r);
                            }
                            s.waiters.remove(&id);
                        }
                        _ => {}
                    }
                }
            }
            if s.view == before {
                return;
            }
        }
        let _ = self.changed.send(printer_id);
    }

    /// The printer's websocket opened: frames for it go to `tx`.
    pub fn ws_opened(&self, printer_id: i64, tx: mpsc::UnboundedSender<Vec<u8>>) {
        {
            let mut all = self.sessions();
            let s = all.entry(printer_id).or_default();
            s.ws = Some(tx);
            s.mode = Some(LinkMode::Websocket);
            s.last_seen = Some(Instant::now());
        }
        let _ = self.changed.send(printer_id);
    }

    /// The printer's websocket closed: running commands fail, the link is down.
    pub fn ws_closed(&self, printer_id: i64) {
        {
            let mut all = self.sessions();
            if let Some(s) = all.get_mut(&printer_id) {
                s.ws = None;
                s.last_seen = None;
                for (_, mut w) in s.waiters.drain() {
                    if let Some(a) = w.accepted.take() {
                        let _ = a.send(Err("the printer disconnected".into()));
                    }
                    if let Some(d) = w.done.take() {
                        let _ = d.send(Err("the printer disconnected".into()));
                    }
                }
            }
        }
        let _ = self.changed.send(printer_id);
    }

    /// Forget a printer (unlinked or removed).
    pub fn forget(&self, printer_id: i64) {
        self.sessions().remove(&printer_id);
        let _ = self.changed.send(printer_id);
    }

    /// HTTP mode: the next command for the printer, handed out with a POST answer.
    pub fn take_http_command(&self, printer_id: i64) -> Option<(u32, Outbound)> {
        self.sessions()
            .get_mut(&printer_id)
            .and_then(|s| s.http_queue.pop_front())
    }

    /// The printer talks to Foreman now.
    pub fn is_live(&self, printer_id: i64) -> bool {
        self.sessions().get(&printer_id).is_some_and(Self::live)
    }

    fn live(s: &Session) -> bool {
        s.ws.is_some() || s.last_seen.is_some_and(|t| t.elapsed() < LIVE_WITHIN)
    }

    /// What the printer last reported, while it is live.
    pub fn view(&self, printer_id: i64) -> Option<ConnectView> {
        self.sessions()
            .get(&printer_id)
            .filter(|s| Self::live(s))
            .map(|s| s.view.clone())
    }

    pub fn link_info(&self, printer_id: i64) -> LinkInfo {
        let all = self.sessions();
        let s = all.get(&printer_id);
        LinkInfo {
            live: s.is_some_and(Self::live),
            mode: s.and_then(|s| s.mode),
            last_seen_secs: s.and_then(|s| s.last_seen).map(|t| t.elapsed().as_secs()),
            serial: s.and_then(|s| s.view.serial.clone()),
            firmware: s.and_then(|s| s.view.firmware.clone()),
        }
    }

    /// Send one command and wait until the printer took it (`ACCEPTED`, or a final
    /// `FINISHED`). The queue stays held until it has finished, so the next
    /// command waits its turn instead of being refused.
    pub async fn execute(&self, printer_id: i64, cmd: Outbound) -> Result<(), AppError> {
        if cmd.body().len() > MAX_COMMAND_BYTES {
            return Err(AppError::InvalidInput(
                "command too long for the printer".into(),
            ));
        }
        let queue = {
            let mut q = self.queues.lock().unwrap_or_else(|p| p.into_inner());
            Arc::clone(q.entry(printer_id).or_default())
        };
        let guard = match tokio::time::timeout(RUN_TIMEOUT, queue.lock_owned()).await {
            Ok(g) => g,
            Err(_) => {
                return Err(AppError::Driver(
                    "the printer is still busy with an earlier command".into(),
                ))
            }
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (acc_tx, acc_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        {
            let mut all = self.sessions();
            let s = all
                .get_mut(&printer_id)
                .filter(|s| Self::live(s))
                .ok_or_else(|| {
                    AppError::Driver(
                    "the printer isn't connected to Foreman Connect (check its Connect settings)"
                        .into(),
                )
                })?;
            s.waiters.insert(
                id,
                Waiter {
                    accepted: Some(acc_tx),
                    done: Some(done_tx),
                },
            );
            match &s.ws {
                Some(ws) => {
                    if ws.send(cmd.ws_frame(id)).is_err() {
                        s.waiters.remove(&id);
                        return Err(AppError::Driver("the printer disconnected".into()));
                    }
                }
                None => s.http_queue.push_back((id, cmd)),
            }
        }
        let accepted = tokio::time::timeout(ACCEPT_TIMEOUT, acc_rx).await;
        let result = match accepted {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(reason))) => Err(AppError::Driver(format!("the printer refused: {reason}"))),
            Ok(Err(_)) => Err(AppError::Driver("the printer disconnected".into())),
            Err(_) => Err(AppError::Driver(
                "the printer didn't take the command within 15 s".into(),
            )),
        };
        if result.is_err() {
            self.drop_waiter(printer_id, id);
            return result;
        }
        // Hold the queue until the command has run (or a generous timeout).
        tokio::spawn(async move {
            let _ = tokio::time::timeout(RUN_TIMEOUT, done_rx).await;
            drop(guard);
        });
        Ok(())
    }

    fn drop_waiter(&self, printer_id: i64, id: u32) {
        let mut all = self.sessions();
        if let Some(s) = all.get_mut(&printer_id) {
            s.waiters.remove(&id);
            s.http_queue.retain(|(i, _)| *i != id);
        }
    }

    /// Send G-code lines (split into commands as needed), in order.
    pub async fn gcode(&self, printer_id: i64, lines: &[String]) -> Result<(), AppError> {
        for chunk in gcode_chunks(lines)? {
            self.execute(printer_id, chunk).await?;
        }
        Ok(())
    }

    // -- Registration --------------------------------------------------------

    fn registrations(&self) -> std::sync::MutexGuard<'_, Vec<Registration>> {
        let mut r = self.registrations.lock().unwrap_or_else(|p| p.into_inner());
        r.retain(|x| x.at.is_some_and(|t| t.elapsed() < PAIR_WITHIN));
        r
    }

    /// `POST /p/register`: a new code for the printer to show.
    pub fn register(&self, body: &Value) -> Result<String, AppError> {
        let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut regs = self.registrations();
        let fingerprint = s("fingerprint");
        // The same printer asking again replaces its earlier request.
        regs.retain(|r| fingerprint.is_none() || r.fingerprint != fingerprint);
        let code = loop {
            let c = random_string(8, b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789")?;
            if !regs.iter().any(|r| r.code == c) {
                break c;
            }
        };
        regs.push(Registration {
            code: code.clone(),
            serial: s("sn"),
            printer_type: s("printer_type"),
            firmware: s("firmware"),
            fingerprint,
            at: Some(Instant::now()),
            token: None,
        });
        Ok(code)
    }

    /// `GET /p/register`: the token once paired (and the request is done), else None.
    pub fn poll_registration(&self, code: &str) -> Option<String> {
        let mut regs = self.registrations();
        let i = regs
            .iter()
            .position(|r| r.code.eq_ignore_ascii_case(code))?;
        let token = regs[i].token.clone()?;
        regs.remove(i);
        Some(token)
    }

    /// Printers waiting to be paired.
    pub fn pending_registrations(&self) -> Vec<Registration> {
        self.registrations()
            .iter()
            .filter(|r| r.token.is_none())
            .cloned()
            .collect()
    }

    /// Pair the registration with this code: its printer gets `token` on its next poll.
    pub fn pair(&self, code: &str, token: &str) -> Result<Registration, AppError> {
        let code = code.trim();
        let mut regs = self.registrations();
        let r = regs
            .iter_mut()
            .find(|r| r.code.eq_ignore_ascii_case(code) && r.token.is_none())
            .ok_or_else(|| {
                AppError::InvalidInput(
                    "no printer is waiting with that code (it is shown on the printer's screen \
                     after \"Add printer to Connect\")"
                        .into(),
                )
            })?;
        r.token = Some(token.to_owned());
        Ok(r.clone())
    }
}

/// `prusa_printer_settings.ini` that points a printer at Foreman (copy it to the
/// root of the printer's USB drive, then load it in the printer's Connect menu).
pub fn settings_ini(host: &str, port: u16, token: &str) -> String {
    format!(
        "# Foreman Connect: this printer talks to Foreman at {host}:{port}.\n\
         # Copy to the USB drive's root, then in the printer's Connect menu\n\
         # (Settings > Network): Load Settings, and switch Enabled on.\n\
         [service::connect]\n\
         hostname = {host}\n\
         port = {port}\n\
         tls = false\n\
         token = {token}\n"
    )
}

#[cfg(test)]
#[path = "prusa_connect_tests.rs"]
mod tests;
