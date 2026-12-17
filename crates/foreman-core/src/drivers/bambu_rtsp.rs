//! The X1 / X2D / H2D chamber camera: H.264 over RTSPS (TLS, port 322).
//!
//! The printer reports it as `ipcam.rtsp_url` (`rtsps://<ip>:322/streaming/live/1`);
//! login `bblp` / access code. A minimal RTSP 1.0 client (RFC 2326): DESCRIBE, SETUP
//! with RTP interleaved on the TLS connection, PLAY; then RTP (RFC 3550) carrying
//! H.264 (RFC 6184: single NAL units, STAP-A, FU-A) is put back together into
//! Annex-B access units. Foreman does not decode them: the browser does (WebCodecs).
//!
//! Blocking: use it from a blocking task. The access code goes to the printer only.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use base64::Engine;

use crate::error::AppError;

/// The stream path every RTSPS Bambu printer reports.
pub const PATH: &str = "/streaming/live/1";
const PORT: u16 = 322;
const USER: &str = "bblp";
/// Largest access unit accepted (a 1080p keyframe is ~100-300 kB).
const MAX_AU: usize = 4 << 20;
/// RTSP sessions time out after about 60 s without a request.
const KEEPALIVE: Duration = Duration::from_secs(25);

fn err(what: impl std::fmt::Display) -> AppError {
    AppError::Driver(format!("camera (rtsp): {what}"))
}

/// One frame: Annex-B NAL units (`00 00 00 01` before each).
#[derive(Debug, Clone, PartialEq)]
pub struct AccessUnit {
    /// An IDR frame, with SPS and PPS in front: a decoder can start here.
    pub key: bool,
    /// RTP timestamp, 90 kHz.
    pub ts: u32,
    pub data: Vec<u8>,
}

/// WebCodecs codec string from an SPS NAL (`avc1.PPCCLL`).
pub fn codec_string(sps: &[u8]) -> Option<String> {
    (sps.len() >= 4).then(|| format!("avc1.{:02x}{:02x}{:02x}", sps[1], sps[2], sps[3]))
}

/// What the client reads from DESCRIBE's SDP.
#[derive(Debug, Default, PartialEq)]
struct Sdp {
    control: Option<String>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
}

fn parse_sdp(sdp: &str) -> Sdp {
    let mut out = Sdp::default();
    let mut in_video = false;
    for line in sdp.lines().map(str::trim) {
        if let Some(m) = line.strip_prefix("m=") {
            in_video = m.starts_with("video");
            continue;
        }
        if !in_video {
            continue;
        }
        if let Some(c) = line.strip_prefix("a=control:") {
            out.control = Some(c.trim().to_owned());
        } else if let Some(fmtp) = line.strip_prefix("a=fmtp:") {
            for kv in fmtp.split(';').map(str::trim) {
                let kv = kv.split_once(' ').map_or(kv, |(_, rest)| rest).trim();
                if let Some(sets) = kv.strip_prefix("sprop-parameter-sets=") {
                    let b64 = base64::engine::general_purpose::STANDARD;
                    let mut it = sets.split(',').filter_map(|s| b64.decode(s.trim()).ok());
                    out.sps = it.next();
                    out.pps = it.next();
                }
            }
        }
    }
    out
}

/// `Authorization` for an RTSP request: Digest (RFC 2617, no qop) or Basic.
#[derive(Debug, Clone)]
enum Auth {
    None,
    Basic,
    Digest { realm: String, nonce: String },
}

fn header_param(h: &str, key: &str) -> Option<String> {
    let i = h.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = h.get(i..)?;
    Some(rest[..rest.find('"')?].to_owned())
}

impl Auth {
    fn from_challenge(www: &str) -> Self {
        if www.trim_start().to_ascii_lowercase().starts_with("digest") {
            match (header_param(www, "realm"), header_param(www, "nonce")) {
                (Some(realm), Some(nonce)) => Auth::Digest { realm, nonce },
                _ => Auth::Basic,
            }
        } else {
            Auth::Basic
        }
    }

