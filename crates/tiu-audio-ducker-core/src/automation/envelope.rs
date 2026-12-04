//! Gain-Automation der Musik: vorausschauende Absenkung um Sprachsegmente.
//!
//! Für jedes Segment (Musik-Zeitachse):
//!
//! ```text
//!   0 dB ──────╮                                  ╭────── 0 dB
//!              │ Attack                   Release │
//!              ╰──╮ Pre-Roll        Hold ╭────────╯
//!   -Tiefe        ╰═════[ Sprache ]══════╯
//!              a0  a1 = start-preroll   end  r0=end+hold  r1
//! ```
//!
//! Übergänge sind Raised-Cosine-Kurven im dB-Bereich. Überlappende Kurven werden
//! per Minimum kombiniert (die tiefere Absenkung gewinnt). Danach begrenzt ein
//! Slew-Limit die Änderungsrate – und zwar nur nach unten (mehr Absenkung),
//! sodass die volle Tiefe zu Sprachbeginn nie verloren geht.

use std::fmt::Write as _;

use super::segments::Segment;

/// Auflösung der Automation: eine Stützstelle pro Millisekunde.
pub const CONTROL_RATE: u32 = 1000;

/// Verhalten der Musik in Sprechpausen, die länger als `bridge_gap` sind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PauseMode {
    /// Die Musik kehrt in jeder solchen Pause ganz zurück; Tempo über `hold`/`release`.
    /// Mit langem Hold/Release ergibt das „langsam zurück“ (siehe [`EnvelopeParams::slow_release`]).
    Full,
    /// Zweistufig: Segmente mit Lücken unter `block_gap` bilden einen Block. Innerhalb eines
    /// Blocks bleibt die Musik in Pausen um `pause_fraction` × (größte Absenkung im Block)
    /// unten, zwischen Blöcken kommt sie ganz zurück (siehe [`EnvelopeParams::two_stage`]).
    TwoStage { block_gap: f64, pause_fraction: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvelopeParams {
    /// So lange vor Sprachbeginn ist die volle Absenkung erreicht (s).
    pub preroll: f64,
    /// Dauer der Absenkung (s).
    pub attack: f64,
    /// Haltezeit nach Sprachende (s).
    pub hold: f64,
    /// Dauer des Zurückblendens (s).
    pub release: f64,
    /// Sprachpausen kürzer als dies lassen die Musik unten (s).
    pub bridge_gap: f64,
    /// Maximale Absenkgeschwindigkeit (dB/s).
    pub max_down_rate: f32,
    /// Maximale Anhebgeschwindigkeit (dB/s).
    pub max_up_rate: f32,
    /// Verhalten in längeren Sprechpausen.
    pub pause: PauseMode,
}

impl Default for EnvelopeParams {
    /// Preset „Video-Voiceover“.
    fn default() -> Self {
        Self {
            preroll: 0.4,
            attack: 0.3,
            hold: 0.3,
            release: 1.2,
            bridge_gap: 1.5,
            max_down_rate: 80.0,
            max_up_rate: 20.0,
            pause: PauseMode::Full,
        }
    }
}

impl EnvelopeParams {
    /// Pausen-Stil „zweistufig“: In Pausen innerhalb eines Sprachblocks (Lücken < 10 s)
    /// bleibt die Musik halb so tief abgesenkt wie während der Sprache, zwischen Blöcken
    /// kommt sie ganz zurück. Hörtest: Variante D (12 dB Sprache, 6 dB Pause).
    pub fn two_stage() -> Self {
        Self {
            pause: PauseMode::TwoStage {
                block_gap: 10.0,
                pause_fraction: 0.5,
            },
            ..Self::default()
        }
    }

    /// Pausen-Stil „langsam zurück“: Pausen bis 3 s überbrückt, danach 1 s halten und
    /// über 3 s weich zurückblenden. Hörtest: Variante E.
    pub fn slow_release() -> Self {
        Self {
            bridge_gap: 3.0,
            hold: 1.0,
            release: 3.0,
            ..Self::default()
        }
    }
}

/// Ein Segment mit seiner Absenkungstiefe (positiv, in dB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckSegment {
    pub start: f64,
    pub end: f64,
    pub depth_db: f32,
}

