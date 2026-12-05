//! Marlin's serial protocol, the pure parts: line numbers and checksums, what a
//! reply line means, `M115` firmware info and capability flags, temperature and SD
//! status reports, `M20` file lists, and the extrusion counter for streamed prints.
//!
//! Nothing here does I/O; [`super::marlin_link`] talks to the printer.

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------

/// Marlin's checksum: XOR of every byte of `N<n> <cmd>`.
pub fn checksum(s: &str) -> u8 {
    s.bytes().fold(0u8, |a, b| a ^ b)
}

/// `N<n> <cmd>*<checksum>`, the line as sent.
pub fn numbered(n: u64, cmd: &str) -> String {
    let body = format!("N{n} {cmd}");
    let cs = checksum(&body);
    format!("{body}*{cs}")
}

/// A G-code line ready to send: comments (`;` and a whole-line `(...)`) and
/// surrounding space dropped, any line number / checksum already in the file
/// removed. None for a line with nothing to send.
pub fn clean_line(raw: &str) -> Option<String> {
    let mut s = raw.split(';').next().unwrap_or("").trim();
    // A checksum left in the file (`... *71`).
    if let Some((body, cs)) = s.rsplit_once('*') {
        if !cs.is_empty() && cs.trim().chars().all(|c| c.is_ascii_digit()) {
            s = body.trim();
        }
    }
    // A line number left in the file (`N123 G1 ...`).
    if let Some(rest) = s.strip_prefix(['N', 'n']) {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            s = rest[digits..].trim();
        }
    }
    if s.starts_with('(') && s.ends_with(')') {
        return None;
    }
    (!s.is_empty()).then(|| s.to_owned())
}

/// Commands that may take minutes before Marlin answers `ok` (heating, homing,
/// probing, waiting for moves, user prompts).
pub fn is_slow(cmd: &str) -> bool {
    let w = cmd
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    matches!(
        w.as_str(),
        "M109"
            | "M190"
            | "M191"
            | "M116"
            | "G28"
            | "G29"
            | "G34"
            | "M48"
            | "M303"
            | "G4"
            | "M400"
            | "M600"
            | "M0"
            | "M1"
            | "M28"
            | "M29"
            | "M23"
            | "M30"
            | "M524"
    )
}

// ---------------------------------------------------------------------------
// Reply lines
// ---------------------------------------------------------------------------

/// What one line from the printer means for the protocol.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// `ok` (with anything after it: `ok T:…`, `ok P15 B3`, `ok N12 P15 B3`).
    Ok,
    /// `Resend: N` (or `rs N`): send line N again.
    Resend(u64),
    /// `echo:busy: processing` (or `paused for user` / `paused for input`):
    /// still working on the last command.
    Busy,
    /// The line number or checksum was wrong (a `Resend` follows).
    LineError,
    /// Any other `Error:` line.
    Error(String),
    /// `start`: the firmware (re)booted; line numbers start again at 0.
    Start,
    /// Everything else (temperature and SD reports, echo:, file lists, //action:).
    Other,
}

pub fn classify(line: &str) -> Reply {
    let l = line.trim();
    let lower = l.to_ascii_lowercase();
    if lower == "ok" || lower.starts_with("ok ") {
        return Reply::Ok;
    }
    if let Some(rest) = lower
        .strip_prefix("resend:")
        .or_else(|| lower.strip_prefix("rs "))
    {
        // "Resend: 12" / "rs N12"
        let digits: String = rest
            .trim()
            .trim_start_matches('n')
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(n) = digits.parse() {
            return Reply::Resend(n);
        }
    }
    if lower.starts_with("echo:busy:") || lower.starts_with("busy:") {
        return Reply::Busy;
    }
    if lower == "start" {
        return Reply::Start;
    }
    if let Some(msg) = l
        .strip_prefix("Error:")
        .or_else(|| l.strip_prefix("error:"))
        .or_else(|| l.strip_prefix("!!"))
    {
        let m = msg.to_ascii_lowercase();
        if m.contains("checksum")
            || m.contains("line number")
            || m.contains("no line number")
            || m.contains("format error")
        {
            return Reply::LineError;
        }
        return Reply::Error(msg.trim().to_owned());
    }
    Reply::Other
}

