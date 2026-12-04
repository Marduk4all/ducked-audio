//! Vergleicht `tiu_audio_ducker_core::analysis::loudness` mit dem Crate `ebur128`.
//!
//!   cargo run --release -p loudness-ref -- [datei.wav …]
//!
//! Ohne Argumente: synthetische Testsignale. Ausgabe: Integrated, max. Short-Term,
//! max. Momentary und True Peak beider Implementierungen mit Differenz.

use anyhow::Result;
use ebur128::{EbuR128, Mode};
use tiu_audio_ducker_core::AudioBuf;
use tiu_audio_ducker_core::analysis::loudness::{Loudness, true_peak_dbtp};
use tiu_audio_ducker_core::testsignals as ts;

struct Values {
    integrated: f64,
    short_max: f64,
    momentary_max: f64,
    true_peak: f64,
}

fn ours(b: &AudioBuf) -> Values {
    let l = Loudness::measure(b);
    let max = |v: Vec<f64>| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
    Values {
        integrated: l.integrated().unwrap_or(f64::NEG_INFINITY),
        short_max: max(l.short_term()),
        momentary_max: max(l.momentary()),
        true_peak: true_peak_dbtp(b),
    }
}

fn reference(b: &AudioBuf) -> Result<Values> {
    let mut e = EbuR128::new(
        b.num_channels() as u32,
        b.sr,
        Mode::I | Mode::S | Mode::M | Mode::TRUE_PEAK,
    )?;
    let step = ((b.sr + 5) / 10) as usize;
    let (mut short_max, mut mom_max) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut pos = 0;
    let mut done_100ms = 0usize;
    while pos + step <= b.frames() {
        let chunk: Vec<&[f32]> = b.channels.iter().map(|c| &c[pos..pos + step]).collect();
        e.add_frames_planar_f32(&chunk)?;
        pos += step;
        done_100ms += 1;
        if done_100ms >= 4 {
            mom_max = mom_max.max(e.loudness_momentary()?);
        }
        if done_100ms >= 30 {
            short_max = short_max.max(e.loudness_shortterm()?);
        }
    }
    let mut tp = 0f64;
    for c in 0..b.num_channels() {
        tp = tp.max(e.true_peak(c as u32)?);
    }
    Ok(Values {
        integrated: e.loudness_global()?,
        short_max,
        momentary_max: mom_max,
        true_peak: 20.0 * tp.log10(),
    })
}

fn compare(name: &str, b: &AudioBuf) -> Result<f64> {
    let (o, r) = (ours(b), reference(b)?);
    let d = [
        (o.integrated - r.integrated).abs(),
        (o.short_max - r.short_max).abs(),
        (o.momentary_max - r.momentary_max).abs(),
    ];
    println!(
        "{name:<28} I {:>7.2} / {:>7.2}  S-max {:>7.2} / {:>7.2}  M-max {:>7.2} / {:>7.2}  TP {:>6.2} / {:>6.2}  max. Δ Lautheit {:.3} LU, Δ TP {:.2} dB",
        o.integrated,
        r.integrated,
        o.short_max,
        r.short_max,
        o.momentary_max,
        r.momentary_max,
        o.true_peak,
        r.true_peak,
        d.iter().cloned().fold(0.0, f64::max),
        (o.true_peak - r.true_peak).abs()
    );
    Ok(d.into_iter().fold(0.0, f64::max))
}

fn main() -> Result<()> {
    println!("Format: eigene / ebur128\n");
    let files: Vec<String> = std::env::args().skip(1).collect();
    let mut worst = 0f64;
    if files.is_empty() {
        for sr in [44_100, 48_000] {
            let p = ts::pink_noise(sr, 30.0, -20.0, 1);
            let w = ts::wind(sr, 30.0, -25.0, 2);
            worst = worst.max(compare(
                &format!("rosa Rauschen {sr}"),
                &AudioBuf::new(sr, vec![p.clone(), w.clone()]),
            )?);
            let sp = ts::Pattern::new(sr, 3)
                .then(ts::Part::Silence(3.0))
                .then(ts::Part::Speech {
                    secs: 10.0,
                    f0: 130.0,
                    rms_dbfs: -24.0,
                })
                .then(ts::Part::Silence(5.0))
                .then(ts::Part::Speech {
                    secs: 10.0,
                    f0: 210.0,
                    rms_dbfs: -30.0,
                })
                .build();
            worst = worst.max(compare(
                &format!("Pseudo-Sprache mono {sr}"),
                &AudioBuf::mono(sr, sp.samples),
            )?);
        }
    }
    for f in &files {
        let (b, _) = tiu_audio_ducker_core::wav::read(f)?;
        worst = worst.max(compare(f.rsplit('/').next().unwrap_or(f), &b)?);
    }
    println!("\nGrößte Lautheitsabweichung: {worst:.3} LU");
    Ok(())
}
