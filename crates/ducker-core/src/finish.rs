//! Finish (Phase 2): Lautheitsnormalisierung des Mixes und True-Peak-Limiter.
//!
//! Ablauf: integrierte Lautheit messen → Gain auf das Ziel → Limiter auf das Ceiling.
//! Senkt der Limiter die Lautheit merklich (> 0,1 LU), wird der Gain bis zu viermal
//! nachgeführt und erneut limitiert, damit Ziel und Ceiling gleichzeitig eingehalten werden.

use crate::analysis::loudness::{Loudness, true_peak_dbtp};
use crate::audio::AudioBuf;
use crate::automation::segments::Segment;
use crate::automation::target::speech_lufs;
use crate::dsp::{LimiterParams, TruePeakLimiter, db_to_lin};

/// Gängige Lautheitsziele.
pub mod targets {
    /// Podcast (Apple/Spotify-Empfehlung, Stereo).
    pub const PODCAST: f64 = -16.0;
    /// YouTube / Streaming.
    pub const STREAMING: f64 = -14.0;
    /// Rundfunk nach EBU R128.
    pub const BROADCAST: f64 = -23.0;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishOptions {
    /// Ziel in LUFS; `None` = keine Normalisierung (nur Limiter).
    pub target_lufs: Option<f64>,
    /// Limiter; `None` = kein Limiter (nicht empfohlen).
    pub limiter: Option<LimiterParams>,
}

impl Default for FinishOptions {
    fn default() -> Self {
        Self {
            target_lufs: Some(targets::PODCAST),
            limiter: Some(LimiterParams::default()), // Ceiling −1 dBTP
        }
    }
}

/// Messwerte vor und nach dem Finish.
#[derive(Clone, Copy, Debug, Default)]
pub struct FinishReport {
    pub input_lufs: Option<f64>,
    pub input_true_peak_dbtp: f64,
    /// Angewendeter Gain vor dem Limiter (dB).
    pub gain_db: f64,
    /// Stärkste Absenkung durch den Limiter (dB).
    pub limiter_max_reduction_db: f64,
    /// Anteil der Samples, die der Limiter bearbeitet hat (0..1).
    pub limiter_fraction: f64,
    pub output_lufs: Option<f64>,
    pub output_true_peak_dbtp: f64,
    /// Lautheit wurde nur an den Sprachstellen gemessen (Dialog-Normalisierung).
    pub measured_on_speech: bool,
}

/// Wendet Gain und Limiter an (Latenz des Limiters wird ausgeglichen).
fn gain_and_limit(
    buf: &AudioBuf,
    gain_db: f64,
    lim: Option<LimiterParams>,
) -> (AudioBuf, f64, f64) {
    let g = db_to_lin(gain_db) as f32;
    let scaled: Vec<Vec<f32>> = buf
        .channels
        .iter()
        .map(|c| c.iter().map(|v| v * g).collect())
        .collect();
    let Some(p) = lim else {
        return (AudioBuf::new(buf.sr, scaled), 0.0, 0.0);
    };
    let mut l = TruePeakLimiter::new(buf.num_channels(), buf.sr, p);
    let lat = l.latency();
    let n = buf.frames();
    let padded: Vec<Vec<f32>> = scaled
        .into_iter()
        .map(|mut c| {
            c.extend(std::iter::repeat_n(0.0, lat));
            c
        })
        .collect();
    let mut out = vec![Vec::new(); buf.num_channels()];
    l.process(&padded, &mut out, n + lat);
    let out: Vec<Vec<f32>> = out.into_iter().map(|c| c[lat..].to_vec()).collect();
    let s = l.stats();
    (
        AudioBuf::new(buf.sr, out),
        s.max_reduction_db(),
        s.limited_fraction(),
    )
}

/// Normalisiert und limitiert einen fertigen Mix (Lautheit über den ganzen Mix gemessen).
pub fn finish(mix: &AudioBuf, opts: &FinishOptions) -> (AudioBuf, FinishReport) {
    finish_on(mix, opts, None)
}

/// Wie [`finish`], aber mit `speech = Some(segmente)` wird die Lautheit nur an den
/// Sprachstellen gemessen („Dialog-Normalisierung“): Die Sprache trifft das Ziel,
/// unabhängig davon, wie viel Musik ohne Sprache der Mix enthält.
pub fn finish_on(
    mix: &AudioBuf,
    opts: &FinishOptions,
    speech: Option<&[Segment]>,
) -> (AudioBuf, FinishReport) {
    let measure = |b: &AudioBuf| -> Option<f64> {
        let l = Loudness::measure(b);
        match speech {
            Some(segs) => speech_lufs(&l, segs),
            None => l.integrated(),
        }
    };
    let mut rep = FinishReport {
        input_lufs: measure(mix),
        measured_on_speech: speech.is_some(),
        input_true_peak_dbtp: true_peak_dbtp(mix),
        ..Default::default()
    };
    let mut gain = match (opts.target_lufs, rep.input_lufs) {
        (Some(t), Some(i)) => t - i,
        _ => 0.0,
    };
    let (mut out, mut red, mut frac) = gain_and_limit(mix, gain, opts.limiter);
    let mut lufs = measure(&out);
    // Nachführen, falls der Limiter Lautheit gekostet hat (max. 4 Runden, Ziel ±0,1 LU).
    for _ in 0..4 {
        let (Some(t), Some(l), Some(_)) = (opts.target_lufs, lufs, opts.limiter) else {
            break;
        };
        if t - l <= 0.1 {
            break;
        }
        gain += t - l;
        (out, red, frac) = gain_and_limit(mix, gain, opts.limiter);
        lufs = measure(&out);
    }
    rep.gain_db = gain;
    rep.limiter_max_reduction_db = red;
    rep.limiter_fraction = frac;
    rep.output_lufs = lufs;
    rep.output_true_peak_dbtp = true_peak_dbtp(&out);
    (out, rep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;

    fn program(sr: u32) -> AudioBuf {
        // Musikähnlich: rosa Rauschen mit lauten Spitzen
        let mut x = ts::pink_noise(sr, 20.0, -18.0, 4);
        let c = ts::clicks(sr, 20.0, 2.0, -1.0, 5);
        x.iter_mut().zip(&c).for_each(|(a, b)| *a += b);
        AudioBuf::new(sr, vec![x.clone(), x])
    }

    #[test]
    fn hits_target_and_ceiling() {
        for target in [targets::PODCAST, targets::STREAMING, targets::BROADCAST] {
            let (out, r) = finish(
                &program(48_000),
                &FinishOptions {
                    target_lufs: Some(target),
                    ..Default::default()
                },
            );
            let l = r.output_lufs.unwrap();
            assert!((l - target).abs() <= 0.2, "Ziel {target}: {l:.2} LUFS");
            assert!(
                r.output_true_peak_dbtp <= -1.0 + 0.05,
                "TP {:.2}",
                r.output_true_peak_dbtp
            );
            assert_eq!(out.frames(), 48_000 * 20);
        }
    }

    #[test]
    fn quiet_input_only_gets_gain() {
        let sr = 44_100;
        let x = ts::sine(sr, 10.0, 1000.0, -40.0);
        let (out, r) = finish(
            &AudioBuf::mono(sr, x),
            &FinishOptions {
                target_lufs: Some(-30.0),
                ..Default::default()
            },
        );
        assert!((r.output_lufs.unwrap() + 30.0).abs() < 0.1);
        assert_eq!(r.limiter_max_reduction_db, 0.0);
        assert!(out.peak() < 1.0);
    }

    #[test]
    fn no_target_only_limits() {
        let (_, r) = finish(
            &program(48_000),
            &FinishOptions {
                target_lufs: None,
                ..Default::default()
            },
        );
        assert_eq!(r.gain_db, 0.0);
        assert!(r.output_true_peak_dbtp <= -0.95);
    }

    #[test]
    fn silence_passes_through() {
        let s = AudioBuf::silent(48_000, 2, 48_000);
        let (out, r) = finish(&s, &FinishOptions::default());
        assert_eq!(r.input_lufs, None);
        assert_eq!(out, s);
    }

    #[test]
    fn dialog_normalization_puts_speech_on_target() {
        // 5 s leise Sprache, umgeben von 25 s lauter Musik (−14 dBFS, unter der Sprache geduckt).
        // Ziel −23 LUFS: dort begrenzt das Ceiling die (sehr spitzige) Pseudo-Sprache nicht.
        let sr = 48_000;
        let mut x = ts::pink_noise(sr, 30.0, -14.0, 1);
        let sp = ts::pseudo_speech(sr, 5.0, 140.0, -26.0, 2);
        let o = 10 * sr as usize;
        for (i, v) in sp.iter().enumerate() {
            x[o + i] = x[o + i] * 0.03 + v;
        }
        let mix = AudioBuf::mono(sr, x);
        let segs = [Segment::new(10.0, 15.0)];
        let opts = FinishOptions {
            target_lufs: Some(targets::BROADCAST),
            ..Default::default()
        };
        let (whole, _) = finish(&mix, &opts);
        let (dialog, r) = finish_on(&mix, &opts, Some(&segs));
        let on_speech = |b: &AudioBuf| Loudness::measure(b).integrated_range(10.0, 15.0).unwrap();
        assert!(r.measured_on_speech);
        assert!(
            (on_speech(&dialog) + 23.0).abs() < 0.3,
            "Dialog: {}",
            on_speech(&dialog)
        );
        // Über den ganzen Mix normalisiert landet die Sprache deutlich zu leise.
        assert!(
            on_speech(&whole) < -28.0,
            "ganzer Mix: Sprache {}",
            on_speech(&whole)
        );
        assert!(r.output_true_peak_dbtp <= -0.95);
    }

    #[test]
    fn timing_is_preserved() {
        // Ein einzelner Impuls muss nach dem Finish an derselben Stelle liegen.
        let sr = 48_000;
        let mut x = vec![0.0f32; sr as usize];
        x[30_000] = 0.5;
        let (out, _) = finish(
            &AudioBuf::mono(sr, x),
            &FinishOptions {
                target_lufs: None,
                ..Default::default()
            },
        );
        let pos = out.channels[0]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap()
            .0;
        assert_eq!(pos, 30_000);
    }
}
