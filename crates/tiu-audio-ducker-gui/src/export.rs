//! Export im Hintergrund: je Sprachdatei ein Ergebnisordner neben dem Original,
//! `<Name>-ducked-<Preset>/` (mix.wav, Stems, Berichte – wie `tiu-audio-ducker process`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tiu_audio_ducker_cli::job::{Job, JobResult, run_job};
use tiu_audio_ducker_core::pipeline::Settings;
use tiu_audio_ducker_core::wav::WriteOptions;

/// Namensteil der Ergebnisordner.
pub const SUFFIX: &str = "-ducked-";

/// Ergebnisordner für eine Sprachdatei.
pub fn output_dir(speech: &Path, label: &str) -> PathBuf {
    let stem = speech
        .file_stem()
        .map_or("sprache".into(), |s| s.to_string_lossy().into_owned());
    speech
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("{stem}{SUFFIX}{label}"))
}

/// Ergebnisordner, die es schon gibt.
pub fn existing(speech: &[PathBuf], label: &str) -> Vec<PathBuf> {
    speech
        .iter()
        .map(|p| output_dir(p, label))
        .filter(|d| d.exists())
        .collect()
}

/// Was mit vorhandenen Ergebnisordnern passiert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existing {
    Overwrite,
    Skip,
}

/// Ergebnis je Datei.
#[derive(Clone, Debug)]
pub enum FileStatus {
    Done(Box<JobResult>),
    Skipped,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct FileOutcome {
    pub speech: PathBuf,
    pub out: PathBuf,
    pub status: FileStatus,
}

/// Laufender Export; die Oberfläche fragt den Zustand je Frame ab.
pub struct Running {
    pub total: usize,
    pub done: Arc<AtomicUsize>,
    pub cancel: Arc<AtomicBool>,
    /// Gerade bearbeitete Dateien (Name).
    pub active: Arc<Mutex<Vec<String>>>,
    pub results: Arc<Mutex<Vec<Option<FileOutcome>>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// Wartet auf das Ende und liefert die Ergebnisse (in Eingabereihenfolge).
    pub fn finish(mut self) -> Vec<FileOutcome> {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.results
            .lock()
            .map(|mut v| v.drain(..).flatten().collect())
            .unwrap_or_default()
    }
}

/// Auftrag für den Export.
#[derive(Clone)]
pub struct Request {
    pub speech: Vec<PathBuf>,
    pub music: PathBuf,
    pub settings: Settings,
    pub label: String,
    pub write: WriteOptions,
    pub jobs: usize,
    pub existing: Existing,
    /// Wird nach jeder fertigen Datei aufgerufen (z. B. Neuzeichnen anstoßen).
    pub notify: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Startet den Export in Hintergrund-Threads.
pub fn start(req: Request) -> Running {
    let total = req.speech.len();
    let done = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let active = Arc::new(Mutex::new(Vec::new()));
    let results = Arc::new(Mutex::new(vec![None; total]));
    let (d, c, a, r) = (
        done.clone(),
        cancel.clone(),
        active.clone(),
        results.clone(),
    );
    let handle = std::thread::spawn(move || run(req, &d, &c, &a, &r));
    Running {
        total,
        done,
        cancel,
        active,
        results,
        handle: Some(handle),
    }
}

/// Führt den Export aus (blockierend). Abbrechen wirkt zwischen den Dateien.
pub fn run(
    req: Request,
    done: &AtomicUsize,
    cancel: &AtomicBool,
    active: &Mutex<Vec<String>>,
    results: &Mutex<Vec<Option<FileOutcome>>>,
) {
    let next = AtomicUsize::new(0);
    let threads = req.jobs.clamp(1, req.speech.len().max(1));
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(speech) = req.speech.get(i) else {
                        break;
                    };
                    let out = output_dir(speech, &req.label);
                    let name = speech
                        .file_name()
                        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                    let status = if cancel.load(Ordering::Relaxed) {
                        FileStatus::Cancelled
                    } else if req.existing == Existing::Skip && out.exists() {
                        FileStatus::Skipped
                    } else {
                        if let Ok(mut a) = active.lock() {
                            a.push(name.clone());
                        }
                        let job = Job {
                            speech: speech.clone(),
                            music: req.music.clone(),
                            offset: None,
                            segments: None,
                            out: out.clone(),
                        };
                        let r = run_job(&job, &req.settings, req.write, false);
                        if let Ok(mut a) = active.lock() {
                            a.retain(|n| n != &name);
                        }
                        match r {
                            Ok(j) => FileStatus::Done(Box::new(j)),
                            Err(e) => FileStatus::Failed(e),
                        }
                    };
                    if let Ok(mut v) = results.lock() {
                        v[i] = Some(FileOutcome {
                            speech: speech.clone(),
                            out,
                            status,
                        });
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                    if let Some(n) = &req.notify {
                        n();
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiu_audio_ducker_core::AudioBuf;
    use tiu_audio_ducker_core::testsignals as ts;
    use tiu_audio_ducker_core::wav;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "tiu-audio-ducker-gui-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn exports_next_to_speech_and_reports_errors() {
        let dir = temp_dir("export");
        let sr = 16_000;
        let speech = dir.join("sprecher.wav");
        let mut x = ts::wind(sr, 6.0, -45.0, 1);
        let w = ts::pseudo_speech(sr, 2.0, 140.0, -22.0, 2);
        x[2 * sr as usize..4 * sr as usize].copy_from_slice(&w[..2 * sr as usize]);
        wav::write(&speech, &AudioBuf::mono(sr, x), WriteOptions::default()).unwrap();
        let music = dir.join("musik.wav");
        wav::write(
            &music,
            &AudioBuf::mono(sr, ts::pink_noise(sr, 8.0, -16.0, 3)),
            WriteOptions::default(),
        )
        .unwrap();
        let broken = dir.join("kaputt.wav");
        std::fs::write(&broken, b"RIFF").unwrap();

        let req = Request {
            speech: vec![speech.clone(), broken],
            music,
            settings: Settings::default(),
            label: "podcast".into(),
            write: WriteOptions::default(),
            jobs: 2,
            existing: Existing::Overwrite,
            notify: None,
        };
        let out = start(req.clone()).finish();
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0].status, FileStatus::Done(_)));
        assert!(matches!(out[1].status, FileStatus::Failed(_)));
        let d = dir.join("sprecher-ducked-podcast");
        assert_eq!(out[0].out, d);
        for f in ["mix.wav", "speech.wav", "music_ducked.wav", "report.txt"] {
            assert!(d.join(f).exists(), "{f}");
        }
        assert_eq!(existing(&req.speech, "podcast"), vec![d.clone()]);

        // Vorhandene überspringen
        let out = start(Request {
            existing: Existing::Skip,
            ..req
        })
        .finish();
        assert!(matches!(out[0].status, FileStatus::Skipped));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