/// Gain-Verlauf der Musik in dB (≤ 0), eine Stützstelle pro Millisekunde.
#[derive(Clone, Debug, PartialEq)]
pub struct GainAutomation {
    pub control_rate: u32,
    pub gain_db: Vec<f32>,
}

/// Sortiert und verschmilzt Segmente mit Lücke < `gap`; Tiefe = Maximum der Beteiligten.
pub fn bridge_ducks(ducks: &[DuckSegment], gap: f64) -> Vec<DuckSegment> {
    let mut sorted: Vec<DuckSegment> = ducks.iter().copied().filter(|d| d.end > d.start).collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<DuckSegment> = Vec::with_capacity(sorted.len());
    for d in sorted {
        match out.last_mut() {
            Some(last) if d.start - last.end < gap || d.start <= last.end => {
                last.end = last.end.max(d.end);
                last.depth_db = last.depth_db.max(d.depth_db);
            }
            _ => out.push(d),
        }
    }
    out
}

/// Raised Cosine: 0 → 1 für x in [0, 1].
fn s_curve(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    0.5 - 0.5 * (std::f64::consts::PI * x).cos()
}

impl GainAutomation {
    /// Konstante 0 dB über `duration` Sekunden.
    pub fn unity(duration: f64) -> Self {
        let n = (duration * CONTROL_RATE as f64).ceil() as usize + 1;
        Self {
            control_rate: CONTROL_RATE,
            gain_db: vec![0.0; n],
        }
    }

    pub fn duration(&self) -> f64 {
        (self.gain_db.len().saturating_sub(1)) as f64 / self.control_rate as f64
    }

    /// Baut die Automation aus Segmenten mit einheitlicher Tiefe.
    /// Kurze Pausen werden gemäß `p.bridge_gap` überbrückt, längere gemäß `p.pause` behandelt.
    pub fn from_segments(
        segs: &[Segment],
        depth_db: f32,
        duration: f64,
        p: &EnvelopeParams,
    ) -> Self {
        let ducks: Vec<DuckSegment> = segs
            .iter()
            .map(|s| DuckSegment {
                start: s.start,
                end: s.end,
                depth_db,
            })
            .collect();
        Self::build(&ducks, duration, p)
    }

    /// Baut die Automation aus Segmenten mit individueller Tiefe (z. B. aus dem
    /// Lautheitsziel). Überbrückt Pausen gemäß `p.bridge_gap` (verschmolzene Segmente
    /// erhalten die größte Tiefe) und wendet den Pausen-Stil `p.pause` an.
    pub fn build(ducks: &[DuckSegment], duration: f64, p: &EnvelopeParams) -> Self {
        let mut all = bridge_ducks(ducks, p.bridge_gap);
        if let PauseMode::TwoStage {
            block_gap,
            pause_fraction,
        } = p.pause
        {
            let f = pause_fraction.clamp(0.0, 1.0);
            let blocks: Vec<DuckSegment> = bridge_ducks(ducks, block_gap)
                .into_iter()
                .map(|b| DuckSegment {
                    depth_db: b.depth_db * f,
                    ..b
                })
                .collect();
            all.extend(blocks);
        }
        Self::from_ducks(&all, duration, p)
    }

    /// Baut die Automation aus Segmenten mit individueller Tiefe (bereits überbrückt).
    pub fn from_ducks(ducks: &[DuckSegment], duration: f64, p: &EnvelopeParams) -> Self {
        let mut a = Self::unity(duration);
        let rate = a.control_rate as f64;
        let n = a.gain_db.len();
        let idx = |t: f64| (t * rate).round().clamp(0.0, (n - 1) as f64) as usize;

        for d in ducks {
            let depth = d.depth_db.max(0.0) as f64;
            if depth == 0.0 || d.end <= d.start {
                continue;
            }
            let a1 = d.start - p.preroll;
            let a0 = a1 - p.attack;
            let r0 = d.end + p.hold;
            let r1 = r0 + p.release;
            let first = idx(a0);
            for (i, slot) in a.gain_db[first..=idx(r1)].iter_mut().enumerate() {
                let t = (first + i) as f64 / rate;
                let g = if t < a1 {
                    if p.attack > 0.0 {
                        -depth * s_curve((t - a0) / p.attack)
                    } else {
                        -depth
                    }
                } else if t <= r0 {
                    -depth
                } else if p.release > 0.0 {
                    -depth * (1.0 - s_curve((t - r0) / p.release))
                } else {
                    0.0
                };
                *slot = slot.min(g as f32);
            }
        }
        a.slew_limit(p.max_down_rate, p.max_up_rate);
        a
    }

