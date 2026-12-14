use super::*;

const FS: f64 = 3200.0;

/// Sines under a Lorentzian envelope around each `(centre Hz, amplitude)`, with
/// fixed phases. The expected numbers in this file come from numpy running
/// Klipper's `_psd` and Shake&Tune v6.0.0's peak, pairing and similarity code on
/// exactly this signal (4 s at 3200 Hz; Y is 0.5 X, Z is 0.25 X).
fn signal(name: &str, peaks: &[(f64, f64)], width: f64) -> Measurement {
    let samples = (0..(FS * 4.0) as usize)
        .map(|i| {
            let t = i as f64 / FS;
            let mut x = 0.0;
            for &(centre, amp) in peaks {
                for k in -16..=16 {
                    let off = f64::from(k) * 0.5;
                    let a = amp / (1.0 + (off / width).powi(2));
                    x += a * (2.0 * PI * (centre + off) * t + 0.7 * f64::from(k * k)).sin();
                }
            }
            [t, x, 0.5 * x, 0.25 * x]
        })
        .collect();
    Measurement {
        name: name.to_owned(),
        samples,
    }
}

fn close(got: f64, want: f64) {
    assert!(
        (got - want).abs() <= want.abs().max(1.0) * 1e-7,
        "got {got}, want {want}"
    );
}

#[test]
fn psd_matches_klipper() {
    let p = freq_response(&signal("axis_X", &[(52.0, 100.0)], 4.0).samples).unwrap();
    assert_eq!(p.freqs.len(), 1025);
    let top = (0..p.all.len()).fold(0, |b, i| if p.all[i] > p.all[b] { i } else { b });
    assert_eq!(top, 33);
    close(p.freqs[top], 51.566_528_635_049_61);
    close(p.x[top], 8_967.664_659_060_321);
    close(p.all[top], 11_770.059_865_016_672);
}

#[test]
fn shaper_peak_and_damping() {
    let m = signal("axis_X", &[(52.0, 100.0)], 4.0);
    let (curves, metrics) = analyse(
        Kind::ShaperX,
        &[m],
        200.0,
        Some("corexy"),
        Printer::default(),
    )
    .unwrap()
    .unwrap();
    close(metrics.peak_hz.unwrap(), 51.566_528_635_049_61);
    close(metrics.damping.unwrap(), 0.039_375_776_795_442_13);
    close(curves.series[0].psd[33], 227.808_218_898_454_95);
    assert_eq!(curves.series[0].peaks.len(), 1);
    assert!(curves.freqs.len() <= 1000 && *curves.freqs.last().unwrap() <= 200.0);
}

