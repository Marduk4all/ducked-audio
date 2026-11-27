//! Silero VAD v5 (16 kHz) – eigene Implementierung in reinem Rust, ohne Abhängigkeiten.
//!
//! Netzaufbau (aus dem ONNX-Graphen übernommen, siehe `tools/silero-ref`):
//!
//! ```text
//! Eingang: 64 Kontext-Samples + 512 neue Samples = 576
//! STFT:    Reflect-Padding rechts um 64 → 640; Faltung mit 258 Basisfiltern
//!          (Kernel 256, Hop 128) → 4 Zeitschritte; Betrag aus Real-/Imaginärteil → 129 × 4
//! Encoder: 4 × [Conv1d (Kernel 3, Padding 1) + ReLU]
//!          129→128 (Stride 1), 128→64 (2), 64→64 (2), 64→128 (1)  → 128 × 1
//! Decoder: LSTM-Zelle (128), ReLU, Linear 128→1, Sigmoid
//! Zustand: h und c der LSTM-Zelle (je 128), zwischen Frames mitgeführt
//! ```
//!
//! Die Gewichte (MIT-Lizenz, `licenses/silero-vad-LICENSE.txt`) sind ins Binary
//! eingebettet. Abgleich gegen die Referenz (tract) per Test-Fixture.

pub const SAMPLE_RATE: u32 = 16_000;
/// Neue Samples pro Frame (32 ms).
pub const FRAME: usize = 512;
const CONTEXT: usize = 64;
const INPUT: usize = CONTEXT + FRAME; // 576
const PADDED: usize = INPUT + 64; // 640
const N_FFT: usize = 256;
const HOP: usize = 128;
const BINS: usize = 129;
const STEPS: usize = (PADDED - N_FFT) / HOP + 1; // 4
const HIDDEN: usize = 128;

/// Gewichte im eigenen Format (erzeugt mit `silero-ref export`).
pub static EMBEDDED_WEIGHTS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/models/silero_vad_v5_16k.bin"
));

#[derive(Debug, thiserror::Error)]
pub enum VadError {
    #[error("Gewichtsdatei: {0}")]
    Weights(String),
}

/// 1D-Faltung mit Kernel 3 und Padding 1, danach ReLU.
struct Conv {
    w: Vec<f32>, // [out][in][3]
    b: Vec<f32>,
    cin: usize,
    cout: usize,
    stride: usize,
}

impl Conv {
    fn out_len(&self, lin: usize) -> usize {
        (lin + 2 - 3) / self.stride + 1
    }

    /// `x`: [cin][lin] → [cout][lout]
    fn forward_relu(&self, x: &[f32], lin: usize) -> (Vec<f32>, usize) {
        let lout = self.out_len(lin);
        let mut y = vec![0.0f32; self.cout * lout];
        for o in 0..self.cout {
            let wo = &self.w[o * self.cin * 3..(o + 1) * self.cin * 3];
            for t in 0..lout {
                let mut acc = self.b[o];
                for k in 0..3 {
                    // Eingangsposition mit Padding 1
                    let pos = (t * self.stride + k) as isize - 1;
                    if pos < 0 || pos as usize >= lin {
                        continue;
                    }
                    let pos = pos as usize;
                    for (i, wik) in wo.as_chunks::<3>().0.iter().enumerate() {
                        acc += wik[k] * x[i * lin + pos];
                    }
                }
                y[o * lout + t] = acc.max(0.0);
            }
        }
        (y, lout)
    }
}

struct Weights {
    basis: Vec<f32>, // [258][256]
    enc: [Conv; 4],
    w_ih: Vec<f32>, // [512][128], Gates i, f, g, o
    b_ih: Vec<f32>,
    w_hh: Vec<f32>,
    b_hh: Vec<f32>,
    dec_w: Vec<f32>, // [128]
    dec_b: f32,
}

