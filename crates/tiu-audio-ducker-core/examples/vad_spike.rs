//! VAD-Spike: Wie reagiert Silero (eigene Implementierung) auf Wind,
//! Knackser und Rauschen – allein und gemischt mit echter Sprache?
//!
//! Aufruf:
//!   cargo run -p tiu-audio-ducker-core --release --example vad_spike --features testsignals -- [sprache.wav]

use std::time::Instant;

use tiu_audio_ducker_core::analysis::silero::{FRAME, SAMPLE_RATE, SileroVad};
use tiu_audio_ducker_core::testsignals::{self as ts, Part, Pattern};

const SR: u32 = SAMPLE_RATE;

/// Beliebige WAV-Datei → Mono, 16 kHz (wie die spätere Analysekopie).
fn load_for_vad(path: &str) -> anyhow::Result<Vec<f32>> {
    let (buf, _) = tiu_audio_ducker_core::wav::read(path)?;
    let mono = tiu_audio_ducker_core::AudioBuf::mono(buf.sr, buf.to_mono());
    Ok(tiu_audio_ducker_core::resample::resample(&mono, SR)?
        .channels
        .remove(0))
}

/// Anteil aktiver Frames (> 0.5), Mittel und Maximum der Wahrscheinlichkeit.
fn stats(p: &[f32]) -> (f32, f32, f32) {
    let active = p.iter().filter(|v| **v > 0.5).count() as f32 / p.len() as f32;
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    let max = p.iter().fold(0.0f32, |m, v| m.max(*v));
    (active, mean, max)
}

fn report(vad: &mut SileroVad, name: &str, x: &[f32]) -> anyhow::Result<Vec<f32>> {
    let t = Instant::now();
    let p = vad.process(x);
    let dt = t.elapsed().as_secs_f64();
    let dur = x.len() as f64 / SR as f64;
    let (a, m, mx) = stats(&p);
    println!(
        "{name:<34} {dur:>6.1} s  aktiv {:>5.1} %  mittel {m:.3}  max {mx:.3}  RTF {:.4}",
        a * 100.0,
        dt / dur
    );
    Ok(p)
}

/// Übereinstimmung zweier Frame-Entscheidungen (> 0.5).
fn agreement(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    (0..n).filter(|&i| (a[i] > 0.5) == (b[i] > 0.5)).count() as f32 / n as f32
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let mut vad = SileroVad::embedded()?;
    println!(
        "Modell geladen in {:.0} ms\n",
        t.elapsed().as_secs_f64() * 1000.0
    );

    println!("--- Nur Störgeräusche (Soll: aktiv ≈ 0 %) ---");
    report(&mut vad, "Stille", &ts::silence(SR, 10.0))?;
    report(
        &mut vad,
        "Rosa Rauschen -40 dBFS",
        &ts::pink_noise(SR, 10.0, -40.0, 1),
    )?;
    report(&mut vad, "Wind -30 dBFS", &ts::wind(SR, 10.0, -30.0, 2))?;
    report(
        &mut vad,
        "Wind -15 dBFS (stark)",
        &ts::wind(SR, 10.0, -15.0, 3),
    )?;
    report(
        &mut vad,
        "Knackser 3/s, Spitze -6 dBFS",
        &ts::clicks(SR, 10.0, 3.0, -6.0, 4),
    )?;
    report(
        &mut vad,
        "Knackser 20/s, Spitze -3 dBFS",
        &ts::clicks(SR, 10.0, 20.0, -3.0, 5),
    )?;
    let storm = ts::mix(
        &ts::wind(SR, 10.0, -18.0, 6),
        &ts::clicks(SR, 10.0, 6.0, -6.0, 7),
    );
    report(&mut vad, "Wind + Knackser", &storm)?;

    println!("\n--- Synthetische Pseudo-Sprache (nur Orientierung, kein echtes Sprachsignal) ---");
    let l = Pattern::new(SR, 11)
        .then(Part::Silence(1.0))
        .then(Part::Speech {
            secs: 3.0,
            f0: 120.0,
            rms_dbfs: -22.0,
        })
        .then(Part::Silence(1.0))
        .build();
    report(&mut vad, "Pseudo-Sprache", &l.samples)?;

    if let Some(path) = args.get(1) {
        let speech = load_for_vad(path)?;
        let dur = speech.len() as f64 / SR as f64;
        println!("\n--- Echte Sprache: {path} ---");
        let clean = report(&mut vad, "sauber", &speech)?;
        let lvl = ts::rms_db(&speech);
        for (name, noise) in [
            (
                "+ Wind (-6 dB unter Sprache)",
                ts::wind(SR, dur, lvl - 6.0, 21),
            ),
            ("+ Wind (gleich laut)", ts::wind(SR, dur, lvl, 22)),
            ("+ Knackser 5/s", ts::clicks(SR, dur, 5.0, -6.0, 23)),
            (
                "+ rosa Rauschen (-15 dB)",
                ts::pink_noise(SR, dur, lvl - 15.0, 24),
            ),
        ] {
            let p = report(&mut vad, name, &ts::mix(&speech, &noise))?;
            println!(
                "{:<34} Übereinstimmung mit sauber: {:.1} %",
                "",
                agreement(&clean, &p) * 100.0
            );
        }
        let frames = clean.len();
        println!("\n({frames} Frames à {FRAME} Samples)");
    }
    Ok(())
}
