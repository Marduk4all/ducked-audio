//! `tiu-audio-ducker` – Musik unter Sprache ducken (Kommandozeile).

mod args;

use tiu_audio_ducker_cli::job::{Job, Res, read_wav, run_job, write_text};

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tiu_audio_ducker_core::align::LengthMode;
use tiu_audio_ducker_core::analysis::vad::{VadParams, detect};
use tiu_audio_ducker_core::automation::envelope::GainAutomation;
use tiu_audio_ducker_core::automation::gate::GateParams;
use tiu_audio_ducker_core::automation::segments;
use tiu_audio_ducker_core::automation::target::LoudnessTarget;
use tiu_audio_ducker_core::pipeline::{Depth, PauseStyle, Preset, Settings};
use tiu_audio_ducker_core::qa::{self, QaLimits};
use tiu_audio_ducker_core::wav::{SampleFormat, WriteOptions};

const HELP: &str = "\
tiu-audio-ducker – Musik unter Sprache ducken (TIU Audio Ducker)

AUFRUF
  tiu-audio-ducker process <sprache.wav> <musik.wav> -o <ordner> [optionen]
  tiu-audio-ducker analyze <sprache.wav> [-o <ordner>] [vad-optionen]
  tiu-audio-ducker batch --music <musik.wav> -o <ordner> <sprache1.wav> … [optionen]
  tiu-audio-ducker batch --list <liste.csv> -o <ordner> [optionen]
  tiu-audio-ducker check <ergebnisordner> [--target LUFS|aus] [--gap LU|aus] [--ceiling DBTP]
  tiu-audio-ducker presets
  tiu-audio-ducker --help | --version

PROCESS – Optionen (überschreiben das Preset)
  --preset NAME        podcast (Standard) | video | radio | hoerbuch   → tiu-audio-ducker presets
  --preset-file DATEI  eigenes Preset (.toml, z. B. aus der Oberfläche gespeichert)
  --segments DATEI     Sprachsegmente als Audacity-Labels oder CSV (Standard: automatisch)
  --offset SEK         Start der Sprache relativ zum Musikbeginn (Standard 0)
  --gap LU             Lautheitsabstand Sprache über Musik (Standard 20)
  --depth DB           stattdessen feste Absenkung in dB
  --music-level LU     ungeduckte Musik so weit unter der Sprache, z. B. -6 | aus
  --pauses STIL        zweistufig | langsam | voll
  --gate DB            Sprachspur in Sprechpausen absenken (Standard 25) | aus
  --gate-release SEK   Schließzeit des Gates (Standard 1,2)
  --tail SEK           Ausgabe endet SEK nach Sprachende (Standard: volle Länge)
  --fade-in SEK        Musik am Anfang einblenden (Standard 0)
  --fade-out SEK       Musik am Ende ausblenden, wenn sie dort abgeschnitten wird (Standard 2)
  --target LUFS        Lautheitsziel des Mixes, z. B. -16 | aus
  --norm ART           sprache (an den Sprachstellen messen) | mix
  --format F           24 (Standard) | 16 (mit Dither) | f32
  --debug              zusätzlich analysis.csv (VAD, Gain-Verläufe im 10-ms-Raster)

VAD-Optionen (process und analyze)
  --vad-threshold P    Segmentbeginn ab Wahrscheinlichkeit P (Standard 0,5)
  --vad-release P      Segmentende unter P (Standard 0,35)
  --min-speech SEK     kürzere Segmente verwerfen (Standard 0,2)

BATCH
  Alle process-Optionen gelten für jeden Auftrag (außer --segments). Ausgabe je Auftrag in
  <ordner>/<name der sprachdatei>/, Übersicht in batch.csv.
  --list DATEI         Zeilen sprache;musik[;offset[;segmente]], Pfade relativ zur Liste
  --jobs N             parallele Aufträge (Standard: Kerne, höchstens 4)

CHECK
  Prüft einen Ergebnisordner: Lautheit, True Peak, Übersteuerung, Abstand Sprache/Musik,
  Musik vor Sprachbeginn abgesenkt, Pegel in Sprechpausen. Exit-Code 2 = nicht bestanden.

AUSGABE (process)
  mix.wav, speech.wav + music_ducked.wav (Stems auf Mix-Pegel, 32 Bit Float),
  segments.csv, segments_audacity.txt, automation.csv, speech_gate.csv, levels.csv,
  report.txt (mit Prüfbericht)
AUSGABE (analyze)
  segments.csv, segments_audacity.txt, vad.csv

Zahlen dürfen ein Dezimalkomma haben. Zeiten in Sekunden.
";