    /// Begrenzt die Änderungsrate. Senkt Werte nur ab (nie mehr Pegel als vorher):
    /// zu steiles Absenken wird zeitlich vorgezogen, zu steiles Anheben verzögert.
    pub fn slew_limit(&mut self, max_down: f32, max_up: f32) {
        let dt = 1.0 / self.control_rate as f32;
        let (down, up) = (max_down.max(0.0) * dt, max_up.max(0.0) * dt);
        let g = &mut self.gain_db;
        // Rückwärts: g[i] ≤ g[i+1] + down  (Absenken früher beginnen)
        for i in (0..g.len().saturating_sub(1)).rev() {
            g[i] = g[i].min(g[i + 1] + down);
        }
        // Vorwärts: g[i+1] ≤ g[i] + up  (Anheben später beenden)
        for i in 0..g.len().saturating_sub(1) {
            g[i + 1] = g[i + 1].min(g[i] + up);
        }
    }

    /// Gain in dB zum Zeitpunkt `t` (linear interpoliert, außerhalb: Randwert).
    pub fn gain_db_at(&self, t: f64) -> f32 {
        let x = (t * self.control_rate as f64).max(0.0);
        let i = x.floor() as usize;
        if i + 1 >= self.gain_db.len() {
            return *self.gain_db.last().unwrap_or(&0.0);
        }
        let f = (x - i as f64) as f32;
        self.gain_db[i] * (1.0 - f) + self.gain_db[i + 1] * f
    }

    /// Größte Änderungsrate nach unten bzw. oben in dB/s.
    pub fn max_rates(&self) -> (f32, f32) {
        let r = self.control_rate as f32;
        self.gain_db
            .windows(2)
            .fold((0.0f32, 0.0f32), |(dn, up), w| {
                let d = (w[1] - w[0]) * r;
                (dn.max(-d), up.max(d))
            })
    }

