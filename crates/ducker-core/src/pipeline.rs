//! Gesamter Ablauf in einem Aufruf – gemeinsame Grundlage für CLI und GUI.
//!
//! Sprache analysieren → beide Spuren ausrichten → Musik-Grundpegel → Sprach-Gate →
//! Ducking-Automation → Musik rendern → mischen → Normalisierung und Limiter.

use crate::align::{AlignError, AlignOptions, LengthMode, align};
use crate::analysis::loudness::Loudness;
use crate::analysis::vad::{DetectError, Detection, VadParams, detect};
use crate::audio::AudioBuf;
use crate::automation::envelope::{EnvelopeParams, GainAutomation};
use crate::automation::gate::{GateParams, speech_gate};
use crate::automation::segments::{self, Segment};
use crate::automation::target::{
    LoudnessTarget, SegmentLevel, duck_segments, music_bed_gain_db, speech_lufs,
};
use crate::dsp::db_to_lin;
use crate::finish::{FinishOptions, FinishReport, finish_on, targets};
use crate::render::{apply_gain, mix};

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error(transparent)]
    Detect(#[from] DetectError),
    #[error(transparent)]
    Align(#[from] AlignError),
}

/// Wie tief die Musik unter der Sprache abgesenkt wird.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    /// Tiefe je Segment aus dem Lautheitsabstand (Standard).
    Target(LoudnessTarget),
    /// Feste Absenkung in dB.
    Fixed(f32),
}

/// Pausen-Stil der Musik (siehe PLAN.md §14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseStyle {
    /// Zweistufig: in Pausen innerhalb eines Blocks halb abgesenkt.
    TwoStage,
    /// Langsam zurück: Pausen bis 3 s überbrückt, weiches Zurückblenden.
    Slow,
    /// Musik kehrt in jeder längeren Pause ganz zurück.
    Full,
}

impl PauseStyle {
    pub fn envelope(self) -> EnvelopeParams {
        match self {
            Self::TwoStage => EnvelopeParams::two_stage(),
            Self::Slow => EnvelopeParams::slow_release(),
            Self::Full => EnvelopeParams::default(),
        }
    }
}

/// Alle Einstellungen eines Durchlaufs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Start der Sprache relativ zum Musikbeginn (s).
    pub offset: f64,
    /// Länge des Ergebnisses.
    pub length: LengthMode,
    pub vad: VadParams,
    pub depth: Depth,
    pub envelope: EnvelopeParams,
    /// Ungeduckte Musik so viele LU relativ zur Sprache (z. B. −6); `None` = unverändert.
    pub music_level_lu: Option<f64>,
    /// Sprach-Gate in Sprechpausen; `None` = aus.
    pub gate: Option<GateParams>,
    pub finish: FinishOptions,
    /// Normalisierung an den Sprachstellen messen (sonst über den ganzen Mix).
    pub normalize_on_speech: bool,
    /// Einblenden der Musik am Anfang (s); 0 = aus.
    pub fade_in: f64,
    /// Ausblenden der Musik am Ende (s), nur wenn die Musik dort abgeschnitten wird; 0 = aus.
    pub fade_out: f64,
}

/// Voreinstellungen für typische Einsätze.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Podcast: −16 LUFS, Abstand 20 LU, Pausen voll (Standard, Preset „music ducking“ vom 2026-11-28).
    Podcast,
    /// Video-Voiceover: −14 LUFS (YouTube/Streaming), zweistufig.
    Video,
    /// Rundfunk: −23 LUFS (EBU R128), langsam zurück, etwas weniger Abstand.
    Radio,
    /// Hörbuch: Musik weit im Hintergrund, −18 LUFS, langsam zurück.
    Audiobook,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Self::Podcast, Self::Video, Self::Radio, Self::Audiobook];

    pub fn name(self) -> &'static str {
        match self {
            Self::Podcast => "podcast",
            Self::Video => "video",
            Self::Radio => "radio",
            Self::Audiobook => "hoerbuch",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == s)
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Podcast => "−16 LUFS, Abstand 20 LU, Musik −6 LU, Pausen voll, Gate 25 dB",
            Self::Video => "−14 LUFS, Abstand 12 LU, Musik −6 LU, Pausen zweistufig",
            Self::Radio => "−23 LUFS, Abstand 10 LU, Musik −6 LU, Pausen langsam",
            Self::Audiobook => "−18 LUFS, Abstand 18 LU, Musik −10 LU, Pausen langsam",
        }
    }

    pub fn settings(self) -> Settings {
        let base = Settings::default();
        let target = |gap_lu| {
            Depth::Target(LoudnessTarget {
                gap_lu,
                ..Default::default()
            })
        };
        let fin = |t| FinishOptions {
            target_lufs: Some(t),
            ..Default::default()
        };
        match self {
            Self::Podcast => base,
            // video, radio, hoerbuch behalten die früheren Werte (Gate 20 dB, 3 s Ausblenden);
            // video zusätzlich zweistufig mit 12 LU.
            Self::Video => Settings {
                depth: target(12.0),
                envelope: PauseStyle::TwoStage.envelope(),
                gate: Some(GateParams::default()),
                fade_out: 3.0,
                finish: fin(targets::STREAMING),
                ..base
            },
            Self::Radio => Settings {
                depth: target(10.0),
                envelope: PauseStyle::Slow.envelope(),
                gate: Some(GateParams::default()),
                fade_out: 3.0,
                finish: fin(targets::BROADCAST),
                ..base
            },
            Self::Audiobook => Settings {
                depth: target(18.0),
                envelope: PauseStyle::Slow.envelope(),
                music_level_lu: Some(-10.0),
                gate: Some(GateParams::default()),
                fade_out: 3.0,
                finish: fin(-18.0),
                ..base
            },
        }
    }
}

