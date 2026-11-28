//! Sprachsegmentierung: Silero-Wahrscheinlichkeiten → Sprachsegmente.
//!
//! Ablauf auf der Analysekopie (Mono, 16 kHz, wird nie gemischt):
//! 1. Silero liefert je 32-ms-Frame eine Sprachwahrscheinlichkeit.
//! 2. Hysterese: Ein Segment beginnt bei `p ≥ threshold` und endet erst bei `p < release`.
//!    Das verhindert Flattern an der Schwelle.
//! 3. Lücken kürzer als `merge_gap` werden geschlossen, danach fallen Segmente kürzer
//!    als `min_speech` weg (vereinzelte Fehlauslösungen).
//! 4. Energie-Gate: Segmente, deren Pegel unter `min_level_db` liegt, fallen weg
//!    (sehr leise Fehlerkennungen, z. B. ferne Stimmen oder Nachhall).
//!
//! Silero trennt auf dem Echtmaterial Sprache von Wind und Knacken zuverlässig
//! (PLAN.md §13); eine merkmalsbasierte Zusatz-VAD ist daher nicht nötig.

use super::silero::{FRAME, SAMPLE_RATE, SileroVad, VadError};
use crate::audio::AudioBuf;
use crate::automation::segments::{self, Segment};
use crate::resample::{ResampleError, resample};

