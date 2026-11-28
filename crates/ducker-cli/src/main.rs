//! `ducker` – Musik unter Sprache ducken (Kommandozeile).

mod args;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ducker_core::AudioBuf;
use ducker_core::align::LengthMode;
use ducker_core::analysis::vad::{VadParams, detect};
use ducker_core::automation::gate::GateParams;
use ducker_core::automation::segments;
use ducker_core::automation::target::{LoudnessTarget, levels_to_csv};
use ducker_core::pipeline::{self, Depth, Output, PauseStyle, Preset, SegmentSource, Settings};
use ducker_core::wav::{self, SampleFormat, WriteOptions};

type Res<T> = Result<T, String>;

const HELP: &str = "\
ducker – Musik unter Sprache ducken (VoiceOver Ducker)

AUFRUF
  ducker process <sprache.wav> <musik.wav> -o <ordner> [optionen]
  ducker analyze <sprache.wav> [-o <ordner>] [vad-optionen]
  ducker presets
  ducker --help | --version

PROCESS – Optionen (überschreiben das Preset)
  --preset NAME        podcast (Standard) | video | radio | hoerbuch   → ducker presets
  --segments DATEI     Sprachsegmente als Audacity-Labels oder CSV (Standard: automatisch)
  --offset SEK         Start der Sprache relativ zum Musikbeginn (Standard 0)
  --gap LU             Lautheitsabstand Sprache über Musik (Standard 12)
  --depth DB           stattdessen feste Absenkung in dB
  --music-level LU     ungeduckte Musik so weit unter der Sprache, z. B. -6 | aus
  --pauses STIL        zweistufig | langsam | voll
  --gate DB            Sprachspur in Sprechpausen absenken, z. B. 20 | aus
  --gate-release SEK   Schließzeit des Gates (Standard 1,2)
  --tail SEK           Ausgabe endet SEK nach Sprachende (Standard: volle Länge)
  --target LUFS        Lautheitsziel des Mixes, z. B. -16 | aus
  --norm ART           sprache (an den Sprachstellen messen) | mix
  --format F           24 (Standard) | 16 (mit Dither) | f32
  --debug              zusätzlich analysis.csv (VAD, Gain-Verläufe im 10-ms-Raster)

VAD-Optionen (process und analyze)
  --vad-threshold P    Segmentbeginn ab Wahrscheinlichkeit P (Standard 0,5)
  --vad-release P      Segmentende unter P (Standard 0,35)
  --min-speech SEK     kürzere Segmente verwerfen (Standard 0,2)

AUSGABE (process)
  mix.wav, music_ducked.wav, segments.csv, segments_audacity.txt, automation.csv,
  speech_gate.csv, levels.csv, report.txt
AUSGABE (analyze)
  segments.csv, segments_audacity.txt, vad.csv

Zahlen dürfen ein Dezimalkomma haben. Zeiten in Sekunden.
";

const VAD_OPTS: [&str; 3] = ["vad-threshold", "vad-release", "min-speech"];
const PROCESS_OPTS: [&str; 14] = [
    "out",
    "preset",
    "segments",
    "offset",
    "gap",
    "depth",
    "music-level",
    "pauses",
    "gate",
    "gate-release",
    "tail",
    "target",
    "norm",
    "format",
];

fn main() -> ExitCode {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("ducker {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("process") => process(&a[1..]),
        Some("analyze") => analyze(&a[1..]),
        Some("presets") => {
            for p in Preset::ALL {
                println!("{:<10} {}", p.name(), p.description());
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "unbekannter Befehl {other:?} – process, analyze, presets oder --help"
        )),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Fehler: {e}");
            ExitCode::FAILURE
        }
    }
}

fn vad_params(p: &args::Parsed, base: VadParams) -> Res<VadParams> {
    let mut v = base;
    if let Some(x) = p.num("vad-threshold")? {
        v.threshold = x as f32;
    }
    if let Some(x) = p.num("vad-release")? {
        v.release = x as f32;
    }
    if let Some(x) = p.num("min-speech")? {
        v.min_speech = x;
    }
    if !(0.0..=1.0).contains(&v.threshold) || !(0.0..=1.0).contains(&v.release) {
        return Err("VAD-Schwellen müssen zwischen 0 und 1 liegen".into());
    }
    Ok(v)
}

