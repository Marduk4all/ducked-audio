//! Pass 2: Automation auf die Musik anwenden und mit der Sprache mischen.

use crate::audio::AudioBuf;
use crate::automation::envelope::GainAutomation;

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1e-12).log10()
}

/// Wendet die Gain-Automation auf die Musik an. Der lineare Gain wird zwischen
/// den 1-ms-Stützstellen pro Sample interpoliert (keine Zipper-Artefakte).
pub fn apply_gain(music: &AudioBuf, auto: &GainAutomation) -> AudioBuf {
    let lin: Vec<f32> = auto.gain_db.iter().map(|g| db_to_lin(*g)).collect();
    let step = auto.control_rate as f64 / music.sr as f64; // Stützstellen pro Sample
    let last = lin.last().copied().unwrap_or(1.0);
    let gain_at = |i: usize| -> f32 {
        let x = i as f64 * step;
        let k = x as usize;
        if k + 1 >= lin.len() {
            return last;
        }
        let f = (x - k as f64) as f32;
        lin[k] + (lin[k + 1] - lin[k]) * f
    };
    let channels = music
        .channels
        .iter()
        .map(|c| c.iter().enumerate().map(|(i, v)| v * gain_at(i)).collect())
        .collect();
    AudioBuf::new(music.sr, channels)
}

/// Ergebnis des Mischens.
#[derive(Clone, Debug)]
pub struct Mix {
    pub audio: AudioBuf,
    /// Spitzenwert (Sample-Peak, linear).
    pub peak: f32,
    /// Samples mit |x| > 1.
    pub over: usize,
}

/// Summiert Sprache und Musik (gleiche Rate, Kanalzahl und Länge, siehe `align`).
/// Begrenzt nicht – Pegelkontrolle folgt in Phase 2 (Normalisierung + Limiter).
pub fn mix(speech: &AudioBuf, music: &AudioBuf) -> Mix {
    assert_eq!(speech.sr, music.sr, "Samplerate");
    assert_eq!(speech.num_channels(), music.num_channels(), "Kanäle");
    assert_eq!(speech.frames(), music.frames(), "Länge");
    let channels: Vec<Vec<f32>> = speech
        .channels
        .iter()
        .zip(&music.channels)
        .map(|(s, m)| s.iter().zip(m).map(|(a, b)| a + b).collect())
        .collect();
    let audio = AudioBuf::new(speech.sr, channels);
    let peak = audio.peak();
    let over = audio
        .channels
        .iter()
        .flatten()
        .filter(|v| v.abs() > 1.0)
        .count();
    Mix { audio, peak, over }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::envelope::EnvelopeParams;
    use crate::automation::segments::Segment;
    use crate::testsignals as ts;

    #[test]
    fn db_conversion() {
        assert!((db_to_lin(-6.0206) - 0.5).abs() < 1e-4);
        assert!((lin_to_db(0.1) + 20.0).abs() < 1e-4);
        assert!(lin_to_db(0.0) < -200.0);
    }

    #[test]
    fn gain_is_applied_sample_accurately() {
        let sr = 48_000;
        let music = AudioBuf::new(sr, vec![vec![1.0; sr as usize * 4]; 2]);
        let auto = GainAutomation::from_segments(
            &[Segment::new(1.5, 2.5)],
            12.0,
            4.0,
            &EnvelopeParams::default(),
        );
        let out = apply_gain(&music, &auto);
        for t in [0.5, 1.0, 1.1, 2.0, 2.9, 3.5] {
            let i = (t * sr as f64) as usize;
            let expect = db_to_lin(auto.gain_db_at(t));
            assert!(
                (out.channels[1][i] - expect).abs() < 1e-4,
                "t={t}: {} statt {expect}",
                out.channels[1][i]
            );
        }
        assert!((out.channels[0][96_000] - db_to_lin(-12.0)).abs() < 1e-6);
    }

    #[test]
    fn no_zipper_steps() {
        // Größter Sprung zwischen zwei Samples eines konstanten Signals bleibt winzig.
        let sr = 44_100;
        let music = AudioBuf::mono(sr, vec![1.0; sr as usize * 3]);
        let hard = EnvelopeParams {
            attack: 0.0,
            release: 0.0,
            ..EnvelopeParams::default()
        };
        let auto = GainAutomation::from_segments(&[Segment::new(1.0, 2.0)], 20.0, 3.0, &hard);
        let out = apply_gain(&music, &auto);
        let max_step = out.channels[0]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // 80 dB/s bei 44,1 kHz → < 0,2 % Änderung pro Sample
        assert!(max_step < 0.002, "{max_step}");
    }

    #[test]
    fn mix_sums_and_reports_overs() {
        let sr = 8000;
        let s = AudioBuf::mono(sr, vec![0.5, 0.7, -0.6]);
        let m = AudioBuf::mono(sr, vec![0.25, 0.4, -0.6]);
        let r = mix(&s, &m);
        assert_eq!(r.audio.channels[0], vec![0.75, 1.1, -1.2]);
        assert_eq!(r.over, 2);
        assert!((r.peak - 1.2).abs() < 1e-6);
    }

    #[test]
    fn ducked_music_stays_below_speech_level() {
        // Musik -14 dBFS RMS, 12 dB Absenkung während Sprache → während Sprache ≈ -26 dBFS
        let sr = 16_000;
        let music = AudioBuf::mono(sr, ts::pink_noise(sr, 6.0, -14.0, 3));
        let auto = GainAutomation::from_segments(
            &[Segment::new(2.0, 4.0)],
            12.0,
            6.0,
            &EnvelopeParams::default(),
        );
        let out = apply_gain(&music, &auto);
        let during = &out.channels[0][2 * sr as usize..4 * sr as usize];
        let before = &out.channels[0][..sr as usize];
        assert!(
            (ts::rms_db(during) + 26.0).abs() < 0.5,
            "{}",
            ts::rms_db(during)
        );
        assert!((ts::rms_db(before) + 14.0).abs() < 0.5);
    }
}
