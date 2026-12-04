//! Vorschau: rechnet den Ablauf für eine Sprachdatei und verdichtet das Ergebnis
//! auf wenige Spalten für die Anzeige (Wellenformen, Gain-Kurve, Segmente).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tiu_audio_ducker_cli::job::read_wav;
use tiu_audio_ducker_core::AudioBuf;
use tiu_audio_ducker_core::automation::segments::Segment;
use tiu_audio_ducker_core::pipeline::{self, SegmentSource, Settings};
use tiu_audio_ducker_core::qa::{self, QaReport};

use crate::playback::Clip;

/// Zeitauflösung der Anzeige: eine Spalte je 20 ms (fein genug zum Hineinzoomen).
pub const COLUMN_S: f64 = 0.02;

/// Verdichtetes Ergebnis für die Anzeige.
#[derive(Clone, Debug)]
pub struct Preview {
    pub duration: f64,
    /// Dauer einer Spalte (s).
    pub column_s: f64,
    /// Sprachspur (mit Gate, auf Mix-Pegel): Spitzenwert je Spalte.
    pub speech: Vec<f32>,
    /// Musik vor dem Ducking (mit Grundpegel, auf Mix-Pegel): Spitzenwert je Spalte.
    pub music_before: Vec<f32>,
    /// Musik nach dem Ducking: Spitzenwert je Spalte.
    pub music_after: Vec<f32>,
    /// Gain der Musik (Ducking + Blenden) in dB je Spalte.
    pub gain_db: Vec<f32>,
    pub segments: Vec<Segment>,
    pub output_lufs: Option<f64>,
    pub true_peak_dbtp: f64,
    pub limiter_db: f64,
    pub music_bed_db: f64,
    pub qa: QaReport,
    /// Audio zum Abhören (nur aus `compute`).
    pub audio: Option<Arc<Clip>>,
}

fn peaks(b: &AudioBuf, cols: usize) -> Vec<f32> {
    let n = b.frames();
    (0..cols)
        .map(|c| {
            let a = c * n / cols;
            let e = ((c + 1) * n / cols).max(a + 1).min(n);
            b.channels
                .iter()
                .flat_map(|ch| ch[a.min(n)..e].iter())
                .fold(0.0f32, |m, v| m.max(v.abs()))
        })
        .collect()
}

/// Verdichtet ein Ergebnis des Ablaufs.
pub fn summarize(r: &pipeline::Output, s: &Settings) -> Preview {
    let duration = r.mix.duration();
    let cols = ((duration / COLUMN_S).ceil() as usize).max(1);
    let column_s = duration / cols as f64;
    let gain_db: Vec<f32> = (0..cols)
        .map(|c| r.music_gain.gain_db_at((c as f64 + 0.5) * column_s))
        .collect();
    let music_after = peaks(&r.music_ducked, cols);
    // Musik vor dem Ducking: Gain je Spalte herausrechnen (Spitze ist der lauteste Teil).
    let music_before = music_after
        .iter()
        .zip(&gain_db)
        .map(|(p, g)| p / 10f32.powf(g.max(-60.0) / 20.0))
        .collect();
    let q = qa::check(
        &r.mix,
        Some(&r.speech),
        Some(&r.music_ducked),
        Some(&r.music_gain),
        &r.segments,
        &tiu_audio_ducker_cli::job::qa_limits(s),
    );
    Preview {
        duration,
        column_s,
        speech: peaks(&r.speech, cols),
        music_before,
        music_after,
        gain_db,
        segments: r.segments.clone(),
        output_lufs: r.finish.output_lufs,
        true_peak_dbtp: r.finish.output_true_peak_dbtp,
        limiter_db: r.finish.limiter_max_reduction_db,
        music_bed_db: r.music_bed_db,
        qa: q,
        audio: None,
    }
}

impl Preview {
    /// Zeitbereich rund um die Sprache (5 s davor, 10 s danach), sonst alles.
    pub fn speech_range(&self) -> (f64, f64) {
        match (self.segments.first(), self.segments.last()) {
            (Some(a), Some(b)) => ((a.start - 5.0).max(0.0), (b.end + 10.0).min(self.duration)),
            _ => (0.0, self.duration),
        }
    }

    /// Spalte zum Zeitpunkt `t`.
    pub fn col(&self, t: f64) -> usize {
        ((t / self.column_s) as usize).min(self.gain_db.len().saturating_sub(1))
    }
}

/// Zwischenspeicher für gelesene WAV-Dateien (die Vorschau rechnet bei jeder Änderung neu).
#[derive(Clone, Default)]
pub struct WavCache(Arc<Mutex<HashMap<PathBuf, Arc<AudioBuf>>>>);

impl WavCache {
    pub fn get(&self, p: &Path) -> Result<Arc<AudioBuf>, String> {
        if let Some(b) = self.0.lock().ok().and_then(|m| m.get(p).cloned()) {
            return Ok(b);
        }
        let b = Arc::new(read_wav(p)?);
        if let Ok(mut m) = self.0.lock() {
            if m.len() >= 4 {
                m.clear();
            }
            m.insert(p.to_path_buf(), b.clone());
        }
        Ok(b)
    }
}

/// Rechnet die Vorschau (blockierend; die App ruft das in einem Hintergrund-Thread auf).
pub fn compute(
    cache: &WavCache,
    speech: &Path,
    music: &Path,
    s: &Settings,
) -> Result<Preview, String> {
    let sp = cache.get(speech)?;
    let mu = cache.get(music)?;
    let r = pipeline::run(&sp, &mu, SegmentSource::Auto, s).map_err(|e| e.to_string())?;
    let mut p = summarize(&r, s);
    p.audio = Some(Arc::new(Clip::new(
        r.mix,
        r.speech,
        r.music_ducked,
        &r.music_gain,
    )));
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiu_audio_ducker_core::testsignals as ts;

    #[test]
    fn summary_has_columns_and_ducking() {
        let sr = 16_000;
        let mut sp = ts::wind(sr, 12.0, -45.0, 1);
        let w = ts::pseudo_speech(sr, 4.0, 140.0, -22.0, 2);
        sp[4 * sr as usize..8 * sr as usize].copy_from_slice(&w[..4 * sr as usize]);
        let mu = ts::pink_noise(sr, 12.0, -14.0, 3);
        let s = Settings::default();
        let r = pipeline::run(
            &AudioBuf::mono(sr, sp),
            &AudioBuf::mono(sr, mu),
            SegmentSource::Given(vec![Segment::new(4.0, 8.0)]),
            &s,
        )
        .unwrap();
        let p = summarize(&r, &s);
        assert_eq!(p.speech.len(), 600);
        assert_eq!(p.gain_db.len(), 600);
        let col = |t: f64| p.col(t);
        assert_eq!(p.speech_range(), (0.0, 12.0));
        assert!(p.gain_db[col(6.0)] < -3.0);
        assert_eq!(p.gain_db[col(1.0)], 0.0);
        // Musik vor dem Ducking ist während der Sprache lauter als danach
        assert!(p.music_before[col(6.0)] > p.music_after[col(6.0)] * 1.4);
        assert!((p.duration - 12.0).abs() < 1e-3);
    }
}
