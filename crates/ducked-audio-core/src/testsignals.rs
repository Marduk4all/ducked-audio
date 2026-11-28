//! Deterministische synthetische Testsignale (Mono, `f32`).
//!
//! Alle Generatoren sind über einen Seed reproduzierbar. Pegel werden als
//! RMS in dBFS angegeben. `Pattern` erzeugt zusammengesetzte Signale mit
//! Ground-Truth-Sprachsegmenten für VAD-Tests.

use std::f32::consts::PI;

/// Kleiner, abhängigkeitsfreier PRNG (xorshift64*).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // Seed 0 wäre ein Fixpunkt von xorshift.
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Gleichverteilt in [0, 1).
    pub fn uniform(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Gleichverteilt in [-1, 1).
    pub fn bipolar(&mut self) -> f32 {
        self.uniform() * 2.0 - 1.0
    }
}

fn n_samples(sr: u32, secs: f64) -> usize {
    (secs * sr as f64).round() as usize
}

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// RMS in dBFS; Stille ergibt -inf.
pub fn rms_db(x: &[f32]) -> f32 {
    if x.is_empty() {
        return f32::NEG_INFINITY;
    }
    let ms = x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64;
    (10.0 * ms.log10()) as f32
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Skaliert ein Signal auf den gewünschten RMS-Pegel (dBFS).
pub fn scale_to_rms_db(mut x: Vec<f32>, target_db: f32) -> Vec<f32> {
    let cur = rms_db(&x);
    if cur.is_finite() {
        let g = db_to_lin(target_db - cur);
        x.iter_mut().for_each(|v| *v *= g);
    }
    x
}

pub fn silence(sr: u32, secs: f64) -> Vec<f32> {
    vec![0.0; n_samples(sr, secs)]
}

pub fn sine(sr: u32, secs: f64, freq: f32, rms_dbfs: f32) -> Vec<f32> {
    let n = n_samples(sr, secs);
    let x = (0..n)
        .map(|i| (2.0 * PI * freq * i as f32 / sr as f32).sin())
        .collect();
    scale_to_rms_db(x, rms_dbfs)
}

pub fn white_noise(sr: u32, secs: f64, rms_dbfs: f32, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let x = (0..n_samples(sr, secs)).map(|_| rng.bipolar()).collect();
    scale_to_rms_db(x, rms_dbfs)
}

/// Rosa Rauschen (Filter nach Paul Kellet, "economy"-Variante).
pub fn pink_noise(sr: u32, secs: f64, rms_dbfs: f32, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
    let x = (0..n_samples(sr, secs))
        .map(|_| {
            let w = rng.bipolar();
            b0 = 0.99765 * b0 + w * 0.0990460;
            b1 = 0.96300 * b1 + w * 0.2965164;
            b2 = 0.57000 * b2 + w * 1.0526913;
            b0 + b1 + b2 + w * 0.1848
        })
        .collect();
    scale_to_rms_db(x, rms_dbfs)
}

/// Einpoliger Tiefpass, Koeffizient aus Grenzfrequenz.
fn one_pole_lp(x: &mut [f32], sr: u32, fc: f32) {
    let a = (-2.0 * PI * fc / sr as f32).exp();
    let mut y = 0.0f32;
    for v in x.iter_mut() {
        y = (1.0 - a) * *v + a * y;
        *v = y;
    }
}

/// Glatte Zufallshüllkurve im Bereich [lo, hi], Änderungsrate ~`rate_hz`.
fn random_envelope(n: usize, sr: u32, rate_hz: f32, lo: f32, hi: f32, rng: &mut Rng) -> Vec<f32> {
    let step = ((sr as f32 / rate_hz) as usize).max(1);
    let knots: Vec<f32> = (0..=n / step + 1)
        .map(|_| lo + (hi - lo) * rng.uniform())
        .collect();
    (0..n)
        .map(|i| {
            let k = i / step;
            let t = (i % step) as f32 / step as f32;
            let s = 0.5 - 0.5 * (PI * t).cos(); // Raised-Cosine-Interpolation
            knots[k] * (1.0 - s) + knots[k + 1] * s
        })
        .collect()
}

/// Windgeräusch: tieffrequent gefärbtes Rauschen mit langsamen Böen.
/// Energie liegt überwiegend unter ~300 Hz, mit Ausläufern ins Sprachband.
pub fn wind(sr: u32, secs: f64, rms_dbfs: f32, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let n = n_samples(sr, secs);
    let mut x: Vec<f32> = (0..n).map(|_| rng.bipolar()).collect();
    one_pole_lp(&mut x, sr, 120.0);
    one_pole_lp(&mut x, sr, 250.0);
    let gust = random_envelope(n, sr, 0.7, 0.2, 1.0, &mut rng);
    x.iter_mut().zip(&gust).for_each(|(v, g)| *v *= g);
    scale_to_rms_db(x, rms_dbfs)
}

/// Knackser: kurze, exponentiell abklingende Impulse (~1 ms) mit zufälligem
/// Abstand um `rate_hz` herum. `peak_dbfs` gibt die Spitzenamplitude an.
pub fn clicks(sr: u32, secs: f64, rate_hz: f32, peak_dbfs: f32, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let n = n_samples(sr, secs);
    let mut x = vec![0.0f32; n];
    let amp = db_to_lin(peak_dbfs);
    let decay = (-1.0 / (0.0003 * sr as f32)).exp();
    let len = (0.003 * sr as f32) as usize;
    let mean_gap = sr as f32 / rate_hz;
    let mut pos = (mean_gap * (0.5 + rng.uniform())) as usize;
    while pos < n {
        let sign = if rng.uniform() < 0.5 { -1.0 } else { 1.0 };
        let mut a = amp * sign * (0.6 + 0.4 * rng.uniform());
        for v in &mut x[pos..(pos + len).min(n)] {
            *v += a;
            a *= -decay; // alternierend → breitbandiger Klick
        }
        pos += (mean_gap * (0.5 + rng.uniform())) as usize;
    }
    x
}

/// Sprachähnliches Signal: harmonischer Klang mit F0-Bewegung, Formant-
/// Gewichtung (~500/1500/2500 Hz) und Silbenmodulation (~4 Hz) mit kurzen
/// Lücken. Kein echtes Sprachmodell – für Merkmals-VAD-Tests, nicht für Silero.
pub fn pseudo_speech(sr: u32, secs: f64, f0: f32, rms_dbfs: f32, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let n = n_samples(sr, secs);
    let syll = random_envelope(n, sr, 4.0, 0.0, 1.0, &mut rng);
    let f0_mod = random_envelope(n, sr, 2.0, 0.85, 1.15, &mut rng);
    let formants = [(500.0f32, 1.0f32), (1500.0, 0.6), (2500.0, 0.35)];
    let weight = |f: f32| -> f32 {
        formants
            .iter()
            .map(|(fc, g)| g / (1.0 + ((f - fc) / 250.0).powi(2)))
            .sum::<f32>()
            + 0.02
    };
    let mut phase = 0.0f32;
    let mut x = Vec::with_capacity(n);
    for i in 0..n {
        let f = f0 * f0_mod[i];
        phase += 2.0 * PI * f / sr as f32;
        if phase > 2.0 * PI * 1000.0 {
            phase -= 2.0 * PI * 1000.0;
        }
        let mut s = 0.0;
        let mut h = 1;
        while (h as f32) * f < 4000.0 {
            s += weight(h as f32 * f) * (h as f32 * phase).sin();
            h += 1;
        }
        // Silben: unter 0.3 stumm, darüber weich ansteigend
        let env = ((syll[i] - 0.3) / 0.7).clamp(0.0, 1.0);
        x.push(s * env * env);
    }
    scale_to_rms_db(x, rms_dbfs)
}

/// Addiert `b` auf `a` (Länge = max beider).
pub fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
    let n = a.len().max(b.len());
    (0..n)
        .map(|i| a.get(i).copied().unwrap_or(0.0) + b.get(i).copied().unwrap_or(0.0))
        .collect()
}

