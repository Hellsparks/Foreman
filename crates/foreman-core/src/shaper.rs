//! Input shaper fitting: which shaper, at which frequency, a spectrum calls for.
//! Pure maths, no I/O.
//!
//! A port of Klipper's `klippy/extras/shaper_defs.py` and `shaper_calibrate.py`
//! (Copyright (C) 2020-2026 Dmitry Butyugin) and of the choice Shake&Tune v6.0.0
//! makes in `graph_creators/computations/shaper_computation.py` (Copyright (C)
//! 2024 Félix Boisselier). Both GPL-3.0, see THIRD_PARTY_NOTICES.md.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

const MAX_FREQ: f64 = 200.0;
const MAX_SHAPER_FREQ: f64 = 150.0;
const FREQ_STEP: f64 = 0.2;
const TEST_DAMPING_RATIOS: [f64; 3] = [0.075, 0.1, 0.15];
const DEFAULT_DAMPING_RATIO: f64 = 0.1;
/// Vibrations below 1/20 of the highest peak cannot be reduced further.
const VIBRATION_REDUCTION: f64 = 20.0;
/// Shake&Tune `MAX_VIBRATIONS`, as a fraction.
const PERFORMANCE_MAX_VIBRATIONS: f64 = 0.05;

/// One shaper type fitted to a spectrum: a row of Shake&Tune's table.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, TS)]
#[ts(export, rename = "ShakeTuneShaperFit")]
pub struct ShaperFit {
    /// `zv`, `mzv`, `ei`, `2hump_ei` or `3hump_ei`.
    pub name: String,
    pub freq_hz: f64,
    /// Remaining vibrations, 0..1.
    pub vibrations: f64,
    pub smoothing: f64,
    pub max_accel: f64,
}

/// What a fit depends on besides the spectrum.
#[derive(Debug, Clone, Copy)]
pub struct Setup {
    pub damping: Option<f64>,
    pub scv: f64,
    pub max_freq: f64,
    /// See [`has_comma_bug`].
    pub comma_bug: bool,
}

impl Setup {
    fn zeta(self) -> f64 {
        self.damping
            .filter(|z| *z > 0.0)
            .unwrap_or(DEFAULT_DAMPING_RATIO)
    }
}

/// What a fit found.
#[derive(Debug, Clone)]
pub struct Fits {
    /// One per shaper type, in Klipper's order.
    pub table: Vec<ShaperFit>,
    /// Klipper's own choice: the low-vibration one.
    pub best: String,
    /// Shake&Tune's faster alternative, when it differs.
    pub performance: Option<String>,
}

#[derive(Clone, Copy)]
enum Shaper {
    Zv,
    Mzv,
    Ei,
    TwoHumpEi,
    ThreeHumpEi,
}

/// Klipper `AUTOTUNE_SHAPERS`, in order.
const SHAPERS: [Shaper; 5] = [
    Shaper::Zv,
    Shaper::Mzv,
    Shaper::Ei,
    Shaper::TwoHumpEi,
    Shaper::ThreeHumpEi,
];

/// Impulses: amplitudes and times.
type Impulses = (Vec<f64>, Vec<f64>);