const VAD_OPTS: [&str; 3] = ["vad-threshold", "vad-release", "min-speech"];
const PROCESS_OPTS: [&str; 17] = [
    "preset-file",
    "fade-in",
    "fade-out",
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
            println!("tiu-audio-ducker {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("process") => process(&a[1..]),
        Some("analyze") => analyze(&a[1..]),
        Some("batch") => batch(&a[1..]),
        Some("check") => match check(&a[1..]) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::from(2),
            Err(e) => Err(e),
        },
        Some("presets") => {
            for p in Preset::ALL {
                println!("{:<10} {}", p.name(), p.description());
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "unbekannter Befehl {other:?} – process, batch, analyze, check, presets oder --help"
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
    let mut s = match (p.get("preset"), preset_file(p)?) {
        (Some(_), Some(_)) => return Err("--preset und --preset-file schließen sich aus".into()),
        (_, Some(f)) => f.settings,
        (None, None) => Preset::Podcast.settings(),
        (Some(n), None) => Preset::from_name(n)
            .ok_or_else(|| format!("unbekanntes Preset {n:?} – siehe tiu-audio-ducker presets"))?
            .settings(),
    };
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
    if let Some(x) = p.num("fade-in")? {
        s.fade_in = x.max(0.0);
    }
    if let Some(x) = p.num("fade-out")? {
        s.fade_out = x.max(0.0);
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

/// Eigenes Preset aus `--preset-file` (gleiches Format wie die Oberfläche).
fn preset_file(p: &args::Parsed) -> Res<Option<tiu_audio_ducker_core::preset::PresetFile>> {
    let Some(path) = p.get("preset-file") else {
        return Ok(None);
    };
    let path = Path::new(path);
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stem = path
        .file_stem()
        .map_or("preset".into(), |s| s.to_string_lossy().into_owned());
    tiu_audio_ducker_core::preset::from_toml(&text, &stem)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn write_options(p: &args::Parsed) -> Res<WriteOptions> {
    let format = match p.get("format") {
        Some("24") => SampleFormat::Int24,
        Some("16") => SampleFormat::Int16,
        Some("f32" | "32f" | "float") => SampleFormat::Float32,
        Some(o) => return Err(format!("--format {o:?} – 24, 16 oder f32")),
        // ohne --format: Format aus dem eigenen Preset, sonst 24 Bit
        None => preset_file(p)?
            .and_then(|f| f.format)
            .unwrap_or(SampleFormat::Int24),
    };
    Ok(WriteOptions {
        format,
        dither: format == SampleFormat::Int16,
        ..Default::default()
    })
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

fn process(a: &[String]) -> Res<()> {
    let opts: Vec<&str> = PROCESS_OPTS.iter().chain(&VAD_OPTS).copied().collect();
    let p = args::parse(a, &opts, &["debug"])?;
    let [speech_path, music_path] = p.positional.as_slice() else {
        return Err(
            "erwartet: tiu-audio-ducker process <sprache.wav> <musik.wav> -o <ordner>".into(),
        );
    };
    let s = settings(&p)?;
    let wopt = write_options(&p)?;
    let job = Job {
        speech: speech_path.into(),
        music: music_path.into(),
        offset: None,
        segments: match p.get("segments") {
            None | Some("auto") => None,
            Some(f) => Some(f.into()),
        },
        out: out_dir(&p, true)?.unwrap_or_default(),
    };
    let rep = run_job(&job, &s, wopt, p.flag("debug"))?.text;
    print!("{rep}");
    println!("Ausgabe: {}", job.out.display());
    Ok(())
}

/// Sprache, Musik, Offset, Segmentdatei.
type ListEntry = (PathBuf, PathBuf, Option<f64>, Option<PathBuf>);

/// Auftragsliste: `sprache;musik[;offset[;segmente]]` (auch Komma/Tab), Pfade relativ zur Liste.
/// Leere Zeilen, `#`-Kommentare und eine Kopfzeile werden übersprungen.
fn parse_list(text: &str, dir: &Path) -> Res<Vec<ListEntry>> {
    let mut jobs = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let sep = [';', '\t', ',']
            .into_iter()
            .find(|c| line.contains(*c))
            .unwrap_or(';');
        let f: Vec<&str> = line.split(sep).map(str::trim).collect();
        let first = f[0].to_lowercase();
        if n == 0 && (first == "sprache" || first == "speech") {
            continue;
        }
        if f.len() < 2 || f[0].is_empty() || f[1].is_empty() {
            return Err(format!(
                "Liste Zeile {}: erwartet sprache;musik[;offset[;segmente]]",
                n + 1
            ));
        }
        let path = |x: &str| {
            let p = PathBuf::from(x);
            if p.is_absolute() { p } else { dir.join(p) }
        };
        let offset = match f.get(2).filter(|x| !x.is_empty()) {
            Some(v) => {
                Some(args::number("offset", v).map_err(|e| format!("Liste Zeile {}: {e}", n + 1))?)
            }
            None => None,
        };
        let segs = f
            .get(3)
            .filter(|x| !x.is_empty() && **x != "auto")
            .map(|x| path(x));
        jobs.push((path(f[0]), path(f[1]), offset, segs));
    }
    Ok(jobs)
}

fn batch(a: &[String]) -> Res<()> {
    let mut opts: Vec<&str> = PROCESS_OPTS.iter().chain(&VAD_OPTS).copied().collect();
    opts.retain(|o| *o != "segments");
    opts.extend(["music", "list", "jobs"]);
    let p = args::parse(a, &opts, &["debug"])?;
    let s = settings(&p)?;
    let wopt = write_options(&p)?;
    let out = out_dir(&p, true)?.unwrap_or_default();

    let mut raw: Vec<ListEntry> = Vec::new();
    if let Some(list) = p.get("list") {
        let text = std::fs::read_to_string(list).map_err(|e| format!("{list}: {e}"))?;
        let dir = Path::new(list).parent().unwrap_or(Path::new("."));
        raw.extend(parse_list(&text, dir)?);
    }
    if !p.positional.is_empty() {
        let music = p
            .get("music")
            .ok_or("Sprachdateien angegeben, aber --music fehlt")?;
        raw.extend(
            p.positional
                .iter()
                .map(|sp| (sp.into(), music.into(), None, None)),
        );
    }
    if raw.is_empty() {
        return Err("keine Aufträge: tiu-audio-ducker batch --music musik.wav -o ordner sprache1.wav … oder --list liste.csv".into());
    }
    // Ausgabeordner je Auftrag nach dem Namen der Sprachdatei (eindeutig gemacht)
    let mut jobs: Vec<Job> = Vec::new();
    for (speech, music, offset, segments) in raw {
        let stem = speech
            .file_stem()
            .map_or("auftrag".into(), |x| x.to_string_lossy().into_owned());
        let mut name = stem.clone();
        let mut k = 2;
        while jobs.iter().any(|j| j.out == out.join(&name)) {
            name = format!("{stem}_{k}");
            k += 1;
        }
        jobs.push(Job {
            speech,
            music,
            offset,
            segments,
            out: out.join(name),
        });
    }
    let threads = match p.num("jobs")? {
        Some(n) if n >= 1.0 => n as usize,
        Some(_) => return Err("--jobs muss mindestens 1 sein".into()),
        // Jeder Auftrag hält beide Spuren im Speicher → höchstens 4 parallel.
        None => std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(4),
    }
    .min(jobs.len());
    println!("{} Aufträge, {threads} parallel", jobs.len());

    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Res<bool>>>> =
        jobs.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let debug = p.flag("debug");
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    let r = run_job(job, &s, wopt, debug).map(|r| r.qa.passed());
                    match &r {
                        Ok(ok) => println!(
                            "{} {}",
                            if *ok { "OK  " } else { "PRÜF" },
                            job.out.display()
                        ),
                        Err(e) => println!("FEHL {}: {e}", job.speech.display()),
                    }
                    if let Ok(mut slot) = results[i].lock() {
                        *slot = Some(r);
                    }
                }
            });
        }
    });
    let mut summary = String::from("auftrag;sprache;musik;ergebnis\n");
    let (mut ok, mut warn, mut err) = (0, 0, 0);
    for (job, r) in jobs.iter().zip(&results) {
        let state = match r.lock().ok().and_then(|mut g| g.take()) {
            Some(Ok(true)) => {
                ok += 1;
                "bestanden".to_string()
            }
            Some(Ok(false)) => {
                warn += 1;
                "Prüfung nicht bestanden (siehe report.txt)".to_string()
            }
            Some(Err(e)) => {
                err += 1;
                format!("Fehler: {e}")
            }
            None => {
                err += 1;
                "nicht ausgeführt".to_string()
            }
        };
        let _ = writeln!(
            summary,
            "{};{};{};{state}",
            job.out
                .file_name()
                .map_or(String::new(), |x| x.to_string_lossy().into_owned()),
            job.speech.display(),
            job.music.display()
        );
    }
    write_text(&out, "batch.csv", &summary)?;
    println!(
        "Fertig: {ok} bestanden, {warn} mit Prüfhinweis, {err} Fehler → {}",
        out.join("batch.csv").display()
    );
    if err > 0 {
        return Err(format!("{err} Aufträge fehlgeschlagen"));
    }
    Ok(())
}