/// Bausteine für zusammengesetzte Testsignale.
#[derive(Clone, Debug)]
pub enum Part {
    Silence(f64),
    Speech {
        secs: f64,
        f0: f32,
        rms_dbfs: f32,
    },
    Noise {
        secs: f64,
        rms_dbfs: f32,
    },
    Wind {
        secs: f64,
        rms_dbfs: f32,
    },
    Clicks {
        secs: f64,
        rate_hz: f32,
        peak_dbfs: f32,
    },
}

/// Signal plus Ground Truth: Sprachsegmente als (Start, Ende) in Sekunden.
#[derive(Clone, Debug)]
pub struct Labeled {
    pub sr: u32,
    pub samples: Vec<f32>,
    pub speech: Vec<(f64, f64)>,
}

/// Hängt Teile aneinander und protokolliert, wo Sprache liegt.
pub struct Pattern {
    sr: u32,
    seed: u64,
    parts: Vec<Part>,
}

impl Pattern {
    pub fn new(sr: u32, seed: u64) -> Self {
        Self {
            sr,
            seed,
            parts: Vec::new(),
        }
    }

    pub fn then(mut self, p: Part) -> Self {
        self.parts.push(p);
        self
    }

    pub fn build(self) -> Labeled {
        let sr = self.sr;
        let mut out = Vec::new();
        let mut speech = Vec::new();
        for (i, p) in self.parts.into_iter().enumerate() {
            let seed = self.seed.wrapping_add(i as u64 * 7919);
            let start = out.len() as f64 / sr as f64;
            let chunk = match p {
                Part::Silence(s) => silence(sr, s),
                Part::Speech { secs, f0, rms_dbfs } => {
                    let c = pseudo_speech(sr, secs, f0, rms_dbfs, seed);
                    speech.push((start, start + c.len() as f64 / sr as f64));
                    c
                }
                Part::Noise { secs, rms_dbfs } => pink_noise(sr, secs, rms_dbfs, seed),
                Part::Wind { secs, rms_dbfs } => wind(sr, secs, rms_dbfs, seed),
                Part::Clicks {
                    secs,
                    rate_hz,
                    peak_dbfs,
                } => clicks(sr, secs, rate_hz, peak_dbfs, seed),
            };
            out.extend(chunk);
        }
        Labeled {
            sr,
            samples: out,
            speech,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 16_000;

    /// Energieanteil im Band [lo, hi) über naive DFT gemittelter Frames.
    fn band_fraction(x: &[f32], sr: u32, lo: f32, hi: f32) -> f32 {
        let n = 1024;
        let (mut band, mut total) = (0.0f64, 0.0f64);
        for frame in x.chunks_exact(n).step_by(4) {
            for k in 1..n / 2 {
                let f = k as f32 * sr as f32 / n as f32;
                let (mut re, mut im) = (0.0f64, 0.0f64);
                for (i, v) in frame.iter().enumerate() {
                    let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos(); // Hann
                    let ph = -2.0 * std::f64::consts::PI * (k * i) as f64 / n as f64;
                    re += (v * w) as f64 * ph.cos();
                    im += (v * w) as f64 * ph.sin();
                }
                let e = re * re + im * im;
                total += e;
                if f >= lo && f < hi {
                    band += e;
                }
            }
        }
        (band / total) as f32
    }

    #[test]
    fn deterministic_with_same_seed() {
        assert_eq!(wind(SR, 0.5, -30.0, 3), wind(SR, 0.5, -30.0, 3));
        assert_ne!(wind(SR, 0.5, -30.0, 3), wind(SR, 0.5, -30.0, 4));
        assert_eq!(
            pseudo_speech(SR, 0.5, 120.0, -20.0, 1),
            pseudo_speech(SR, 0.5, 120.0, -20.0, 1)
        );
    }

    #[test]
    fn lengths_and_levels() {
        let s = sine(SR, 1.0, 440.0, -12.0);
        assert_eq!(s.len(), 16_000);
        assert!((rms_db(&s) + 12.0).abs() < 0.01);
        for x in [
            white_noise(SR, 1.0, -30.0, 1),
            pink_noise(SR, 1.0, -30.0, 1),
            wind(SR, 1.0, -30.0, 1),
            pseudo_speech(SR, 1.0, 150.0, -30.0, 1),
        ] {
            assert_eq!(x.len(), 16_000);
            assert!((rms_db(&x) + 30.0).abs() < 0.01);
        }
        assert_eq!(rms_db(&silence(SR, 0.1)), f32::NEG_INFINITY);
    }

    #[test]
    fn wind_is_low_frequency() {
        let w = wind(SR, 2.0, -20.0, 5);
        assert!(band_fraction(&w, SR, 0.0, 300.0) > 0.8);
    }

    #[test]
    fn pseudo_speech_lives_in_speech_band() {
        let s = pseudo_speech(SR, 2.0, 130.0, -20.0, 5);
        assert!(band_fraction(&s, SR, 250.0, 4000.0) > 0.8);
    }

    #[test]
    fn clicks_are_sparse_and_peaky() {
        let c = clicks(SR, 2.0, 3.0, -6.0, 9);
        let p = peak(&c);
        assert!(p > db_to_lin(-6.0) * 0.55 && p <= db_to_lin(-6.0) * 1.01);
        // hoher Crest-Faktor: Spitze weit über RMS
        assert!(20.0 * p.log10() - rms_db(&c) > 20.0);
        let nonzero = c.iter().filter(|v| v.abs() > 1e-4).count();
        assert!(nonzero < c.len() / 20);
    }

    #[test]
    fn pattern_labels_match_layout() {
        let l = Pattern::new(SR, 42)
            .then(Part::Silence(0.5))
            .then(Part::Speech {
                secs: 1.0,
                f0: 120.0,
                rms_dbfs: -20.0,
            })
            .then(Part::Wind {
                secs: 0.5,
                rms_dbfs: -30.0,
            })
            .then(Part::Speech {
                secs: 0.75,
                f0: 200.0,
                rms_dbfs: -22.0,
            })
            .then(Part::Clicks {
                secs: 0.25,
                rate_hz: 8.0,
                peak_dbfs: -3.0,
            })
            .build();
        assert_eq!(l.samples.len(), (3.0 * SR as f64) as usize);
        assert_eq!(l.speech.len(), 2);
        assert!((l.speech[0].0 - 0.5).abs() < 1e-9 && (l.speech[0].1 - 1.5).abs() < 1e-9);
        assert!((l.speech[1].0 - 2.0).abs() < 1e-9 && (l.speech[1].1 - 2.75).abs() < 1e-9);
    }

    #[test]
    fn mix_pads_shorter_signal() {
        let m = mix(&[1.0, 1.0, 1.0], &[0.5]);
        assert_eq!(m, vec![1.5, 1.0, 1.0]);
    }
}