impl Shaper {
    fn name(self) -> &'static str {
        match self {
            Shaper::Zv => "zv",
            Shaper::Mzv => "mzv",
            Shaper::Ei => "ei",
            Shaper::TwoHumpEi => "2hump_ei",
            Shaper::ThreeHumpEi => "3hump_ei",
        }
    }

    fn min_freq(self) -> f64 {
        match self {
            Shaper::Zv => 21.0,
            Shaper::Mzv => 23.0,
            Shaper::Ei => 29.0,
            Shaper::TwoHumpEi => 39.0,
            Shaper::ThreeHumpEi => 48.0,
        }
    }

    fn impulses(self, freq: f64, zeta: f64, comma_bug: bool) -> Impulses {
        let df = (1.0 - zeta * zeta).sqrt();
        let t_d = 1.0 / (freq * df);
        match self {
            Shaper::Zv => {
                let k = (-zeta * PI / df).exp();
                (vec![1.0, k], vec![0.0, 0.5 * t_d])
            }
            Shaper::Mzv => {
                let k = (-0.75 * zeta * PI / df).exp();
                let a1 = 1.0 - 1.0 / std::f64::consts::SQRT_2;
                let a2 = (std::f64::consts::SQRT_2 - 1.0) * k;
                (vec![a1, a2, a1 * k * k], vec![0.0, 0.375 * t_d, 0.75 * t_d])
            }
            Shaper::Ei => {
                let v = 1.0 / VIBRATION_REDUCTION;
                let a1 = (0.24968 + 0.24961 * v)
                    + ((0.80008 + 1.23328 * v) + (0.49599 + 3.17316 * v) * zeta) * zeta;
                let a3 = (0.25149 + 0.21474 * v)
                    + ((-0.83249 + 1.41498 * v) + (0.85181 - 4.90094 * v) * zeta) * zeta;
                let t2 = 0.4999
                    + (((0.46159 + 8.57843 * v) * v)
                        + (((4.26169 - 108.644 * v) * v) + ((1.75601 + 336.989 * v) * v) * zeta)
                            * zeta)
                        * zeta;
                (vec![a1, 1.0 - a1 - a3, a3], vec![0.0, t2 * t_d, t_d])
            }
            Shaper::TwoHumpEi => expansion(
                freq,
                zeta,
                &[
                    [0.0, 0.0, 0.0, 0.0],
                    [0.49890, 0.16270, -0.54262, 6.16180],
                    [0.99748, 0.18382, -1.58270, 8.17120],
                    [1.49920, -0.09297, -0.28338, 1.85710],
                ],
                &[
                    [0.16054, 0.76699, 2.26560, -1.22750],
                    [0.33911, 0.45081, -2.58080, 1.73650],
                    [0.34089, -0.61533, -0.68765, 0.42261],
                    [0.15997, -0.60246, 1.00280, -0.93145],
                ],
                4,
            ),
            Shaper::ThreeHumpEi => {
                let t = [
                    [0.0, 0.0, 0.0, 0.0],
                    [0.49974, 0.23834, 0.44559, 12.4720],
                    [0.99849, 0.29808, -2.36460, 23.3990],
                    [1.49870, 0.10306, -2.01390, 17.0320],
                    [1.99960, -0.28231, 0.61536, 5.40450],
                ];
                let mut a = [
                    [0.11275, 0.76632, 3.29160, -1.44380],
                    [0.23698, 0.61164, -2.57850, 4.85220],
                    [0.30008, -0.19062, -2.14560, 0.13744],
                    [0.23775, -0.73297, 0.46885, -2.08650],
                    [0.11244, -0.45439, 0.96382, -1.46000],
                ];
                if !comma_bug {
                    return expansion(freq, zeta, &t, &a, 4);
                }
                // The missing comma makes the first row `3.29160 - 1.44380`, and
                // Klipper then reads only as many columns as that row has.
                a[0][2] -= 1.44380;
                expansion(freq, zeta, &t, &a, 3)
            }
        }
    }
}

/// Klipper builds `v0.13.0-N` in this range ship 3HUMP_EI with a missing comma
/// (commits 5da026a337 to 0d1445a723). Such a printer really runs that shaper.
pub fn has_comma_bug(klipper_version: Option<&str>) -> bool {
    klipper_version
        .and_then(|v| v.strip_prefix("v0.13.0-"))
        .and_then(|v| v.split('-').next()?.parse::<u32>().ok())
        .is_some_and(|n| (273..594).contains(&n))
}

/// Amplitudes and times as polynomials of the damping ratio.
fn expansion(freq: f64, zeta: f64, t: &[[f64; 4]], a: &[[f64; 4]], columns: usize) -> Impulses {
    let poly = |c: &[f64; 4]| {
        c.iter()
            .take(columns)
            .rev()
            .fold(0.0, |acc, v| acc * zeta + v)
    };
    (
        a.iter().map(poly).collect(),
        t.iter().map(|c| poly(c) / freq).collect(),
    )
}

