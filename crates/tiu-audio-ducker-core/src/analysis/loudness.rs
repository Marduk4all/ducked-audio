//! Lautheitsmessung nach ITU-R BS.1770-4 / EBU R128 – eigene Implementierung.
//!
//! - K-Filter (High-Shelf + RLB-Hochpass) mit Koeffizienten für jede Samplerate
//! - Energie je 100-ms-Teilblock; Momentary = 400 ms (4 Teilblöcke, 75 % Überlappung),
//!   Short-Term = 3 s
//! - Integrated mit absolutem (−70 LUFS) und relativem (−10 LU) Gate
//! - Kanalgewicht 1 für Mono, L und R (Surround wird nicht unterstützt)
//! - True Peak über 4-fach-Oversampling (`dsp::PeakOversampler`)
//!
//! Abgeglichen mit dem Crate `ebur128` über das Entwicklerwerkzeug `tools/loudness-ref`.

use crate::audio::AudioBuf;
use crate::dsp::{PeakOversampler, lin_to_db};

const ABS_GATE_LUFS: f64 = -70.0;
const REL_GATE_LU: f64 = -10.0;

/// Biquad (Direktform I) in f64.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    fn run(&self, x: &mut [f64]) {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in x.iter_mut() {
            let x0 = *v;
            let y0 =
                self.b[0] * x0 + self.b[1] * x1 + self.b[2] * x2 - self.a[0] * y1 - self.a[1] * y2;
            (x2, x1, y2, y1) = (x1, x0, y1, y0);
            *v = y0;
        }
    }
}

/// K-Filter-Stufen nach BS.1770 für beliebige Sampleraten (Formeln wie libebur128).
fn k_filter(sr: u32) -> [Biquad; 2] {
    let fs = sr as f64;
    // Stufe 1: High-Shelf (Kopfmodell)
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    // Stufe 2: RLB-Hochpass
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    [shelf, hp]
}

fn energy_to_lufs(e: f64) -> f64 {
    if e <= 0.0 {
        f64::NEG_INFINITY
    } else {
        -0.691 + 10.0 * e.log10()
    }
}

/// Lautheitsverlauf einer Datei: gewichtete K-Energie je 100-ms-Teilblock.
#[derive(Clone, Debug)]
pub struct Loudness {
    /// Teilblockdauer in Sekunden (100 ms, bezogen auf die tatsächliche Samplezahl).
    pub step: f64,
    /// Summe der kanalgewichteten mittleren K-Energie je Teilblock.
    sub: Vec<f64>,
}

impl Loudness {
    /// Misst ein Mono- oder Stereosignal.
    pub fn measure(buf: &AudioBuf) -> Self {
        let n100 = ((buf.sr + 5) / 10) as usize; // wie libebur128
        let filters = k_filter(buf.sr);
        let nsub = buf.frames() / n100;
        let mut sub = vec![0.0f64; nsub];
        for ch in &buf.channels {
            let mut x: Vec<f64> = ch.iter().map(|v| *v as f64).collect();
            for f in &filters {
                f.run(&mut x);
            }
            for (k, s) in sub.iter_mut().enumerate() {
                let blk = &x[k * n100..(k + 1) * n100];
                *s += blk.iter().map(|v| v * v).sum::<f64>() / n100 as f64;
            }
        }
        Self {
            step: n100 as f64 / buf.sr as f64,
            sub,
        }
    }

    /// Energie eines Fensters aus `len` Teilblöcken, das bei Teilblock `end` (exklusiv) endet.
    fn window(&self, end: usize, len: usize) -> f64 {
        self.sub[end - len..end].iter().sum::<f64>() / len as f64
    }

    /// Momentary-Lautheit (400 ms) alle 100 ms; Eintrag `j` endet bei `(j+4)·100 ms`.
    pub fn momentary(&self) -> Vec<f64> {
        (4..=self.sub.len())
            .map(|e| energy_to_lufs(self.window(e, 4)))
            .collect()
    }

