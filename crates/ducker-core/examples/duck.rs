//! Vorläufiges Werkzeug bis zum CLI (Meilenstein 1.6): Musik unter Sprache ducken.
//!
//!   cargo run -p ducker-core --release --example duck -- \
//!       <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [option=wert …]
//!
//! Optionen (alle optional):
//! - `offset=3.0`       Start der Sprache in Sekunden relativ zum Musikbeginn (Default 0)
//! - `absenkung=lu12`   Lautheitsziel: Sprache 12 LU über der Musik (Default); `absenkung=12` = feste dB
//! - `musik=-6`         Musik-Grundpegel: ungeduckte Musik 6 LU unter der Sprache
//!   (Default −6; `aus` = unverändert; wird nur leiser, nie lauter)
//! - `pausen=zweistufig` `zweistufig` (Default) | `langsam` | `voll`
//! - `gate_release=1.2` Schließzeit des Gates in Sekunden (Default 1,2)
//! - `gate=20`         Sprachspur zwischen den Segmenten um 20 dB absenken (Wind, Rauschen;
//!   Default `aus`)
//! - `nachlauf=5`       Ausgabe endet 5 s nach Sprachende (Default: volle Musiklänge)
//! - `ziel=-16`         Lautheit des fertigen Mixes in LUFS (Default −16), `ziel=aus` = nicht normalisieren
//! - `norm=sprache`     Ziel an den Sprachstellen messen (Default) | `mix` = über den ganzen Mix
//!
//! Immer mit True-Peak-Limiter bei −1 dBTP.
//! Segmente: Audacity-Labels oder CSV, Zeiten relativ zur Sprachdatei; `auto` = Silero.
//!
//! Ausgabe: mix.wav, music_ducked.wav (24 Bit), segments.csv, segments_audacity.txt,
//! automation.csv (10-ms-Raster), levels.csv (bei Lautheitsziel).

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use ducker_core::AudioBuf;
use ducker_core::align::{AlignOptions, LengthMode, align};
use ducker_core::analysis::loudness::Loudness;
use ducker_core::analysis::silero::{FRAME, SAMPLE_RATE, SileroVad};
use ducker_core::automation::envelope::{EnvelopeParams, GainAutomation};
use ducker_core::automation::gate::{GateParams, speech_gate};
use ducker_core::automation::segments::{self, Segment};
use ducker_core::automation::target::{
    LoudnessTarget, duck_segments, levels_to_csv, music_bed_gain_db, speech_lufs,
};
use ducker_core::dsp::db_to_lin;
use ducker_core::finish::{FinishOptions, finish_on};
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
                segs.push(Segment::new(s as f64 * frame_s, i as f64 * frame_s));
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