/// How much of a vibration at each frequency is left (Klipper `_estimate_shaper`).
fn response((a, t): &Impulses, zeta: f64, freqs: &[f64]) -> Vec<f64> {
    let sum: f64 = a.iter().sum();
    let last = t.last().copied().unwrap_or_default();
    freqs
        .iter()
        .map(|f| {
            let omega = 2.0 * PI * f;
            let damping = zeta * omega;
            let omega_d = omega * (1.0 - zeta * zeta).sqrt();
            let (mut s, mut c) = (0.0, 0.0);
            for (a, t) in a.iter().zip(t) {
                let w = a * (-damping * (last - t)).exp();
                let (sin, cos) = (omega_d * t).sin_cos();
                s += w * sin;
                c += w * cos;
            }
            (s * s + c * c).sqrt() / sum
        })
        .collect()
}

/// Klipper `_get_shaper_smoothing`.
fn smoothing((a, t): &Impulses, accel: f64, scv: f64) -> f64 {
    let half = accel * 0.5;
    let inv = 1.0 / a.iter().sum::<f64>();
    let shift = a.iter().zip(t).map(|(a, t)| a * t).sum::<f64>() * inv;
    let (mut offset_90, mut offset_180) = (0.0, 0.0);
    for (a, t) in a.iter().zip(t) {
        if *t >= shift {
            offset_90 += a * (scv + half * (t - shift)) * (t - shift);
        }
        offset_180 += a * half * (t - shift).powi(2);
    }
    f64::max(offset_90 * inv * std::f64::consts::SQRT_2, offset_180 * inv)
}

/// Klipper `find_shaper_max_accel`: the acceleration that smooths by 0.12 mm.
fn max_accel(shaper: &Impulses, scv: f64) -> f64 {
    let ok = |accel: f64| smoothing(shaper, accel, scv) <= 0.12;
    if !ok(1e-9) {
        return 0.0;
    }
    // Klipper `_bisect`.
    let (mut left, mut right) = (1.0, 1.0);
    while !ok(left) && left > 1e-12 {
        right = left;
        left *= 0.5;
    }
    if right == left {
        while ok(right) && right < 1e12 {
            right *= 2.0;
        }
    }
    while right - left > 1e-8 {
        let middle = (left + right) * 0.5;
        if middle <= left || middle >= right {
            break;
        }
        if ok(middle) {
            left = middle;
        } else {
            right = middle;
        }
    }
    left
}

#[derive(Clone, Copy)]
struct Candidate {
    freq: f64,
    vibrations: f64,
    smoothing: f64,
    score: f64,
    max_accel: f64,
}

/// Klipper `fit_shaper`: the chosen frequency, and every frequency tried (from
/// high to low).
fn fit(
    shaper: Shaper,
    freqs: &[f64],
    psd: &[f64],
    setup: Setup,
) -> Option<(Candidate, Vec<Candidate>)> {
    let Setup { scv, max_freq, .. } = setup;
    let start = shaper.min_freq();
    let count = ((MAX_SHAPER_FREQ - start) / FREQ_STEP).ceil() as usize;
    let tests: Vec<f64> = (0..count).map(|i| start + i as f64 * FREQ_STEP).collect();
    let limit = if max_freq > 0.0 { max_freq } else { MAX_FREQ }.max(*tests.last()?);
    let (freqs, psd): (Vec<f64>, Vec<f64>) = freqs
        .iter()
        .zip(psd)
        .filter(|(f, _)| **f <= limit)
        .map(|(f, p)| (*f, *p))
        .unzip();
    let top = psd.iter().copied().fold(0.0, f64::max);
    let threshold = top / VIBRATION_REDUCTION;
    let all: f64 = psd.iter().map(|p| (p - threshold).max(0.0)).sum();
    if all <= 0.0 {
        return None;
    }

    let mut tried: Vec<Candidate> = Vec::with_capacity(tests.len());
    let mut best: Option<Candidate> = None;
    for &freq in tests.iter().rev() {
        let impulses = shaper.impulses(freq, setup.zeta(), setup.comma_bug);
        let smooth = smoothing(&impulses, 5000.0, scv);
        // The printer's damping is not known exactly: take the worst case.
        let vibrations = TEST_DAMPING_RATIOS
            .iter()
            .map(|&dr| {
                response(&impulses, dr, &freqs)
                    .iter()
                    .zip(&psd)
                    .map(|(v, p)| (v * p - threshold).max(0.0))
                    .sum::<f64>()
                    / all
            })
            .fold(0.0, f64::max);
        let candidate = Candidate {
            freq,
            vibrations,
            smoothing: smooth,
            score: smooth * (vibrations.powf(1.5) + vibrations * 0.2 + 0.01),
            max_accel: max_accel(&impulses, scv),
        };
        tried.push(candidate);
        if best.is_none_or(|b| b.vibrations > vibrations) {
            best = Some(candidate);
        }
    }
    // Not much worse than the best one, but smoothing much less.
    let best = best?;
    let mut selected = best;
    for c in tried.iter().rev() {
        if c.vibrations < best.vibrations * 1.1 + 0.0005 && c.score < selected.score {
            selected = *c;
        }
    }
    Some((selected, tried))
}