    /// Short-Term-Lautheit (3 s) alle 100 ms; Eintrag `j` endet bei `(j+30)·100 ms`.
    pub fn short_term(&self) -> Vec<f64> {
        (30..=self.sub.len())
            .map(|e| energy_to_lufs(self.window(e, 30)))
            .collect()
    }

    /// Integrierte Lautheit (gegatet) über die ganze Datei. `None`, wenn alles unter −70 LUFS liegt.
    pub fn integrated(&self) -> Option<f64> {
        self.integrated_where(|_, _| true)
    }

    /// Integrierte Lautheit nur über 400-ms-Blöcke, für die `include(start, end)` (Sekunden)
    /// zutrifft – z. B. sprachgegatete Lautheit oder Lautheit eines Abschnitts.
    pub fn integrated_where(&self, include: impl Fn(f64, f64) -> bool) -> Option<f64> {
        let blocks: Vec<f64> = (4..=self.sub.len())
            .filter(|&e| include((e - 4) as f64 * self.step, e as f64 * self.step))
            .map(|e| self.window(e, 4))
            .filter(|&en| energy_to_lufs(en) > ABS_GATE_LUFS)
            .collect();
        if blocks.is_empty() {
            return None;
        }
        let rel = energy_to_lufs(blocks.iter().sum::<f64>() / blocks.len() as f64) + REL_GATE_LU;
        let gated: Vec<f64> = blocks
            .into_iter()
            .filter(|&en| energy_to_lufs(en) > rel)
            .collect();
        Some(energy_to_lufs(
            gated.iter().sum::<f64>() / gated.len() as f64,
        ))
    }

    /// Integrierte Lautheit im Zeitbereich `[t0, t1]` (Blöcke vollständig darin).
    pub fn integrated_range(&self, t0: f64, t1: f64) -> Option<f64> {
        let eps = 1e-9;
        self.integrated_where(|a, b| a >= t0 - eps && b <= t1 + eps)
    }
}