/// Baut die Einstellungen aus Preset und Optionen.
fn settings(p: &args::Parsed) -> Res<Settings> {
    let preset = match p.get("preset") {
        None => Preset::Podcast,
        Some(n) => Preset::from_name(n)
            .ok_or_else(|| format!("unbekanntes Preset {n:?} – siehe ducker presets"))?,
    };
    let mut s = preset.settings();
    s.vad = vad_params(p, s.vad)?;
    if let Some(x) = p.num("offset")? {
        s.offset = x;
    }
    match (p.num("gap")?, p.num("depth")?) {
        (Some(_), Some(_)) => return Err("--gap und --depth schließen sich aus".into()),
        (Some(gap_lu), None) => {
            let base = match s.depth {
                Depth::Target(t) => t,
                Depth::Fixed(_) => LoudnessTarget::default(),
            };
            s.depth = Depth::Target(LoudnessTarget { gap_lu, ..base });
        }
        (None, Some(db)) => s.depth = Depth::Fixed(db.abs() as f32),
        (None, None) => {}
    }
    if let Some(v) = p.num_or_off("music-level")? {
        s.music_level_lu = v;
    }
    if let Some(st) = p.get("pauses") {
        s.envelope = match st {
            "zweistufig" | "two-stage" => PauseStyle::TwoStage,
            "langsam" | "slow" => PauseStyle::Slow,
            "voll" | "full" => PauseStyle::Full,
            o => return Err(format!("--pauses {o:?} – zweistufig, langsam oder voll")),
        }
        .envelope();
    }
    if let Some(v) = p.num_or_off("gate")? {
        s.gate = v.map(|d| GateParams {
            depth_db: d.abs() as f32,
            ..s.gate.unwrap_or_default()
        });
    }
    if let Some(r) = p.num("gate-release")? {
        match s.gate.as_mut() {
            Some(g) => g.close = r.max(0.0),
            None => return Err("--gate-release ohne aktives Gate".into()),
        }
    }
    if let Some(t) = p.num("tail")? {
        s.length = LengthMode::Speech { tail: t.max(0.0) };
    }
    if let Some(v) = p.num_or_off("target")? {
        s.finish.target_lufs = v;
    }
    if let Some(n) = p.get("norm") {
        s.normalize_on_speech = match n {
            "sprache" | "speech" => true,
            "mix" => false,
            o => return Err(format!("--norm {o:?} – sprache oder mix")),
        };
    }
    Ok(s)
}

fn write_options(p: &args::Parsed) -> Res<WriteOptions> {
    let format = match p.get("format").unwrap_or("24") {
        "24" => SampleFormat::Int24,
        "16" => SampleFormat::Int16,
        "f32" | "32f" | "float" => SampleFormat::Float32,
        o => return Err(format!("--format {o:?} – 24, 16 oder f32")),
    };
    Ok(WriteOptions {
        format,
        dither: format == SampleFormat::Int16,
        ..Default::default()
    })
}

fn read_wav(path: &str) -> Res<AudioBuf> {
    wav::read(path)
        .map(|(b, _)| b)
        .map_err(|e| format!("{path}: {e}"))
}

fn write_text(dir: &Path, name: &str, text: &str) -> Res<()> {
    std::fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"))
}

fn out_dir(p: &args::Parsed, required: bool) -> Res<Option<PathBuf>> {
    match p.get("out") {
        Some(o) => {
            let d = PathBuf::from(o);
            std::fs::create_dir_all(&d).map_err(|e| format!("{o}: {e}"))?;
            Ok(Some(d))
        }
        None if required => Err("Ausgabeordner fehlt (-o <ordner>)".into()),
        None => Ok(None),
    }
}

fn lufs(v: Option<f64>) -> String {
    v.map_or("–".into(), |l| format!("{l:.1} LUFS"))
}

