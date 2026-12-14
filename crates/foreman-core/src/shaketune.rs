//! Klippain Shake&Tune results (doc 15): raw data readers, the signal maths and
//! console line parsing. Pure functions, no I/O.
//!
//! The maths is a port of Shake&Tune v6.0.0 (`helpers/common_func.py`,
//! `graph_creators/computations/belts_computation.py`) and Klipper's
//! `shaper_calibrate.calc_freq_response` (both GPL-3.0, see THIRD_PARTY_NOTICES.md).

use std::f64::consts::PI;
use std::io::BufRead;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    error::AppError,
    shaper::{self, ShaperFit},
};

/// Klipper `WINDOW_T_SEC`: length of one Welch window.
const WINDOW_SECS: f64 = 0.5;
/// Klipper `MIN_FREQ`.
const MIN_FREQ: f64 = 5.0;
/// Points the two belt PSDs are resampled to.
const BELT_POINTS: usize = 500;
/// Largest number of samples one measurement may hold (about 20 minutes at 3.2 kHz).
const MAX_SAMPLES: usize = 4_000_000;

// ---------------------------------------------------------------------------
// Kinds
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneKind")]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ShaperX,
    ShaperY,
    Belts,
    Vibrations,
    AxesMap,
    StaticFreq,
}

/// Result subfolders Shake&Tune writes to.
pub const FOLDERS: [&str; 5] = [
    "input_shaper",
    "belts",
    "vibrations",
    "axes_map",
    "static_freq",
];

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ShaperX => "shaper_x",
            Kind::ShaperY => "shaper_y",
            Kind::Belts => "belts",
            Kind::Vibrations => "vibrations",
            Kind::AxesMap => "axes_map",
            Kind::StaticFreq => "static_freq",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        [
            Kind::ShaperX,
            Kind::ShaperY,
            Kind::Belts,
            Kind::Vibrations,
            Kind::AxesMap,
            Kind::StaticFreq,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    /// Kind of a result from its subfolder and file stem. A shaper stem names the
    /// axis after the date (`inputshaper_YYYYMMDD_HHMMSS_X` or `..._axis_X`).
    pub fn of(folder: &str, stem: &str) -> Option<Kind> {
        match folder {
            "input_shaper" => match stem.rsplit('_').next()? {
                "x" | "X" => Some(Kind::ShaperX),
                "y" | "Y" => Some(Kind::ShaperY),
                _ => None,
            },
            "belts" => Some(Kind::Belts),
            "vibrations" => Some(Kind::Vibrations),
            "axes_map" => Some(Kind::AxesMap),
            "static_freq" => Some(Kind::StaticFreq),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Raw data
// ---------------------------------------------------------------------------

/// One accelerometer recording: `[time, ax, ay, az]` rows.
#[derive(Debug, Clone, Deserialize)]
pub struct Measurement {
    pub name: String,
    pub samples: Vec<[f64; 4]>,
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::InvalidInput(msg.into())
}

/// `.stdata`: zstd-compressed text, one JSON measurement per line.
pub fn read_stdata(bytes: &[u8]) -> Result<Vec<Measurement>, AppError> {
    let decoder =
        zstd::stream::read::Decoder::new(bytes).map_err(|e| invalid(format!("stdata: {e}")))?;
    let mut out = Vec::new();
    let mut total = 0usize;
    for line in std::io::BufReader::new(decoder).lines() {
        let line = line.map_err(|e| invalid(format!("stdata: {e}")))?;
        if line.trim().is_empty() {
            continue;
        }
        let m: Measurement =
            serde_json::from_str(&line).map_err(|e| invalid(format!("stdata: {e}")))?;
        total += m.samples.len();
        if total > MAX_SAMPLES {
            return Err(invalid("stdata: too many samples"));
        }
        out.push(m);
    }
    Ok(out)
}

/// Legacy Klipper raw CSV (`#time,accel_x,accel_y,accel_z`).
pub fn read_csv(name: &str, text: &str) -> Result<Measurement, AppError> {
    let mut lines = text.lines().map(str::trim);
    if !lines.any(|l| l.starts_with("#time,accel_x,accel_y,accel_z")) {
        return Err(invalid("csv: not raw accelerometer data"));
    }
    let mut samples = Vec::new();
    for line in lines.filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut row = [0.0; 4];
        let mut fields = line.split(',');
        for v in &mut row {
            *v = fields
                .next()
                .and_then(|f| f.trim().parse().ok())
                .ok_or_else(|| invalid("csv: bad row"))?;
        }
        samples.push(row);
        if samples.len() > MAX_SAMPLES {
            return Err(invalid("csv: too many samples"));
        }
    }
    Ok(Measurement {
        name: name.to_owned(),
        samples,
    })
}

// ---------------------------------------------------------------------------
// PSD (Welch, as Klipper does it)
// ---------------------------------------------------------------------------

/// Modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, half) = (1.0, 1.0, x / 2.0);
    for k in 1..200 {
        term *= (half / f64::from(k)).powi(2);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// `numpy.kaiser(n, beta)`.
fn kaiser(n: usize, beta: f64) -> Vec<f64> {
    let a = (n as f64 - 1.0) / 2.0;
    let norm = bessel_i0(beta);
    (0..n)
        .map(|i| {
            let r = (i as f64 - a) / a;
            bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / norm
        })
        .collect()
}

/// In-place radix-2 FFT; the length must be a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let twiddles: Vec<(f64, f64)> = (0..n / 2)
        .map(|k| {
            let (s, c) = (-2.0 * PI * k as f64 / n as f64).sin_cos();
            (c, s)
        })
        .collect();
    let mut len = 2;
    while len <= n {
        let stride = n / len;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = twiddles[k * stride];
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * wr - im[b] * wi;
                let ti = re[b] * wi + im[b] * wr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Power spectral density of the three axes and their sum.
#[derive(Debug, Clone)]
pub struct Psd {
    pub freqs: Vec<f64>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub z: Vec<f64>,
    pub all: Vec<f64>,
}

/// Klipper `calc_freq_response`.
pub fn freq_response(samples: &[[f64; 4]]) -> Result<Psd, AppError> {
    let n = samples.len();
    let (first, last) = match (samples.first(), samples.last()) {
        (Some(a), Some(b)) => (a[0], b[0]),
        _ => return Err(invalid("no samples")),
    };
    let duration = last - first;
    if duration.is_nan() || duration <= 0.0 {
        return Err(invalid("samples span no time"));
    }
    let fs = n as f64 / duration;
    let half = (fs * WINDOW_SECS - 1.0) as i64;
    if !(1..=1 << 20).contains(&half) {
        return Err(invalid("unusable sample rate"));
    }
    // 1 << bit_length(half)
    let m = 1usize << (64 - (half as u64).leading_zeros());
    if n <= m {
        return Err(invalid("recording too short"));
    }
    let window = kaiser(m, 6.0);
    let scale = 1.0 / window.iter().map(|w| w * w).sum::<f64>() / fs;
    let step = m - m / 2;
    let windows = (n - m / 2) / step;
    let bins = m / 2 + 1;

    let axis = |col: usize| -> Vec<f64> {
        let mut acc = vec![0.0; bins];
        let mut re = vec![0.0; m];
        let mut im = vec![0.0; m];
        for w in 0..windows {
            let chunk = &samples[w * step..w * step + m];
            let mean = chunk.iter().map(|s| s[col]).sum::<f64>() / m as f64;
            for ((r, s), k) in re.iter_mut().zip(chunk).zip(&window) {
                *r = k * (s[col] - mean);
            }
            im.fill(0.0);
            fft(&mut re, &mut im);
            for (k, a) in acc.iter_mut().enumerate() {
                *a += (re[k] * re[k] + im[k] * im[k]) * scale;
            }
        }
        for (k, a) in acc.iter_mut().enumerate() {
            *a /= windows as f64;
            if k != 0 && k != bins - 1 {
                *a *= 2.0;
            }
        }
        acc
    };
    let (x, y, z) = (axis(1), axis(2), axis(3));
    let all = (0..bins).map(|k| x[k] + y[k] + z[k]).collect();
    let freqs = (0..bins).map(|k| k as f64 * fs / m as f64).collect();
    Ok(Psd {
        freqs,
        x,
        y,
        z,
        all,
    })
}

/// Klipper `CalibrationData.normalize_to_frequencies`.
pub fn normalize_to_frequencies(freqs: &[f64], psd: &mut [f64]) {
    for (p, f) in psd.iter_mut().zip(freqs) {
        *p /= f + 0.1;
        if *f < 2.0 * MIN_FREQ {
            *p *= (-(2.0 * MIN_FREQ / (f + 0.1)).powi(2) + 1.0).exp();
        }
    }
}

// ---------------------------------------------------------------------------
// Peaks
// ---------------------------------------------------------------------------

/// Shake&Tune `compute_mechanical_parameters`: the highest peak's frequency and,
/// from its half-power bandwidth, the damping ratio.
pub fn mechanical_parameters(psd: &[f64], freqs: &[f64]) -> (Option<f64>, Option<f64>) {
    let len = psd.len().min(freqs.len());
    if len == 0 {
        return (None, None);
    }
    // First maximum, as numpy.argmax.
    let top = (1..len).fold(0, |best, i| if psd[i] > psd[best] { i } else { best });
    let fr = freqs[top];
    let half = psd[top] / std::f64::consts::SQRT_2;
    let below = (0..top).rev().find(|&i| psd[i] <= half);
    let above = (top..len).find(|&i| psd[i] <= half);
    let (Some(lo), Some(hi)) = (below, above) else {
        return (Some(fr), None);
    };
    let cross =
        |a: usize, b: usize| freqs[a] + (half - psd[a]) * (freqs[b] - freqs[a]) / (psd[b] - psd[a]);
    let ratio = (cross(hi - 1, hi) - cross(lo, lo + 1)) / fr;
    let inner = 1.0 / (4.0 + 4.0 * ratio.powi(2) - ratio.powi(4));
    let zeta = (0.5 - inner.sqrt()).sqrt();
    (Some(fr), zeta.is_finite().then_some(zeta))
}

/// Shake&Tune `detect_peaks` (without the relative height test, which the
/// shaper and belts graphs do not use). Returns indices into `data`.
pub fn detect_peaks(data: &[f64], threshold: f64, window: usize, vicinity: usize) -> Vec<usize> {
    let n = data.len();
    if window == 0 || n < window {
        return Vec::new();
    }
    let mean = |s: &[f64]| s.iter().sum::<f64>() / s.len() as f64;
    let mut smooth = vec![mean(&data[..window]); window / 2];
    smooth.extend(
        data.windows(window)
            .map(|w| w.iter().sum::<f64>() / window as f64),
    );
    (1..smooth.len().saturating_sub(1))
        .filter(|&i| {
            smooth[i - 1] < smooth[i] && smooth[i] > smooth[i + 1] && smooth[i] > threshold
        })
        .filter_map(|p| {
            let lo = p.saturating_sub(vicinity);
            let hi = n.min(p + vicinity + 1);
            let slice = data.get(lo..hi)?;
            let best = (1..slice.len()).fold(0, |b, i| if slice[i] > slice[b] { i } else { b });
            // Upstream adds `best - vicinity` to the peak; clamped at the start.
            Some((p + best).saturating_sub(vicinity))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Belts
// ---------------------------------------------------------------------------

/// `numpy.interp` for ascending `xp`.
fn interp(x: f64, xp: &[f64], fp: &[f64]) -> f64 {
    let n = xp.len().min(fp.len());
    if n == 0 {
        return 0.0;
    }
    if x <= xp[0] {
        return fp[0];
    }
    if x >= xp[n - 1] {
        return fp[n - 1];
    }
    let i = xp[..n].partition_point(|&v| v <= x);
    let (x0, x1, y0, y1) = (xp[i - 1], xp[i], fp[i - 1], fp[i]);
    y0 + (x - x0) * (y1 - y0) / (x1 - x0)
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len()) as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma).powi(2);
        bb += (y - mb).powi(2);
    }
    ab / (aa * bb).sqrt()
}

/// `numpy.percentile` with linear interpolation; `sorted` must be ascending.
fn percentile(sorted: &[f64], q: f64) -> f64 {
    let pos = q / 100.0 * (sorted.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// Pairs the two belts' peaks by frequency: pairs, then what stayed unpaired.
pub fn pair_peaks(
    freqs: &[f64],
    a: &[usize],
    b: &[usize],
) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let gap = |i: usize, j: usize| (freqs[i] - freqs[j]).abs();
    let mut gaps: Vec<f64> = a
        .iter()
        .flat_map(|&i| b.iter().map(move |&j| gap(i, j)))
        .collect();
    gaps.sort_by(f64::total_cmp);
    let threshold = if gaps.is_empty() {
        10.0
    } else {
        let iqr = percentile(&gaps, 75.0) - percentile(&gaps, 25.0);
        (percentile(&gaps, 50.0) + 1.5 * iqr).min(10.0)
    };
    let (mut left, mut right) = (a.to_vec(), b.to_vec());
    let mut pairs = Vec::new();
    loop {
        let mut best = threshold + 1.0;
        let mut pick = None;
        for (li, &i) in left.iter().enumerate() {
            for (ri, &j) in right.iter().enumerate() {
                if gap(i, j) < best {
                    best = gap(i, j);
                    pick = Some((li, ri));
                }
            }
        }
        let Some((li, ri)) = pick else { break };
        pairs.push((left.remove(li), right.remove(ri)));
    }
    (pairs, left, right)
}

/// Mechanical health text for a 0..100 indicator.
pub fn health_text(mhi: f64) -> &'static str {
    // Upstream's bands exclude 0 itself ("Unknown"); 0 is the worst band here.
    match mhi.clamp(0.0, 100.0) {
        v if v > 70.0 => "Excellent mechanical health",
        v if v > 55.0 => "Good mechanical health",
        v if v > 45.0 => "Acceptable mechanical health",
        v if v > 30.0 => "Potential signs of a mechanical issue",
        v if v > 15.0 => "Likely a mechanical issue",
        _ => "Mechanical issue detected",
    }
}

// ---------------------------------------------------------------------------
// Analysis: what is stored on a run
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneSeries")]
pub struct Series {
    pub label: String,
    pub psd: Vec<f64>,
    /// Frequencies of the detected peaks, Hz.
    pub peaks: Vec<f64>,
}

/// How much of each frequency a fitted shaper leaves, 0..1.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneShaperResponse")]
pub struct ShaperResponse {
    pub name: String,
    pub vals: Vec<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneCurves")]
pub struct Curves {
    pub freqs: Vec<f64>,
    pub series: Vec<Series>,
    /// Shaper runs: one response curve per fitted shaper, on `freqs`.
    #[serde(default)]
    pub shapers: Vec<ShaperResponse>,
}

/// Version of what `analyse` stores; runs below it are computed again.
pub const ANALYSIS_VERSION: u32 = 2;
/// Klipper's default `square_corner_velocity`, for when the printer's is unknown.
pub const DEFAULT_SCV: f64 = 5.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneMetrics")]
pub struct Metrics {
    pub peak_hz: Option<f64>,
    pub damping: Option<f64>,
    pub similarity: Option<f64>,
    pub mechanical_health: Option<String>,
    /// Shaper runs: Shake&Tune's table, computed from the raw data.
    #[serde(default)]
    pub shapers: Vec<ShaperFit>,
    #[serde(default)]
    pub recommendations: Vec<Recommendation>,
    /// The `square_corner_velocity` the table assumes; `scv_assumed` when the
    /// printer's own was not known.
    #[serde(default)]
    pub scv: Option<f64>,
    #[serde(default)]
    pub scv_assumed: bool,
    #[serde(default)]
    pub version: u32,
}

/// What the shaper fit needs to know about the printer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Printer<'a> {
    /// `square_corner_velocity`.
    pub scv: Option<f64>,
    pub klipper_version: Option<&'a str>,
}

/// Curves and metrics from a run's raw data. Shaper and belts runs only; the
/// other kinds keep the printer's graph.
pub fn analyse(
    kind: Kind,
    measurements: &[Measurement],
    max_freq: f64,
    kinematics: Option<&str>,
    printer: Printer<'_>,
) -> Result<Option<(Curves, Metrics)>, AppError> {
    let max_freq = if max_freq > 0.0 { max_freq } else { 200.0 };
    match kind {
        Kind::ShaperX | Kind::ShaperY => {
            let m = measurements
                .first()
                .ok_or_else(|| invalid("no measurement"))?;
            shaper_run(m, max_freq, printer).map(Some)
        }
        Kind::Belts => match measurements {
            [a, b] => belts(a, b, max_freq, kinematics).map(Some),
            _ => Err(invalid("belts need two measurements")),
        },
        _ => Ok(None),
    }
}

fn shaper_run(
    m: &Measurement,
    max_freq: f64,
    printer: Printer<'_>,
) -> Result<(Curves, Metrics), AppError> {
    let mut p = freq_response(&m.samples)?;
    for psd in [&mut p.x, &mut p.y, &mut p.z, &mut p.all] {
        normalize_to_frequencies(&p.freqs, psd);
    }
    let (peak_hz, damping) = mechanical_parameters(&p.all, &p.freqs);
    let keep = p.freqs.partition_point(|&f| f <= max_freq);
    let freqs = p.freqs[..keep].to_vec();
    let top = p.all[..keep].iter().copied().fold(0.0, f64::max);
    // Shake&Tune's `PEAKS_DETECTION_THRESHOLD` for shapers.
    let peaks = detect_peaks(&p.all[..keep], 0.05 * top, 5, 3)
        .into_iter()
        .map(|i| freqs[i])
        .collect();
    let series = |label: &str, psd: &[f64], peaks: Vec<f64>| Series {
        label: label.to_owned(),
        psd: psd[..keep].to_vec(),
        peaks,
    };
    // The fit looks above `max_freq` too, so it gets the whole spectrum.
    let setup = shaper::Setup {
        damping,
        scv: printer.scv.unwrap_or(DEFAULT_SCV),
        max_freq,
        comma_bug: shaper::has_comma_bug(printer.klipper_version),
    };
    let fits = shaper::find(&p.freqs, &p.all, setup);
    let mut metrics = Metrics {
        peak_hz,
        damping,
        scv: Some(setup.scv),
        scv_assumed: printer.scv.is_none(),
        version: ANALYSIS_VERSION,
        ..Metrics::default()
    };
    let mut responses = Vec::new();
    if let Some(fits) = fits {
        for row in &fits.table {
            if let Some(vals) = shaper::curve(&row.name, row.freq_hz, setup, &freqs) {
                responses.push(ShaperResponse {
                    name: row.name.clone(),
                    vals,
                });
            }
        }
        metrics.recommendations = recommendations(&fits, damping);
        metrics.shapers = fits.table;
    }
    let curves = Curves {
        series: vec![
            series("X+Y+Z", &p.all, peaks),
            series("X", &p.x, Vec::new()),
            series("Y", &p.y, Vec::new()),
            series("Z", &p.z, Vec::new()),
        ],
        freqs,
        shapers: responses,
    };
    Ok((curves, metrics))
}

/// The fit as Shake&Tune words it: one "best" shaper, or a performance and a
/// low-vibration one.
fn recommendations(fits: &shaper::Fits, damping: Option<f64>) -> Vec<Recommendation> {
    let row = |name: &str, role: &str| {
        let fit = fits.table.iter().find(|r| r.name == name)?;
        Some(Recommendation {
            role: role.to_owned(),
            shaper: name.to_ascii_uppercase(),
            freq_hz: fit.freq_hz,
            damping,
        })
    };
    let low = match &fits.performance {
        Some(_) => "low_vibration",
        None => "best",
    };
    fits.performance
        .iter()
        .filter_map(|p| row(p, "performance"))
        .chain(row(&fits.best, low))
        .collect()
}

fn belts(
    a: &Measurement,
    b: &Measurement,
    max_freq: f64,
    kinematics: Option<&str>,
) -> Result<(Curves, Metrics), AppError> {
    let freqs: Vec<f64> = (0..BELT_POINTS)
        .map(|i| max_freq * i as f64 / (BELT_POINTS - 1) as f64)
        .collect();
    let resample = |m: &Measurement| -> Result<Vec<f64>, AppError> {
        let p = freq_response(&m.samples)?;
        let keep = p.freqs.partition_point(|&f| f <= max_freq);
        Ok(freqs
            .iter()
            .map(|&f| interp(f, &p.freqs[..keep], &p.all[..keep]))
            .collect())
    };
    let (pa, pb) = (resample(a)?, resample(b)?);
    let top = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let peaks_a = detect_peaks(&pa, 0.1 * top(&pa), 20, 15);
    let peaks_b = detect_peaks(&pb, 0.1 * top(&pb), 20, 15);

    let mut metrics = Metrics::default();
    let symmetric = matches!(
        kinematics,
        Some("corexy" | "limited_corexy" | "corexz" | "limited_corexz")
    );
    if symmetric {
        let similarity = (pearson(&pa, &pb) * 100.0).clamp(0.0, 100.0);
        if similarity.is_finite() {
            let (pairs, lone_a, lone_b) = pair_peaks(&freqs, &peaks_a, &peaks_b);
            let mut mhi = similarity;
            if pairs.len() >= 2 {
                mhi *= 2.0 / pairs.len() as f64;
            }
            let highest = top(&pa).max(top(&pb));
            for (lone, psd) in [(&lone_a, &pa), (&lone_b, &pb)] {
                for &i in lone {
                    mhi -= psd[i] / highest * 30.0;
                }
            }
            metrics.similarity = Some(similarity);
            metrics.mechanical_health = Some(health_text(mhi).to_owned());
        }
    }

    // The belt letter is the part of the name after the first "_".
    let label = |m: &Measurement| match m.name.split('_').nth(1) {
        Some(l) => format!("Belt {l}"),
        None => m.name.clone(),
    };
    let series = |m: &Measurement, psd: Vec<f64>, peaks: &[usize]| Series {
        label: label(m),
        peaks: peaks.iter().map(|&i| freqs[i]).collect(),
        psd,
    };
    let curves = Curves {
        series: vec![series(a, pa, &peaks_a), series(b, pb, &peaks_b)],
        freqs,
        shapers: Vec::new(),
    };
    metrics.version = ANALYSIS_VERSION;
    Ok((curves, metrics))
}

// ---------------------------------------------------------------------------
// Console
// ---------------------------------------------------------------------------

/// One entry of Moonraker's `server.gcode_store`.
#[derive(Debug, Clone, Deserialize)]
pub struct ConsoleLine {
    pub message: String,
    /// Unix seconds, the printer host's clock.
    pub time: f64,
    /// `command` or `response`.
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, TS)]
#[ts(export, rename = "ShakeTuneRecommendation")]
pub struct Recommendation {
    /// `best`, `performance` or `low_vibration`.
    pub role: String,
    pub shaper: String,
    pub freq_hz: f64,
    pub damping: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneConsole")]
pub struct Console {
    pub recommendations: Vec<Recommendation>,
    pub similarity: Option<f64>,
    pub mechanical_health: Option<String>,
    pub vibration_symmetry: Option<f64>,
    /// The printer's own summary lines, as printed.
    pub lines: Vec<String>,
}

impl Console {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// How long before a result's PNG was written its console lines may be.
const CONSOLE_BEFORE: f64 = 600.0;
/// Slack after the PNG was written.
const CONSOLE_AFTER: f64 = 5.0;

fn clean(line: &str) -> &str {
    line.trim().trim_start_matches("//").trim()
}

fn percent(s: &str) -> Option<f64> {
    s.trim().trim_end_matches('%').parse().ok()
}

fn recommendation(line: &str) -> Option<Recommendation> {
    let rest = line.strip_prefix("->")?.trim();
    let (role, rest) = rest.split_once(':')?;
    let role = match role {
        "Best shaper" => "best",
        "For performance" => "performance",
        "For low vibrations" => "low_vibration",
        _ => return None,
    };
    let (shaper, rest) = rest.split_once('@')?;
    let (freq, rest) = rest.split_once("Hz")?;
    let damping = rest
        .split_once("damping ratio of")
        .and_then(|(_, d)| d.trim().trim_end_matches(')').parse().ok());
    Some(Recommendation {
        role: role.to_owned(),
        shaper: shaper.trim().to_owned(),
        freq_hz: freq.trim().parse().ok()?,
        damping,
    })
}

/// The console summary that belongs to a result whose PNG was written at
/// `written` (unix seconds): the last summary of its kind printed before then.
pub fn console_for(kind: Kind, lines: &[ConsoleLine], written: f64) -> Console {
    let near: Vec<String> = lines
        .iter()
        .filter(|l| l.kind != "command")
        .filter(|l| l.time >= written - CONSOLE_BEFORE && l.time <= written + CONSOLE_AFTER)
        .flat_map(|l| l.message.lines())
        .map(|l| clean(l).to_owned())
        .collect();
    let mut out = Console::default();
    let last = |prefix: &str| {
        near.iter()
            .rev()
            .find_map(|l| l.strip_prefix(prefix).map(|v| (l.clone(), v.trim())))
    };
    match kind {
        Kind::ShaperX | Kind::ShaperY => {
            let Some(end) = near.iter().rposition(|l| recommendation(l).is_some()) else {
                return out;
            };
            let mut start = end;
            while start > 0 && recommendation(&near[start - 1]).is_some() {
                start -= 1;
            }
            for line in &near[start..=end] {
                out.recommendations.extend(recommendation(line));
                out.lines.push(line.clone());
            }
        }
        Kind::Belts => {
            if let Some((line, v)) = last("Belts estimated similarity:") {
                out.similarity = percent(v);
                out.lines.push(line);
            }
            if let Some((line, v)) = last("Mechanical health:") {
                out.mechanical_health = Some(v.to_owned());
                out.lines.push(line);
            }
        }
        Kind::Vibrations => {
            if let Some((line, v)) = last("Machine estimated vibration symmetry:") {
                out.vibration_symmetry = percent(v);
                out.lines.push(line);
            }
        }
        Kind::AxesMap => {
            if let Some(line) = near.iter().rev().find(|l| l.contains("axes_map:")) {
                out.lines.push(line.clone());
            }
        }
        Kind::StaticFreq => {}
    }
    out
}

/// The Shake&Tune command that produced a result, as typed or clicked.
pub fn command_for(kind: Kind, lines: &[ConsoleLine], written: f64) -> Option<String> {
    let name = match kind {
        Kind::ShaperX | Kind::ShaperY => "AXES_SHAPER_CALIBRATION",
        Kind::Belts => "COMPARE_BELTS_RESPONSES",
        Kind::Vibrations => "CREATE_VIBRATIONS_PROFILE",
        Kind::AxesMap => "AXES_MAP_CALIBRATION",
        Kind::StaticFreq => "EXCITATE_AXIS_AT_FREQ",
    };
    lines
        .iter()
        .rev()
        .filter(|l| l.kind == "command")
        .filter(|l| l.time >= written - 3600.0 && l.time <= written)
        .map(|l| l.message.trim())
        .find(|m| m.to_ascii_uppercase().contains(name))
        .map(str::to_owned)
}

#[cfg(test)]
#[path = "shaketune_tests.rs"]
mod tests;