    /// CSV `time_s,gain_db` mit Schrittweite `step` Sekunden (z. B. 0.01).
    pub fn to_csv(&self, step: f64) -> String {
        let mut s = String::from("time_s,gain_db\n");
        let n = (self.duration() / step).floor() as usize;
        for k in 0..=n {
            let t = k as f64 * step;
            let _ = writeln!(s, "{t:.3},{:.3}", self.gain_db_at(t));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> EnvelopeParams {
        EnvelopeParams::default()
    }

    fn at(a: &GainAutomation, t: f64) -> f32 {
        a.gain_db_at(t)
    }

    #[test]
    fn single_segment_shape() {
        let a = GainAutomation::from_segments(&[Segment::new(5.0, 8.0)], 12.0, 20.0, &p());
        // vor dem Attack unberührt
        assert_eq!(at(&a, 4.2), 0.0);
        // Pre-Roll: 400 ms vor Sprachbeginn volle Tiefe
        assert_eq!(at(&a, 4.6), -12.0);
        assert_eq!(at(&a, 5.0), -12.0);
        // Hold
        assert_eq!(at(&a, 8.3), -12.0);
        // Release halb durch: Raised Cosine → halbe Tiefe
        assert!((at(&a, 8.9) + 6.0).abs() < 0.05, "{}", at(&a, 8.9));
        // Ende
        assert_eq!(at(&a, 9.5), 0.0);
        assert_eq!(at(&a, 19.9), 0.0);
        assert!(a.gain_db.iter().all(|g| *g <= 0.0 && *g >= -12.0));
    }

    #[test]
    fn attack_and_release_are_monotonic() {
        let a = GainAutomation::from_segments(&[Segment::new(5.0, 8.0)], 12.0, 20.0, &p());
        let (i0, i1) = (4300, 4600);
        assert!(a.gain_db[i0..=i1].windows(2).all(|w| w[1] <= w[0]));
        let (r0, r1) = (8300, 9500);
        assert!(a.gain_db[r0..=r1].windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn rates_respect_limits_even_with_hard_edges() {
        let hard = EnvelopeParams {
            attack: 0.0,
            release: 0.0,
            max_down_rate: 60.0,
            max_up_rate: 10.0,
            ..p()
        };
        let a = GainAutomation::from_segments(&[Segment::new(3.0, 4.0)], 18.0, 10.0, &hard);
        let (dn, up) = a.max_rates();
        assert!(dn <= 60.0 + 1e-3 && up <= 10.0 + 1e-3, "dn {dn}, up {up}");
        // Volle Tiefe trotzdem spätestens zum Pre-Roll-Punkt
        assert_eq!(at(&a, 2.6), -18.0);
        // Anheben dauert 18 dB / 10 dB/s = 1,8 s nach Hold-Ende
        assert!(at(&a, 4.3 + 1.7) < 0.0);
        assert_eq!(at(&a, 4.3 + 1.85), 0.0);
    }

    #[test]
    fn default_rates_are_gentle() {
        let a = GainAutomation::from_segments(&[Segment::new(2.0, 3.0)], 12.0, 10.0, &p());
        let (dn, up) = a.max_rates();
        // Raised Cosine: max. Steigung = Tiefe·π / (2·Dauer)
        assert!(
            dn <= 12.0 * std::f32::consts::PI / (2.0 * 0.3) + 0.1,
            "{dn}"
        );
        assert!(
            up <= 12.0 * std::f32::consts::PI / (2.0 * 1.2) + 0.1,
            "{up}"
        );
    }

    #[test]
    fn short_pauses_stay_down_long_pauses_rise() {
        let segs = [
            Segment::new(2.0, 4.0),
            Segment::new(5.2, 7.0),
            Segment::new(12.0, 13.0),
        ];
        let a = GainAutomation::from_segments(&segs, 12.0, 20.0, &p());
        // Lücke 1,2 s < 1,5 s → durchgehend unten
        assert!(a.gain_db[1600..=7300].iter().all(|g| *g == -12.0));
        // Lücke 5 s → Musik kommt zwischendurch ganz zurück
        assert_eq!(at(&a, 9.5), 0.0);
    }

    #[test]
    fn gap_just_above_bridge_rises_only_partially() {
        // 1,6 s Lücke: nicht überbrückt, aber Hold+Release (1,5 s) und Pre-Roll+Attack (0,7 s)
        // überlappen → die Musik steigt nur teilweise, ohne Sprung.
        let segs = [Segment::new(2.0, 4.0), Segment::new(5.6, 7.0)];
        let a = GainAutomation::from_segments(&segs, 12.0, 10.0, &p());
        let peak = a.gain_db[4000..5600]
            .iter()
            .cloned()
            .fold(f32::MIN, f32::max);
        assert!(peak < -3.0 && peak > -12.0, "{peak}");
    }

    #[test]
    fn overlapping_depths_take_minimum() {
        let ducks = [
            DuckSegment {
                start: 2.0,
                end: 4.0,
                depth_db: 6.0,
            },
            DuckSegment {
                start: 3.0,
                end: 5.0,
                depth_db: 15.0,
            },
        ];
        let a = GainAutomation::from_ducks(&ducks, 10.0, &p());
        assert_eq!(at(&a, 2.2), -6.0); // zweites Segment beginnt erst bei 2,3 s abzusenken
        assert_eq!(at(&a, 3.5), -15.0);
    }

    #[test]
    fn segment_at_file_start_and_end_is_clamped() {
        let a = GainAutomation::from_segments(&[Segment::new(0.1, 9.9)], 10.0, 10.0, &p());
        assert_eq!(a.gain_db.len(), 10_001);
        assert_eq!(a.gain_db[0], -10.0);
        assert_eq!(*a.gain_db.last().unwrap(), -10.0);
    }

    /// Typisches Muster aus dem Hörtest: Sätze mit 5–8 s Pausen, dann lange Stille.
    fn block_with_pauses() -> Vec<Segment> {
        vec![
            Segment::new(2.0, 4.0),
            Segment::new(10.0, 12.0),
            Segment::new(17.0, 19.0),
            Segment::new(40.0, 42.0),
        ]
    }

    #[test]
    fn two_stage_pauses_rise_only_halfway_within_block() {
        let a = GainAutomation::from_segments(
            &block_with_pauses(),
            12.0,
            50.0,
            &EnvelopeParams::two_stage(),
        );
        assert_eq!(at(&a, 3.0), -12.0); // Sprache
        assert_eq!(at(&a, 7.0), -6.0); // 6-s-Pause im Block: nur halb hoch
        assert_eq!(at(&a, 14.5), -6.0);
        assert_eq!(at(&a, 30.0), 0.0); // 21 s Lücke: neuer Block, Musik ganz zurück
        assert_eq!(at(&a, 41.0), -12.0);
        // nie über die Pausentiefe innerhalb des Blocks
        assert!(a.gain_db[1600..19_300].iter().all(|g| *g <= -6.0));
        let (dn, up) = a.max_rates();
        assert!(dn <= 80.0 + 1e-3 && up <= 20.0 + 1e-3);
    }

    #[test]
    fn two_stage_pause_depth_is_relative() {
        let a = GainAutomation::from_segments(
            &block_with_pauses(),
            4.0,
            50.0,
            &EnvelopeParams::two_stage(),
        );
        assert_eq!(at(&a, 7.0), -2.0);
        assert!(a.gain_db.iter().all(|g| *g >= -4.0));
    }

    #[test]
    fn variable_depths_bridge_to_maximum_and_pause_follows_block() {
        let ducks = [
            DuckSegment {
                start: 2.0,
                end: 4.0,
                depth_db: 10.0,
            },
            DuckSegment {
                start: 5.0,
                end: 6.0,
                depth_db: 20.0,
            }, // Lücke 1 s → verschmolzen
            DuckSegment {
                start: 12.0,
                end: 14.0,
                depth_db: 8.0,
            }, // Lücke 6 s → gleicher Block
        ];
        let a = GainAutomation::build(&ducks, 30.0, &EnvelopeParams::two_stage());
        assert_eq!(at(&a, 3.0), -20.0); // verschmolzen: größte Tiefe
        assert_eq!(at(&a, 9.0), -10.0); // Pause: halbe größte Tiefe im Block
        assert_eq!(at(&a, 13.0), -10.0); // 8 dB Sprache < 10 dB Blockboden
        assert_eq!(at(&a, 25.0), 0.0);
    }

    #[test]
    fn slow_release_rises_gradually_in_pauses() {
        let a = GainAutomation::from_segments(
            &block_with_pauses(),
            12.0,
            50.0,
            &EnvelopeParams::slow_release(),
        );
        assert_eq!(at(&a, 4.9), -12.0); // 1 s Hold
        let mid = at(&a, 6.5); // halb durch das 3-s-Release
        assert!((mid + 6.0).abs() < 0.1, "{mid}");
        assert!(at(&a, 8.5) > -1.0); // vor dem nächsten Satz fast zurück
        assert_eq!(at(&a, 30.0), 0.0);
        // langsamer als der Standard
        let (_, up) = a.max_rates();
        assert!(
            up <= 12.0 * std::f32::consts::PI / (2.0 * 3.0) + 0.1,
            "{up}"
        );
    }

    #[test]
    fn pause_styles_differ_from_full_return() {
        let segs = block_with_pauses();
        let full = GainAutomation::from_segments(&segs, 12.0, 50.0, &p());
        assert_eq!(at(&full, 7.0), 0.0); // Standard: Musik in 6-s-Pause ganz zurück
    }

    #[test]
    fn no_segments_is_unity_and_csv_export() {
        let a = GainAutomation::from_segments(&[], 12.0, 1.0, &p());
        assert!(a.gain_db.iter().all(|g| *g == 0.0));
        let csv = a.to_csv(0.5);
        assert_eq!(
            csv,
            "time_s,gain_db\n0.000,0.000\n0.500,0.000\n1.000,0.000\n"
        );
    }
}