/// Liest automation.csv (`time_s,gain_db`, 10-ms-Raster) zurück.
fn read_automation(path: &Path) -> Res<GainAutomation> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut g = Vec::new();
    for line in text.lines().skip(1) {
        let v = line
            .split(',')
            .nth(1)
            .and_then(|x| x.trim().parse::<f32>().ok())
            .ok_or_else(|| format!("{}: Zeile {line:?}", path.display()))?;
        g.push(v);
    }
    Ok(GainAutomation {
        control_rate: 100,
        gain_db: g,
    })
}

fn check(a: &[String]) -> Res<bool> {
    let p = args::parse(a, &["target", "gap", "ceiling"], &[])?;
    let [dir] = p.positional.as_slice() else {
        return Err("erwartet: tiu-audio-ducker check <ergebnisordner>".into());
    };
    let dir = Path::new(dir);
    let mix = read_wav(dir.join("mix.wav"))?;
    let opt_wav = |n: &str| {
        let f = dir.join(n);
        f.exists().then(|| read_wav(&f)).transpose()
    };
    let speech = opt_wav("speech.wav")?;
    let music = opt_wav("music_ducked.wav")?;
    let auto_path = dir.join("automation.csv");
    let auto = auto_path
        .exists()
        .then(|| read_automation(&auto_path))
        .transpose()?;
    let seg_path = dir.join("segments.csv");
    let segs = segments::read(&seg_path).map_err(|e| format!("{}: {e}", seg_path.display()))?;
    let d = QaLimits::default();
    let lim = QaLimits {
        target_lufs: p.num_or_off("target")?.unwrap_or(d.target_lufs),
        gap_lu: p.num_or_off("gap")?.unwrap_or(d.gap_lu),
        ceiling_dbtp: p.num("ceiling")?.unwrap_or(d.ceiling_dbtp),
        ..d
    };
    let q = qa::check(
        &mix,
        speech.as_ref(),
        music.as_ref(),
        auto.as_ref(),
        &segs,
        &lim,
    );
    print!(
        "{}: {} Segmente\n{}",
        dir.display(),
        segs.len(),
        q.to_text()
    );
    Ok(q.passed())
}