    fn header(&self, method: &str, uri: &str, code: &str) -> Option<String> {
        match self {
            Auth::None => None,
            Auth::Basic => Some(format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{code}"))
            )),
            Auth::Digest { realm, nonce } => {
                let ha1 = md5::compute(format!("{USER}:{realm}:{code}"));
                let ha2 = md5::compute(format!("{method}:{uri}"));
                let resp = md5::compute(format!("{ha1:x}:{nonce}:{ha2:x}"));
                Some(format!(
                    "Digest username=\"{USER}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", response=\"{resp:x}\""
                ))
            }
        }
    }
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Puts RTP H.264 packets back together into access units.
#[derive(Debug, Default)]
pub struct Depacketizer {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    nals: Vec<Vec<u8>>,
    fu: Option<Vec<u8>>,
    ts: Option<u32>,
    last_seq: Option<u16>,
    /// A packet went missing: drop frames until the next keyframe.
    broken: bool,
    /// Nothing sent yet: wait for a keyframe.
    started: bool,
}

impl Depacketizer {
    fn with_params(sps: Option<Vec<u8>>, pps: Option<Vec<u8>>) -> Self {
        Self {
            sps,
            pps,
            ..Self::default()
        }
    }

    /// The codec string, once an SPS is known.
    pub fn codec(&self) -> Option<String> {
        self.sps.as_deref().and_then(codec_string)
    }

    /// Feed one RTP packet; returns a finished access unit when this packet ends one.
    pub fn push(&mut self, pkt: &[u8]) -> Option<AccessUnit> {
        if pkt.len() < 12 || pkt[0] >> 6 != 2 {
            return None;
        }
        let cc = usize::from(pkt[0] & 0x0F);
        let ext = pkt[0] & 0x10 != 0;
        let marker = pkt[1] & 0x80 != 0;
        let seq = u16::from_be_bytes([pkt[2], pkt[3]]);
        let ts = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let mut off = 12 + 4 * cc;
        if ext {
            let words = pkt.get(off + 2..off + 4)?;
            off += 4 + 4 * usize::from(u16::from_be_bytes([words[0], words[1]]));
        }
        let mut payload = pkt.get(off..)?;
        if pkt[0] & 0x20 != 0 {
            // Padding: the last byte says how much.
            let pad = usize::from(*payload.last()?);
            payload = payload.get(..payload.len().checked_sub(pad)?)?;
        }
        if let Some(prev) = self.last_seq {
            if seq != prev.wrapping_add(1) {
                self.broken = true;
                self.fu = None;
            }
        }
        self.last_seq = Some(seq);

        // A new timestamp without a marker on the previous frame: close it first.
        let mut out = None;
        if self.ts.is_some_and(|t| t != ts) && !self.nals.is_empty() {
            out = self.finish();
        }
        self.ts = Some(ts);
        self.payload(payload);
        if marker {
            out = self.finish().or(out);
        }
        out
    }

    fn payload(&mut self, p: &[u8]) {
        let Some(&first) = p.first() else { return };
        match first & 0x1F {
            1..=23 => self.nal(p.to_vec()),
            24 => {
                // STAP-A: [size u16][NAL]...
                let mut rest = &p[1..];
                while rest.len() >= 2 {
                    let n = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
                    let Some(nal) = rest.get(2..2 + n) else { break };
                    self.nal(nal.to_vec());
                    rest = &rest[2 + n..];
                }
            }
            28 if p.len() >= 2 => {
                // FU-A: indicator, header (S E R type), fragment.
                let (start, end) = (p[1] & 0x80 != 0, p[1] & 0x40 != 0);
                if start {
                    let mut nal = vec![(first & 0xE0) | (p[1] & 0x1F)];
                    nal.extend_from_slice(&p[2..]);
                    self.fu = Some(nal);
                } else if let Some(nal) = self.fu.as_mut() {
                    nal.extend_from_slice(&p[2..]);
                    if nal.len() > MAX_AU {
                        self.fu = None;
                        self.broken = true;
                    }
                }
                if end {
                    if let Some(nal) = self.fu.take() {
                        self.nal(nal);
                    }
                }
            }
            _ => {}
        }
    }