impl Default for Settings {
    /// Entspricht dem Preset „podcast“: vom Nutzer gespeichertes Preset „music ducking“
    /// (PLAN.md §25) – Abstand 20 LU, Pausen voll mit 0,2 s Vorlauf und 0,7 s Absenken,
    /// Gate 25 dB, 2 s Ausblenden.
    fn default() -> Self {
        Self {
            offset: 0.0,
            length: LengthMode::Longest,
            vad: VadParams::default(),
            depth: Depth::Target(LoudnessTarget {
                gap_lu: 20.0,
                ..LoudnessTarget::default()
            }),
            envelope: EnvelopeParams {
                preroll: 0.2,
                attack: 0.7,
                ..EnvelopeParams::default()
            },
            music_level_lu: Some(-6.0),
            gate: Some(GateParams {
                depth_db: 25.0,
                ..GateParams::default()
            }),
            finish: FinishOptions::default(),
            normalize_on_speech: true,
            fade_in: 0.0,
            fade_out: 2.0,
        }
    }
}

/// Herkunft der Sprachsegmente.
#[derive(Clone, Debug)]
pub enum SegmentSource {
    /// Automatisch mit Silero.
    Auto,
    /// Vorgegeben (z. B. Audacity-Labels), Zeiten relativ zur Sprachdatei.
    Given(Vec<Segment>),
}

/// Ergebnis eines Durchlaufs.
#[derive(Clone, Debug)]
pub struct Output {
    /// Fertiger Mix (normalisiert, limitiert).
    pub mix: AudioBuf,
    /// Sprachspur (mit Gate) auf dem Pegel des Mixes, vor dem Limiter.
    pub speech: AudioBuf,
    /// Geduckte Musik (Grundpegel, Ducking, Blenden) auf dem Pegel des Mixes, vor dem Limiter.
    /// `speech + music_ducked` ergibt den Mix vor dem Limiter.
    pub music_ducked: AudioBuf,
    /// Sprachsegmente auf der Musik-Zeitachse.
    pub segments: Vec<Segment>,
    /// Gain-Verlauf der Musik: Ducking und Blenden (ohne Grundpegel und Normalisierung).
    pub music_gain: GainAutomation,
    /// Gain-Verlauf der Sprachspur (Gate), falls aktiv.
    pub speech_gain: Option<GainAutomation>,
    /// Pegel je Segment (nur bei Lautheitsziel).
    pub levels: Vec<SegmentLevel>,
    /// Angewendeter Musik-Grundpegel (dB).
    pub music_bed_db: f64,
    /// Sprachlautheit vor dem Finish (an den Sprachstellen).
    pub speech_lufs: Option<f64>,
    /// Musiklautheit vor dem Finish (ungeduckt, integriert).
    pub music_lufs: Option<f64>,
    pub finish: FinishReport,
    /// Silero-Analyse (nur bei automatischen Segmenten).
    pub detection: Option<Detection>,
}

/// Blendet die Automation am Anfang ein und am Ende aus (Raised Cosine auf der Amplitude).
pub fn apply_fades(a: &mut GainAutomation, fade_in: f64, fade_out: f64) {
    let rate = a.control_rate as f64;
    let n = a.gain_db.len();
    let curve = |x: f64| {
        let lin = 0.5 - 0.5 * (std::f64::consts::PI * x.clamp(0.0, 1.0)).cos();
        (20.0 * lin.max(1e-6).log10()) as f32 // höchstens −120 dB
    };
    let k_in = ((fade_in.max(0.0) * rate).round() as usize).min(n);
    for (i, g) in a.gain_db[..k_in].iter_mut().enumerate() {
        *g += curve(i as f64 / k_in as f64);
    }
    let k_out = ((fade_out.max(0.0) * rate).round() as usize).min(n);
    for j in 0..k_out {
        // j = 0 ist die letzte Stützstelle (Stille)
        a.gain_db[n - 1 - j] += curve(j as f64 / k_out as f64);
    }
}

