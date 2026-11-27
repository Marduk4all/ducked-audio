//! Vorläufiges Werkzeug bis zum CLI (Meilenstein 1.6): Musik unter Sprache ducken.
//!
//!   cargo run -p ducker-core --release --example duck -- \
//!       <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [offset_s] [absenkung] [nachlauf_s] [pausen] [ziel_lufs]
//!
//! `absenkung`: `lu12` (Default) = Lautheitsziel, Sprache 12 LU über der Musik (Tiefe je
//! Segment automatisch, 3–24 dB); eine Zahl wie `12` = feste Absenkung in dB.
//! `nachlauf_s`: Ausgabe endet so viele Sekunden nach Sprachende (`-` oder fehlt: volle Musiklänge).
//! `pausen`: `zweistufig` (Default; Musik kommt in Satzpausen nur halb hoch),
//! `langsam` (weich und langsam zurück) oder `voll` (in jeder Pause ganz zurück).
//! `ziel_lufs`: Lautheit des Mixes (Default −16 LUFS, `aus` = nicht normalisieren);
//! immer mit True-Peak-Limiter bei −1 dBTP.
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
use ducker_core::automation::target::{LoudnessTarget, duck_segments, levels_to_csv};
use ducker_core::finish::{FinishOptions, finish};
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
            "Aufruf: duck <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [offset_s] [absenkung]"
        );
    }
    let offset: f64 = a
        .get(5)
        .map(|s| s.parse())
        .transpose()
        .context("offset_s")?
        .unwrap_or(0.0);
    let mode = a.get(6).map(String::as_str).unwrap_or("lu12");
    let gap: Option<f64> = match mode.strip_prefix("lu") {
        Some(v) => Some(v.parse().context("absenkung: luNN")?),
        None => None,
    };
    let depth: f32 = if gap.is_none() {
        mode.parse().context("absenkung")?
    } else {
        0.0
    };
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
    let target_lufs: Option<f64> = match a.get(9).map(String::as_str) {
        None => Some(-16.0),
        Some("aus") => None,
        Some(v) => Some(v.parse().context("ziel_lufs")?),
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
    let auto = if let Some(gap_lu) = gap {
        let t = LoudnessTarget {
            gap_lu,
            ..Default::default()
        };
        let (ducks, levels) = duck_segments(&on_music, &al.speech, &al.music, &params, &t);
        std::fs::write(out.join("levels.csv"), levels_to_csv(&levels))?;
        let d: Vec<f64> = levels.iter().map(|l| l.depth_db).collect();
        println!(
            "Lautheitsziel {gap_lu} LU: Absenkung je Segment {:.1}–{:.1} dB (Details: levels.csv)",
            d.iter().cloned().fold(f64::INFINITY, f64::min),
            d.iter().cloned().fold(0.0, f64::max)
        );
        GainAutomation::build(&ducks, al.music.duration(), &params)
    } else {
        GainAutomation::from_segments(&on_music, depth, al.music.duration(), &params)
    };
    let ducked = apply_gain(&al.music, &auto);
    let m = mix(&al.speech, &ducked);

    let (final_mix, fin) = finish(
        &m.audio,
        &FinishOptions {
            target_lufs,
            ..Default::default()
        },
    );
    let r1 = wav::write(out.join("mix.wav"), &final_mix, WriteOptions::default())?;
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
    let lufs = |v: Option<f64>| v.map_or("–".to_string(), |l| format!("{l:.1} LUFS"));
    println!(
        "Mix vor Finish: {}, {:.1} dBTP\nMix fertig:     {}, {:.1} dBTP (Gain {:+.1} dB, Limiter max. {:.1} dB auf {:.1} % der Samples), {} Samples übersteuert\nAutomation: max. {dn:.1} dB/s runter, {up:.1} dB/s hoch\nAusgabe: {}",
        lufs(fin.input_lufs),
        fin.input_true_peak_dbtp,
        lufs(fin.output_lufs),
        fin.output_true_peak_dbtp,
        fin.gain_db,
        fin.limiter_max_reduction_db,
        fin.limiter_fraction * 100.0,
        r1.clipped,
        out.display()
    );
    Ok(())
}
