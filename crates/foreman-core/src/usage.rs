//! Filament usage ranges (doc 11, "Uncertainty"). Pure maths, no I/O.
//!
//! Every deduction is a *range of grams used* (`best`, `min`, `max`). A spool keeps a best
//! estimate of what is left and, from the ranges of its deductions, a range around it. The
//! range accumulates as the worst case, so the low end of "what is left" is a guaranteed
//! minimum. A reweigh resets the range.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Error margins, settable in Settings → Filament (doc 11).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UsageSettings {
    /// The slicer's per-tool estimate is off by up to this share (0.05 = 5 %).
    pub slicer_error: f64,
    /// A confirmed progress is off by up to this much of the print (0.10 = 10 points).
    pub progress_error: f64,
    /// Extrusion counted from the G-code Foreman streams is off by up to this share.
    pub stream_error: f64,
    /// A spool range wider than this many grams earns a "reweigh" suggestion…
    pub wide_grams: f64,
    /// …or one wider than this share of what is left on the spool.
    pub wide_fraction: f64,
}

impl Default for UsageSettings {
    fn default() -> Self {
        Self {
            slicer_error: 0.05,
            progress_error: 0.10,
            stream_error: 0.01,
            wide_grams: 50.0,
            wide_fraction: 0.20,
        }
    }
}

impl UsageSettings {
    /// Out-of-range values fall back to the defaults (a typo must not break tracking).
    pub fn sanitised(self) -> Self {
        let d = Self::default();
        let share = |v: f64, dflt: f64| {
            if v.is_finite() && (0.0..=1.0).contains(&v) {
                v
            } else {
                dflt
            }
        };
        let grams = |v: f64, dflt: f64| if v.is_finite() && v >= 0.0 { v } else { dflt };
        Self {
            slicer_error: share(self.slicer_error, d.slicer_error),
            progress_error: share(self.progress_error, d.progress_error),
            stream_error: share(self.stream_error, d.stream_error),
            wide_grams: grams(self.wide_grams, d.wide_grams),
            wide_fraction: share(self.wide_fraction, d.wide_fraction),
        }
    }
}

/// A best estimate with the lowest and highest it could be, in grams.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Range {
    pub best: f64,
    pub min: f64,
    pub max: f64,
}

impl Range {
    pub const ZERO: Range = Range {
        best: 0.0,
        min: 0.0,
        max: 0.0,
    };

    /// An exact amount (no uncertainty).
    pub fn exact(g: f64) -> Self {
        Self {
            best: g,
            min: g,
            max: g,
        }
    }

    pub fn spread(&self) -> f64 {
        (self.max - self.min).max(0.0)
    }
}

/// What Foreman knows about one tool of one job.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Basis {
    /// Printing, progress `p` known, no live usage feedback: so far somewhere in
    /// 0 … the full estimate, best guess estimate × p.
    Printing { progress: f64 },
    /// Finished successfully: the estimate, within the slicer's error.
    Finished,
    /// Cancelled or failed at a confirmed progress.
    Stopped { progress: f64 },
    /// Stopped with no confirmed progress (connection lost): from the last confirmed
    /// progress up to everything.
    StoppedUnknown { last_progress: Option<f64> },
    /// Counted or measured grams (Foreman streams the G-code, or the host reports).
    Measured { grams: f64 },
}

fn unit(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Grams a tool used, as a range, for the doc 11 table.
pub fn used_range(estimate: f64, basis: Basis, s: &UsageSettings) -> Range {
    let est = if estimate.is_finite() {
        estimate.max(0.0)
    } else {
        0.0
    };
    match basis {
        Basis::Printing { progress } => Range {
            best: est * unit(progress),
            min: 0.0,
            max: est,
        },
        Basis::Finished => Range {
            best: est,
            min: est * (1.0 - s.slicer_error).max(0.0),
            max: est * (1.0 + s.slicer_error),
        },
        Basis::Stopped { progress } => {
            let p = unit(progress);
            Range {
                best: est * p,
                min: est * unit(p - s.progress_error),
                max: est * unit(p + s.progress_error),
            }
        }
        Basis::StoppedUnknown { last_progress } => {
            let p = unit(last_progress.unwrap_or(0.0));
            // Nothing says where it stopped between the last confirmed point and the
            // end: the best guess is the middle of that span.
            Range {
                best: est * (p + 1.0) / 2.0,
                min: est * p,
                max: est,
            }
        }
        Basis::Measured { grams } => {
            let g = if grams.is_finite() {
                grams.max(0.0)
            } else {
                0.0
            };
            Range {
                best: g,
                min: g * (1.0 - s.stream_error).max(0.0),
                max: g * (1.0 + s.stream_error),
            }
        }
    }
}

/// What is left on a spool: the best estimate, with the range its ledger earns.
/// `entries`: the used ranges recorded since the spool was last reweighed. A reweigh
/// resets the range, so the caller passes only those.
pub fn remaining_range(remaining_best: f64, entries: &[Range]) -> Range {
    let best = if remaining_best.is_finite() {
        remaining_best.max(0.0)
    } else {
        0.0
    };
    // Worst case: every entry used as much as it could have (low end of what is left)
    // or as little (high end). Summed, not clamped per entry: a job's closing row is a
    // correction against its live row, and only the two together are a range.
    let sum = |f: fn(&Range) -> f64| entries.iter().map(f).sum::<f64>();
    let more = (sum(|e| e.max) - sum(|e| e.best)).max(0.0);
    let less = (sum(|e| e.best) - sum(|e| e.min)).max(0.0);
    Range {
        best,
        min: (best - more).max(0.0),
        max: best + less,
    }
}

/// Does the spool have enough for a job?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Enough {
    /// Even the guaranteed minimum covers it.
    Yes,
    /// Between the guaranteed minimum and the maximum: a warning, overridable.
    Maybe,
    /// More than the spool can have: blocked.
    No,
}