#[derive(Debug, thiserror::Error)]
pub enum DetectError {
    #[error(transparent)]
    Vad(#[from] VadError),
    #[error(transparent)]
    Resample(#[from] ResampleError),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VadParams {
    /// Segmentbeginn ab dieser Wahrscheinlichkeit.
    pub threshold: f32,
    /// Segmentende unter dieser Wahrscheinlichkeit (≤ `threshold`).
    pub release: f32,
    /// Lücken kürzer als dies werden geschlossen (s).
    pub merge_gap: f64,
    /// Kürzere Segmente fallen weg (s).
    pub min_speech: f64,
    /// Segmente mit RMS-Pegel darunter fallen weg (dBFS); `None` = kein Energie-Gate.
    pub min_level_db: Option<f32>,
}

impl Default for VadParams {
    /// Hörtest-geprüfte Werte (PLAN.md §13): Hysterese 0,5/0,35, mindestens 200 ms.
    fn default() -> Self {
        Self {
            threshold: 0.5,
            release: 0.35,
            merge_gap: 0.0,
            min_speech: 0.2,
            min_level_db: Some(-55.0),
        }
    }
}

/// Ergebnis der Sprachanalyse.
#[derive(Clone, Debug)]
pub struct Detection {
    /// Silero-Wahrscheinlichkeit je Frame.
    pub probs: Vec<f32>,
    /// Frame-Dauer in Sekunden (32 ms).
    pub frame_s: f64,
    /// Gefundene Sprachsegmente (Zeiten relativ zur Sprachdatei).
    pub segments: Vec<Segment>,
    /// Anzahl der Segmente, die das Energie-Gate verworfen hat.
    pub dropped_quiet: usize,
}

impl Detection {
    /// Anteil der Sprache an der Gesamtdauer (0..1).
    pub fn speech_fraction(&self) -> f64 {
        let total = self.probs.len() as f64 * self.frame_s;
        if total <= 0.0 {
            return 0.0;
        }
        self.segments.iter().map(|s| s.duration()).sum::<f64>() / total
    }
}

/// Analysiert eine Sprachaufnahme beliebiger Rate und Kanalzahl.
pub fn detect(speech: &AudioBuf, p: &VadParams) -> Result<Detection, DetectError> {
    let mono = AudioBuf::mono(speech.sr, speech.to_mono());
    let x = resample(&mono, SAMPLE_RATE)?.channels.remove(0);
    let probs = SileroVad::embedded()?.process(&x);
    let power: Vec<f64> = (0..probs.len())
        .map(|i| {
            let f = &x[(i * FRAME).min(x.len())..((i + 1) * FRAME).min(x.len())];
            if f.is_empty() {
                0.0
            } else {
                f.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / f.len() as f64
            }
        })
        .collect();
    let frame_s = FRAME as f64 / SAMPLE_RATE as f64;
    let (segments, dropped_quiet) = segment(&probs, &power, frame_s, p);
    Ok(Detection {
        probs,
        frame_s,
        segments,
        dropped_quiet,
    })
}

/// Segmentierung aus Wahrscheinlichkeit und mittlerer Leistung je Frame.
/// Gibt die Segmente und die Anzahl der vom Energie-Gate verworfenen zurück.
pub fn segment(probs: &[f32], power: &[f64], frame_s: f64, p: &VadParams) -> (Vec<Segment>, usize) {
    let release = p.release.min(p.threshold);
    // Hysterese, Segmente als Frame-Bereiche
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &pr) in probs.iter().enumerate() {
        match start {
            None if pr >= p.threshold => start = Some(i),
            Some(s) if pr < release => {
                ranges.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        ranges.push((s, probs.len()));
    }
    // Lücken schließen
    let max_gap = (p.merge_gap / frame_s).round() as usize;
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match merged.last_mut() {
            Some(last) if r.0 - last.1 < max_gap => last.1 = r.1,
            _ => merged.push(r),
        }
    }
    // Mindestlänge und Energie-Gate
    let min_frames = p.min_speech / frame_s;
    let mut dropped = 0;
    let mut out = Vec::new();
    for (a, b) in merged {
        if ((b - a) as f64) < min_frames - 1e-9 {
            continue;
        }
        if let Some(min_db) = p.min_level_db {
            let pw = &power[a.min(power.len())..b.min(power.len())];
            let mean = pw.iter().sum::<f64>() / pw.len().max(1) as f64;
            let db = 10.0 * mean.max(1e-20).log10();
            if db < min_db as f64 {
                dropped += 1;
                continue;
            }
        }
        out.push(Segment::new(a as f64 * frame_s, b as f64 * frame_s));
    }
    (segments::normalize(out), dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals::{self as ts, Part, Pattern};

    const F: f64 = 0.032;

    fn probs(spec: &[(f32, usize)]) -> Vec<f32> {
        spec.iter()
            .flat_map(|&(p, n)| std::iter::repeat_n(p, n))
            .collect()
    }

    fn loud(n: usize) -> Vec<f64> {
        vec![0.01; n] // −20 dBFS
    }

    fn no_gate() -> VadParams {
        VadParams {
            min_level_db: None,
            ..Default::default()
        }
    }

    #[test]
    fn hysteresis_keeps_segment_through_dips() {
        // 0,4 liegt zwischen release und threshold: Segment läuft weiter.
        let pr = probs(&[(0.1, 10), (0.8, 10), (0.4, 5), (0.8, 10), (0.2, 10)]);
        let (s, _) = segment(&pr, &loud(pr.len()), F, &no_gate());
        assert_eq!(s.len(), 1);
        assert!((s[0].start - 10.0 * F).abs() < 1e-9);
        assert!((s[0].end - 35.0 * F).abs() < 1e-9);
        // 0,4 allein startet kein Segment.
        let pr = probs(&[(0.4, 50)]);
        assert!(segment(&pr, &loud(50), F, &no_gate()).0.is_empty());
    }

    #[test]
    fn open_segment_runs_to_end() {
        let pr = probs(&[(0.1, 5), (0.9, 20)]);
        let (s, _) = segment(&pr, &loud(25), F, &no_gate());
        assert!((s[0].end - 25.0 * F).abs() < 1e-9);
    }

    #[test]
    fn short_blips_dropped_merge_rescues() {
        // Zwei 5-Frame-Stücke (160 ms) mit 2 Frames Lücke
        let pr = probs(&[(0.0, 10), (0.9, 5), (0.0, 2), (0.9, 5), (0.0, 10)]);
        let n = pr.len();
        assert!(segment(&pr, &loud(n), F, &no_gate()).0.is_empty());
        let p = VadParams {
            merge_gap: 0.1,
            ..no_gate()
        };
        let (s, _) = segment(&pr, &loud(n), F, &p);
        assert_eq!(s.len(), 1);
        assert!((s[0].duration() - 12.0 * F).abs() < 1e-9);
    }

    #[test]
    fn energy_gate_drops_quiet_segments() {
        let pr = probs(&[(0.9, 20), (0.0, 10), (0.9, 20)]);
        let mut pw = vec![1e-2; 30]; // −20 dBFS
        pw.extend(vec![1e-7; 20]); // −70 dBFS
        let (s, dropped) = segment(&pr, &pw, F, &VadParams::default());
        assert_eq!((s.len(), dropped), (1, 1));
        assert_eq!(s[0].start, 0.0);
    }

    #[test]
    fn noise_wind_and_clicks_do_not_trigger() {
        // 44,1 kHz Stereo, damit Resampling und Downmix mitgeprüft werden.
        let sr = 44_100;
        let l = Pattern::new(sr, 11)
            .then(Part::Silence(2.0))
            .then(Part::Wind {
                secs: 8.0,
                rms_dbfs: -15.0,
            })
            .then(Part::Clicks {
                secs: 6.0,
                rate_hz: 6.0,
                peak_dbfs: -3.0,
            })
            .then(Part::Noise {
                secs: 6.0,
                rms_dbfs: -30.0,
            })
            .build();
        let buf = AudioBuf::new(sr, vec![l.samples.clone(), l.samples]);
        let d = detect(&buf, &VadParams::default()).unwrap();
        assert!(d.segments.is_empty(), "{:?}", d.segments);
        assert_eq!(d.speech_fraction(), 0.0);
        assert!((d.probs.len() as f64 * d.frame_s - 22.0).abs() < 0.05);
    }

    #[test]
    fn silence_gives_nothing() {
        let d = detect(
            &AudioBuf::mono(16_000, ts::silence(16_000, 3.0)),
            &VadParams::default(),
        )
        .unwrap();
        assert!(d.segments.is_empty());
    }
}