/// True Peak in dBTP (4-fach-Oversampling, Maximum über alle Kanäle).
pub fn true_peak_dbtp(buf: &AudioBuf) -> f64 {
    let mut peak = 0f32;
    for ch in &buf.channels {
        let mut os = PeakOversampler::new(4, 16);
        for &x in ch {
            peak = peak.max(os.push_peak(x)).max(x.abs());
        }
        for _ in 0..16 {
            peak = peak.max(os.push_peak(0.0)); // Nachlauf: letzte Intervalle prüfen
        }
    }
    lin_to_db(peak as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;
    use std::f64::consts::PI;

    /// Stereo-Sinus 1 kHz mit Spitzenpegel `dbfs` (EBU-Tech-3341-Konvention).
    fn sine_stereo(sr: u32, secs: f64, dbfs: f64) -> Vec<f32> {
        let a = 10f64.powf(dbfs / 20.0);
        (0..(secs * sr as f64) as usize)
            .map(|i| (a * (2.0 * PI * 1000.0 * i as f64 / sr as f64).sin()) as f32)
            .collect()
    }

    fn stereo(x: Vec<f32>, sr: u32) -> AudioBuf {
        AudioBuf::new(sr, vec![x.clone(), x])
    }

    #[test]
    fn ebu3341_case1_and_2_sine_levels() {
        for sr in [48_000, 44_100, 96_000] {
            for lvl in [-23.0, -33.0] {
                let l = Loudness::measure(&stereo(sine_stereo(sr, 20.0, lvl), sr));
                let i = l.integrated().unwrap();
                assert!((i - lvl).abs() < 0.1, "{sr} Hz, {lvl}: {i:.3}");
            }
        }
    }

    #[test]
    fn ebu3341_case3_and_4_gating() {
        let sr = 48_000;
        let mut x = sine_stereo(sr, 10.0, -36.0);
        x.extend(sine_stereo(sr, 60.0, -23.0));
        x.extend(sine_stereo(sr, 10.0, -36.0));
        let i = Loudness::measure(&stereo(x, sr)).integrated().unwrap();
        assert!((i + 23.0).abs() < 0.1, "Fall 3: {i:.3}");

        let mut x = sine_stereo(sr, 10.0, -72.0);
        x.extend(sine_stereo(sr, 10.0, -36.0));
        x.extend(sine_stereo(sr, 60.0, -23.0));
        x.extend(sine_stereo(sr, 10.0, -36.0));
        x.extend(sine_stereo(sr, 10.0, -72.0));
        let i = Loudness::measure(&stereo(x, sr)).integrated().unwrap();
        assert!((i + 23.0).abs() < 0.1, "Fall 4: {i:.3}");
    }

    #[test]
    fn momentary_and_short_term_of_steady_tone() {
        let sr = 48_000;
        let l = Loudness::measure(&stereo(sine_stereo(sr, 10.0, -20.0), sr));
        let m = l.momentary();
        let s = l.short_term();
        assert_eq!(m.len(), 100 - 3);
        assert_eq!(s.len(), 100 - 29);
        assert!(m.iter().skip(2).all(|v| (v + 20.0).abs() < 0.1));
        assert!(s.iter().all(|v| (v + 20.0).abs() < 0.1));
    }

    #[test]
    fn mono_counts_one_channel() {
        // Mono hat 3 dB weniger Lautheit als dasselbe Signal auf beiden Kanälen.
        let sr = 48_000;
        let x = sine_stereo(sr, 10.0, -20.0);
        let mono = Loudness::measure(&AudioBuf::mono(sr, x.clone()))
            .integrated()
            .unwrap();
        let st = Loudness::measure(&stereo(x, sr)).integrated().unwrap();
        assert!((st - mono - 3.01).abs() < 0.02, "{st} vs {mono}");
    }

    #[test]
    fn silence_has_no_integrated_loudness() {
        let l = Loudness::measure(&AudioBuf::silent(48_000, 2, 48_000 * 3));
        assert_eq!(l.integrated(), None);
    }

    #[test]
    fn range_and_where_select_blocks() {
        let sr = 48_000;
        let mut x = sine_stereo(sr, 5.0, -30.0);
        x.extend(sine_stereo(sr, 5.0, -15.0));
        let l = Loudness::measure(&stereo(x, sr));
        let a = l.integrated_range(0.0, 5.0).unwrap();
        let b = l.integrated_range(5.0, 10.0).unwrap();
        assert!((a + 30.0).abs() < 0.1 && (b + 15.0).abs() < 0.1, "{a} {b}");
        assert_eq!(l.integrated_range(20.0, 30.0), None);
    }

    #[test]
    fn true_peak_finds_intersample_peak() {
        // fs/4 mit 45° Phase: Samples bei −3 dBFS, echter Spitzenwert 0 dBTP.
        let x: Vec<f32> = (0..48_000)
            .map(|i| (2.0 * PI * 0.25 * i as f64 + PI / 4.0).sin() as f32)
            .collect();
        let b = AudioBuf::mono(48_000, x);
        assert!((20.0 * (b.peak() as f64).log10() + 3.01).abs() < 0.01);
        let tp = true_peak_dbtp(&b);
        assert!(tp.abs() < 0.1, "{tp}");
    }

    #[test]
    fn pink_noise_level_is_plausible() {
        // Rosa Rauschen −20 dBFS RMS: K-Gewichtung hebt Höhen leicht an, senkt Bässe ab.
        let sr = 48_000;
        let n = ts::pink_noise(sr, 10.0, -20.0, 1);
        let i = Loudness::measure(&AudioBuf::mono(sr, n))
            .integrated()
            .unwrap();
        assert!(i > -24.0 && i < -18.0, "{i}");
    }
}