/// Verdict for `need` grams against a spool's remaining range.
pub fn enough(need: f64, left: &Range) -> Enough {
    if need > left.max {
        Enough::No
    } else if need > left.min {
        Enough::Maybe
    } else {
        Enough::Yes
    }
}

/// The range has grown wide enough to suggest a reweigh.
pub fn is_wide(left: &Range, s: &UsageSettings) -> bool {
    let spread = left.spread();
    spread > s.wide_grams || (left.best > 0.0 && spread > s.wide_fraction * left.best)
}

/// Grams to deduct live, as progress moves: every 1 g or 1 % of the tool's estimate,
/// whichever is larger.
pub fn live_step_grams(estimate: f64) -> f64 {
    (estimate.max(0.0) * 0.01).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> UsageSettings {
        UsageSettings::default()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn assert_range(r: Range, best: f64, min: f64, max: f64) {
        assert!(
            close(r.best, best) && close(r.min, min) && close(r.max, max),
            "got {r:?}, want best {best} min {min} max {max}"
        );
    }

    // ---- the doc 11 table, row by row (100 g estimate) ----

    #[test]
    fn row_printing_no_feedback_is_zero_to_the_full_estimate() {
        assert_range(
            used_range(100.0, Basis::Printing { progress: 0.0 }, &s()),
            0.0,
            0.0,
            100.0,
        );
        // Best guess follows progress; the range stays 0 … full.
        assert_range(
            used_range(100.0, Basis::Printing { progress: 0.3 }, &s()),
            30.0,
            0.0,
            100.0,
        );
    }

    #[test]
    fn row_finished_is_the_estimate_within_the_slicer_error() {
        assert_range(used_range(100.0, Basis::Finished, &s()), 100.0, 95.0, 105.0);
    }

    #[test]
    fn row_stopped_at_a_confirmed_progress_uses_the_progress_error() {
        // The doc's example: fail at 50 % → 40-60 g.
        assert_range(
            used_range(100.0, Basis::Stopped { progress: 0.5 }, &s()),
            50.0,
            40.0,
            60.0,
        );
        // Job 42 on the A1: 17 % of 9.63 g.
        let r = used_range(9.63, Basis::Stopped { progress: 0.17 }, &s());
        assert!(
            close(r.best, 9.63 * 0.17) && close(r.min, 9.63 * 0.07) && close(r.max, 9.63 * 0.27),
            "{r:?}"
        );
    }

    #[test]
    fn stopped_range_is_clamped_to_the_print() {
        assert_range(
            used_range(100.0, Basis::Stopped { progress: 0.03 }, &s()),
            3.0,
            0.0,
            13.0,
        );
        assert_range(
            used_range(100.0, Basis::Stopped { progress: 0.97 }, &s()),
            97.0,
            87.0,
            100.0,
        );
        // Nonsense progress is held to 0 … 1.
        assert_range(
            used_range(100.0, Basis::Stopped { progress: 1.7 }, &s()),
            100.0,
            90.0,
            100.0,
        );
        assert_range(
            used_range(100.0, Basis::Stopped { progress: f64::NAN }, &s()),
            0.0,
            0.0,
            10.0,
        );
    }

    #[test]
    fn row_stopped_with_unknown_progress_runs_from_last_confirmed_to_all() {
        let r = used_range(
            100.0,
            Basis::StoppedUnknown {
                last_progress: Some(0.4),
            },
            &s(),
        );
        assert_range(r, 70.0, 40.0, 100.0);
        // Never confirmed anything: 0 … everything.
        assert_range(
            used_range(
                100.0,
                Basis::StoppedUnknown {
                    last_progress: None,
                },
                &s(),
            ),
            50.0,
            0.0,
            100.0,
        );
    }

    #[test]
    fn row_measured_is_near_exact() {
        assert_range(
            used_range(0.0, Basis::Measured { grams: 80.0 }, &s()),
            80.0,
            79.2,
            80.8,
        );
    }

    #[test]
    fn the_error_settings_are_used() {
        let wide = UsageSettings {
            slicer_error: 0.10,
            progress_error: 0.20,
            stream_error: 0.05,
            ..s()
        };
        assert_range(
            used_range(100.0, Basis::Finished, &wide),
            100.0,
            90.0,
            110.0,
        );
        assert_range(
            used_range(100.0, Basis::Stopped { progress: 0.5 }, &wide),
            50.0,
            30.0,
            70.0,
        );
        assert_range(
            used_range(0.0, Basis::Measured { grams: 100.0 }, &wide),
            100.0,
            95.0,
            105.0,
        );
    }

    #[test]
    fn bad_settings_fall_back_to_the_defaults() {
        let bad = UsageSettings {
            slicer_error: -1.0,
            progress_error: f64::NAN,
            stream_error: 9.0,
            wide_grams: -5.0,
            wide_fraction: 2.0,
        };
        assert_eq!(bad.sanitised(), UsageSettings::default());
    }

    // ---- the doc 11 example: 500 g spool, 100 g print ----

    #[test]
    fn example_500_g_spool_100_g_print() {
        let st = s();
        // While printing with no feedback: 400-500 g.
        let used = used_range(100.0, Basis::Printing { progress: 0.0 }, &st);
        let left = remaining_range(500.0 - used.best, &[used]);
        assert_range(left, 500.0, 400.0, 500.0);
        // Success: 395-405 g (best 400).
        let used = used_range(100.0, Basis::Finished, &st);
        let left = remaining_range(500.0 - used.best, &[used]);
        assert_range(left, 400.0, 395.0, 405.0);
        // Fail at 50 %: used 40-60 g → 440-460 g (best 450).
        let used = used_range(100.0, Basis::Stopped { progress: 0.5 }, &st);
        let left = remaining_range(500.0 - used.best, &[used]);
        assert_range(left, 450.0, 440.0, 460.0);
    }

    // ---- accumulation, reweigh, verdicts ----

    #[test]
    fn ranges_accumulate_as_the_worst_case() {
        let st = s();
        // Three finished 100 g prints off a 1000 g spool: each ±5 g.
        let e = used_range(100.0, Basis::Finished, &st);
        let left = remaining_range(1000.0 - 300.0, &[e, e, e]);
        assert_range(left, 700.0, 685.0, 715.0);
        // The low end is the guaranteed minimum: every print at its maximum.
        assert!(close(left.min, 1000.0 - 3.0 * e.max));
    }

    #[test]
    fn a_reweigh_resets_the_range() {
        let st = s();
        let e = used_range(100.0, Basis::Finished, &st);
        let before = remaining_range(900.0, &[e, e]);
        assert!(before.spread() > 0.0);
        // After a reweigh to 640 g the entries since it are none: range 0.
        assert_range(remaining_range(640.0, &[]), 640.0, 640.0, 640.0);
        // …and later deductions start from there.
        let after = remaining_range(640.0 - 100.0, &[e]);
        assert_range(after, 540.0, 535.0, 545.0);
    }

    #[test]
    fn the_low_end_never_goes_below_zero() {
        let e = used_range(100.0, Basis::Printing { progress: 0.0 }, &s());
        assert_eq!(remaining_range(20.0, &[e, e]).min, 0.0);
    }

    #[test]
    fn verdict_uses_the_minimum_and_the_maximum() {
        let left = Range {
            best: 450.0,
            min: 440.0,
            max: 460.0,
        };
        assert_eq!(enough(430.0, &left), Enough::Yes);
        assert_eq!(enough(440.0, &left), Enough::Yes);
        assert_eq!(enough(450.0, &left), Enough::Maybe);
        assert_eq!(enough(460.0, &left), Enough::Maybe);
        assert_eq!(enough(460.1, &left), Enough::No);
        // No range: a plain comparison.
        assert_eq!(enough(100.0, &Range::exact(100.0)), Enough::Yes);
        assert_eq!(enough(100.5, &Range::exact(100.0)), Enough::No);
    }

    #[test]
    fn a_wide_range_asks_for_a_reweigh() {
        let st = s();
        // > 50 g wide.
        assert!(is_wide(
            &Range {
                best: 900.0,
                min: 840.0,
                max: 910.0
            },
            &st
        ));
        // Narrow in grams but > 20 % of what is left.
        assert!(is_wide(
            &Range {
                best: 40.0,
                min: 30.0,
                max: 40.0
            },
            &st
        ));
        // 10 g on 900 g: fine.
        assert!(!is_wide(
            &Range {
                best: 900.0,
                min: 895.0,
                max: 905.0
            },
            &st
        ));
        // No range at all.
        assert!(!is_wide(&Range::exact(0.0), &st));
        // The thresholds are settings.
        let tight = UsageSettings {
            wide_grams: 5.0,
            ..st
        };
        assert!(is_wide(
            &Range {
                best: 900.0,
                min: 895.0,
                max: 905.0
            },
            &tight
        ));
    }

    #[test]
    fn live_steps_are_one_gram_or_one_percent_whichever_is_larger() {
        assert_eq!(live_step_grams(9.63), 1.0);
        assert_eq!(live_step_grams(100.0), 1.0);
        assert_eq!(live_step_grams(500.0), 5.0);
        assert_eq!(live_step_grams(0.0), 1.0);
    }
}