const KEYS: [&str; 9] = [
    "offset",
    "gate",
    "gate_release",
    "absenkung",
    "musik",
    "pausen",
    "nachlauf",
    "ziel",
    "norm",
];

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        bail!(
            "Aufruf: duck <sprache.wav> <musik.wav> <segmente.txt|auto> <ausgabeordner> [option=wert …]\nOptionen: {}",
            KEYS.join(", ")
        );
    }
    let mut opt: HashMap<String, String> = HashMap::new();
    for kv in &a[5..] {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| anyhow!("Option {kv:?}: erwartet name=wert"))?;
        if !KEYS.contains(&k) {
            bail!("unbekannte Option {k:?} – erlaubt: {}", KEYS.join(", "));
        }
        opt.insert(k.to_string(), v.to_string());
    }
    let get = |k: &str, d: &str| opt.get(k).cloned().unwrap_or_else(|| d.to_string());
    let num = |k: &str, v: &str| -> Result<f64> { v.parse().with_context(|| format!("{k}={v}")) };

    let offset = num("offset", &get("offset", "0"))?;
    let absenkung = get("absenkung", "lu12");
    let gap = absenkung
        .strip_prefix("lu")
        .map(|v| num("absenkung", v))
        .transpose()?;
    let fixed_depth = if gap.is_none() {
        num("absenkung", &absenkung)? as f32
    } else {
        0.0
    };
    let music_level = match get("musik", "-6").as_str() {
        "aus" => None,
        v => Some(num("musik", v)?),
    };
    let params = match get("pausen", "zweistufig").as_str() {
        "zweistufig" => EnvelopeParams::two_stage(),
        "langsam" => EnvelopeParams::slow_release(),
        "voll" => EnvelopeParams::default(),
        other => bail!("pausen={other} – erlaubt: zweistufig, langsam, voll"),
    };
    let gate_db = match get("gate", "aus").as_str() {
        "aus" => None,
        v => Some(num("gate", v)? as f32),
    };
    let gate_close = num("gate_release", &get("gate_release", "1.2"))?;
    let tail = opt
        .get("nachlauf")
        .map(|v| num("nachlauf", v))
        .transpose()?;
    let target_lufs = match get("ziel", "-16").as_str() {
        "aus" => None,
        v => Some(num("ziel", v)?),
    };
    let norm_on_speech = match get("norm", "sprache").as_str() {
        "sprache" => true,
        "mix" => false,
        other => bail!("norm={other} – erlaubt: sprache, mix"),
    };

    let out = PathBuf::from(&a[4]);
    std::fs::create_dir_all(&out)?;
    let (speech, _) = wav::read(&a[1]).with_context(|| a[1].clone())?;
    let (music, _) = wav::read(&a[2]).with_context(|| a[2].clone())?;
    println!(
        "Sprache: {:.1} s, {} Hz · Musik: {:.1} s, {} Hz",
        speech.duration(),
        speech.sr,
        music.duration(),
        music.sr
    );

    let segs = if a[3] == "auto" {
        auto_segments(&speech)?
    } else {
        segments::read(&a[3]).map_err(|e| anyhow!("{}: {e}", a[3]))?
    };
    println!(
        "{} Segmente, {:.1} s Sprache",
        segs.len(),
        segs.iter().map(|s| s.duration()).sum::<f64>()
    );

    let length = tail.map_or(LengthMode::Longest, |tail| LengthMode::Speech { tail });
    let mut al = align(
        &speech,
        &music,
        AlignOptions {
            offset,
            length,
            ..Default::default()
        },
    )?;
    let on_music = segments::shift(&segs, offset);

    // Musik-Grundpegel relativ zur Sprache
    if let Some(level) = music_level {
        let sp = speech_lufs(&Loudness::measure(&al.speech), &on_music);
        let mu = Loudness::measure(&al.music).integrated();
        let g = music_bed_gain_db(sp, mu, level);
        let lin = db_to_lin(g) as f32;
        al.music
            .channels
            .iter_mut()
            .flatten()
            .for_each(|v| *v *= lin);
        println!(
            "Musik-Grundpegel {level:+.0} LU zur Sprache: Sprache {:.1} LUFS, Musik {:.1} LUFS → Musik {g:+.1} dB",
            sp.unwrap_or(f64::NAN),
            mu.unwrap_or(f64::NAN)
        );
    }

    // Sprachspur zwischen den Segmenten absenken
    if let Some(depth) = gate_db {
        let g = speech_gate(
            &on_music,
            al.speech.duration(),
            &GateParams::with_depth_and_close(depth, gate_close),
        );
        al.speech = apply_gain(&al.speech, &g);
        println!("Sprach-Gate: zwischen den Segmenten −{depth:.0} dB");
    }

    let auto = if let Some(gap_lu) = gap {
        let t = LoudnessTarget {
            gap_lu,
            ..Default::default()
        };
        let (ducks, levels) = duck_segments(&on_music, &al.speech, &al.music, &params, &t);
        std::fs::write(out.join("levels.csv"), levels_to_csv(&levels))?;
        let d: Vec<f64> = levels.iter().map(|l| l.depth_db).collect();
        println!(
            "Lautheitsziel {gap_lu} LU: Absenkung je Segment {:.1}–{:.1} dB",
            d.iter().cloned().fold(f64::INFINITY, f64::min),
            d.iter().cloned().fold(0.0, f64::max)
        );
        GainAutomation::build(&ducks, al.music.duration(), &params)
    } else {
        GainAutomation::from_segments(&on_music, fixed_depth, al.music.duration(), &params)
    };
    let ducked = apply_gain(&al.music, &auto);
    let m = mix(&al.speech, &ducked);

    let fopts = FinishOptions {
        target_lufs,
        ..Default::default()
    };
    let (final_mix, fin) = finish_on(
        &m.audio,
        &fopts,
        norm_on_speech.then_some(on_music.as_slice()),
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

    let lufs = |v: Option<f64>| v.map_or("–".to_string(), |l| format!("{l:.1} LUFS"));
    let ganz = Loudness::measure(&final_mix).integrated();
    println!(
        "Mix fertig: {} an den Sprachstellen{}, ganzer Mix {}, {:.1} dBTP (Gain {:+.1} dB, Limiter max. {:.1} dB), {} Samples übersteuert\nAusgabe: {}",
        lufs(speech_lufs(&Loudness::measure(&final_mix), &on_music)),
        if fin.measured_on_speech {
            " (= Ziel)"
        } else {
            ""
        },
        lufs(ganz),
        fin.output_true_peak_dbtp,
        fin.gain_db,
        fin.limiter_max_reduction_db,
        r1.clipped,
        out.display()
    );
    Ok(())
}