fn process(a: &[String]) -> Res<()> {
    let opts: Vec<&str> = PROCESS_OPTS.iter().chain(&VAD_OPTS).copied().collect();
    let p = args::parse(a, &opts, &["debug"])?;
    let [speech_path, music_path] = p.positional.as_slice() else {
        return Err("erwartet: ducker process <sprache.wav> <musik.wav> -o <ordner>".into());
    };
    let s = settings(&p)?;
    let wopt = write_options(&p)?;
    let out = out_dir(&p, true)?.unwrap_or_default();

    let speech = read_wav(speech_path)?;
    let music = read_wav(music_path)?;
    let source = match p.get("segments") {
        None | Some("auto") => SegmentSource::Auto,
        Some(f) => SegmentSource::Given(segments::read(f).map_err(|e| format!("{f}: {e}"))?),
    };
    let r = pipeline::run(&speech, &music, source, &s).map_err(|e| e.to_string())?;

    let w = |name: &str, b: &AudioBuf| -> Res<usize> {
        wav::write(out.join(name), b, wopt)
            .map(|r| r.clipped)
            .map_err(|e| format!("{name}: {e}"))
    };
    let clipped = w("mix.wav", &r.mix)?;
    w("music_ducked.wav", &r.music_ducked)?;
    write_text(&out, "segments.csv", &segments::to_csv(&r.segments))?;
    write_text(
        &out,
        "segments_audacity.txt",
        &segments::to_audacity(&r.segments),
    )?;
    write_text(&out, "automation.csv", &r.music_gain.to_csv(0.01))?;
    if let Some(g) = &r.speech_gain {
        write_text(&out, "speech_gate.csv", &g.to_csv(0.01))?;
    }
    if !r.levels.is_empty() {
        write_text(&out, "levels.csv", &levels_to_csv(&r.levels))?;
    }
    if p.flag("debug") {
        write_text(&out, "analysis.csv", &analysis_csv(&r, s.offset))?;
    }
    let rep = report(&r, &s, speech_path, music_path, clipped);
    write_text(&out, "report.txt", &rep)?;
    print!("{rep}");
    println!("Ausgabe: {}", out.display());
    Ok(())
}

fn report(r: &Output, s: &Settings, speech: &str, music: &str, clipped: usize) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "Sprache: {speech}\nMusik:   {music}");
    let total: f64 = r.segments.iter().map(|x| x.duration()).sum();
    let _ = writeln!(
        t,
        "Segmente: {} ({:.1} s Sprache){}",
        r.segments.len(),
        total,
        r.detection.as_ref().map_or(String::new(), |d| format!(
            ", automatisch, {} leise verworfen",
            d.dropped_quiet
        ))
    );
    let _ = writeln!(
        t,
        "Vorher: Sprache {}, Musik {}",
        lufs(r.speech_lufs),
        lufs(r.music_lufs)
    );
    if let Some(l) = s.music_level_lu {
        let _ = writeln!(t, "Musik-Grundpegel {l:+.0} LU → {:+.1} dB", r.music_bed_db);
    }
    match s.depth {
        Depth::Target(tg) => {
            let d: Vec<f64> = r.levels.iter().map(|l| l.depth_db).collect();
            if d.is_empty() {
                let _ = writeln!(t, "Ducking: Abstand {} LU, keine Segmente", tg.gap_lu);
            } else {
                let _ = writeln!(
                    t,
                    "Ducking: Abstand {} LU, Absenkung {:.1}–{:.1} dB",
                    tg.gap_lu,
                    d.iter().copied().fold(f64::INFINITY, f64::min),
                    d.iter().copied().fold(0.0, f64::max)
                );
            }
        }
        Depth::Fixed(db) => {
            let _ = writeln!(t, "Ducking: fest {db:.1} dB");
        }
    }
    match s.gate {
        Some(g) => {
            let _ = writeln!(
                t,
                "Sprach-Gate: −{:.0} dB in Pausen, Schließen {:.1} s",
                g.depth_db, g.close
            );
        }
        None => {
            let _ = writeln!(t, "Sprach-Gate: aus");
        }
    }
    let f = &r.finish;
    let _ = writeln!(
        t,
        "Finish: Ziel {} ({}), Gain {:+.1} dB, Limiter max. {:.1} dB",
        lufs(s.finish.target_lufs),
        if f.measured_on_speech {
            "an den Sprachstellen"
        } else {
            "ganzer Mix"
        },
        f.gain_db,
        f.limiter_max_reduction_db
    );
    let _ = writeln!(
        t,
        "Ergebnis: {}, True Peak {:.1} dBTP, Dauer {:.1} s{}",
        lufs(f.output_lufs),
        f.output_true_peak_dbtp,
        r.mix.duration(),
        if clipped > 0 {
            format!(", {clipped} Samples übersteuert")
        } else {
            String::new()
        }
    );
    t
}

