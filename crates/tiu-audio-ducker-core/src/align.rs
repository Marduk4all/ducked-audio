//! Bringt Sprach- und Musikspur auf eine gemeinsame Zeitachse:
//! gleiche Samplerate, gleiche Kanalzahl, Sprach-Offset, Gesamtlänge.
//!
//! Zeitbasis ist die Musik: Sample 0 = Musikbeginn. Die Sprache beginnt bei
//! `offset` Sekunden. Ein negativer Offset schneidet den Sprachanfang ab.

use crate::audio::AudioBuf;
use crate::resample::{ResampleError, resample};

#[derive(Debug, thiserror::Error)]
pub enum AlignError {
    #[error("{0}: {1} Kanäle – unterstützt sind Mono und Stereo")]
    Channels(&'static str, usize),
    #[error(transparent)]
    Resample(#[from] ResampleError),
}

/// Wie lang das Ergebnis wird.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LengthMode {
    /// Bis die längere der beiden Spuren endet (Default).
    Longest,
    /// Genau so lang wie die Musik; überstehende Sprache wird abgeschnitten.
    Music,
    /// Bis Sprachende plus `tail` Sekunden Musik (Ausblenden folgt in Phase 2).
    Speech { tail: f64 },
}

#[derive(Clone, Copy, Debug)]
pub struct AlignOptions {
    /// Ziel-Samplerate; `None` = Rate der Sprachspur.
    pub sample_rate: Option<u32>,
    /// Ziel-Kanalzahl; `None` = Maximum beider Spuren.
    pub channels: Option<usize>,
    /// Start der Sprache relativ zum Musikbeginn in Sekunden.
    pub offset: f64,
    pub length: LengthMode,
}

impl Default for AlignOptions {
    fn default() -> Self {
        Self {
            sample_rate: None,
            channels: None,
            offset: 0.0,
            length: LengthMode::Longest,
        }
    }
}

/// Beide Spuren, gleich lang, gleiche Rate und Kanalzahl.
#[derive(Clone, Debug)]
pub struct Aligned {
    pub speech: AudioBuf,
    pub music: AudioBuf,
}

impl Aligned {
    pub fn sr(&self) -> u32 {
        self.music.sr
    }
    pub fn frames(&self) -> usize {
        self.music.frames()
    }
}

fn check_channels(name: &'static str, b: &AudioBuf) -> Result<(), AlignError> {
    match b.num_channels() {
        1 | 2 => Ok(()),
        n => Err(AlignError::Channels(name, n)),
    }
}

pub fn align(
    speech: &AudioBuf,
    music: &AudioBuf,
    opts: AlignOptions,
) -> Result<Aligned, AlignError> {
    check_channels("Sprachspur", speech)?;
    check_channels("Musikspur", music)?;
    let sr = opts.sample_rate.unwrap_or(speech.sr);
    let nch = opts
        .channels
        .unwrap_or(speech.num_channels().max(music.num_channels()));
    if !(1..=2).contains(&nch) {
        return Err(AlignError::Channels("Ausgabe", nch));
    }

    let speech = resample(speech, sr)?.with_channels(nch);
    let music = resample(music, sr)?.with_channels(nch);

    // Sprache auf die Musik-Zeitachse legen.
    let off = (opts.offset * sr as f64).round() as i64;
    let skip = (-off).max(0) as usize; // Sprachanfang abschneiden
    let lead = off.max(0) as usize; // Stille vor der Sprache
    let speech_len = speech.frames().saturating_sub(skip);
    let speech_end = lead + speech_len;

    let total = match opts.length {
        LengthMode::Longest => speech_end.max(music.frames()),
        LengthMode::Music => music.frames(),
        LengthMode::Speech { tail } => speech_end + (tail.max(0.0) * sr as f64).round() as usize,
    };

    let mut placed = AudioBuf::silent(sr, nch, total);
    for (dst, src) in placed.channels.iter_mut().zip(&speech.channels) {
        let n = speech_len.min(total.saturating_sub(lead));
        if n > 0 {
            dst[lead..lead + n].copy_from_slice(&src[skip..skip + n]);
        }
    }
    let mut music = music;
    music.resize(total);
    Ok(Aligned {
        speech: placed,
        music,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(sr: u32, n: usize, ch: usize) -> AudioBuf {
        AudioBuf::new(sr, vec![(1..=n).map(|i| i as f32 / 1000.0).collect(); ch])
    }

    #[test]
    fn offset_places_speech_and_longest_pads_music() {
        let speech = ramp(1000, 500, 1);
        let music = ramp(1000, 1000, 2);
        let a = align(
            &speech,
            &music,
            AlignOptions {
                offset: 0.8,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(a.frames(), 1300);
        assert_eq!(a.speech.num_channels(), 2);
        assert_eq!(a.speech.channels[0][799], 0.0);
        assert_eq!(a.speech.channels[1][800], 0.001);
        assert_eq!(a.speech.channels[0][1299], 0.5);
        assert_eq!(a.music.channels[0][999], 1.0);
        assert_eq!(a.music.channels[0][1000], 0.0);
    }

    #[test]
    fn negative_offset_trims_speech_start() {
        let a = align(
            &ramp(1000, 500, 1),
            &ramp(1000, 1000, 1),
            AlignOptions {
                offset: -0.1,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(a.speech.channels[0][0], 0.101);
        assert_eq!(a.speech.channels[0][399], 0.5);
        assert_eq!(a.speech.channels[0][400], 0.0);
        assert_eq!(a.frames(), 1000);
    }

    #[test]
    fn length_modes() {
        let (s, m) = (ramp(1000, 500, 1), ramp(1000, 1000, 1));
        let opts = |length| AlignOptions {
            offset: 0.8,
            length,
            ..Default::default()
        };
        let a = align(&s, &m, opts(LengthMode::Music)).unwrap();
        assert_eq!(a.frames(), 1000);
        assert_eq!(a.speech.channels[0][999], 0.2); // Sprache bei Musikende abgeschnitten
        let a = align(&s, &m, opts(LengthMode::Speech { tail: 0.25 })).unwrap();
        assert_eq!(a.frames(), 1550);
        let a = align(
            &s,
            &m,
            AlignOptions {
                length: LengthMode::Speech { tail: 0.0 },
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(a.frames(), 500);
        assert_eq!(a.music.channels[0][499], 0.5);
    }

    #[test]
    fn offset_beyond_music_with_music_length_gives_no_speech() {
        let a = align(
            &ramp(1000, 500, 1),
            &ramp(1000, 1000, 1),
            AlignOptions {
                offset: 2.0,
                length: LengthMode::Music,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(a.frames(), 1000);
        assert!(a.speech.channels[0].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn different_rates_and_channel_override() {
        let speech = AudioBuf::silent(48_000, 1, 48_000);
        let music = AudioBuf::silent(44_100, 2, 44_100 * 2);
        let a = align(&speech, &music, AlignOptions::default()).unwrap();
        assert_eq!(a.sr(), 48_000);
        assert_eq!(a.frames(), 96_000);
        assert_eq!(a.music.num_channels(), 2);
        let a = align(
            &speech,
            &music,
            AlignOptions {
                sample_rate: Some(44_100),
                channels: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (a.sr(), a.frames(), a.speech.num_channels()),
            (44_100, 88_200, 1)
        );
    }

    #[test]
    fn rejects_multichannel() {
        let six = AudioBuf::silent(48_000, 6, 10);
        let mono = AudioBuf::silent(48_000, 1, 10);
        assert!(matches!(
            align(&mono, &six, AlignOptions::default()),
            Err(AlignError::Channels("Musikspur", 6))
        ));
    }
}
