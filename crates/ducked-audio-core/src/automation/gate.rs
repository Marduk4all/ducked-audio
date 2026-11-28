//! Sprach-Gate: senkt die Sprachspur zwischen den Sprachsegmenten ab
//! (Wind, Rascheln, Raumrauschen in Sprechpausen).
//!
//! Wie das Ducking eine reine Breitband-Lautstärkereduktion. Die Kurve ist die
//! gespiegelte Ducking-Hüllkurve: 0 dB während der Sprache, `−depth` dazwischen.
//!
//! ```text
//!    0 dB        ╭══════[ Sprache ]══════╮
//!               ╱ open      Pre-Roll  Hold╲ close
//!   −Tiefe ────╯                          ╰──────
//! ```
//!
//! Das Gate öffnet kurz *vor* dem Segment (Pre-Roll), damit Wortanfänge nie
//! abgeschnitten werden, und schließt erst nach einer Haltezeit langsam (Default
//! 1,2 s Raised Cosine), damit Ausklang und Raum nicht ruckartig wegbrechen. Pausen kürzer
//! als `bridge_gap` bleiben offen, damit es zwischen Wörtern nicht „pumpt“.

use super::envelope::{EnvelopeParams, GainAutomation, PauseMode};
use super::segments::Segment;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateParams {
    /// Absenkung außerhalb der Sprache (dB, positiv). 0 = Gate aus.
    pub depth_db: f32,
    /// So lange vor Sprachbeginn ist das Gate ganz offen (s).
    pub preroll: f64,
    /// Dauer des Öffnens (s).
    pub open: f64,
    /// Haltezeit nach Sprachende (s).
    pub hold: f64,
    /// Dauer des Schließens (s).
    pub close: f64,
    /// Pausen kürzer als dies bleiben offen (s).
    pub bridge_gap: f64,
}

impl Default for GateParams {
    fn default() -> Self {
        Self {
            depth_db: 20.0,
            preroll: 0.15,
            open: 0.15,
            hold: 0.4,
            close: 1.2,
            bridge_gap: 1.0,
        }
    }
}

impl GateParams {
    /// Mit gegebener Tiefe und Schließzeit, sonst Standardzeiten.
    pub fn with_depth_and_close(depth_db: f32, close: f64) -> Self {
        Self {
            depth_db,
            close,
            ..Self::default()
        }
    }

    /// Mit gegebener Tiefe, sonst Standardzeiten.
    pub fn with_depth(depth_db: f32) -> Self {
        Self {
            depth_db,
            ..Self::default()
        }
    }
}

/// Gain-Verlauf (dB, ≤ 0) für die Sprachspur über `duration` Sekunden.
pub fn speech_gate(segs: &[Segment], duration: f64, g: &GateParams) -> GainAutomation {
    let depth = g.depth_db.max(0.0);
    if depth == 0.0 {
        return GainAutomation::unity(duration);
    }
    let env = EnvelopeParams {
        preroll: g.preroll,
        attack: g.open,
        hold: g.hold,
        release: g.close,
        bridge_gap: g.bridge_gap,
        // Die Raised-Cosine-Kurven bestimmen das Tempo; das Slew-Limit würde das
        // Gate nur früher öffnen bzw. später schließen.
        max_down_rate: 2000.0,
        max_up_rate: 2000.0,
        pause: PauseMode::Full,
    };
    let mut a = GainAutomation::from_segments(segs, depth, duration, &env);
    // Spiegeln: Ducking-Kurve d ∈ [−depth, 0] → Gate = −depth − d ∈ [−depth, 0].
    a.gain_db
        .iter_mut()
        .for_each(|v| *v = (-depth - *v).min(0.0));
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioBuf;
    use crate::render::apply_gain;
    use crate::testsignals as ts;

    #[test]
    fn open_during_speech_closed_between() {
        let segs = [Segment::new(2.0, 4.0), Segment::new(8.0, 9.0)];
        let a = speech_gate(&segs, 12.0, &GateParams::with_depth(15.0));
        assert_eq!(a.gain_db_at(0.5), -15.0);
        assert_eq!(a.gain_db_at(6.0), -15.0);
        assert_eq!(a.gain_db_at(11.0), -15.0);
        for t in [1.86, 2.0, 3.0, 4.0, 4.4, 7.9, 8.5, 9.4] {
            assert_eq!(a.gain_db_at(t), 0.0, "t={t}");
        }
        // Übergänge liegen dazwischen
        let mid = a.gain_db_at(5.0);
        assert!(mid < -1.0 && mid > -14.0, "{mid}");
        assert!(a.gain_db.iter().all(|v| (-15.0..=0.0).contains(v)));
        // Schließen ist weich: höchstens ~25 dB/s bei 15 dB über 1,2 s
        let (down, up) = a.max_rates();
        assert!(down < 25.0, "Schließen {down:.0} dB/s");
        assert!(up > 50.0, "Öffnen {up:.0} dB/s");
    }

    #[test]
    fn short_pauses_stay_open() {
        let segs = [Segment::new(1.0, 2.0), Segment::new(2.9, 3.4)];
        let a = speech_gate(&segs, 5.0, &GateParams::default());
        for k in 0..=24 {
            let t = 1.0 + k as f64 * 0.1;
            assert_eq!(a.gain_db_at(t), 0.0, "t={t}");
        }
    }

    #[test]
    fn zero_depth_is_unity() {
        let a = speech_gate(&[Segment::new(1.0, 2.0)], 3.0, &GateParams::with_depth(0.0));
        assert!(a.gain_db.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn wind_between_speech_is_reduced() {
        // Wind über 10 s, Sprache 3–6 s: Wind außerhalb um 18 dB leiser, Sprache unverändert.
        let sr = 16_000;
        let mut x = ts::wind(sr, 10.0, -30.0, 3);
        let sp = ts::pseudo_speech(sr, 3.0, 140.0, -20.0, 4);
        let o = 3 * sr as usize;
        x[o..o + sp.len()]
            .iter_mut()
            .zip(&sp)
            .for_each(|(a, b)| *a += b);
        let buf = AudioBuf::mono(sr, x.clone());
        let a = speech_gate(
            &[Segment::new(3.0, 6.0)],
            buf.duration(),
            &GateParams::with_depth(18.0),
        );
        let out = apply_gain(&buf, &a);
        let s = |b: &[f32], t0: f64, t1: f64| {
            ts::rms_db(&b[(t0 * sr as f64) as usize..(t1 * sr as f64) as usize])
        };
        let y = &out.channels[0];
        assert!((s(y, 0.0, 2.0) - s(&x, 0.0, 2.0) + 18.0).abs() < 0.1);
        assert!((s(y, 8.0, 10.0) - s(&x, 8.0, 10.0) + 18.0).abs() < 0.1);
        assert!((s(y, 3.0, 6.0) - s(&x, 3.0, 6.0)).abs() < 1e-3);
    }
}
