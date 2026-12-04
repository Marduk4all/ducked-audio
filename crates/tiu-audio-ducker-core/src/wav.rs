//! WAV lesen und schreiben – eigene Implementierung ohne Abhängigkeiten.
//!
//! Lesen: RIFF, RF64 und BW64; PCM 8/16/24/32 Bit Integer, 32/64 Bit Float;
//! `WAVE_FORMAT_EXTENSIBLE`; unbekannte Chunks werden übersprungen.
//! Schreiben: 16 Bit (optional mit TPDF-Dither), 24 Bit Integer, 32 Bit Float.
//! Dateien über 4 GB werden automatisch als RF64 (EBU Tech 3306) geschrieben:
//! Der Header enthält dafür einen `JUNK`-Platzhalter, der bei Bedarf zu `ds64` wird.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::audio::AudioBuf;

#[derive(Debug, thiserror::Error)]
pub enum WavError {
    #[error("Datei: {0}")]
    Io(#[from] io::Error),
    #[error("ungültige WAV-Datei: {0}")]
    Format(String),
    #[error("nicht unterstütztes Format: {0}")]
    Unsupported(String),
}

fn bad(msg: impl Into<String>) -> WavError {
    WavError::Format(msg.into())
}

/// Ausgabeformat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    Int16,
    Int24,
    Float32,
}

/// Format einer gelesenen Datei (zur Information / als Default fürs Schreiben).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFormat {
    pub bits: u16,
    pub float: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct WriteOptions {
    pub format: SampleFormat,
    /// TPDF-Dither (±1 LSB) bei Integer-Formaten. Bei 16 Bit empfohlen.
    pub dither: bool,
    /// Seed für reproduzierbaren Dither.
    pub seed: u64,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            format: SampleFormat::Int24,
            dither: false,
            seed: 0x5EED,
        }
    }
}

impl WriteOptions {
    pub fn int16_dithered() -> Self {
        Self {
            format: SampleFormat::Int16,
            dither: true,
            ..Self::default()
        }
    }
}

/// Ergebnis eines Schreibvorgangs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// Anzahl Samples, die auf den Wertebereich begrenzt werden mussten.
    pub clipped: usize,
    /// Datei wurde als RF64 geschrieben (> 4 GB).
    pub rf64: bool,
}

const TAG_PCM: u16 = 1;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xFFFE;

// ------------------------------------------------------------------ Lesen

fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().expect("8 Bytes"))
}

struct Fmt {
    channels: usize,
    sr: u32,
    bits: u16,
    float: bool,
}

fn parse_fmt(b: &[u8]) -> Result<Fmt, WavError> {
    if b.len() < 16 {
        return Err(bad("fmt-Chunk zu kurz"));
    }
    let mut tag = u16le(&b[0..]);
    let channels = u16le(&b[2..]) as usize;
    let sr = u32le(&b[4..]);
    let block_align = u16le(&b[12..]) as usize;
    let bits = u16le(&b[14..]);
    if tag == TAG_EXTENSIBLE {
        // cbSize(2) validBits(2) channelMask(4) SubFormat-GUID(16): die ersten 2 Bytes = Format-Tag
        if b.len() < 40 {
            return Err(bad("WAVE_FORMAT_EXTENSIBLE zu kurz"));
        }
        tag = u16le(&b[24..]);
    }
    let float = match (tag, bits) {
        (TAG_PCM, 8 | 16 | 24 | 32) => false,
        (TAG_FLOAT, 32 | 64) => true,
        _ => {
            return Err(WavError::Unsupported(format!(
                "Format-Tag {tag} mit {bits} Bit"
            )));
        }
    };
    if channels == 0 || sr == 0 {
        return Err(bad("0 Kanäle oder Samplerate 0"));
    }
    if block_align != channels * bits as usize / 8 {
        return Err(bad("blockAlign passt nicht zu Kanälen und Bittiefe"));
    }
    Ok(Fmt {
        channels,
        sr,
        bits,
        float,
    })
}