#[test]
fn matching_belts_are_healthy() {
    let a = signal("belt_A", &[(50.0, 100.0), (95.0, 60.0)], 3.0);
    let b = signal("belt_B", &[(51.0, 95.0), (96.0, 55.0)], 3.0);
    let (curves, metrics) = analyse(
        Kind::Belts,
        &[a, b],
        200.0,
        Some("corexy"),
        Printer::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(curves.freqs.len(), 500);
    assert_eq!(curves.series[0].label, "Belt A");
    close(curves.series[0].peaks[0], 50.100_200_400_801_604);
    close(curves.series[1].peaks[0], 51.302_605_210_420_84);
    close(metrics.similarity.unwrap(), 94.737_829_418_783_1);
    assert_eq!(
        metrics.mechanical_health.as_deref(),
        Some("Excellent mechanical health")
    );
}

#[test]
fn different_belts_are_flagged_and_cartesians_get_no_score() {
    let a = signal("belt_A", &[(45.0, 100.0), (120.0, 80.0)], 3.0);
    let b = signal("belt_B", &[(62.0, 90.0)], 3.0);
    let both = [a, b];
    let (_, metrics) = analyse(
        Kind::Belts,
        &both,
        200.0,
        Some("corexy"),
        Printer::default(),
    )
    .unwrap()
    .unwrap();
    close(metrics.similarity.unwrap(), 0.0);
    assert_eq!(
        metrics.mechanical_health.as_deref(),
        Some("Mechanical issue detected")
    );
    let (_, cartesian) = analyse(
        Kind::Belts,
        &both,
        200.0,
        Some("cartesian"),
        Printer::default(),
    )
    .unwrap()
    .unwrap();
    assert!(cartesian.similarity.is_none() && cartesian.mechanical_health.is_none());
}

#[test]
fn health_bands() {
    assert_eq!(health_text(70.1), "Excellent mechanical health");
    assert_eq!(health_text(70.0), "Good mechanical health");
    assert_eq!(health_text(46.0), "Acceptable mechanical health");
    assert_eq!(health_text(31.0), "Potential signs of a mechanical issue");
    assert_eq!(health_text(16.0), "Likely a mechanical issue");
    assert_eq!(health_text(-5.0), "Mechanical issue detected");
}

#[test]
fn reads_stdata_and_csv() {
    let text = "{\"name\":\"belt_A\",\"samples\":[[0.0,1,2,3],[0.1,4,5,6]]}\n\
                {\"name\":\"belt_B\",\"samples\":[]}\n";
    let packed = zstd::encode_all(text.as_bytes(), 3).unwrap();
    let got = read_stdata(&packed).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].samples[1], [0.1, 4.0, 5.0, 6.0]);
    assert!(read_stdata(b"not zstd").is_err());

    let csv = "#time,accel_x,accel_y,accel_z\n0.0,1,2,3\n0.1,4,5,6\n";
    assert_eq!(read_csv("raw", csv).unwrap().samples.len(), 2);
    assert!(read_csv("psd", "#freq,psd_x\n1,2\n").is_err());
}

#[test]
fn kinds_from_file_names() {
    let of = |f, s| Kind::of(f, s);
    assert_eq!(
        of("input_shaper", "inputshaper_20260101_120000_X"),
        Some(Kind::ShaperX)
    );
    assert_eq!(
        of("input_shaper", "inputshaper_20260101_120000_axis_Y"),
        Some(Kind::ShaperY)
    );
    assert_eq!(
        of("belts", "beltscomparison_20260101_120000"),
        Some(Kind::Belts)
    );
    assert_eq!(of("other", "x"), None);
}

fn line(time: f64, message: &str) -> ConsoleLine {
    ConsoleLine {
        message: message.to_owned(),
        time,
        kind: "response".to_owned(),
    }
}

#[test]
fn console_lines_belong_to_the_png_written_after_them() {
    let lines = [
        line(100.0, "// Recommended filters:"),
        line(
            100.0,
            "//     -> For performance: MZV @ 52.4 Hz (with a damping ratio of 0.071)\n//     -> For low vibrations: EI @ 58.0 Hz (with a damping ratio of 0.071)",
        ),
        line(200.0, "// Recommended filters:"),
        line(
            200.0,
            "//     -> Best shaper: ZV @ 40.0 Hz (with a damping ratio of 0.050)",
        ),
        line(300.0, "// Belts estimated similarity: 93.4%"),
        line(300.0, "// Mechanical health: Excellent mechanical health"),
    ];
    let x = console_for(Kind::ShaperX, &lines, 101.0);
    assert_eq!(x.recommendations.len(), 2);
    assert_eq!(x.recommendations[0].role, "performance");
    assert_eq!(x.recommendations[0].shaper, "MZV");
    close(x.recommendations[0].freq_hz, 52.4);
    close(x.recommendations[0].damping.unwrap(), 0.071);
    let y = console_for(Kind::ShaperY, &lines, 201.0);
    assert_eq!(y.recommendations.len(), 1);
    assert_eq!(y.recommendations[0].shaper, "ZV");
    let belts = console_for(Kind::Belts, &lines, 302.0);
    close(belts.similarity.unwrap(), 93.4);
    assert_eq!(
        belts.mechanical_health.as_deref(),
        Some("Excellent mechanical health")
    );
    // A result older than the console buffer gets nothing.
    assert!(console_for(Kind::Belts, &lines, 50.0).is_empty());
}
