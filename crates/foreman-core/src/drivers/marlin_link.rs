//! One connection to a Marlin printer: a task that owns the socket and sends one
//! command at a time, line-numbered and checksummed, waiting for its `ok`.
//!
//! - Every command goes out as `N<n> <cmd>*<cs>`; the link starts with `M110 N0`.
//! - `Resend: N` (after a checksum or line-number error) is honoured: line N is sent
//!   again on the `ok` that follows, before anything new.
//! - `echo:busy: processing` keeps a slow command alive.
//! - A command with no answer in time is sent once more with the same number (if
//!   Marlin already had it, it answers `Resend: N+1`, i.e. "got it"); a second
//!   timeout ends the link.
//! - `start` (the firmware rebooted) and a closed socket end the link.
//!
//! Every line received goes to the `on_line` callback first (temperatures, SD
//! reports, host actions), whether it answers a command or not.

use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot},
    time::Instant,
};
use tracing::{debug, warn};

use super::marlin_proto::{classify, is_slow, numbered, Reply};
use crate::error::AppError;

/// How long a normal command may go without `ok` (or `busy`).
pub const CMD_TIMEOUT: Duration = Duration::from_secs(20);
/// Heating, homing, probing, dwell: Marlin answers when done.
pub const SLOW_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Sent lines kept for resends.
const HISTORY: usize = 64;

/// Why a link ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkEnd {
    /// The socket closed or failed.
    Closed(String),
    /// The firmware rebooted (`start`).
    Restarted,
    /// No answer to a command, twice.
    Timeout(String),
    /// The driver dropped its handle.
    Shutdown,
}

impl std::fmt::Display for LinkEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed(e) => write!(f, "connection closed: {e}"),
            Self::Restarted => write!(f, "the printer restarted"),
            Self::Timeout(c) => write!(f, "no answer to {c}"),
            Self::Shutdown => write!(f, "disconnected"),
        }
    }
}

struct Request {
    cmd: String,
    timeout: Duration,
    reply: oneshot::Sender<Result<Vec<String>, AppError>>,
}

/// Send commands over a running link. Cheap to clone.
#[derive(Clone)]
pub struct LinkHandle {
    tx: mpsc::Sender<Request>,
}

impl LinkHandle {
    /// Send one command and wait for its `ok`. Returns the lines Marlin sent
    /// before the `ok` (and the `ok` line itself, last).
    pub async fn cmd(&self, cmd: &str) -> Result<Vec<String>, AppError> {
        let timeout = if is_slow(cmd) {
            SLOW_TIMEOUT
        } else {
            CMD_TIMEOUT
        };
        self.cmd_with(cmd, timeout).await
    }

    pub async fn cmd_with(&self, cmd: &str, timeout: Duration) -> Result<Vec<String>, AppError> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Request {
                cmd: cmd.trim().to_owned(),
                timeout,
                reply: tx,
            })
            .await
            .map_err(|_| AppError::Driver("Marlin: not connected".into()))?;
        rx.await
            .map_err(|_| AppError::Driver("Marlin: connection lost".into()))?
    }

    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

struct Outstanding {
    n: u64,
    cmd: String,
    reply: oneshot::Sender<Result<Vec<String>, AppError>>,
    lines: Vec<String>,
    timeout: Duration,
    deadline: Instant,
    retried: bool,
}

/// Start a link over `stream`. Returns the handle and the task's join handle,
/// which yields why the link ended. A `start` line within `boot_grace` of opening
/// is the board booting because we connected (bridges that reset it), not a restart.
pub fn spawn<S, F>(
    stream: S,
    boot_grace: Duration,
    on_line: F,
) -> (LinkHandle, tokio::task::JoinHandle<LinkEnd>)
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    F: Fn(&str) + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::channel(32);
    let task = tokio::spawn(run(stream, rx, boot_grace, on_line));
    (LinkHandle { tx }, task)
}

