use super::*;
use crate::shaketune::{
    freq_response, mechanical_parameters, normalize_to_frequencies, read_stdata,
};

/// Fits one of the two fixtures: the spectra of real runs on HellV0 (Klipper
/// v0.13.0-540, SCV 6), whose graphs Shake&Tune v6.0.0 drew itself.
fn real(csv: &str, klipper: &str) -> Fits {
    let (freqs, psd): (Vec<f64>, Vec<f64>) = csv
        .lines()
        .filter_map(|l| l.split_once(','))
        .map(|(f, p)| (f.parse::<f64>().unwrap(), p.parse::<f64>().unwrap()))
        .unzip();
    let (_, damping) = mechanical_parameters(&psd, &freqs);
    let setup = Setup {
        damping,
        scv: 6.0,
        max_freq: 120.0,
        comma_bug: has_comma_bug(Some(klipper)),
    };
    find(&freqs, &psd, setup).unwrap()
}

/// `(name, Hz, vibrations %, smoothing, max accel)` as the graph prints them.
type Row = (&'static str, f64, f64, f64, f64);

fn assert_table(fits: &Fits, rows: [Row; 5]) {
    assert_eq!(fits.table.len(), rows.len());
    for (got, (name, hz, vibrations, smooth, accel)) in fits.table.iter().zip(rows) {
        assert_eq!(got.name, name);
        assert_eq!(
            format!("{:.1}", got.freq_hz),
            format!("{hz:.1}"),
            "{name} Hz"
        );
        assert_eq!(
            format!("{:.1}", got.vibrations * 100.0),
            format!("{vibrations:.1}"),
            "{name} vibrations"
        );
        assert_eq!(
            format!("{:.3}", got.smoothing),
            format!("{smooth:.3}"),
            "{name} smoothing"
        );
        assert_eq!((got.max_accel / 10.0).round() * 10.0, accel, "{name} accel");
    }
}

const HELLV0: &str = "v0.13.0-540-g57c2e0c96";

#[test]
fn matches_the_printers_x_graph() {
    let fits = real(include_str!("shaper_fixtures/x.csv"), HELLV0);
    assert_table(
        &fits,
        [
            ("zv", 97.6, 8.1, 0.024, 37240.0),
            ("mzv", 91.2, 0.7, 0.029, 24560.0),
            ("ei", 110.2, 0.0, 0.032, 22140.0),
            ("2hump_ei", 142.2, 0.0, 0.033, 21420.0),
            ("3hump_ei", 149.8, 0.0, 0.045, 15140.0),
        ],
    );
    assert_eq!((fits.best.as_str(), fits.performance), ("mzv", None));
}

#[test]
fn matches_the_printers_y_graph() {
    let fits = real(include_str!("shaper_fixtures/y.csv"), HELLV0);
    assert_table(
        &fits,
        [
            ("zv", 73.4, 8.5, 0.037, 20800.0),
            ("mzv", 67.2, 0.6, 0.048, 13210.0),
            ("ei", 84.6, 0.5, 0.047, 13020.0),
            ("2hump_ei", 104.6, 0.0, 0.055, 11650.0),
            ("3hump_ei", 131.2, 0.0, 0.053, 11730.0),
        ],
    );
    assert_eq!(fits.best, "ei");
    assert_eq!(fits.performance.as_deref(), Some("mzv"));
}

/// Only the builds between the bug and its fix run the three-column 3HUMP_EI.
#[test]
fn the_comma_bug_is_tied_to_its_builds() {
    assert!(has_comma_bug(Some(HELLV0)));
    for fine in ["v0.13.0-272-gabc", "v0.13.0-594-gabc", "v0.12.0-300-gabc"] {
        assert!(!has_comma_bug(Some(fine)), "{fine}");
    }
    assert!(!has_comma_bug(None));
    let fixed = real(include_str!("shaper_fixtures/x.csv"), "v0.13.0-600-gabc");
    assert_eq!((fixed.table[4].max_accel / 10.0).round() * 10.0, 14820.0);
}

/// Prints the table for a real recording, and the spectrum as a fixture:
/// `ST_STDATA=<file> ST_SCV=6 cargo test -p foreman-core from_a_file -- --ignored --nocapture`
#[test]
#[ignore = "needs a recording: set ST_STDATA"]
fn from_a_file() {
    let path = std::env::var("ST_STDATA").unwrap();
    let scv = std::env::var("ST_SCV").map_or(5.0, |v| v.parse().unwrap());
    let measurements = read_stdata(&std::fs::read(path).unwrap()).unwrap();
    let mut p = freq_response(&measurements[0].samples).unwrap();
    normalize_to_frequencies(&p.freqs, &mut p.all);
    let (peak, zeta) = mechanical_parameters(&p.all, &p.freqs);
    let setup = Setup {
        damping: zeta,
        scv,
        max_freq: 120.0,
        comma_bug: has_comma_bug(std::env::var("ST_KLIPPER").ok().as_deref()),
    };
    let fits = find(&p.freqs, &p.all, setup).unwrap();
    println!("peak {peak:?} zeta {zeta:?}");
    for r in &fits.table {
        println!(
            "{:9} {:6.1} Hz {:5.1} % {:.3} {:6.0}",
            r.name,
            r.freq_hz,
            r.vibrations * 100.0,
            r.smoothing,
            r.max_accel
        );
    }
    println!("best {} performance {:?}", fits.best, fits.performance);
    for (f, v) in p.freqs.iter().zip(&p.all).take_while(|(f, _)| **f <= 160.0) {
        println!("FIXTURE {f:.6},{v:.3}");
    }
}