/// 10-ms-Raster: VAD-Wahrscheinlichkeit (Musik-Zeitachse), Gain der Musik, Gain der Sprache.
fn analysis_csv(r: &Output, offset: f64) -> String {
    let mut s = String::from("time_s,vad_prob,music_gain_db,speech_gain_db\n");
    let n = (r.music_gain.duration() / 0.01).floor() as usize;
    for k in 0..=n {
        let t = k as f64 * 0.01;
        let prob = r.detection.as_ref().and_then(|d| {
            let i = (t - offset) / d.frame_s;
            (i >= 0.0)
                .then(|| d.probs.get(i as usize).copied())
                .flatten()
        });
        let _ = writeln!(
            s,
            "{t:.2},{},{:.3},{:.3}",
            prob.map_or(String::new(), |p| format!("{p:.3}")),
            r.music_gain.gain_db_at(t),
            r.speech_gain.as_ref().map_or(0.0, |g| g.gain_db_at(t))
        );
    }
    s
}

fn analyze(a: &[String]) -> Res<()> {
    let p = args::parse(
        a,
        &["out", "vad-threshold", "vad-release", "min-speech"],
        &[],
    )?;
    let [speech_path] = p.positional.as_slice() else {
        return Err("erwartet: ducker analyze <sprache.wav> [-o <ordner>]".into());
    };
    let v = vad_params(&p, VadParams::default())?;
    let speech = read_wav(speech_path)?;
    let d = detect(&speech, &v).map_err(|e| e.to_string())?;
    println!(
        "{speech_path}: {:.1} s, {} Segmente, {:.0} % Sprache, {} leise verworfen",
        speech.duration(),
        d.segments.len(),
        d.speech_fraction() * 100.0,
        d.dropped_quiet
    );
    for sg in &d.segments {
        println!("  {:8.2} – {:8.2} s", sg.start, sg.end);
    }
    if let Some(out) = out_dir(&p, false)? {
        write_text(&out, "segments.csv", &segments::to_csv(&d.segments))?;
        write_text(
            &out,
            "segments_audacity.txt",
            &segments::to_audacity(&d.segments),
        )?;
        let mut csv = String::from("time_s,prob\n");
        for (i, pr) in d.probs.iter().enumerate() {
            let _ = writeln!(csv, "{:.3},{pr:.4}", i as f64 * d.frame_s);
        }
        write_text(&out, "vad.csv", &csv)?;
        println!("Ausgabe: {}", out.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(v: &[&str]) -> args::Parsed {
        let opts: Vec<&str> = PROCESS_OPTS.iter().chain(&VAD_OPTS).copied().collect();
        let v: Vec<String> = v.iter().map(|x| x.to_string()).collect();
        args::parse(&v, &opts, &["debug"]).unwrap()
    }

    #[test]
    fn defaults_are_podcast() {
        assert_eq!(settings(&parsed(&[])).unwrap(), Settings::default());
    }

    #[test]
    fn overrides() {
        let s = settings(&parsed(&[
            "--preset",
            "radio",
            "--gap",
            "14",
            "--gate",
            "aus",
            "--music-level",
            "-10",
            "--pauses",
            "voll",
            "--target",
            "aus",
            "--tail",
            "5",
            "--offset",
            "2,5",
        ]))
        .unwrap();
        assert_eq!(
            s.depth,
            Depth::Target(LoudnessTarget {
                gap_lu: 14.0,
                ..Default::default()
            })
        );
        assert_eq!(s.gate, None);
        assert_eq!(s.music_level_lu, Some(-10.0));
        assert_eq!(s.envelope, PauseStyle::Full.envelope());
        assert_eq!(s.finish.target_lufs, None);
        assert_eq!(s.length, LengthMode::Speech { tail: 5.0 });
        assert_eq!(s.offset, 2.5);

        let s = settings(&parsed(&[
            "--depth",
            "-12",
            "--gate",
            "15",
            "--gate-release",
            "2",
        ]))
        .unwrap();
        assert_eq!(s.depth, Depth::Fixed(12.0));
        let g = s.gate.unwrap();
        assert_eq!((g.depth_db, g.close), (15.0, 2.0));
    }

    #[test]
    fn invalid_combinations() {
        for bad in [
            &["--gap", "12", "--depth", "10"][..],
            &["--preset", "xy"],
            &["--pauses", "x"],
            &["--gate", "aus", "--gate-release", "1"],
            &["--vad-threshold", "2"],
            &["--norm", "x"],
        ] {
            assert!(settings(&parsed(bad)).is_err(), "{bad:?}");
        }
    }
}
