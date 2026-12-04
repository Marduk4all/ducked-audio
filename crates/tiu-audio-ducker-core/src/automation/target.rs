//! Lautheitsziel (Meilenstein 1.5): Absenkungstiefe je Sprachsegment so wählen, dass die
//! Musik während der Sprache um einen festen Lautheitsabstand (LU) unter der Sprache liegt.
//!
//! Für jedes (überbrückte) Sprachsegment:
//!
//! ```text
//! L_sprache = gegatete Lautheit der Sprachspur im Segment (BS.1770, 400-ms-Blöcke)
//! L_musik   = gegatete Lautheit der Musik in [Start − Pre-Roll, Ende]
//! Tiefe     = clamp(L_musik − (L_sprache − Abstand), min, max)
//! ```
//!
//! Laute Musikpassagen werden so stärker, leise weniger abgesenkt; leise Sprecher
//! bekommen mehr Platz. Die Tiefe ist je Segment konstant (kein Nachregeln während
//! der Sprache → kein Pumpen).

use super::envelope::{DuckSegment, EnvelopeParams};
use super::segments::{Segment, bridge};
use crate::analysis::loudness::Loudness;
use crate::audio::AudioBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessTarget {
    /// Gewünschter Abstand: Sprache liegt so viele LU über der Musik.
    pub gap_lu: f64,
    /// Mindestabsenkung (dB) – auch bei leiser Musik etwas Platz machen.
    pub min_depth_db: f64,
    /// Höchstabsenkung (dB) – Musik nie ganz verschwinden lassen.
    pub max_depth_db: f64,
}

impl Default for LoudnessTarget {
    fn default() -> Self {
        Self {
            gap_lu: 12.0,
            min_depth_db: 3.0,
            max_depth_db: 24.0,
        }
    }
}

/// Messwerte und Ergebnis je Segment (für Report, Debug-CSV und GUI).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentLevel {
    pub start: f64,
    pub end: f64,
    pub speech_lufs: Option<f64>,
    pub music_lufs: Option<f64>,
    /// Ungeklemmte Wunschtiefe (dB).
    pub wanted_db: f64,
    /// Tatsächliche Tiefe nach min/max (dB).
    pub depth_db: f64,
}

/// Mindestfenster für eine Messung: ein BS.1770-Block.
const MIN_WINDOW: f64 = 0.4;

/// Lautheit im Bereich; zu kurze Bereiche werden um die Mitte auf 400 ms erweitert.
fn range_lufs(l: &Loudness, t0: f64, t1: f64) -> Option<f64> {
    let (mut a, mut b) = (t0, t1);
    if b - a < MIN_WINDOW + l.step {
        let mid = 0.5 * (a + b);
        a = (mid - 0.5 * (MIN_WINDOW + l.step)).max(0.0);
        b = a + MIN_WINDOW + l.step;
    }
    l.integrated_range(a, b)
}

/// Berechnet die Absenkung je Segment. `speech` und `music` liegen bereits auf der
/// gemeinsamen Zeitachse (siehe `align`), `segs` ebenfalls. Pausen werden gemäß
/// `env.bridge_gap` überbrückt, bevor gemessen wird.
pub fn duck_segments(
    segs: &[Segment],
    speech: &AudioBuf,
    music: &AudioBuf,
    env: &EnvelopeParams,
    target: &LoudnessTarget,
) -> (Vec<DuckSegment>, Vec<SegmentLevel>) {
    let mut sorted = segs.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let bridged = bridge(sorted.clone(), env.bridge_gap);

    let ls = Loudness::measure(speech);
    let lm = Loudness::measure(music);
    // Rückfall, falls ein Segment selbst keinen messbaren Sprachblock enthält.
    let global_speech = speech_lufs(&ls, &sorted);

    let mut ducks = Vec::with_capacity(bridged.len());
    let mut levels = Vec::with_capacity(bridged.len());
    for s in &bridged {
        let speech_lufs = range_lufs(&ls, s.start, s.end).or(global_speech);
        let music_lufs = range_lufs(&lm, (s.start - env.preroll).max(0.0), s.end);
        let wanted = match (speech_lufs, music_lufs) {
            (Some(sp), Some(mu)) => mu - (sp - target.gap_lu),
            // Musik praktisch still oder Sprache nicht messbar → Mindestabsenkung
            _ => target.min_depth_db,
        };
        let depth = wanted.clamp(
            target.min_depth_db,
            target.max_depth_db.max(target.min_depth_db),
        );
        ducks.push(DuckSegment {
            start: s.start,
            end: s.end,
            depth_db: depth as f32,
        });
        levels.push(SegmentLevel {
            start: s.start,
            end: s.end,
            speech_lufs,
            music_lufs,
            wanted_db: wanted,
            depth_db: depth,
        });
    }
    (ducks, levels)
}

