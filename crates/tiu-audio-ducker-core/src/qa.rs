//! Qualitätsprüfung eines Ergebnisses (für `tiu-audio-ducker check`, Berichte und Tests).
//!
//! Geprüft werden messbare Kriterien – „klingt natürlich“ bleibt Sache des Gehörs:
//! - Lautheit an den Sprachstellen trifft das Ziel (±0,5 LU)
//! - True Peak unter dem Ceiling, keine übersteuerten Samples
//! - Abstand Sprache/Musik je Segment (ab 0,8 s) mindestens Zielabstand − 1,5 LU
//! - Musik ist bei jedem Sprachbeginn bereits abgesenkt (aus der Automation)
//! - Information: Pegel der Sprachspur in Sprechpausen (Wind, Rauschen)

use std::fmt::Write as _;

use crate::analysis::loudness::{Loudness, true_peak_dbtp};
use crate::audio::AudioBuf;
use crate::automation::envelope::GainAutomation;
use crate::automation::segments::Segment;
use crate::automation::target::speech_lufs;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QaLimits {
    /// Ziel an den Sprachstellen (LUFS); `None` = nur messen.
    pub target_lufs: Option<f64>,
    pub target_tolerance: f64,
    pub ceiling_dbtp: f64,
    /// Gewünschter Abstand Sprache über Musik (LU); `None` = nur messen.
    pub gap_lu: Option<f64>,
    pub gap_tolerance: f64,
}

impl Default for QaLimits {
    fn default() -> Self {
        Self {
            target_lufs: Some(-16.0),
            target_tolerance: 0.5,
            ceiling_dbtp: -1.0,
            // wie die Vorgabe (Preset „podcast“, PLAN.md §25)
            gap_lu: Some(20.0),
            gap_tolerance: 1.5,
        }
    }
}

/// Ein Prüfpunkt. `pass = None` heißt: nur zur Information.
#[derive(Clone, Debug, PartialEq)]
pub struct QaItem {
    pub name: &'static str,
    pub pass: Option<bool>,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QaReport {
    pub items: Vec<QaItem>,
}

impl QaReport {
    /// Alle Prüfpunkte bestanden (Informationen zählen nicht).
    pub fn passed(&self) -> bool {
        self.items.iter().all(|i| i.pass != Some(false))
    }

