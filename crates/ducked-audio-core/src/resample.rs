//! Samplerate-Wandlung (offline, ganze Datei) mit rubato (FFT-Resampler).

use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};

use crate::audio::AudioBuf;

#[derive(Debug, thiserror::Error)]
pub enum ResampleError {
    #[error("Resampling {from} → {to} Hz: {msg}")]
    Rubato { from: u32, to: u32, msg: String },
}

/// Wandelt `buf` auf `target_sr`. Gleiche Rate → Kopie ohne Bearbeitung.
/// Die Ausgabelänge entspricht `round(frames * target/source)`; die
/// Resampler-Latenz wird von rubato herausgerechnet.
pub fn resample(buf: &AudioBuf, target_sr: u32) -> Result<AudioBuf, ResampleError> {
    if buf.sr == target_sr {
        return Ok(buf.clone());
    }
    let err = |e: &dyn std::fmt::Display| ResampleError::Rubato {
        from: buf.sr,
        to: target_sr,
        msg: e.to_string(),
    };
    let nch = buf.num_channels();
    let frames = buf.frames();
    let mut rs = Fft::<f32>::new(
        buf.sr as usize,
        target_sr as usize,
        1024,
        nch,
        FixedSync::Both,
    )
    .map_err(|e| err(&e))?;
    let input = SequentialSliceOfVecs::new(&buf.channels, nch, frames).map_err(|e| err(&e))?;
    let out = rs.process_all(&input, frames, None).map_err(|e| err(&e))?;

    let expected = (frames as f64 * target_sr as f64 / buf.sr as f64).round() as usize;
    let data = out.take_data(); // interleaved
    let got = data.len() / nch;
    let mut channels = vec![Vec::with_capacity(expected); nch];
    for frame in data.chunks_exact(nch).take(expected) {
        for (c, v) in channels.iter_mut().zip(frame) {
            c.push(*v);
        }
    }
    let mut res = AudioBuf::new(target_sr, channels);
    if got < expected {
        res.resize(expected);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;

    /// Frequenzschätzung über Nulldurchgänge (Mitte des Signals, Ränder ignoriert).
    fn zero_cross_freq(x: &[f32], sr: u32) -> f32 {
        let mid = &x[x.len() / 4..3 * x.len() / 4];
        let crossings = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        crossings as f32 * sr as f32 / mid.len() as f32
    }

    #[test]
    fn identity_when_rates_match() {
        let b = AudioBuf::mono(48_000, ts::sine(48_000, 0.1, 1000.0, -6.0));
        assert_eq!(resample(&b, 48_000).unwrap(), b);
    }

    #[test]
    fn common_rate_pairs_keep_length_pitch_and_level() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (48_000, 16_000),
            (22_050, 48_000),
        ] {
            let src = AudioBuf::new(
                from,
                vec![
                    ts::sine(from, 2.0, 1000.0, -12.0),
                    ts::sine(from, 2.0, 440.0, -12.0),
                ],
            );
            let out = resample(&src, to).unwrap();
            assert_eq!(out.sr, to);
            assert_eq!(out.num_channels(), 2);
            let expected = (src.frames() as f64 * to as f64 / from as f64).round() as usize;
            assert_eq!(out.frames(), expected, "{from}→{to}");
            for (ch, f) in [(0, 1000.0), (1, 440.0)] {
                let fe = zero_cross_freq(&out.channels[ch], to);
                assert!((fe - f).abs() < 2.0, "{from}→{to}: {fe} Hz statt {f}");
                let mid = &out.channels[ch][out.frames() / 4..3 * out.frames() / 4];
                assert!(
                    (ts::rms_db(mid) + 12.0).abs() < 0.1,
                    "{from}→{to}: Pegel {}",
                    ts::rms_db(mid)
                );
            }
        }
    }

    #[test]
    fn no_time_shift() {
        // Ein Klick bei 0,5 s muss nach dem Resampling ebenfalls bei 0,5 s liegen.
        let mut x = vec![0.0f32; 44_100];
        x[22_050] = 1.0;
        let out = resample(&AudioBuf::mono(44_100, x), 48_000).unwrap();
        let pos = out.channels[0]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap()
            .0;
        assert!(
            (pos as i64 - 24_000).abs() <= 1,
            "Klick bei Sample {pos} statt 24000"
        );
    }
}