/// Wandelt einen Block Rohdaten (ganze Frames) in Samples und hängt sie an.
fn decode_into(raw: &[u8], fmt: &Fmt, channels: &mut [Vec<f32>]) {
    let bps = fmt.bits as usize / 8;
    let mut ch = 0;
    for s in raw.chunks_exact(bps) {
        let v = match (fmt.float, fmt.bits) {
            (true, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            (true, _) => f64::from_le_bytes(s.try_into().expect("8 Bytes")) as f32,
            (false, 8) => (s[0] as f32 - 128.0) / 128.0,
            (false, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32_768.0,
            (false, 24) => {
                let i = i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8; // Vorzeichen erweitern
                (i as f64 / 8_388_608.0) as f32
            }
            (false, _) => {
                (i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 2_147_483_648.0) as f32
            }
        };
        channels[ch].push(v);
        ch = (ch + 1) % fmt.channels;
    }
}

pub fn read(path: impl AsRef<Path>) -> Result<(AudioBuf, SourceFormat), WavError> {
    let file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut r = BufReader::with_capacity(1 << 16, file);

    let mut hdr = [0u8; 12];
    r.read_exact(&mut hdr).map_err(|_| bad("Datei zu kurz"))?;
    let rf64 = match &hdr[0..4] {
        b"RIFF" => false,
        b"RF64" | b"BW64" => true,
        _ => return Err(bad("keine RIFF/RF64-Kennung")),
    };
    if &hdr[8..12] != b"WAVE" {
        return Err(bad("keine WAVE-Kennung"));
    }

    let mut pos: u64 = 12;
    let mut fmt: Option<Fmt> = None;
    let mut ds64_data_size: Option<u64> = None;
    loop {
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            return Err(bad("kein data-Chunk gefunden"));
        }
        pos += 8;
        let id = [ch[0], ch[1], ch[2], ch[3]];
        let size32 = u32le(&ch[4..]);
        match &id {
            b"data" => {
                let fmt = fmt.ok_or_else(|| bad("data-Chunk vor fmt-Chunk"))?;
                let declared = match (rf64, size32) {
                    (true, 0xFFFF_FFFF) => ds64_data_size.ok_or_else(|| bad("RF64 ohne ds64"))?,
                    _ => size32 as u64,
                };
                // Manche Recorder schreiben Platzhaltergrößen: auf die Dateilänge begrenzen.
                let avail = file_len.saturating_sub(pos);
                let block = (fmt.channels * fmt.bits as usize / 8) as u64;
                let size = declared.min(avail) / block * block;
                let frames = (size / block) as usize;

                let mut channels = vec![Vec::with_capacity(frames); fmt.channels];
                let chunk = (1 << 16) / block as usize * block as usize; // ganze Frames je Block
                let mut buf = vec![0u8; chunk];
                let mut left = size as usize;
                while left > 0 {
                    let n = left.min(chunk);
                    r.read_exact(&mut buf[..n])?;
                    decode_into(&buf[..n], &fmt, &mut channels);
                    left -= n;
                }
                let sf = SourceFormat {
                    bits: fmt.bits,
                    float: fmt.float,
                };
                return Ok((AudioBuf::new(fmt.sr, channels), sf));
            }
            _ => {
                let size = size32 as u64;
                let padded = size + (size & 1); // Chunks sind auf gerade Länge aufgefüllt
                if id == *b"fmt " || id == *b"ds64" {
                    let mut body = vec![0u8; size as usize];
                    r.read_exact(&mut body)
                        .map_err(|_| bad("Chunk abgeschnitten"))?;
                    if size & 1 == 1 {
                        r.seek_relative(1)?;
                    }
                    if id == *b"fmt " {
                        fmt = Some(parse_fmt(&body)?);
                    } else {
                        if body.len() < 24 {
                            return Err(bad("ds64-Chunk zu kurz"));
                        }
                        ds64_data_size = Some(u64le(&body[8..]));
                    }
                } else {
                    r.seek_relative(padded as i64)?;
                }
                pos += padded;
            }
        }
    }
}

// ------------------------------------------------------------- Schreiben

/// TPDF-Rauschen in LSB (Differenz zweier gleichverteilter Werte, Bereich ±1 LSB).
struct Tpdf(u64);

impl Tpdf {
    fn next_uniform(&mut self) -> f64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn next(&mut self) -> f64 {
        self.next_uniform() - self.next_uniform()
    }
}

pub fn write(
    path: impl AsRef<Path>,
    buf: &AudioBuf,
    opts: WriteOptions,
) -> Result<WriteReport, WavError> {
    write_with_limit(path, buf, opts, u32::MAX as u64)
}

/// Wie `write`, mit einstellbarer RIFF-Größengrenze (für Tests des RF64-Pfads).
fn write_with_limit(
    path: impl AsRef<Path>,
    buf: &AudioBuf,
    opts: WriteOptions,
    riff_limit: u64,
) -> Result<WriteReport, WavError> {
    let nch = buf.num_channels();
    if nch > u16::MAX as usize {
        return Err(WavError::Unsupported(format!("{nch} Kanäle")));
    }
    let (bits, tag): (u16, u16) = match opts.format {
        SampleFormat::Int16 => (16, TAG_PCM),
        SampleFormat::Int24 => (24, TAG_PCM),
        SampleFormat::Float32 => (32, TAG_FLOAT),
    };
    let bps = bits as usize / 8;
    let block = nch * bps;
    let frames = buf.frames() as u64;
    let data_size = frames * block as u64;

    let mut w = BufWriter::with_capacity(1 << 16, File::create(path)?);

    // Header: RIFF, JUNK (Platzhalter für ds64), fmt, [fact], data
    w.write_all(b"RIFF\0\0\0\0WAVE")?;
    w.write_all(b"JUNK")?;
    w.write_all(&28u32.to_le_bytes())?;
    w.write_all(&[0u8; 28])?;
    let fmt_len: u32 = if tag == TAG_FLOAT { 18 } else { 16 };
    w.write_all(b"fmt ")?;
    w.write_all(&fmt_len.to_le_bytes())?;
    w.write_all(&tag.to_le_bytes())?;
    w.write_all(&(nch as u16).to_le_bytes())?;
    w.write_all(&buf.sr.to_le_bytes())?;
    w.write_all(&(buf.sr * block as u32).to_le_bytes())?;
    w.write_all(&(block as u16).to_le_bytes())?;
    w.write_all(&bits.to_le_bytes())?;
    if tag == TAG_FLOAT {
        w.write_all(&0u16.to_le_bytes())?; // cbSize
        w.write_all(b"fact")?;
        w.write_all(&4u32.to_le_bytes())?;
        w.write_all(&(frames.min(u32::MAX as u64) as u32).to_le_bytes())?;
    }
    w.write_all(b"data")?;
    let data_size_pos = w.stream_position()?;
    w.write_all(&[0u8; 4])?;
    let header_len = data_size_pos + 4;

    // Samples
    let mut report = WriteReport::default();
    let mut tpdf = Tpdf(opts.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let full = (1i64 << (bits - 1)) as f64;
    let (lo, hi) = (-full, full - 1.0);
    for i in 0..buf.frames() {
        for c in &buf.channels {
            let v = c[i];
            match opts.format {
                SampleFormat::Float32 => {
                    // Float darf über 0 dBFS liegen; nur zählen, nicht begrenzen.
                    if v.abs() > 1.0 {
                        report.clipped += 1;
                    }
                    w.write_all(&v.to_le_bytes())?;
                }
                SampleFormat::Int16 | SampleFormat::Int24 => {
                    let mut s = v as f64 * full;
                    if opts.dither {
                        s += tpdf.next();
                    }
                    let q = s.round();
                    if q < lo || q > hi {
                        report.clipped += 1;
                    }
                    let q = q.clamp(lo, hi) as i32;
                    w.write_all(&q.to_le_bytes()[..bps])?;
                }
            }
        }
    }
    if data_size & 1 == 1 {
        w.write_all(&[0])?; // Füllbyte
    }

    // Größen eintragen
    let riff_size = header_len - 8 + data_size + (data_size & 1);
    let mut f = w.into_inner().map_err(|e| e.into_error())?;
    if riff_size <= riff_limit && data_size <= riff_limit {
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&(riff_size as u32).to_le_bytes())?;
        f.seek(SeekFrom::Start(data_size_pos))?;
        f.write_all(&(data_size as u32).to_le_bytes())?;
    } else {
        report.rf64 = true;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(b"RF64")?;
        f.write_all(&u32::MAX.to_le_bytes())?;
        f.seek(SeekFrom::Start(12))?;
        f.write_all(b"ds64")?;
        f.write_all(&28u32.to_le_bytes())?;
        f.write_all(&riff_size.to_le_bytes())?;
        f.write_all(&data_size.to_le_bytes())?;
        f.write_all(&frames.to_le_bytes())?;
        f.write_all(&0u32.to_le_bytes())?; // keine Tabelle
        f.seek(SeekFrom::Start(data_size_pos))?;
        f.write_all(&u32::MAX.to_le_bytes())?;
    }
    f.sync_all()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignals as ts;

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("tiu-audio-ducker-tests");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}-{name}", std::process::id()))
    }

    fn stereo_test_signal() -> AudioBuf {
        AudioBuf::new(
            44_100,
            vec![
                ts::sine(44_100, 0.2, 440.0, -6.0),
                ts::pink_noise(44_100, 0.2, -20.0, 3),
            ],
        )
    }

    fn max_err(a: &AudioBuf, b: &AudioBuf) -> f32 {
        a.channels
            .iter()
            .flatten()
            .zip(b.channels.iter().flatten())
            .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
    }

    /// Baut eine WAV-Datei von Hand: Chunks werden in der angegebenen Reihenfolge geschrieben.
    fn handmade(magic: &[u8; 4], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = b"WAVE".to_vec();
        for (id, data) in chunks {
            body.extend_from_slice(*id);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = magic.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    fn fmt_chunk(tag: u16, ch: u16, sr: u32, bits: u16) -> Vec<u8> {
        let block = ch * bits / 8;
        let mut v = Vec::new();
        v.extend_from_slice(&tag.to_le_bytes());
        v.extend_from_slice(&ch.to_le_bytes());
        v.extend_from_slice(&sr.to_le_bytes());
        v.extend_from_slice(&(sr * block as u32).to_le_bytes());
        v.extend_from_slice(&block.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v
    }

    fn read_bytes(name: &str, bytes: &[u8]) -> Result<(AudioBuf, SourceFormat), WavError> {
        let p = tmp(name);
        std::fs::write(&p, bytes).unwrap();
        let r = read(&p);
        std::fs::remove_file(p).ok();
        r
    }

    #[test]
    fn roundtrip_all_formats() {
        let src = stereo_test_signal();
        for (fmt, tol, bits, float) in [
            (SampleFormat::Float32, 0.0, 32, true),
            (SampleFormat::Int24, 1.0 / 8_388_608.0, 24, false),
            (SampleFormat::Int16, 1.0 / 32_768.0, 16, false),
        ] {
            let p = tmp(&format!("{fmt:?}.wav"));
            let rep = write(
                &p,
                &src,
                WriteOptions {
                    format: fmt,
                    dither: false,
                    seed: 0,
                },
            )
            .unwrap();
            assert_eq!(
                rep,
                WriteReport {
                    clipped: 0,
                    rf64: false
                }
            );
            let (back, sf) = read(&p).unwrap();
            assert_eq!(sf, SourceFormat { bits, float });
            assert_eq!(
                (back.sr, back.num_channels(), back.frames()),
                (44_100, 2, src.frames())
            );
            assert!(
                max_err(&src, &back) <= tol,
                "{fmt:?}: Fehler {}",
                max_err(&src, &back)
            );
            std::fs::remove_file(p).ok();
        }
    }

    #[test]
    fn header_is_standard_conform() {
        // 1 Sample 24 Bit Mono → 3 Byte Daten (ungerade) → Füllbyte nötig.
        let p = tmp("hdr.wav");
        write(
            &p,
            &AudioBuf::mono(8000, vec![0.5]),
            WriteOptions::default(),
        )
        .unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(u32le(&b[4..]) as usize, b.len() - 8, "RIFF-Größe");
        assert_eq!(b.len() % 2, 0, "Füllbyte nach ungeradem data-Chunk");
        let data = b.windows(4).position(|w| w == b"data").unwrap();
        assert_eq!(u32le(&b[data + 4..]), 3);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn reads_8_bit_unsigned_and_32_bit_int() {
        let b8 = handmade(
            b"RIFF",
            &[
                (b"fmt ", fmt_chunk(1, 1, 8000, 8)),
                (b"data", vec![128, 192, 64]),
            ],
        );
        assert_eq!(
            read_bytes("u8.wav", &b8).unwrap().0.channels[0],
            vec![0.0, 0.5, -0.5]
        );
        let mut d = Vec::new();
        for v in [0i32, 1 << 30, -(1 << 30)] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let b32 = handmade(
            b"RIFF",
            &[(b"fmt ", fmt_chunk(1, 1, 8000, 32)), (b"data", d)],
        );
        assert_eq!(
            read_bytes("i32.wav", &b32).unwrap().0.channels[0],
            vec![0.0, 0.5, -0.5]
        );
    }

    #[test]
    fn reads_float64_and_negative_24_bit() {
        let mut d = Vec::new();
        for v in [0.25f64, -1.0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let b = handmade(
            b"RIFF",
            &[(b"fmt ", fmt_chunk(3, 1, 8000, 64)), (b"data", d)],
        );
        assert_eq!(
            read_bytes("f64.wav", &b).unwrap().0.channels[0],
            vec![0.25, -1.0]
        );
        // -0.5 in 24 Bit = 0xC00000
        let b = handmade(
            b"RIFF",
            &[
                (b"fmt ", fmt_chunk(1, 1, 8000, 24)),
                (b"data", vec![0, 0, 0xC0, 0xFF, 0xFF, 0x7F]),
            ],
        );
        let x = read_bytes("i24.wav", &b).unwrap().0.channels[0].clone();
        assert_eq!(x[0], -0.5);
        assert!((x[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn reads_extensible_and_skips_unknown_chunks() {
        let mut fmt = fmt_chunk(0xFFFE, 2, 48_000, 16);
        fmt.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        fmt.extend_from_slice(&16u16.to_le_bytes()); // validBits
        fmt.extend_from_slice(&3u32.to_le_bytes()); // Kanalmaske FL|FR
        fmt.extend_from_slice(&[
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ]); // PCM-GUID
        let mut d = Vec::new();
        for v in [16_384i16, -16_384, 0, 8_192] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let b = handmade(
            b"RIFF",
            &[
                (b"LIST", b"INFOodd".to_vec()), // ungerade Länge → Füllbyte
                (b"fmt ", fmt),
                (b"bext", vec![0; 10]),
                (b"data", d),
            ],
        );
        let (buf, sf) = read_bytes("ext.wav", &b).unwrap();
        assert_eq!(
            sf,
            SourceFormat {
                bits: 16,
                float: false
            }
        );
        assert_eq!(buf.channels, vec![vec![0.5, 0.0], vec![-0.5, 0.25]]);
    }

    #[test]
    fn reads_rf64_with_ds64() {
        let mut ds64 = Vec::new();
        ds64.extend_from_slice(&0u64.to_le_bytes()); // riffSize (egal)
        ds64.extend_from_slice(&4u64.to_le_bytes()); // dataSize
        ds64.extend_from_slice(&2u64.to_le_bytes()); // sampleCount
        ds64.extend_from_slice(&0u32.to_le_bytes());
        let mut b = handmade(
            b"RF64",
            &[
                (b"ds64", ds64),
                (b"fmt ", fmt_chunk(1, 1, 8000, 16)),
                (b"data", vec![0, 0x40, 0, 0xC0]),
            ],
        );
        let n = b.len();
        b[n - 8..n - 4].copy_from_slice(&u32::MAX.to_le_bytes()); // data-Größe = 0xFFFFFFFF
        assert_eq!(
            read_bytes("rf64.wav", &b).unwrap().0.channels[0],
            vec![0.5, -0.5]
        );
    }

    #[test]
    fn writes_rf64_when_over_limit_and_reads_it_back() {
        let src = stereo_test_signal();
        let p = tmp("rf64w.wav");
        let rep = write_with_limit(&p, &src, WriteOptions::default(), 1000).unwrap();
        assert!(rep.rf64);
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[0..4], b"RF64");
        assert_eq!(&b[12..16], b"ds64");
        assert_eq!(u64le(&b[20..]) as usize, b.len() - 8, "riffSize in ds64");
        let (back, _) = read(&p).unwrap();
        assert_eq!(back.frames(), src.frames());
        assert!(max_err(&src, &back) <= 1.0 / 8_388_608.0);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn truncated_data_chunk_is_tolerated() {
        // Recorder-Abbruch: data-Größe größer als die Datei
        let mut b = handmade(
            b"RIFF",
            &[
                (b"fmt ", fmt_chunk(1, 1, 8000, 16)),
                (b"data", vec![0, 0x40, 0, 0xC0]),
            ],
        );
        let n = b.len();
        b[n - 8..n - 4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(
            read_bytes("trunc.wav", &b).unwrap().0.channels[0],
            vec![0.5, -0.5]
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            read_bytes("junk.wav", b"hello world, not a wav"),
            Err(WavError::Format(_))
        ));
        let b = handmade(
            b"RIFF",
            &[(b"fmt ", fmt_chunk(2, 1, 8000, 4)), (b"data", vec![0])],
        );
        assert!(matches!(
            read_bytes("adpcm.wav", &b),
            Err(WavError::Unsupported(_))
        ));
        let b = handmade(b"RIFF", &[(b"data", vec![0, 0])]);
        assert!(read_bytes("nofmt.wav", &b).is_err());
    }

    #[test]
    fn clipping_is_counted_and_limited() {
        let src = AudioBuf::mono(8000, vec![0.0, 1.5, -2.0, 0.999]);
        let p = tmp("clip.wav");
        let rep = write(
            &p,
            &src,
            WriteOptions {
                format: SampleFormat::Int16,
                dither: false,
                seed: 0,
            },
        )
        .unwrap();
        assert_eq!(rep.clipped, 2);
        let (b, _) = read(&p).unwrap();
        assert!(b.channels[0][1] < 1.0 && b.channels[0][2] == -1.0);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn dither_is_small_unbiased_and_decorrelating() {
        // Sehr leiser Sinus (-100 dBFS) wäre ohne Dither in 16 Bit komplett weg.
        let src = AudioBuf::mono(48_000, ts::sine(48_000, 1.0, 1000.0, -100.0));
        let p = tmp("dither.wav");
        write(&p, &src, WriteOptions::int16_dithered()).unwrap();
        let (b, _) = read(&p).unwrap();
        let lsb = 1.0 / 32_768.0;
        let err: Vec<f32> = src.channels[0]
            .iter()
            .zip(&b.channels[0])
            .map(|(a, b)| b - a)
            .collect();
        assert!(
            err.iter().all(|e| e.abs() <= 1.5 * lsb + 1e-9),
            "Fehler > 1,5 LSB"
        );
        let mean = err.iter().sum::<f32>() / err.len() as f32;
        assert!(
            mean.abs() < 0.02 * lsb,
            "Dither nicht mittelwertfrei: {mean}"
        );
        write(
            &p,
            &src,
            WriteOptions {
                format: SampleFormat::Int16,
                dither: false,
                seed: 0,
            },
        )
        .unwrap();
        let (nd, _) = read(&p).unwrap();
        assert!(nd.channels[0].iter().all(|v| *v == 0.0));
        let corr: f32 = src.channels[0]
            .iter()
            .zip(&b.channels[0])
            .map(|(a, b)| a * b)
            .sum();
        assert!(corr > 0.0);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn dither_is_reproducible() {
        let src = AudioBuf::mono(48_000, ts::pink_noise(48_000, 0.1, -30.0, 1));
        let (p1, p2) = (tmp("d1.wav"), tmp("d2.wav"));
        write(&p1, &src, WriteOptions::int16_dithered()).unwrap();
        write(&p2, &src, WriteOptions::int16_dithered()).unwrap();
        assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&p2).unwrap());
        std::fs::remove_file(p1).ok();
        std::fs::remove_file(p2).ok();
    }
}
