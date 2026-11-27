//! Vorläufiges Werkzeug bis zum CLI (Meilenstein 1.6): Musik unter Sprache ducken.
//!
//!   cargo run -p ducker-core --release --example duck -- \
//!       <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [offset_s] [tiefe_db] [nachlauf_s] [pausen]
//!
//! `nachlauf_s`: Ausgabe endet so viele Sekunden nach Sprachende (`-` oder fehlt: volle Musiklänge).
//! `pausen`: `zweistufig` (Default; Musik kommt in Satzpausen nur halb hoch),
//! `langsam` (weich und langsam zurück) oder `voll` (in jeder Pause ganz zurück).
//!
//! Segmente: Audacity-Labels oder CSV, Zeiten relativ zur Sprachdatei.
//! `auto`: vorläufige Erkennung mit Silero (Schwelle + Mindestlänge); die
//! robuste Fusion folgt in Meilenstein 1.3/1.4.
//!
//! Ausgabe: mix.wav, music_ducked.wav (24 Bit), segments.csv, segments_audacity.txt,
//! automation.csv (10-ms-Raster).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use ducker_core::AudioBuf;
use ducker_core::align::{AlignOptions, LengthMode, align};
use ducker_core::analysis::silero::{FRAME, SAMPLE_RATE, SileroVad};
use ducker_core::automation::envelope::{EnvelopeParams, GainAutomation};
use ducker_core::automation::segments::{self, Segment};
use ducker_core::render::{apply_gain, mix};
use ducker_core::resample::resample;
use ducker_core::wav::{self, WriteOptions};

/// Vorläufige automatische Segmentierung: Hysterese 0,5/0,35, min. 200 ms.
fn auto_segments(speech: &AudioBuf) -> Result<Vec<Segment>> {
    let mono = AudioBuf::mono(speech.sr, speech.to_mono());
    let x = resample(&mono, SAMPLE_RATE)?.channels.remove(0);
    let probs = SileroVad::embedded()?.process(&x);
    let frame_s = FRAME as f64 / SAMPLE_RATE as f64;
    let mut segs = Vec::new();
    let mut start: Option<usize> = None;
    for (i, p) in probs.iter().enumerate() {
        match start {
            None if *p >= 0.5 => start = Some(i),
            Some(s) if *p < 0.35 => {
                segs.push(Segment {
                    start: s as f64 * frame_s,
                    end: i as f64 * frame_s,
                    confidence: 1.0,
                });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        segs.push(Segment::new(
            s as f64 * frame_s,
            probs.len() as f64 * frame_s,
        ));
    }
    Ok(segments::drop_short(segs, 0.2))
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        bail!(
            "Aufruf: duck <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [offset_s] [tiefe_db]"
        );
    }
    let offset: f64 = a
        .get(5)
        .map(|s| s.parse())
        .transpose()
        .context("offset_s")?
        .unwrap_or(0.0);
    let depth: f32 = a
        .get(6)
        .map(|s| s.parse())
        .transpose()
        .context("tiefe_db")?
        .unwrap_or(12.0);
    let tail: Option<f64> = a
        .get(7)
        .filter(|s| *s != "-")
        .map(|s| s.parse())
        .transpose()
        .context("nachlauf_s")?;
    let params = match a.get(8).map(String::as_str).unwrap_or("zweistufig") {
        "zweistufig" => EnvelopeParams::two_stage(),
        "langsam" => EnvelopeParams::slow_release(),
        "voll" => EnvelopeParams::default(),
        other => bail!("pausen: {other:?} – erlaubt sind zweistufig, langsam, voll"),
    };
    let out = PathBuf::from(&a[4]);
    std::fs::create_dir_all(&out)?;

    let (speech, sf) = wav::read(&a[1]).with_context(|| a[1].clone())?;
    let (music, mf) = wav::read(&a[2]).with_context(|| a[2].clone())?;
    println!(
        "Sprache: {:.1} s, {} Hz, {} Kanäle, {:?}\nMusik:   {:.1} s, {} Hz, {} Kanäle, {:?}",
        speech.duration(),
        speech.sr,
        speech.num_channels(),
        sf,
        music.duration(),
        music.sr,
        music.num_channels(),
        mf
    );

    let segs = if a[3] == "auto" {
        auto_segments(&speech)?
    } else {
        segments::read(&a[3]).map_err(|e| anyhow::anyhow!("{}: {e}", a[3]))?
    };
    let speech_time: f64 = segs.iter().map(|s| s.duration()).sum();
    println!("{} Segmente, {:.1} s Sprache", segs.len(), speech_time);

    let length = tail.map_or(LengthMode::Longest, |tail| LengthMode::Speech { tail });
    let al = align(
        &speech,
        &music,
        AlignOptions {
            offset,
            length,
            ..Default::default()
        },
    )?;
    let on_music = segments::shift(&segs, offset);
    let auto = GainAutomation::from_segments(&on_music, depth, al.music.duration(), &params);
    let ducked = apply_gain(&al.music, &auto);
    let m = mix(&al.speech, &ducked);

    let r1 = wav::write(out.join("mix.wav"), &m.audio, WriteOptions::default())?;
    wav::write(
        out.join("music_ducked.wav"),
        &ducked,
        WriteOptions::default(),
    )?;
    std::fs::write(out.join("segments.csv"), segments::to_csv(&on_music))?;
    std::fs::write(
        out.join("segments_audacity.txt"),
        segments::to_audacity(&on_music),
    )?;
    std::fs::write(out.join("automation.csv"), auto.to_csv(0.01))?;

    let (dn, up) = auto.max_rates();
    println!(
        "Mix: {:.1} s, Spitze {:.2} dBFS, {} Samples über 0 dBFS (begrenzt)\nAutomation: max. {dn:.1} dB/s runter, {up:.1} dB/s hoch\nAusgabe: {}",
        m.audio.duration(),
        20.0 * m.peak.max(1e-9).log10(),
        r1.clipped,
        out.display()
    );
    Ok(())
}