    fn nal(&mut self, nal: Vec<u8>) {
        match nal.first().map(|b| b & 0x1F) {
            Some(7) => self.sps = Some(nal),
            Some(8) => self.pps = Some(nal),
            Some(9) | None => {} // access unit delimiter
            Some(_) => self.nals.push(nal),
        }
    }

    fn finish(&mut self) -> Option<AccessUnit> {
        let nals = std::mem::take(&mut self.nals);
        let ts = self.ts?;
        if nals.is_empty() {
            return None;
        }
        let key = nals.iter().any(|n| n[0] & 0x1F == 5);
        if key {
            self.broken = false;
            self.started = true;
        }
        if self.broken || !self.started {
            return None;
        }
        let mut data = Vec::new();
        let mut put = |n: &[u8]| {
            data.extend_from_slice(&[0, 0, 0, 1]);
            data.extend_from_slice(n);
        };
        if key {
            let (Some(sps), Some(pps)) = (self.sps.as_deref(), self.pps.as_deref()) else {
                return None;
            };
            put(sps);
            put(pps);
        }
        for n in &nals {
            put(n);
        }
        (data.len() <= MAX_AU).then_some(AccessUnit { key, ts, data })
    }
}

/// An open RTSPS session, playing.
pub struct RtspConn {
    rd: BufReader<native_tls::TlsStream<TcpStream>>,
    url: String,
    code: String,
    auth: Auth,
    cseq: u32,
    session: Option<String>,
    last_request: Instant,
    depack: Depacketizer,
    /// A frame finished while reading.
    pending: Option<AccessUnit>,
}