/// Liest das `SVAD`-Format: Magic, Version, Anzahl, dann je Tensor
/// Name (u16-Länge + UTF-8), Dimensionen (u8 + u32…), Daten (f32 LE).
fn parse(bytes: &[u8]) -> Result<Weights, VadError> {
    let err = |m: &str| VadError::Weights(m.to_string());
    let mut pos = 0usize;
    let mut take = |n: usize| -> Result<&[u8], VadError> {
        let s = bytes
            .get(pos..pos + n)
            .ok_or_else(|| err("Datei zu kurz"))?;
        pos += n;
        Ok(s)
    };
    if take(4)? != b"SVAD" {
        return Err(err("falsche Kennung"));
    }
    let u32le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    if u32le(take(4)?) != 1 {
        return Err(err("unbekannte Version"));
    }
    let count = u32le(take(4)?) as usize;
    let mut tensors = std::collections::HashMap::new();
    for _ in 0..count {
        let nlen = u16::from_le_bytes(take(2)?.try_into().expect("2 Bytes")) as usize;
        let name = String::from_utf8(take(nlen)?.to_vec()).map_err(|_| err("Name kein UTF-8"))?;
        let ndim = take(1)?[0] as usize;
        let dims: Vec<usize> = (0..ndim)
            .map(|_| take(4).map(|b| u32le(b) as usize))
            .collect::<Result<_, _>>()?;
        let n: usize = dims.iter().product();
        let data: Vec<f32> = take(n * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        tensors.insert(name, (dims, data));
    }
    let mut get = |name: &str, dims: &[usize]| -> Result<Vec<f32>, VadError> {
        let (d, v) = tensors
            .remove(name)
            .ok_or_else(|| VadError::Weights(format!("Tensor {name} fehlt")))?;
        if d != dims {
            return Err(VadError::Weights(format!(
                "{name}: Form {d:?} statt {dims:?}"
            )));
        }
        Ok(v)
    };
    let mut conv = |i: usize, cin: usize, cout: usize, stride: usize| -> Result<Conv, VadError> {
        Ok(Conv {
            w: get(&format!("enc{i}.w"), &[cout, cin, 3])?,
            b: get(&format!("enc{i}.b"), &[cout])?,
            cin,
            cout,
            stride,
        })
    };
    let enc = [
        conv(0, BINS, 128, 1)?,
        conv(1, 128, 64, 2)?,
        conv(2, 64, 64, 2)?,
        conv(3, 64, HIDDEN, 1)?,
    ];
    Ok(Weights {
        basis: get("stft.basis", &[2 * BINS, N_FFT])?,
        enc,
        w_ih: get("lstm.w_ih", &[4 * HIDDEN, HIDDEN])?,
        b_ih: get("lstm.b_ih", &[4 * HIDDEN])?,
        w_hh: get("lstm.w_hh", &[4 * HIDDEN, HIDDEN])?,
        b_hh: get("lstm.b_hh", &[4 * HIDDEN])?,
        dec_w: get("dec.w", &[HIDDEN])?,
        dec_b: get("dec.b", &[1])?[0],
    })
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // 8 Teilsummen → vom Compiler vektorisierbar
    let mut acc = [0.0f32; 8];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in ca.iter().zip(cb) {
        for j in 0..8 {
            acc[j] += x[j] * y[j];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    s
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub struct SileroVad {
    w: Weights,
    h: [f32; HIDDEN],
    c: [f32; HIDDEN],
    context: [f32; CONTEXT],
}

impl SileroVad {
    /// Lädt die eingebetteten Gewichte (Normalfall).
    pub fn embedded() -> Result<Self, VadError> {
        Self::from_bytes(EMBEDDED_WEIGHTS)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VadError> {
        Ok(Self {
            w: parse(bytes)?,
            h: [0.0; HIDDEN],
            c: [0.0; HIDDEN],
            context: [0.0; CONTEXT],
        })
    }

    /// Setzt den rekurrenten Zustand zurück (neue Datei).
    pub fn reset(&mut self) {
        self.h = [0.0; HIDDEN];
        self.c = [0.0; HIDDEN];
        self.context = [0.0; CONTEXT];
    }

    /// Aktueller LSTM-Zustand (h, dann c) – für Tests und Vergleiche.
    pub fn state(&self) -> Vec<f32> {
        self.h.iter().chain(&self.c).copied().collect()
    }

    /// Verarbeitet genau einen Frame mit 512 Samples und liefert die Sprachwahrscheinlichkeit.
    pub fn process_frame(&mut self, frame: &[f32]) -> f32 {
        assert_eq!(frame.len(), FRAME, "Frame muss {FRAME} Samples haben");
        let w = &self.w;

        // Eingang mit Kontext, rechts reflektierend aufgefüllt.
        let mut x = [0.0f32; PADDED];
        x[..CONTEXT].copy_from_slice(&self.context);
        x[CONTEXT..INPUT].copy_from_slice(frame);
        for i in 0..PADDED - INPUT {
            x[INPUT + i] = x[INPUT - 2 - i];
        }

        // STFT-Betrag: [129][4]
        let mut mag = vec![0.0f32; BINS * STEPS];
        for t in 0..STEPS {
            let seg = &x[t * HOP..t * HOP + N_FFT];
            for f in 0..BINS {
                let re = dot(&w.basis[f * N_FFT..(f + 1) * N_FFT], seg);
                let im = dot(&w.basis[(f + BINS) * N_FFT..(f + BINS + 1) * N_FFT], seg);
                mag[f * STEPS + t] = (re * re + im * im).sqrt();
            }
        }

        // Encoder
        let (mut y, mut len) = (mag, STEPS);
        for conv in &w.enc {
            (y, len) = conv.forward_relu(&y, len);
        }
        debug_assert_eq!(len, 1);
        let inp = &y[..HIDDEN];

        // LSTM-Zelle
        let mut gates = [0.0f32; 4 * HIDDEN];
        for (n, g) in gates.iter_mut().enumerate() {
            let row = n * HIDDEN..(n + 1) * HIDDEN;
            *g =
                dot(&w.w_ih[row.clone()], inp) + w.b_ih[n] + dot(&w.w_hh[row], &self.h) + w.b_hh[n];
        }
        let mut out = w.dec_b;
        for j in 0..HIDDEN {
            let i = sigmoid(gates[j]);
            let f = sigmoid(gates[HIDDEN + j]);
            let g = gates[2 * HIDDEN + j].tanh();
            let o = sigmoid(gates[3 * HIDDEN + j]);
            self.c[j] = f * self.c[j] + i * g;
            self.h[j] = o * self.c[j].tanh();
            out += w.dec_w[j] * self.h[j].max(0.0);
        }

        self.context.copy_from_slice(&frame[FRAME - CONTEXT..]);
        sigmoid(out)
    }

    /// Verarbeitet ein ganzes Signal (16 kHz Mono) ab frischem Zustand. Der letzte
    /// Frame wird mit Nullen aufgefüllt. Ergebnis: eine Wahrscheinlichkeit pro 32-ms-Frame.
    pub fn process(&mut self, samples: &[f32]) -> Vec<f32> {
        self.reset();
        let mut frame = [0.0f32; FRAME];
        samples
            .chunks(FRAME)
            .map(|chunk| {
                frame[..chunk.len()].copy_from_slice(chunk);
                frame[chunk.len()..].fill(0.0);
                self.process_frame(&frame)
            })
            .collect()
    }
}

/// Festes Testsignal für den Abgleich mit der Referenz (`silero-ref reference`).
/// Nicht ändern, sonst muss die Fixture neu erzeugt werden.
#[cfg(any(test, feature = "testsignals"))]
pub fn reference_signal() -> Vec<f32> {
    use crate::testsignals::{self as ts, Part, Pattern};
    let sr = SAMPLE_RATE;
    let base = Pattern::new(sr, 2024)
        .then(Part::Silence(0.5))
        .then(Part::Speech {
            secs: 3.0,
            f0: 120.0,
            rms_dbfs: -20.0,
        })
        .then(Part::Noise {
            secs: 2.0,
            rms_dbfs: -30.0,
        })
        .then(Part::Speech {
            secs: 3.0,
            f0: 210.0,
            rms_dbfs: -14.0,
        })
        .then(Part::Wind {
            secs: 2.0,
            rms_dbfs: -18.0,
        })
        .then(Part::Clicks {
            secs: 2.0,
            rate_hz: 6.0,
            peak_dbfs: -3.0,
        })
        .then(Part::Silence(0.5))
        .build()
        .samples;
    let n = base.len();
    // Breitbandiger Anteil, damit alle Filter und Zustände angeregt werden.
    ts::mix(&base, &ts::white_noise(sr, n as f64 / sr as f64, -45.0, 7))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;

    /// Referenz aus tract (`silero-ref reference`): Anzahl Frames, Wahrscheinlichkeiten, Endzustand.
    static FIXTURE: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/silero_reference.bin"
    ));

    #[test]
    fn matches_reference_implementation() {
        let f: Vec<f32> = FIXTURE[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let n = u32::from_le_bytes(FIXTURE[..4].try_into().unwrap()) as usize;
        let (ref_p, ref_state) = f.split_at(n);

        let mut vad = SileroVad::embedded().unwrap();
        let p = vad.process(&reference_signal());
        assert_eq!(p.len(), n);
        let max_p = p
            .iter()
            .zip(ref_p)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        // Der Zellzustand c ist unbeschränkt (hier bis ~57) und summiert über
        // hunderte Schritte f32-Rundung auf → relativer Fehler statt absolut.
        let max_s = vad
            .state()
            .iter()
            .zip(ref_state)
            .map(|(a, b)| (a - b).abs() / b.abs().max(1.0))
            .fold(0.0f32, f32::max);
        assert!(max_p <= 1e-5, "Wahrscheinlichkeit weicht um {max_p:e} ab");
        assert!(max_s <= 1e-5, "Zustand weicht relativ um {max_s:e} ab");
    }

    #[test]
    fn stays_quiet_on_noise() {
        let mut vad = SileroVad::embedded().unwrap();
        let sr = SAMPLE_RATE;
        for x in [
            ts::silence(sr, 2.0),
            ts::wind(sr, 3.0, -15.0, 1),
            ts::clicks(sr, 3.0, 10.0, -3.0, 2),
        ] {
            let p = vad.process(&x);
            assert_eq!(p.len(), x.len().div_ceil(FRAME));
            assert!(
                p.iter().all(|v| *v < 0.5),
                "Fehlauslösung: max {}",
                p.iter().cloned().fold(0.0, f32::max)
            );
        }
    }

    #[test]
    fn partial_last_frame_is_padded() {
        let mut vad = SileroVad::embedded().unwrap();
        assert_eq!(vad.process(&vec![0.0; FRAME * 3 + 10]).len(), 4);
    }

    #[test]
    fn process_resets_state() {
        let mut vad = SileroVad::embedded().unwrap();
        let x = ts::pink_noise(SAMPLE_RATE, 1.0, -30.0, 5);
        assert_eq!(vad.process(&x), vad.process(&x));
    }

    #[test]
    fn rejects_broken_weights() {
        assert!(SileroVad::from_bytes(b"XXXX").is_err());
        assert!(SileroVad::from_bytes(&EMBEDDED_WEIGHTS[..EMBEDDED_WEIGHTS.len() / 2]).is_err());
    }
}