fn analyze(a: &[String]) -> Res<()> {
    let p = args::parse(
        a,
        &["out", "vad-threshold", "vad-release", "min-speech"],
        &[],
    )?;
    let [speech_path] = p.positional.as_slice() else {
        return Err("erwartet: tiu-audio-ducker analyze <sprache.wav> [-o <ordner>]".into());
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
    fn preset_file_with_overrides() {
        let dir = std::env::temp_dir().join(format!(
            "tiu-audio-ducker-cli-preset-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("eigen.toml");
        std::fs::write(&f, "[gate]\ndepth_db = 12\n[output]\nformat = \"int16\"\n").unwrap();
        let fs = f.to_str().unwrap();
        let s = settings(&parsed(&["--preset-file", fs, "--gap", "15"])).unwrap();
        assert_eq!(s.gate.unwrap().depth_db, 12.0);
        assert!(matches!(s.depth, Depth::Target(t) if t.gap_lu == 15.0));
        let w = write_options(&parsed(&["--preset-file", fs])).unwrap();
        assert_eq!(w.format, SampleFormat::Int16);
        let w = write_options(&parsed(&["--preset-file", fs, "--format", "24"])).unwrap();
        assert_eq!(w.format, SampleFormat::Int24);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_list() {
        let text = "sprache;musik;offset;segmente\n# Kommentar\n\na.wav;m.wav\n/x/b.wav;m2.wav;2,5;b.txt\nc.wav,m.wav,,auto\n";
        let j = parse_list(text, Path::new("/liste")).unwrap();
        assert_eq!(j.len(), 3);
        assert_eq!(
            j[0],
            ("/liste/a.wav".into(), "/liste/m.wav".into(), None, None)
        );
        assert_eq!(
            j[1],
            (
                "/x/b.wav".into(),
                "/liste/m2.wav".into(),
                Some(2.5),
                Some("/liste/b.txt".into())
            )
        );
        assert_eq!(j[2].3, None);
        assert!(parse_list("nur_eins.wav\n", Path::new(".")).is_err());
        assert!(parse_list("a.wav;m.wav;x\n", Path::new(".")).is_err());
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
            &["--preset", "radio", "--preset-file", "x.toml"],
            &["--preset-file", "/gibt/es/nicht.toml"],
        ] {
            assert!(settings(&parsed(bad)).is_err(), "{bad:?}");
        }
    }
}