/// Klipper `find_best_shaper` with Shake&Tune's arguments, then Shake&Tune's
/// performance pick. None when the spectrum has nothing to fit.
pub fn find(freqs: &[f64], psd: &[f64], setup: Setup) -> Option<Fits> {
    let mut best: Option<(Shaper, Candidate)> = None;
    let mut chosen: Vec<(Shaper, Candidate)> = Vec::new();
    for shaper in SHAPERS {
        let (mut mine, tried) = fit(shaper, freqs, psd, setup)?;
        let mut top = match best {
            Some((name, top))
                if !(mine.score * 1.2 < top.score
                    || (mine.score * 1.05 < top.score && mine.smoothing * 1.1 < top.smoothing)) =>
            {
                (name, top)
            }
            _ => (shaper, mine),
        };
        for c in tried.iter().rev() {
            if c.vibrations < top.1.vibrations && c.smoothing < top.1.smoothing {
                top = (shaper, *c);
                mine = *c;
            }
        }
        best = Some(top);
        chosen.push((shaper, mine));
    }

    let (mut name, mut top) = best?;
    if matches!(name, Shaper::Zv) {
        if let Some((n, c)) = chosen
            .iter()
            .find(|(s, c)| !matches!(s, Shaper::Zv) && c.vibrations * 1.1 < top.vibrations)
        {
            (name, top) = (*n, *c);
        }
    }

    // The fastest one that still leaves under 5 % of the vibrations.
    let mut performance: Option<(Shaper, f64)> = None;
    for (s, c) in &chosen {
        if c.vibrations < PERFORMANCE_MAX_VIBRATIONS
            && c.max_accel > performance.map_or(0.0, |p| p.1)
        {
            performance = Some((*s, c.max_accel));
        }
    }
    // Shake&Tune compares with the table row of the chosen type.
    let row_accel = chosen
        .iter()
        .find(|(s, _)| s.name() == name.name())
        .map_or(top.max_accel, |(_, c)| c.max_accel);
    let performance = performance
        .filter(|(s, accel)| s.name() != name.name() && *accel >= row_accel)
        .map(|(s, _)| s.name().to_owned());

    Some(Fits {
        table: chosen
            .iter()
            .map(|(s, c)| ShaperFit {
                name: s.name().to_owned(),
                freq_hz: c.freq,
                vibrations: c.vibrations,
                smoothing: c.smoothing,
                max_accel: c.max_accel,
            })
            .collect(),
        best: name.name().to_owned(),
        performance,
    })
}

/// The response curve of a fitted shaper, as drawn over the spectrum: the worst
/// case over the tested damping ratios.
pub fn curve(name: &str, freq_hz: f64, setup: Setup, freqs: &[f64]) -> Option<Vec<f64>> {
    let shaper = SHAPERS.into_iter().find(|s| s.name() == name)?;
    let impulses = shaper.impulses(freq_hz, setup.zeta(), setup.comma_bug);
    let mut out = vec![0.0_f64; freqs.len()];
    for dr in TEST_DAMPING_RATIOS {
        for (o, v) in out.iter_mut().zip(response(&impulses, dr, freqs)) {
            *o = o.max(v);
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "shaper_tests.rs"]
mod tests;