/// Führt den gesamten Ablauf aus.
pub fn run(
    speech: &AudioBuf,
    music: &AudioBuf,
    source: SegmentSource,
    s: &Settings,
) -> Result<Output, PipelineError> {
    let (segs, detection) = match source {
        SegmentSource::Auto => {
            let d = detect(speech, &s.vad)?;
            (d.segments.clone(), Some(d))
        }
        SegmentSource::Given(v) => (segments::normalize(v), None),
    };
    let mut al = align(
        speech,
        music,
        AlignOptions {
            offset: s.offset,
            length: s.length,
            ..Default::default()
        },
    )?;
    let segs = segments::shift(&segs, s.offset);
    let duration = al.music.duration();

    let sp_lufs = speech_lufs(&Loudness::measure(&al.speech), &segs);
    let mu_lufs = Loudness::measure(&al.music).integrated();
    let music_bed_db = s
        .music_level_lu
        .map_or(0.0, |lvl| music_bed_gain_db(sp_lufs, mu_lufs, lvl));
    if music_bed_db != 0.0 {
        let g = db_to_lin(music_bed_db) as f32;
        al.music.channels.iter_mut().flatten().for_each(|v| *v *= g);
    }

    let speech_gain = s.gate.map(|g| speech_gate(&segs, duration, &g));
    if let Some(g) = &speech_gain {
        al.speech = apply_gain(&al.speech, g);
    }

    let (music_gain, levels) = match s.depth {
        Depth::Target(t) => {
            let (ducks, levels) = duck_segments(&segs, &al.speech, &al.music, &s.envelope, &t);
            (GainAutomation::build(&ducks, duration, &s.envelope), levels)
        }
        Depth::Fixed(db) => (
            GainAutomation::from_segments(&segs, db, duration, &s.envelope),
            Vec::new(),
        ),
    };
    let mut music_gain = music_gain;
    // Musik endet im Ergebnis vorzeitig (z. B. Nachlauf nach Sprachende)
    let music_cut = music.duration() > duration + 1e-3;
    apply_fades(
        &mut music_gain,
        s.fade_in,
        if music_cut { s.fade_out } else { 0.0 },
    );
    let music_ducked = apply_gain(&al.music, &music_gain);
    let m = mix(&al.speech, &music_ducked);
    let (mix, finish) = finish_on(
        &m.audio,
        &s.finish,
        s.normalize_on_speech.then_some(segs.as_slice()),
    );
    let g = db_to_lin(finish.gain_db) as f32;
    let scale = |mut b: AudioBuf| {
        b.channels.iter_mut().flatten().for_each(|v| *v *= g);
        b
    };
    Ok(Output {
        mix,
        speech: scale(al.speech),
        music_ducked: scale(music_ducked),
        segments: segs,
        music_gain,
        speech_gain,
        levels,
        music_bed_db,
        speech_lufs: sp_lufs,
        music_lufs: mu_lufs,
        finish,
        detection,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;

    fn tracks() -> (AudioBuf, AudioBuf) {
        let sr = 48_000;
        let mut sp = ts::wind(sr, 12.0, -40.0, 1);
        let words = ts::pseudo_speech(sr, 4.0, 140.0, -22.0, 2);
        let o = 4 * sr as usize;
        sp[o..o + words.len()]
            .iter_mut()
            .zip(&words)
            .for_each(|(a, b)| *a += b);
        let mu = ts::pink_noise(sr, 20.0, -14.0, 3);
        (
            AudioBuf::mono(sr, sp),
            AudioBuf::new(sr, vec![mu.clone(), mu]),
        )
    }

    #[test]
    fn given_segments_full_chain() {
        let (sp, mu) = tracks();
        let s = Settings {
            offset: 2.0,
            finish: FinishOptions {
                target_lufs: Some(targets::BROADCAST),
                ..Default::default()
            },
            ..Default::default()
        };
        let out = run(
            &sp,
            &mu,
            SegmentSource::Given(vec![Segment::new(4.0, 8.0)]),
            &s,
        )
        .unwrap();
        assert_eq!(out.segments, vec![Segment::new(6.0, 10.0)]);
        assert_eq!(out.mix.num_channels(), 2);
        assert!((out.mix.duration() - 20.0).abs() < 1e-3);
        // Musik während der Sprache abgesenkt, davor nicht
        assert!(out.music_gain.gain_db_at(8.0) <= -3.0);
        assert_eq!(out.music_gain.gain_db_at(1.0), 0.0);
        // Gate: Sprachspur außerhalb um 25 dB abgesenkt (Vorgabe)
        let g = out.speech_gain.as_ref().unwrap();
        assert_eq!(g.gain_db_at(3.0), -25.0);
        assert_eq!(g.gain_db_at(8.0), 0.0);
        // Grundpegel nur absenkend, Ziel getroffen, Ceiling eingehalten
        assert!(out.music_bed_db <= 0.0);
        let on_sp = speech_lufs(&Loudness::measure(&out.mix), &out.segments).unwrap();
        assert!((on_sp + 23.0).abs() < 0.3, "{on_sp}");
        assert!(out.finish.output_true_peak_dbtp <= -0.95);
        assert!(out.detection.is_none());
        assert!(!out.levels.is_empty());
    }

    #[test]
    fn fixed_depth_and_everything_off() {
        let (sp, mu) = tracks();
        let s = Settings {
            depth: Depth::Fixed(10.0),
            music_level_lu: None,
            gate: None,
            envelope: PauseStyle::Full.envelope(),
            ..Default::default()
        };
        let out = run(
            &sp,
            &mu,
            SegmentSource::Given(vec![Segment::new(4.0, 8.0)]),
            &s,
        )
        .unwrap();
        assert_eq!(out.music_gain.gain_db_at(6.0), -10.0);
        assert!(out.speech_gain.is_none() && out.levels.is_empty());
        assert_eq!(out.music_bed_db, 0.0);
    }

    #[test]
    fn auto_without_speech_leaves_music_alone() {
        // Nur Wind auf der Sprachspur: keine Segmente, Musik ungeduckt.
        let sr = 16_000;
        let sp = AudioBuf::mono(sr, ts::wind(sr, 6.0, -20.0, 9));
        let mu = AudioBuf::mono(sr, ts::pink_noise(sr, 6.0, -20.0, 8));
        let out = run(&sp, &mu, SegmentSource::Auto, &Settings::default()).unwrap();
        assert!(out.segments.is_empty());
        assert!(out.music_gain.gain_db.iter().all(|v| *v == 0.0));
        assert!(out.detection.is_some());
    }

    #[test]
    fn fades() {
        let mut a = GainAutomation::unity(10.0);
        apply_fades(&mut a, 1.0, 2.0);
        assert!(a.gain_db[0] <= -119.0);
        assert!((a.gain_db_at(0.5) + 6.02).abs() < 0.05); // halbe Amplitude
        assert_eq!(a.gain_db_at(1.5), 0.0);
        assert_eq!(a.gain_db_at(7.9), 0.0);
        assert!((a.gain_db_at(9.0) + 6.02).abs() < 0.05);
        assert!(*a.gain_db.last().unwrap() <= -119.0);
        // monoton im Ausblenden
        assert!(a.gain_db[8000..].windows(2).all(|w| w[1] <= w[0]));
    }

    #[test]
    fn fade_out_only_when_music_is_cut() {
        let (sp, mu) = tracks(); // Musik 20 s, Sprache 12 s
        let given = || SegmentSource::Given(vec![Segment::new(4.0, 8.0)]);
        let s = Settings {
            gate: None,
            ..Default::default()
        };
        let full = run(&sp, &mu, given(), &s).unwrap();
        assert_eq!(*full.music_gain.gain_db.last().unwrap(), 0.0);
        let cut = run(
            &sp,
            &mu,
            given(),
            &Settings {
                length: LengthMode::Speech { tail: 3.0 },
                ..s
            },
        )
        .unwrap();
        assert!((cut.mix.duration() - 15.0).abs() < 1e-3);
        assert!(*cut.music_gain.gain_db.last().unwrap() <= -119.0);
        // 2 s Ausblenden (Vorgabe): ab 13 s, bei 14,5 s schon deutlich leiser
        assert_eq!(cut.music_gain.gain_db_at(12.9), 0.0);
        assert!(cut.music_gain.gain_db_at(14.5) < -3.0);
    }

    #[test]
    fn presets_have_names_and_differ() {
        for p in Preset::ALL {
            assert_eq!(Preset::from_name(p.name()), Some(p));
        }
        assert_eq!(Preset::Podcast.settings(), Settings::default());
        assert_ne!(Preset::Radio.settings(), Settings::default());
        assert_eq!(
            Preset::Video.settings().finish.target_lufs,
            Some(targets::STREAMING)
        );
    }
}