/// Sprachgegatete Lautheit über alle Segmente. Gemessen wird bevorzugt über 400-ms-Blöcke,
/// die vollständig in einem Segment liegen; gibt es keine (nur sehr kurze Segmente), über
/// Blöcke, die mindestens zur Hälfte darin liegen, zuletzt über alle berührenden Blöcke.
/// Stille innerhalb der Segmente entfernt das relative Gate.
pub fn speech_lufs(l: &Loudness, segs: &[Segment]) -> Option<f64> {
    let eps = 1e-9;
    let overlap = |a: f64, b: f64| -> f64 {
        segs.iter()
            .map(|s| (b.min(s.end) - a.max(s.start)).max(0.0))
            .sum()
    };
    l.integrated_where(|a, b| segs.iter().any(|s| a >= s.start - eps && b <= s.end + eps))
        .or_else(|| l.integrated_where(|a, b| overlap(a, b) >= 0.5 * (b - a)))
        .or_else(|| l.integrated_where(|a, b| overlap(a, b) > 0.0))
}

/// Gain (dB, ≤ 0) für den Musik-Grundpegel: Die ungeduckte Musik soll `level_lu`
/// relativ zur Sprache liegen (z. B. −6 = sechs LU leiser als die Sprache).
/// Ist die Musik schon leiser, bleibt sie unverändert (es wird nie angehoben).
pub fn music_bed_gain_db(speech_lufs: Option<f64>, music_lufs: Option<f64>, level_lu: f64) -> f64 {
    match (speech_lufs, music_lufs) {
        (Some(sp), Some(mu)) => ((sp + level_lu) - mu).clamp(-60.0, 0.0),
        _ => 0.0,
    }
}