    pub fn to_text(&self) -> String {
        let mut t = String::new();
        for i in &self.items {
            let mark = match i.pass {
                Some(true) => "OK  ",
                Some(false) => "FEHL",
                None => "info",
            };
            let _ = writeln!(t, "[{mark}] {:<28} {}", i.name, i.detail);
        }
        let _ = writeln!(
            t,
            "Gesamt: {}",
            if self.passed() {
                "bestanden"
            } else {
                "NICHT bestanden"
            }
        );
        t
    }
}

/// Kürzere Segmente gehen nicht in die Abstandsprüfung ein (s).
pub const MIN_GAP_SEGMENT: f64 = 0.8;

/// Prüft ein Ergebnis. `speech`/`music` sind die Stems auf Mix-Pegel (optional),
/// `music_gain` die Musik-Automation (optional).
pub fn check(
    mix: &AudioBuf,
    speech: Option<&AudioBuf>,
    music: Option<&AudioBuf>,
    music_gain: Option<&GainAutomation>,
    segs: &[Segment],
    lim: &QaLimits,
) -> QaReport {
    let mut items = Vec::new();
    let lm = Loudness::measure(mix);

    // Lautheit
    let on_speech = speech_lufs(&lm, segs);
    let whole = lm.integrated();
    let f = |v: Option<f64>| v.map_or("–".to_string(), |l| format!("{l:.1} LUFS"));
    items.push(match (lim.target_lufs, on_speech) {
        (Some(t), Some(l)) => QaItem {
            name: "Lautheit an Sprachstellen",
            pass: Some((l - t).abs() <= lim.target_tolerance),
            detail: format!(
                "{l:.1} LUFS (Ziel {t:.1} ±{:.1}), ganzer Mix {}",
                lim.target_tolerance,
                f(whole)
            ),
        },
        _ => QaItem {
            name: "Lautheit",
            pass: None,
            detail: format!("Sprachstellen {}, ganzer Mix {}", f(on_speech), f(whole)),
        },
    });

    // Pegelspitzen
    let tp = true_peak_dbtp(mix);
    items.push(QaItem {
        name: "True Peak",
        pass: Some(tp <= lim.ceiling_dbtp + 0.1),
        detail: format!("{tp:.2} dBTP (Ceiling {:.1})", lim.ceiling_dbtp),
    });
    let over = mix
        .channels
        .iter()
        .flatten()
        .filter(|v| v.abs() >= 1.0)
        .count();
    items.push(QaItem {
        name: "Übersteuerte Samples",
        pass: Some(over == 0),
        detail: over.to_string(),
    });

    // Abstand Sprache/Musik je Segment
    if let (Some(sp), Some(mu)) = (speech, music) {
        let (ls, lmu) = (Loudness::measure(sp), Loudness::measure(mu));
        // Lautheit braucht 400-ms-Blöcke: Segmente unter MIN_GAP_SEGMENT sind nicht
        // zuverlässig messbar (Ergebnis hängt an der Blockwahl) und werden nicht bewertet.
        let short = segs
            .iter()
            .filter(|s| s.duration() < MIN_GAP_SEGMENT)
            .count();
        let note = if short > 0 {
            format!(", {short} kurze nicht bewertet")
        } else {
            String::new()
        };
        let mut gaps: Vec<(f64, f64)> = segs
            .iter()
            .filter(|s| s.duration() >= MIN_GAP_SEGMENT)
            .filter_map(|s| {
                // Blockauswahl wie bei der Sprachlautheit: vollständig im Segment,
                // sonst überwiegend, sonst überlappend (kurze Segmente).
                let seg = std::slice::from_ref(s);
                let x = speech_lufs(&ls, seg)?;
                // Stille Musik zählt als beliebig großer Abstand
                let y = speech_lufs(&lmu, seg).unwrap_or(-120.0);
                Some((s.start, x - y))
            })
            .collect();
        if gaps.is_empty() {
            items.push(QaItem {
                name: "Abstand Sprache/Musik",
                pass: None,
                detail: format!("keine Segmente ab {MIN_GAP_SEGMENT} s{note}"),
            });
        } else {
            gaps.sort_by(|a, b| a.1.total_cmp(&b.1));
            let (worst_t, worst) = gaps[0];
            let median = gaps[gaps.len() / 2].1;
            let (pass, extra) = match lim.gap_lu {
                Some(g) => {
                    let bad = gaps.iter().filter(|x| x.1 < g - lim.gap_tolerance).count();
                    (
                        Some(bad == 0),
                        format!(
                            ", Ziel {g:.0} −{:.1}: {bad} von {} darunter",
                            lim.gap_tolerance,
                            gaps.len()
                        ),
                    )
                }
                None => (None, String::new()),
            };
            items.push(QaItem {
                name: "Abstand Sprache/Musik",
                pass,
                detail: format!(
                    "min. {worst:.1} LU (bei {worst_t:.1} s), Median {median:.1} LU{extra}{note}"
                ),
            });
        }
    }

    // Musik bei Sprachbeginn schon unten
    if let Some(a) = music_gain {
        let late: Vec<f64> = segs
            .iter()
            .filter(|s| {
                let at_start = a.gain_db_at(s.start);
                let deepest = (0..=20)
                    .map(|k| a.gain_db_at(s.start + s.duration() * k as f64 / 20.0))
                    .fold(f32::INFINITY, f32::min);
                at_start > deepest + 0.5
            })
            .map(|s| s.start)
            .collect();
        items.push(QaItem {
            name: "Musik vor Sprachbeginn unten",
            pass: Some(late.is_empty()),
            detail: if late.is_empty() {
                format!("alle {} Segmente", segs.len())
            } else {
                format!("zu spät bei {late:.1?} s")
            },
        });
    }

    // Sprachspur in Pausen
    if let Some(sp) = speech {
        let n = sp.frames();
        let sr = sp.sr as f64;
        let mut inside = vec![false; n];
        for s in segs {
            let a = ((s.start * sr) as usize).min(n);
            let b = ((s.end * sr) as usize).min(n);
            inside[a..b].iter_mut().for_each(|v| *v = true);
        }
        let (mut pi, mut ni, mut po, mut no) = (0.0f64, 0usize, 0.0f64, 0usize);
        for (i, &is) in inside.iter().enumerate() {
            let e: f64 = sp
                .channels
                .iter()
                .map(|c| (c[i] as f64).powi(2))
                .sum::<f64>()
                / sp.num_channels() as f64;
            if is {
                pi += e;
                ni += 1;
            } else {
                po += e;
                no += 1;
            }
        }
        let db = |p: f64, k: usize| 10.0 * (p / k.max(1) as f64).max(1e-12).log10();
        if ni > 0 && no > 0 {
            items.push(QaItem {
                name: "Sprachspur in Pausen",
                pass: None,
                detail: format!(
                    "{:.1} dBFS RMS, {:.1} dB unter der Sprache",
                    db(po, no),
                    db(pi, ni) - db(po, no)
                ),
            });
        }
    }
    QaReport { items }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{SegmentSource, Settings, run};
    use crate::testsignals as ts;

    fn result() -> crate::pipeline::Output {
        let sr = 48_000;
        let mut sp = ts::wind(sr, 14.0, -40.0, 1);
        for (at, seed) in [(3usize, 2u64), (8, 3)] {
            let w = ts::pseudo_speech(sr, 3.0, 140.0, -22.0, seed);
            let o = at * sr as usize;
            sp[o..o + w.len()]
                .iter_mut()
                .zip(&w)
                .for_each(|(a, b)| *a += b);
        }
        let mu = ts::pink_noise(sr, 14.0, -14.0, 4);
        let s = Settings {
            finish: crate::finish::FinishOptions {
                target_lufs: Some(-23.0),
                ..Default::default()
            },
            ..Default::default()
        };
        run(
            &AudioBuf::mono(sr, sp),
            &AudioBuf::mono(sr, mu),
            SegmentSource::Given(vec![Segment::new(3.0, 6.0), Segment::new(8.0, 11.0)]),
            &s,
        )
        .unwrap()
    }

    #[test]
    fn pipeline_result_passes() {
        let r = result();
        let lim = QaLimits {
            target_lufs: Some(-23.0),
            ..Default::default()
        };
        let q = check(
            &r.mix,
            Some(&r.speech),
            Some(&r.music_ducked),
            Some(&r.music_gain),
            &r.segments,
            &lim,
        );
        assert!(q.passed(), "{}", q.to_text());
        assert_eq!(q.items.len(), 6);
        assert!(q.to_text().contains("bestanden"));
    }

    #[test]
    fn detects_failures() {
        let r = result();
        // falsches Ziel, Musik nicht geduckt, zu lauter Mix
        let lim = QaLimits {
            target_lufs: Some(-16.0),
            ..Default::default()
        };
        let mut loud = r.mix.clone();
        loud.channels.iter_mut().flatten().for_each(|v| *v *= 4.0);
        let flat = GainAutomation::unity(r.mix.duration());
        let undocked = {
            let mut m = r.music_ducked.clone();
            m.channels.iter_mut().flatten().for_each(|v| *v *= 20.0);
            m
        };
        let q = check(
            &loud,
            Some(&r.speech),
            Some(&undocked),
            Some(&flat),
            &r.segments,
            &lim,
        );
        let fail: Vec<&str> = q
            .items
            .iter()
            .filter(|i| i.pass == Some(false))
            .map(|i| i.name)
            .collect();
        assert!(fail.contains(&"Lautheit an Sprachstellen"), "{fail:?}");
        assert!(fail.contains(&"True Peak"));
        assert!(fail.contains(&"Abstand Sprache/Musik"));
        assert!(!q.passed());
        // Automation, die erst nach Sprachbeginn absenkt
        let mut late = GainAutomation::unity(r.mix.duration());
        late.gain_db[3500..6000].fill(-12.0);
        let q = check(&r.mix, None, None, Some(&late), &r.segments, &lim);
        assert!(
            q.items
                .iter()
                .any(|i| i.name == "Musik vor Sprachbeginn unten" && i.pass == Some(false))
        );
    }
}