impl RtspConn {
    /// Connect, log in and start playing. `host` may carry the MQTT port: it is dropped.
    pub fn connect(host: &str, access_code: &str, timeout: Duration) -> Result<Self, AppError> {
        let (host, _) = super::bambu::mqtt_host_port(host);
        let addr = (host.as_str(), PORT)
            .to_socket_addrs()
            .map_err(|e| err(format!("resolve {host}: {e}")))?
            .next()
            .ok_or_else(|| err(format!("no address for {host}")))?;
        let tcp = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| err(format!("port {PORT}: {e}")))?;
        tcp.set_read_timeout(Some(timeout)).ok();
        tcp.set_write_timeout(Some(timeout)).ok();
        // The printer's certificate is self-signed.
        let tls = native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(|e| err(format!("tls: {e}")))?
            .connect(&host, tcp)
            .map_err(|e| err(format!("tls handshake: {e}")))?;
        let mut c = Self {
            rd: BufReader::with_capacity(256 * 1024, tls),
            url: format!("rtsps://{host}:{PORT}{PATH}"),
            code: access_code.to_owned(),
            auth: Auth::None,
            cseq: 0,
            session: None,
            last_request: Instant::now(),
            depack: Depacketizer::default(),
            pending: None,
        };
        let url = c.url.clone();
        let desc = c.request("DESCRIBE", &url, &["Accept: application/sdp"])?;
        let base = desc
            .header("Content-Base")
            .unwrap_or(&url)
            .trim_end_matches('/')
            .to_owned();
        let sdp = parse_sdp(&String::from_utf8_lossy(&desc.body));
        let track = match sdp.control.as_deref() {
            None | Some("*") => base.clone(),
            Some(c) if c.starts_with("rtsp") => c.to_owned(),
            Some(c) => format!("{base}/{c}"),
        };
        c.depack = Depacketizer::with_params(sdp.sps, sdp.pps);
        let setup = c.request(
            "SETUP",
            &track,
            &["Transport: RTP/AVP/TCP;unicast;interleaved=0-1"],
        )?;
        c.session = setup
            .header("Session")
            .map(|s| s.split(';').next().unwrap_or(s).trim().to_owned());
        c.request("PLAY", &base, &["Range: npt=0.000-"])?;
        Ok(c)
    }

    /// The codec string, once the stream has named its SPS.
    pub fn codec(&self) -> Option<String> {
        self.depack.codec()
    }

    fn send(&mut self, method: &str, uri: &str, extra: &[&str]) -> Result<(), AppError> {
        self.cseq += 1;
        let mut req = format!(
            "{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: Foreman\r\n",
            self.cseq
        );
        if let Some(a) = self.auth.header(method, uri, &self.code) {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        if let Some(s) = &self.session {
            req.push_str(&format!("Session: {s}\r\n"));
        }
        for h in extra {
            req.push_str(h);
            req.push_str("\r\n");
        }
        req.push_str("\r\n");
        self.last_request = Instant::now();
        self.rd
            .get_mut()
            .write_all(req.as_bytes())
            .map_err(|e| err(format!("{method}: {e}")))
    }

    /// A request and its answer; a 401 is answered once with the printer's challenge.
    fn request(&mut self, method: &str, uri: &str, extra: &[&str]) -> Result<Response, AppError> {
        for _ in 0..2 {
            self.send(method, uri, extra)?;
            let r = loop {
                if let Some(r) = self.read_message()? {
                    break r;
                }
            };
            if r.status == 401 && matches!(self.auth, Auth::None) {
                self.auth = Auth::from_challenge(r.header("WWW-Authenticate").unwrap_or(""));
                continue;
            }
            if r.status == 401 {
                return Err(AppError::Driver(
                    "camera (rtsp): the printer refused the access code".into(),
                ));
            }
            if !(200..300).contains(&r.status) {
                return Err(err(format!("{method} answered {}", r.status)));
            }
            return Ok(r);
        }
        Err(err(format!("{method}: no login accepted")))
    }

    /// The next message: `Some` for an RTSP response, `None` after an interleaved
    /// packet (fed to the depacketizer; `self.pending` holds a finished frame).
    fn read_message(&mut self) -> Result<Option<Response>, AppError> {
        let first = {
            let buf = self.rd.fill_buf().map_err(|e| err(format!("read: {e}")))?;
            *buf.first()
                .ok_or_else(|| err("the printer closed the stream"))?
        };
        if first == b'$' {
            let mut h = [0u8; 4];
            self.rd
                .read_exact(&mut h)
                .map_err(|e| err(format!("read: {e}")))?;
            let mut pkt = vec![0u8; usize::from(u16::from_be_bytes([h[2], h[3]]))];
            self.rd
                .read_exact(&mut pkt)
                .map_err(|e| err(format!("read: {e}")))?;
            if h[1] == 0 {
                self.pending = self.depack.push(&pkt).or(self.pending.take());
            }
            return Ok(None);
        }
        let mut status_line = String::new();
        self.read_line(&mut status_line)?;
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| err(format!("bad answer {:?}", status_line.trim())))?;
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            self.read_line(&mut line)?;
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_owned(), v.trim().to_owned()));
            }
        }
        let len = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(1 << 20);
        let mut body = vec![0u8; len];
        self.rd
            .read_exact(&mut body)
            .map_err(|e| err(format!("read: {e}")))?;
        Ok(Some(Response {
            status,
            headers,
            body,
        }))
    }

    fn read_line(&mut self, line: &mut String) -> Result<(), AppError> {
        let n = (&mut self.rd)
            .take(8192)
            .read_line(line)
            .map_err(|e| err(format!("read: {e}")))?;
        if n == 0 {
            return Err(err("the printer closed the stream"));
        }
        Ok(())
    }

    /// The next frame. Keeps the session alive while it reads.
    pub fn next_frame(&mut self) -> Result<AccessUnit, AppError> {
        loop {
            if self.last_request.elapsed() > KEEPALIVE {
                let url = self.url.clone();
                // The answer arrives between packets and is skipped by `read_message`.
                self.send("GET_PARAMETER", &url, &[])?;
            }
            self.read_message()?;
            if let Some(au) = self.pending.take() {
                return Ok(au);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtp(seq: u16, ts: u32, marker: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x80, if marker { 0xE0 } else { 0x60 }];
        p.extend_from_slice(&seq.to_be_bytes());
        p.extend_from_slice(&ts.to_be_bytes());
        p.extend_from_slice(&[0, 0, 0, 1]);
        p.extend_from_slice(payload);
        p
    }

    const SPS: [u8; 4] = [0x67, 0x64, 0x00, 0x28];
    const PPS: [u8; 2] = [0x68, 0xEE];

    #[test]
    fn sdp_gives_track_and_parameter_sets() {
        let sdp = "v=0\r\nm=audio 0 RTP/AVP 0\r\na=control:audio\r\nm=video 0 RTP/AVP 96\r\n\
                   a=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1;sprop-parameter-sets=Z2QAKA==,aO4=\r\n\
                   a=control:track1\r\n";
        let s = parse_sdp(sdp);
        assert_eq!(s.control.as_deref(), Some("track1"));
        assert_eq!(s.sps.as_deref(), Some(&SPS[..]));
        assert_eq!(s.pps.as_deref(), Some(&PPS[..]));
        assert_eq!(codec_string(&SPS).as_deref(), Some("avc1.640028"));
    }

    #[test]
    fn fu_a_and_stap_a_make_annex_b_frames_from_a_keyframe_on() {
        let mut d = Depacketizer::default();
        // A P-frame before any keyframe is dropped.
        assert_eq!(d.push(&rtp(1, 100, true, &[0x41, 1, 2])), None);
        // STAP-A with SPS + PPS, then an IDR in two FU-A fragments.
        let mut stap = vec![0x18, 0, 4];
        stap.extend_from_slice(&SPS);
        stap.extend_from_slice(&[0, 2]);
        stap.extend_from_slice(&PPS);
        assert_eq!(d.push(&rtp(2, 200, false, &stap)), None);
        assert_eq!(d.push(&rtp(3, 200, false, &[0x7C, 0x85, 0xAA])), None);
        let key = d.push(&rtp(4, 200, true, &[0x7C, 0x45, 0xBB])).unwrap();
        assert!(key.key);
        assert_eq!(
            key.data,
            [
                &[0, 0, 0, 1][..],
                &SPS,
                &[0, 0, 0, 1],
                &PPS,
                &[0, 0, 0, 1, 0x65, 0xAA, 0xBB]
            ]
            .concat()
        );
        assert_eq!(d.codec().as_deref(), Some("avc1.640028"));
        let p = d.push(&rtp(5, 300, true, &[0x41, 9])).unwrap();
        assert_eq!((p.key, p.data), (false, vec![0, 0, 0, 1, 0x41, 9]));
        // A lost packet drops frames until the next keyframe.
        assert_eq!(d.push(&rtp(7, 400, true, &[0x41, 9])), None);
        assert!(d.push(&rtp(8, 500, true, &[0x65, 1])).unwrap().key);
    }

    /// Live check against a real printer (read-only):
    /// `FOREMAN_RTSP_HOST=… FOREMAN_RTSP_CODE=… cargo test -p foreman-core live_rtsp -- --ignored`
    #[test]
    #[ignore]
    fn live_rtsp() {
        let (Ok(host), Ok(code)) = (
            std::env::var("FOREMAN_RTSP_HOST"),
            std::env::var("FOREMAN_RTSP_CODE"),
        ) else {
            return;
        };
        let mut c = RtspConn::connect(&host, &code, Duration::from_secs(8)).unwrap();
        let mut keys = 0;
        let mut bytes = 0;
        for _ in 0..90 {
            let au = c.next_frame().unwrap();
            keys += usize::from(au.key);
            bytes += au.data.len();
        }
        println!(
            "codec {:?}, 90 frames, {keys} keyframes, {bytes} bytes",
            c.codec()
        );
        assert!(keys > 0 && c.codec().is_some());
    }

    #[test]
    fn digest_answer_matches_rfc_2617_without_qop() {
        let a = Auth::from_challenge(r#"Digest realm="r", nonce="n""#);
        let h = a.header("DESCRIBE", "rtsps://h:322/x", "code").unwrap();
        let ha1 = md5::compute("bblp:r:code");
        let ha2 = md5::compute("DESCRIBE:rtsps://h:322/x");
        let want = md5::compute(format!("{ha1:x}:n:{ha2:x}"));
        assert!(h.contains(&format!("response=\"{want:x}\"")));
        assert!(matches!(
            Auth::from_challenge("Basic realm=\"x\""),
            Auth::Basic
        ));
    }
}