// ---------------------------------------------------------------------------
// Firmware info (M115)
// ---------------------------------------------------------------------------

/// What `M115` says: the firmware line and the `Cap:` flags.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FirmwareInfo {
    /// `FIRMWARE_NAME`, e.g. `Marlin bugfix-2.1.x (Dec  5 2026 01:05:30)`.
    pub name: Option<String>,
    /// `MACHINE_TYPE`, e.g. `Ender-3`.
    pub machine_type: Option<String>,
    pub extruder_count: Option<u32>,
    pub uuid: Option<String>,
    pub protocol_version: Option<String>,
    pub caps: BTreeMap<String, bool>,
}

const M115_KEYS: &[&str] = &[
    "FIRMWARE_NAME:",
    "FIRMWARE_VERSION:",
    "SOURCE_CODE_URL:",
    "PROTOCOL_VERSION:",
    "MACHINE_TYPE:",
    "KINEMATICS:",
    "EXTRUDER_COUNT:",
    "UUID:",
];

impl FirmwareInfo {
    /// A capability flag (`Cap:NAME:1`); false when not reported.
    pub fn cap(&self, name: &str) -> bool {
        self.caps.get(name).copied().unwrap_or(false)
    }

    /// Is this Marlin (as opposed to another firmware answering M115)?
    pub fn is_marlin(&self) -> bool {
        self.name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("marlin"))
    }

    /// Merge one reply line of `M115`.
    pub fn apply_line(&mut self, line: &str) {
        let l = line.trim();
        let l = l.strip_prefix("ok").map(str::trim).unwrap_or(l);
        if let Some(cap) = l.strip_prefix("Cap:") {
            if let Some((k, v)) = cap.rsplit_once(':') {
                self.caps.insert(k.trim().to_owned(), v.trim() == "1");
            }
            return;
        }
        if !l.contains("FIRMWARE_NAME:") {
            return;
        }
        let field = |key: &str| -> Option<String> {
            let start = l.find(key)? + key.len();
            let rest = &l[start..];
            let end = M115_KEYS
                .iter()
                .filter_map(|k| rest.find(&format!(" {k}")))
                .min()
                .unwrap_or(rest.len());
            let v = rest[..end].trim();
            (!v.is_empty()).then(|| v.to_owned())
        };
        self.name = field("FIRMWARE_NAME:");
        self.machine_type = field("MACHINE_TYPE:");
        self.extruder_count = field("EXTRUDER_COUNT:").and_then(|v| v.parse().ok());
        self.uuid = field("UUID:");
        self.protocol_version = field("PROTOCOL_VERSION:");
    }

    pub fn from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut f = Self::default();
        for l in lines {
            f.apply_line(l);
        }
        f
    }
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// A temperature report (`M105`, `M155` autoreport, `M109` waits).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Temps {
    /// (actual, target) per hot end: `T0`, `T1`… or the single `T`.
    pub tools: Vec<(f64, f64)>,
    pub bed: Option<(f64, f64)>,
}