async fn run<S, F>(
    stream: S,
    mut rx: mpsc::Receiver<Request>,
    boot_grace: Duration,
    on_line: F,
) -> LinkEnd
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    F: Fn(&str) + Send + Sync + 'static,
{
    let opened = Instant::now();
    let restarted = |l: &str| classify(l) == Reply::Start && opened.elapsed() >= boot_grace;
    let (rd, mut wr) = tokio::io::split(stream);
    let mut reader = BufReader::new(rd).lines();
    let mut history: HashMap<u64, String> = HashMap::new();
    let mut order: VecDeque<u64> = VecDeque::new();
    // M110 N0 goes out as line 0: the next is 1.
    let mut next_n: u64 = 0;
    let mut out: Option<Outstanding> = None;
    let mut resends: VecDeque<u64> = VecDeque::new();
    // The link opens with M110 N0 (Marlin skips the sequence check for M110).
    let (first_tx, _first_rx) = oneshot::channel();
    let mut pending_first = Some(Request {
        cmd: "M110 N0".into(),
        timeout: CMD_TIMEOUT,
        reply: first_tx,
    });

    let end = loop {
        // Next command when nothing is outstanding.
        if out.is_none() {
            let req = match pending_first.take() {
                Some(r) => r,
                None => {
                    tokio::select! {
                        r = rx.recv() => match r {
                            Some(r) => r,
                            None => break LinkEnd::Shutdown,
                        },
                        l = reader.next_line() => match l {
                            Ok(Some(l)) => {
                                let l = l.trim();
                                if l.is_empty() { continue; }
                                on_line(l);
                                if restarted(l) {
                                    break LinkEnd::Restarted;
                                }
                                continue;
                            }
                            Ok(None) => break LinkEnd::Closed("closed by the printer".into()),
                            Err(e) => break LinkEnd::Closed(e.to_string()),
                        },
                    }
                }
            };
            let n = next_n;
            next_n += 1;
            let line = numbered(n, &req.cmd);
            history.insert(n, line.clone());
            order.push_back(n);
            while order.len() > HISTORY {
                if let Some(old) = order.pop_front() {
                    history.remove(&old);
                }
            }
            if let Err(e) = write_line(&mut wr, &line).await {
                let _ = req
                    .reply
                    .send(Err(AppError::Driver(format!("Marlin: send failed: {e}"))));
                break LinkEnd::Closed(e.to_string());
            }
            resends.clear();
            out = Some(Outstanding {
                n,
                cmd: req.cmd,
                reply: req.reply,
                lines: Vec::new(),
                timeout: req.timeout,
                deadline: Instant::now() + req.timeout,
                retried: false,
            });
            continue;
        }

        // Waiting for the outstanding command's ok.
        let deadline = out
            .as_ref()
            .map(|o| o.deadline)
            .unwrap_or_else(|| Instant::now() + CMD_TIMEOUT);
        tokio::select! {
            l = reader.next_line() => {
                let l = match l {
                    Ok(Some(l)) => l,
                    Ok(None) => break LinkEnd::Closed("closed by the printer".into()),
                    Err(e) => break LinkEnd::Closed(e.to_string()),
                };
                let l = l.trim();
                if l.is_empty() {
                    continue;
                }
                on_line(l);
                let Some(o) = out.as_mut() else { continue };
                match classify(l) {
                    Reply::Ok => {
                        if let Some(r) = resends.pop_front() {
                            // The ok after "Resend: r": send line r again.
                            match history.get(&r) {
                                Some(line) => {
                                    debug!(line = r, "marlin: resending");
                                    if let Err(e) = write_line(&mut wr, line).await {
                                        break LinkEnd::Closed(e.to_string());
                                    }
                                    o.deadline = Instant::now() + o.timeout;
                                }
                                None => {
                                    warn!(line = r, "marlin: resend asked for a line no longer kept");
                                }
                            }
                            continue;
                        }
                        let mut done = match out.take() {
                            Some(o) => o,
                            None => continue,
                        };
                        done.lines.push(l.to_owned());
                        let _ = done.reply.send(Ok(done.lines));
                    }
                    Reply::Resend(r) => {
                        // r ≤ n: lines r..=n are resent, one per ok. r = n+1: Marlin
                        // already has line n (a retried send); its ok follows.
                        if r <= o.n && history.contains_key(&r) {
                            resends = (r..=o.n).collect();
                        }
                        o.deadline = Instant::now() + o.timeout;
                    }
                    Reply::Busy => o.deadline = Instant::now() + o.timeout,
                    Reply::LineError => {}
                    Reply::Start if !restarted(l) => {}
                    Reply::Start => {
                        let o = out.take();
                        if let Some(o) = o {
                            let _ = o.reply.send(Err(AppError::Driver(
                                "Marlin: the printer restarted".into(),
                            )));
                        }
                        break LinkEnd::Restarted;
                    }
                    Reply::Error(_) | Reply::Other => o.lines.push(l.to_owned()),
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                let Some(o) = out.as_mut() else { continue };
                if o.retried {
                    let cmd = o.cmd.clone();
                    if let Some(o) = out.take() {
                        let _ = o.reply.send(Err(AppError::Driver(format!(
                            "Marlin: no answer to {cmd}"
                        ))));
                    }
                    break LinkEnd::Timeout(cmd);
                }
                // Once more with the same number: Marlin runs it if it never got
                // it, or answers "Resend: n+1" + ok if it did.
                o.retried = true;
                o.deadline = Instant::now() + o.timeout;
                warn!(line = o.n, cmd = %o.cmd, "marlin: no ok in time; sending the line again");
                if let Some(line) = history.get(&o.n) {
                    if let Err(e) = write_line(&mut wr, line).await {
                        break LinkEnd::Closed(e.to_string());
                    }
                }
            }
        }
    };
    if let Some(o) = out.take() {
        let _ = o
            .reply
            .send(Err(AppError::Driver(format!("Marlin: {end}"))));
    }
    // Refuse what is still queued.
    rx.close();
    while let Ok(r) = rx.try_recv() {
        let _ = r
            .reply
            .send(Err(AppError::Driver(format!("Marlin: {end}"))));
    }
    end
}

async fn write_line<W: AsyncWrite + Unpin>(w: &mut W, line: &str) -> std::io::Result<()> {
    w.write_all(line.as_bytes()).await?;
    w.write_all(b"\n").await?;
    w.flush().await
}