/// CSV der Segmentmessung (für `--debug` und zur Kontrolle).
pub fn levels_to_csv(levels: &[SegmentLevel]) -> String {
    use std::fmt::Write as _;
    let f = |v: Option<f64>| v.map_or(String::new(), |x| format!("{x:.2}"));
    let mut s = String::from("start,end,speech_lufs,music_lufs,wanted_db,depth_db\n");
    for l in levels {
        let _ = writeln!(
            s,
            "{:.3},{:.3},{},{},{:.2},{:.2}",
            l.start,
            l.end,
            f(l.speech_lufs),
            f(l.music_lufs),
            l.wanted_db,
            l.depth_db
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::envelope::GainAutomation;
    use crate::render::apply_gain;
    use crate::testsignals as ts;

    const SR: u32 = 16_000;

    /// Sprachspur: Pseudo-Sprache in den Segmenten, sonst Stille.
    fn speech_track(segs: &[(f64, f64, f32)], secs: f64) -> AudioBuf {
        let mut x = ts::silence(SR, secs);
        for (i, (a, b, lvl)) in segs.iter().enumerate() {
            let s = ts::pseudo_speech(SR, b - a, 150.0, *lvl, i as u64 + 1);
            let o = (a * SR as f64) as usize;
            x[o..o + s.len()].copy_from_slice(&s);
        }
        AudioBuf::mono(SR, x)
    }

    /// Musik: rosa Rauschen mit Pegelstufen [(ab Sekunde, dBFS)].
    fn music_track(steps: &[(f64, f32)], secs: f64) -> AudioBuf {
        let mut x = Vec::new();
        for (i, (t, lvl)) in steps.iter().enumerate() {
            let next = steps.get(i + 1).map_or(secs, |s| s.0);
            x.extend(ts::pink_noise(SR, next - t, *lvl, 10 + i as u64));
        }
        AudioBuf::mono(SR, x)
    }

    fn gap_after_ducking(
        segs: &[Segment],
        speech: &AudioBuf,
        music: &AudioBuf,
        t: &LoudnessTarget,
    ) -> Vec<f64> {
        let env = EnvelopeParams::default();
        let (ducks, _) = duck_segments(segs, speech, music, &env, t);
        let auto = GainAutomation::build(&ducks, music.duration(), &env);
        let ducked = apply_gain(music, &auto);
        let (ls, lm) = (Loudness::measure(speech), Loudness::measure(&ducked));
        segs.iter()
            .map(|s| {
                ls.integrated_range(s.start, s.end).unwrap()
                    - lm.integrated_range(s.start, s.end).unwrap()
            })
            .collect()
    }

    #[test]
    fn reaches_target_gap() {
        let speech = speech_track(&[(3.0, 8.0, -24.0), (15.0, 20.0, -24.0)], 25.0);
        let music = music_track(&[(0.0, -16.0)], 25.0);
        let segs = [Segment::new(3.0, 8.0), Segment::new(15.0, 20.0)];
        for gap in [8.0, 12.0, 15.0] {
            let t = LoudnessTarget {
                gap_lu: gap,
                ..Default::default()
            };
            for g in gap_after_ducking(&segs, &speech, &music, &t) {
                assert!((g - gap).abs() < 0.5, "Ziel {gap} LU, erreicht {g:.2}");
            }
        }
    }

    #[test]
    fn louder_music_gets_ducked_more() {
        let speech = speech_track(&[(3.0, 8.0, -24.0), (18.0, 23.0, -24.0)], 28.0);
        let music = music_track(&[(0.0, -24.0), (13.0, -12.0)], 28.0);
        let segs = [Segment::new(3.0, 8.0), Segment::new(18.0, 23.0)];
        let (_, lv) = duck_segments(
            &segs,
            &speech,
            &music,
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        let (m0, m1) = (lv[0].music_lufs.unwrap(), lv[1].music_lufs.unwrap());
        let (s0, s1) = (lv[0].speech_lufs.unwrap(), lv[1].speech_lufs.unwrap());
        assert!(m1 - m0 > 10.0, "Musikstufe nicht erkannt: {lv:?}");
        let expect = (m1 - m0) - (s1 - s0);
        assert!(
            (lv[1].depth_db - lv[0].depth_db - expect).abs() < 0.01,
            "{lv:?}"
        );
        for g in gap_after_ducking(&segs, &speech, &music, &LoudnessTarget::default()) {
            assert!((g - 12.0).abs() < 0.5, "{g}");
        }
    }

    #[test]
    fn quieter_speaker_gets_more_room() {
        let speech = speech_track(&[(3.0, 8.0, -18.0), (15.0, 20.0, -28.0)], 25.0);
        let music = music_track(&[(0.0, -20.0)], 25.0);
        let segs = [Segment::new(3.0, 8.0), Segment::new(15.0, 20.0)];
        let (_, lv) = duck_segments(
            &segs,
            &speech,
            &music,
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        let (s0, s1) = (lv[0].speech_lufs.unwrap(), lv[1].speech_lufs.unwrap());
        let (m0, m1) = (lv[0].music_lufs.unwrap(), lv[1].music_lufs.unwrap());
        assert!(s0 - s1 > 5.0, "{lv:?}");
        let expect = (s0 - s1) + (m1 - m0);
        assert!(
            (lv[1].depth_db - lv[0].depth_db - expect).abs() < 0.01,
            "{lv:?}"
        );
        assert!(lv[1].depth_db > lv[0].depth_db + 5.0);
    }

    #[test]
    fn depth_is_clamped() {
        let speech = speech_track(&[(3.0, 8.0, -20.0)], 12.0);
        let segs = [Segment::new(3.0, 8.0)];
        // Sehr laute Musik → max
        let (_, lv) = duck_segments(
            &segs,
            &speech,
            &music_track(&[(0.0, -3.0)], 12.0),
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        assert_eq!(lv[0].depth_db, 24.0);
        assert!(lv[0].wanted_db > 24.0);
        // Sehr leise Musik → min
        let (_, lv) = duck_segments(
            &segs,
            &speech,
            &music_track(&[(0.0, -50.0)], 12.0),
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        assert_eq!(lv[0].depth_db, 3.0);
        // Stille Musik → min, ohne Messwert
        let (_, lv) = duck_segments(
            &segs,
            &speech,
            &AudioBuf::silent(SR, 1, 12 * SR as usize),
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        assert_eq!((lv[0].music_lufs, lv[0].depth_db), (None, 3.0));
    }

    #[test]
    fn short_segments_are_measured() {
        // 250-ms-Segment: kürzer als ein BS.1770-Block → Fenster wird erweitert.
        let speech = speech_track(&[(4.0, 4.25, -20.0)], 10.0);
        let music = music_track(&[(0.0, -20.0)], 10.0);
        let (_, lv) = duck_segments(
            &[Segment::new(4.0, 4.25)],
            &speech,
            &music,
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        assert!(
            lv[0].speech_lufs.is_some() && lv[0].music_lufs.is_some(),
            "{lv:?}"
        );
        assert!(lv[0].depth_db > 3.0);
    }

    #[test]
    fn music_bed_gain_only_lowers() {
        assert_eq!(music_bed_gain_db(Some(-24.0), Some(-12.0), -6.0), -18.0);
        assert_eq!(music_bed_gain_db(Some(-24.0), Some(-35.0), -6.0), 0.0);
        assert_eq!(music_bed_gain_db(None, Some(-12.0), -6.0), 0.0);
        assert_eq!(music_bed_gain_db(Some(-24.0), None, -6.0), 0.0);
    }

    #[test]
    fn speech_loudness_ignores_pauses() {
        let speech = speech_track(&[(3.0, 8.0, -24.0), (20.0, 25.0, -24.0)], 30.0);
        let segs = [Segment::new(3.0, 8.0), Segment::new(20.0, 25.0)];
        let l = Loudness::measure(&speech);
        let gated = speech_lufs(&l, &segs).unwrap();
        let a = l.integrated_range(3.0, 8.0).unwrap();
        let b = l.integrated_range(20.0, 25.0).unwrap();
        // Liegt zwischen beiden Segmenten – die 12 s Stille dazwischen zählen nicht mit.
        assert!(
            gated >= a.min(b) - 0.1 && gated <= a.max(b) + 0.1,
            "{gated} vs {a}/{b}"
        );
    }

    #[test]
    fn bridged_segments_are_measured_together() {
        let speech = speech_track(&[(3.0, 5.0, -24.0), (6.0, 8.0, -24.0)], 12.0);
        let music = music_track(&[(0.0, -16.0)], 12.0);
        let segs = [Segment::new(3.0, 5.0), Segment::new(6.0, 8.0)];
        let (ducks, lv) = duck_segments(
            &segs,
            &speech,
            &music,
            &EnvelopeParams::default(),
            &LoudnessTarget::default(),
        );
        assert_eq!(ducks.len(), 1);
        assert_eq!((lv[0].start, lv[0].end), (3.0, 8.0));
        let csv = levels_to_csv(&lv);
        assert!(csv.starts_with("start,end,speech_lufs") && csv.lines().count() == 2);
    }
}