/// `ok T:25.00 /0.00 B:25.00 /0.00 @:0 B@:0`, ` T:210.1 /210.0 B:60.2 /60.0 T0:…`.
/// None when the line is not a temperature report.
pub fn parse_temps(line: &str) -> Option<Temps> {
    let l = line.trim();
    let l = l.strip_prefix("ok").map(str::trim_start).unwrap_or(l);
    if !l.starts_with("T:") && !l.starts_with("T0:") && !l.starts_with("B:") {
        return None;
    }
    let tokens: Vec<&str> = l.split_whitespace().collect();
    let mut single: Option<(f64, f64)> = None;
    let mut numbered: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
    let mut bed = None;
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        if let Some((key, val)) = t.split_once(':') {
            let actual = val.parse::<f64>().ok();
            // Target in the next token ("/200.0") or glued ("T:200.0/200.0").
            let (actual, glued_target) = match val.split_once('/') {
                Some((a, b)) => (a.parse::<f64>().ok(), b.parse::<f64>().ok()),
                None => (actual, None),
            };
            let target = glued_target.or_else(|| {
                tokens
                    .get(i + 1)
                    .and_then(|n| n.strip_prefix('/'))
                    .and_then(|n| n.parse::<f64>().ok())
            });
            if let Some(a) = actual {
                let pair = (a, target.unwrap_or(0.0));
                match key {
                    "T" => single = Some(pair),
                    "B" => bed = Some(pair),
                    k if k.starts_with('T') => {
                        if let Ok(n) = k[1..].parse::<u32>() {
                            numbered.insert(n, pair);
                        }
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }
    let tools: Vec<(f64, f64)> = if numbered.is_empty() {
        single.into_iter().collect()
    } else {
        numbered.into_values().collect()
    };
    (!tools.is_empty() || bed.is_some()).then_some(Temps { tools, bed })
}

/// What an SD status line says.
#[derive(Debug, Clone, PartialEq)]
pub enum SdReport {
    /// `SD printing byte 1234/5678`
    Printing { done: u64, total: u64 },
    /// `Not SD printing`
    NotPrinting,
    /// `Done printing file`
    Done,
    /// `Current file: NAME.GCO Long Name.gcode` (`M27 C`)
    CurrentFile(String),
    /// `File opened: NAME.GCO Size: 1234`
    Opened { name: String, size: Option<u64> },
    /// `echo:No media`, `echo:No SD card`, `SD init fail`
    NoMedia,
    /// `echo:SD card ok`, `echo:Media Initialized`
    MediaOk,
    /// `open failed, File: x.gco.`
    OpenFailed(String),
}

pub fn parse_sd(line: &str) -> Option<SdReport> {
    let l = line.trim();
    let l = l.strip_prefix("echo:").unwrap_or(l).trim();
    let lower = l.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("sd printing byte") {
        let (a, b) = rest.trim().split_once('/')?;
        return Some(SdReport::Printing {
            done: a.trim().parse().ok()?,
            total: b.trim().parse().ok()?,
        });
    }
    if lower.starts_with("not sd printing") {
        return Some(SdReport::NotPrinting);
    }
    if lower.starts_with("done printing file") {
        return Some(SdReport::Done);
    }
    if let Some(rest) = l.strip_prefix("Current file:") {
        let rest = rest.trim();
        // "NAME.GCO Long Name.gcode": the long name when there is one.
        let name = rest
            .split_once(' ')
            .map(|(_, long)| long.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(rest);
        return Some(SdReport::CurrentFile(name.to_owned()));
    }
    if let Some(rest) = l.strip_prefix("File opened:") {
        let rest = rest.trim();
        let (name, size) = match rest.split_once(" Size:") {
            Some((n, s)) => (n.trim(), s.trim().parse().ok()),
            None => (rest, None),
        };
        return Some(SdReport::Opened {
            name: name.to_owned(),
            size,
        });
    }
    if lower.starts_with("no media")
        || lower.starts_with("no sd card")
        || lower.contains("sd init fail")
        || lower.contains("sd card init fail")
    {
        return Some(SdReport::NoMedia);
    }
    if lower.starts_with("sd card ok") || lower.starts_with("media initialized") {
        return Some(SdReport::MediaOk);
    }
    if let Some(rest) = lower.strip_prefix("open failed, file:") {
        return Some(SdReport::OpenFailed(
            rest.trim().trim_end_matches('.').to_owned(),
        ));
    }
    None
}

/// One file of an `M20` listing.
#[derive(Debug, Clone, PartialEq)]
pub struct SdFile {
    /// The DOS (8.3) path Marlin opens it by (`M23`), e.g. `/FOLDER/NAME.GCO`.
    pub short: String,
    /// The long name when Marlin reports it (`M20 L`), else the short one.
    pub name: String,
    pub size: Option<u64>,
}

/// The files between `Begin file list` and `End file list` of an `M20` reply.
pub fn parse_file_list<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<SdFile> {
    let mut inside = false;
    let mut out = Vec::new();
    for l in lines {
        let l = l.trim();
        if l.eq_ignore_ascii_case("Begin file list") {
            inside = true;
            continue;
        }
        if l.eq_ignore_ascii_case("End file list") {
            break;
        }
        if !inside || l.is_empty() {
            continue;
        }
        let mut parts = l.splitn(3, ' ');
        let short = parts.next().unwrap_or("").to_owned();
        let size = parts.next().and_then(|s| s.parse().ok());
        let long = parts.next().map(str::trim).filter(|s| !s.is_empty());
        let name = long.map(str::to_owned).unwrap_or_else(|| {
            short
                .rsplit('/')
                .next()
                .unwrap_or(&short)
                .to_ascii_lowercase()
        });
        if !short.is_empty() {
            out.push(SdFile { short, name, size });
        }
    }
    out
}

/// A DOS 8.3 name for uploading `name` to SD (`M28`): letters and digits, upper case,
/// `.GCO`.
pub fn dos_name(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let stem = base.rsplit_once('.').map(|(s, _)| s).unwrap_or(base);
    let mut s: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(8)
        .collect();
    if s.is_empty() {
        s = "FOREMAN".into();
    }
    format!("{s}.GCO")
}

/// `//action:pause` → `pause` (Marlin host action commands).
pub fn host_action(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("//action:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Extrusion counter
// ---------------------------------------------------------------------------

/// Counts filament pushed per tool from the G-code Foreman streamed (and the
/// printer acknowledged): `G0`–`G3` E moves in absolute (`M82`/`G90`) or relative
/// (`M83`/`G91`) mode, `G92 E` resets, `T<n>` tool changes. Retractions count
/// negative, so a retract and its unretract net out; a print that stops retracted
/// counts what actually left the nozzle path.
/// Firmware retraction (`G10`/`G11`) moves no counted E and nets out in pairs.
#[derive(Debug, Clone)]
pub struct ECounter {
    absolute: bool,
    pos: f64,
    tool: usize,
    per_tool: Vec<f64>,
}

impl Default for ECounter {
    fn default() -> Self {
        // Marlin boots in absolute positioning (E too).
        Self {
            absolute: true,
            pos: 0.0,
            tool: 0,
            per_tool: vec![0.0],
        }
    }
}

/// The letter/number words of a G-code line (`G1X10 E2.5` too).
fn words(line: &str) -> Vec<(char, &str)> {
    let mut out = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() {
            let start = i + 1;
            let mut j = start;
            while j < b.len() {
                let d = b[j] as char;
                if d.is_ascii_digit() || d == '.' || d == '-' || d == '+' {
                    j += 1;
                } else {
                    break;
                }
            }
            out.push((c.to_ascii_uppercase(), &line[start..j]));
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

impl ECounter {
    /// Count one line the printer acknowledged.
    pub fn feed(&mut self, line: &str) {
        let w = words(line);
        let Some(&(letter, code)) = w.first() else {
            return;
        };
        let e = || {
            w.iter()
                .skip(1)
                .find(|(c, _)| *c == 'E')
                .and_then(|(_, v)| v.parse::<f64>().ok())
        };
        match (letter, code) {
            ('G', "0" | "1" | "2" | "3" | "00" | "01" | "02" | "03") => {
                if let Some(v) = e() {
                    let delta = if self.absolute { v - self.pos } else { v };
                    self.pos = if self.absolute { v } else { self.pos + v };
                    self.add(delta);
                }
            }
            ('G', "92") => {
                if w.len() == 1 {
                    // Bare G92: every axis to 0.
                    self.pos = 0.0;
                } else if let Some(v) = e() {
                    self.pos = v;
                }
            }
            ('G', "90") => self.absolute = true,
            ('G', "91") => self.absolute = false,
            ('M', "82") => self.absolute = true,
            ('M', "83") => self.absolute = false,
            ('T', n) => {
                if let Ok(t) = n.parse::<usize>() {
                    // A sanity bound: no printer has 64 tools.
                    if t < 64 {
                        self.tool = t;
                        if self.per_tool.len() <= t {
                            self.per_tool.resize(t + 1, 0.0);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, delta: f64) {
        if delta.is_finite() {
            if self.per_tool.len() <= self.tool {
                self.per_tool.resize(self.tool + 1, 0.0);
            }
            self.per_tool[self.tool] += delta;
        }
    }

    /// Net filament per tool, mm (never below 0).
    pub fn per_tool(&self) -> Vec<f64> {
        self.per_tool
            .iter()
            .map(|v| (v.max(0.0) * 1000.0).round() / 1000.0)
            .collect()
    }

    pub fn total(&self) -> f64 {
        self.per_tool().iter().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_marlin() {
        // Known values (OctoPrint / Marlin docs).
        assert_eq!(numbered(0, "M110 N0"), "N0 M110 N0*125");
        assert_eq!(numbered(1, "M105"), "N1 M105*38");
        assert_eq!(checksum("N1 M105"), 38);
    }

    #[test]
    fn cleaning_lines() {
        assert_eq!(clean_line("G1 X10 ; move").as_deref(), Some("G1 X10"));
        assert_eq!(clean_line("   ; only a comment"), None);
        assert_eq!(clean_line(""), None);
        assert_eq!(clean_line("(a comment)"), None);
        assert_eq!(clean_line("N12 G1 X1*71").as_deref(), Some("G1 X1"));
        assert_eq!(clean_line("M117 Hello").as_deref(), Some("M117 Hello"));
        assert!(is_slow("M109 S200"));
        assert!(is_slow("g28"));
        assert!(!is_slow("G1 X10"));
    }

    #[test]
    fn classifying_replies() {
        assert_eq!(classify("ok"), Reply::Ok);
        assert_eq!(classify("ok P15 B3"), Reply::Ok);
        assert_eq!(classify("ok T:25.00 /0.00"), Reply::Ok);
        assert_eq!(classify("Resend: 12"), Reply::Resend(12));
        assert_eq!(classify("rs N7"), Reply::Resend(7));
        assert_eq!(classify("echo:busy: processing"), Reply::Busy);
        assert_eq!(classify("echo:busy: paused for user"), Reply::Busy);
        assert_eq!(
            classify("Error:checksum mismatch, Last Line: 4"),
            Reply::LineError
        );
        assert_eq!(
            classify("Error:Line Number is not Last Line Number+1, Last Line: 0"),
            Reply::LineError
        );
        assert_eq!(
            classify("Error:Printer halted. kill() called!"),
            Reply::Error("Printer halted. kill() called!".into())
        );
        assert_eq!(classify("start"), Reply::Start);
        assert_eq!(classify("echo:No media"), Reply::Other);
        assert_eq!(
            classify(" T:25.00 /0.00 B:25.00 /0.00 @:0 B@:0"),
            Reply::Other
        );
    }

    #[test]
    fn m115_capabilities() {
        // As Ender3-sim (Marlin bugfix-2.1.x in the simulator) answers.
        let lines = [
            "FIRMWARE_NAME:Marlin bugfix-2.1.x (Dec  5 2026 01:05:30) SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Ender-3 (Simulated) KINEMATICS:Cartesian EXTRUDER_COUNT:1 UUID:cede2a2f-41a2-4748-9b12-c55c62f367ff",
            "Cap:SERIAL_XON_XOFF:0",
            "Cap:AUTOREPORT_TEMP:1",
            "Cap:AUTOREPORT_SD_STATUS:0",
            "Cap:SDCARD:1",
            "Cap:EMERGENCY_PARSER:0",
            "Cap:LONG_FILENAME:0",
            "ok P15 B3",
        ];
        let f = FirmwareInfo::from_lines(lines);
        assert_eq!(
            f.name.as_deref(),
            Some("Marlin bugfix-2.1.x (Dec  5 2026 01:05:30)")
        );
        assert_eq!(f.machine_type.as_deref(), Some("Ender-3 (Simulated)"));
        assert_eq!(f.extruder_count, Some(1));
        assert_eq!(
            f.uuid.as_deref(),
            Some("cede2a2f-41a2-4748-9b12-c55c62f367ff")
        );
        assert!(f.is_marlin());
        assert!(f.cap("AUTOREPORT_TEMP"));
        assert!(f.cap("SDCARD"));
        assert!(!f.cap("AUTOREPORT_SD_STATUS"));
        assert!(!f.cap("EMERGENCY_PARSER"));
        assert!(!f.cap("NOT_REPORTED"));
        // Other firmware (no FIRMWARE_NAME Marlin).
        let other = FirmwareInfo::from_lines(["FIRMWARE_NAME:RepRapFirmware 3.4"]);
        assert!(!other.is_marlin());
        assert!(!FirmwareInfo::default().is_marlin());
    }

    #[test]
    fn temperature_reports() {
        let t = parse_temps("ok T:25.00 /0.00 B:24.50 /60.00 @:0 B@:0").expect("temps");
        assert_eq!(t.tools, vec![(25.0, 0.0)]);
        assert_eq!(t.bed, Some((24.5, 60.0)));
        let t = parse_temps(" T:210.1 /210.0 B:60.2 /60.0 T0:210.1 /210.0 T1:25.0 /0.0 @:64")
            .expect("temps");
        assert_eq!(t.tools, vec![(210.1, 210.0), (25.0, 0.0)]);
        // M109 wait lines.
        let t = parse_temps("T:180.5 E:0 W:?").expect("temps");
        assert_eq!(t.tools, vec![(180.5, 0.0)]);
        assert_eq!(parse_temps("ok"), None);
        assert_eq!(parse_temps("echo:busy: processing"), None);
        assert_eq!(parse_temps("X:130.00 Y:110.00 Z:12.00 E:0.00"), None);
    }

    #[test]
    fn sd_reports() {
        assert_eq!(
            parse_sd("SD printing byte 1234/5678"),
            Some(SdReport::Printing {
                done: 1234,
                total: 5678
            })
        );
        assert_eq!(parse_sd("Not SD printing"), Some(SdReport::NotPrinting));
        assert_eq!(parse_sd("Done printing file"), Some(SdReport::Done));
        assert_eq!(parse_sd("echo:No media"), Some(SdReport::NoMedia));
        assert_eq!(parse_sd("echo:No SD card"), Some(SdReport::NoMedia));
        assert_eq!(parse_sd("echo:SD card ok"), Some(SdReport::MediaOk));
        assert_eq!(
            parse_sd("File opened: CUBE.GCO Size: 4096"),
            Some(SdReport::Opened {
                name: "CUBE.GCO".into(),
                size: Some(4096)
            })
        );
        assert_eq!(
            parse_sd("Current file: CUBE~1.GCO cube small.gcode"),
            Some(SdReport::CurrentFile("cube small.gcode".into()))
        );
        assert_eq!(
            parse_sd("open failed, File: nope.gco."),
            Some(SdReport::OpenFailed("nope.gco".into()))
        );
        assert_eq!(parse_sd("ok"), None);
    }

    #[test]
    fn file_lists() {
        let lines = [
            "Begin file list",
            "CUBE.GCO 4096",
            "/PARTS/BRACKET.GCO 1200 Bracket v2.gcode",
            "End file list",
            "ok",
        ];
        let f = parse_file_list(lines);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].short, "CUBE.GCO");
        assert_eq!(f[0].name, "cube.gco");
        assert_eq!(f[0].size, Some(4096));
        assert_eq!(f[1].short, "/PARTS/BRACKET.GCO");
        assert_eq!(f[1].name, "Bracket v2.gcode");
        assert_eq!(dos_name("my cube (v2).gcode"), "MYCUBEV2.GCO");
        assert_eq!(dos_name("folder/__.gcode"), "FOREMAN.GCO");
        assert_eq!(host_action("//action:pause"), Some("pause"));
        assert_eq!(host_action("echo:x"), None);
    }

    fn count(lines: &[&str]) -> ECounter {
        let mut c = ECounter::default();
        for l in lines {
            c.feed(l);
        }
        c
    }

    #[test]
    fn e_absolute_with_resets() {
        // M82 absolute: deltas between positions, G92 E0 resets without extruding.
        let c = count(&[
            "M82",
            "G92 E0",
            "G1 X10 E5",
            "G1 X20 E12.5",
            "G92 E0",
            "G1 X30 E3",
        ]);
        assert_eq!(c.per_tool(), vec![15.5]);
        // Bare G92 zeroes every axis, E included.
        let c = count(&["G1 E10", "G92", "G1 E4"]);
        assert_eq!(c.total(), 14.0);
        // G92 X… without E leaves E alone.
        let c = count(&["G1 E10", "G92 X0", "G1 E12"]);
        assert_eq!(c.total(), 12.0);
    }

    #[test]
    fn e_relative_and_mode_switches() {
        let c = count(&["M83", "G1 X1 E2", "G1 X2 E2", "M82", "G92 E0", "G1 E3"]);
        assert_eq!(c.total(), 7.0);
        // G91 makes E relative too; G90 back to absolute.
        let c = count(&["G91", "G1 E1.5", "G90", "G92 E0", "G1 E2"]);
        assert_eq!(c.total(), 3.5);
        // No spaces between words.
        let c = count(&["M83", "G1X10Y10E1.25F1800"]);
        assert_eq!(c.total(), 1.25);
    }

    #[test]
    fn retraction_nets_out() {
        // Relative: retract 0.8, travel, unretract 0.8, extrude 4.
        let c = count(&[
            "M83",
            "G1 E4",
            "G1 E-0.8 F2700",
            "G0 X50",
            "G1 E0.8",
            "G1 E4",
        ]);
        assert_eq!(c.total(), 8.0);
        // Absolute: retract from 10 to 9.2, back to 10, on to 14.
        let c = count(&["M82", "G1 E10", "G1 E9.2", "G1 E10", "G1 E14"]);
        assert_eq!(c.total(), 14.0);
        // Ends retracted: the retracted filament is not used.
        let c = count(&["M83", "G1 E10", "G1 E-2"]);
        assert_eq!(c.total(), 8.0);
        // Firmware retraction moves no counted E.
        let c = count(&["M83", "G1 E5", "G10", "G11", "G1 E5"]);
        assert_eq!(c.total(), 10.0);
        // Never below zero.
        let c = count(&["M83", "G1 E-3"]);
        assert_eq!(c.per_tool(), vec![0.0]);
    }

    #[test]
    fn tool_changes() {
        let c = count(&[
            "M83", "T0", "G1 E10", "T1", "G1 E4", "G1 E-1", "T0", "G1 E2", "T2", "G1 E0.5",
        ]);
        assert_eq!(c.per_tool(), vec![12.0, 3.0, 0.5]);
        // Absolute with a reset at each change (slicer style).
        let c = count(&["M82", "T0", "G92 E0", "G1 E5", "T1", "G92 E0", "G1 E7"]);
        assert_eq!(c.per_tool(), vec![5.0, 7.0]);
        // Comments are stripped before counting; T with junk ignored.
        let c = count(&["M83", "Tx", "T99", "G1 E1"]);
        assert_eq!(c.per_tool(), vec![1.0]);
    }
}
