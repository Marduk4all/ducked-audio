//! Eigene Presets der Oberfläche: Ordner im Benutzerprofil, Liste, Laden und Speichern.
//! Das Dateiformat steckt im Kern (`tiu_audio_ducker_core::preset`), die CLI liest dieselben Dateien.

use std::path::{Path, PathBuf};

use tiu_audio_ducker_core::pipeline::Preset;
use tiu_audio_ducker_core::preset::{self, PresetFile};

/// Mit diesem Preset startet die Oberfläche.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    Builtin(Preset),
    File(PathBuf),
}

/// Frühere Programmnamen, jüngster zuerst: (Ordnername macOS/Windows, Ordnername Linux).
const LEGACY_NAMES: [(&str, &str); 2] = [
    ("Ducked Audio", "ducked-audio"),
    ("VoiceOver Ducker", "voiceover-ducker"),
];

/// Programmordner unter einem früheren Namen.
fn legacy_app_dir(name: &str, unix_name: &str) -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support").join(name))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join(name))
    } else {
        env("XDG_CONFIG_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".config")))
            .map(|c| c.join(unix_name))
    }
}

/// Übernimmt Presets und Start-Preset aus dem Ordner eines früheren Programmnamens,
/// falls es den neuen Ordner noch nicht gibt. Pfade im Start-Preset werden angepasst.
pub fn migrate_legacy() {
    let Some(new) = user_dir().and_then(|d| d.parent().map(Path::to_path_buf)) else {
        return;
    };
    for (name, unix_name) in LEGACY_NAMES {
        if let Some(old) = legacy_app_dir(name, unix_name) {
            let _ = migrate(&old, &new);
        }
    }
}

fn migrate(old: &Path, new: &Path) -> std::io::Result<bool> {
    if !old.is_dir() || new.exists() {
        return Ok(false);
    }
    if let Some(parent) = new.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(old, new)?;
    let start = new.join("start-preset.txt");
    if let Ok(text) = std::fs::read_to_string(&start) {
        let (o, n) = (old.to_string_lossy(), new.to_string_lossy());
        std::fs::write(&start, text.replace(o.as_ref(), n.as_ref()))?;
    }
    Ok(true)
}

/// Datei, in der das Start-Preset steht (neben dem Preset-Ordner).
pub fn start_file() -> Option<PathBuf> {
    Some(user_dir()?.parent()?.join("start-preset.txt"))
}

/// Liest das Start-Preset: eine Zeile `builtin:<name>` oder `file:<pfad>`.
pub fn read_start(file: &Path) -> Option<Start> {
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().next()?.trim();
    if let Some(n) = line.strip_prefix("builtin:") {
        Preset::from_name(n.trim()).map(Start::Builtin)
    } else {
        line.strip_prefix("file:")
            .map(|p| Start::File(PathBuf::from(p.trim())))
    }
}

/// Schreibt das Start-Preset; `None` löscht es (dann gilt die eingebaute Vorgabe).
pub fn write_start(file: &Path, start: Option<&Start>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    match start {
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(err(e)),
            _ => Ok(()),
        },
        Some(s) => {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(err)?;
            }
            let line = match s {
                Start::Builtin(p) => format!("builtin:{}\n", p.name()),
                Start::File(p) => format!("file:{}\n", p.display()),
            };
            std::fs::write(file, line).map_err(err)
        }
    }
}

/// Ordner für eigene Presets (wird beim Speichern angelegt).
/// macOS: `~/Library/Application Support/TIU Audio Ducker/Presets`,
/// Windows: `%APPDATA%\TIU Audio Ducker\Presets`, sonst `$XDG_CONFIG_HOME/tiu-audio-ducker/presets`.
pub fn user_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/TIU Audio Ducker/Presets"))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join("TIU Audio Ducker").join("Presets"))
    } else {
        env("XDG_CONFIG_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".config")))
            .map(|c| c.join("tiu-audio-ducker").join("presets"))
    }
}

/// Preset-Dateien eines Ordners, nach Namen sortiert: (Name = Dateiname ohne Endung, Pfad).
pub fn list(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(String, PathBuf)> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(preset::EXTENSION))
        })
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    v.sort_by_key(|(n, _)| n.to_lowercase());
    v
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or("preset".into(), |s| s.to_string_lossy().into_owned())
}

/// Liest eine Preset-Datei; Fehlermeldung mit Dateiname.
pub fn load(path: &Path) -> Result<PresetFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    preset::from_toml(&text, &stem(path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Schreibt eine Preset-Datei (Ordner wird angelegt); der Name kommt aus dem Dateinamen.
pub fn save(path: &Path, mut p: PresetFile) -> Result<PresetFile, String> {
    p.name = stem(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, preset::to_toml(&p)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(p)
}

/// Name als Teil eines Ordnernamens (`<Sprache>-ducked-<Name>`): nur sichere Zeichen.
pub fn folder_label(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "preset".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiu_audio_ducker_core::pipeline::Settings;
    use tiu_audio_ducker_core::wav::SampleFormat;

    #[test]
    fn save_list_and_load() {
        let dir =
            std::env::temp_dir().join(format!("tiu-audio-ducker-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Settings {
            fade_in: 1.5,
            ..Default::default()
        };
        let p = PresetFile {
            name: "egal".into(),
            settings: s,
            format: Some(SampleFormat::Int16),
        };
        let saved = save(&dir.join("Sprecher B.toml"), p.clone()).unwrap();
        assert_eq!(saved.name, "Sprecher B");
        save(&dir.join("alpha.toml"), p).unwrap();
        std::fs::write(dir.join("notiz.txt"), "x").unwrap();
        let l = list(&dir);
        let names: Vec<&str> = l.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["alpha", "Sprecher B"]);
        let back = load(&l[1].1).unwrap();
        assert_eq!(back, saved);
        std::fs::write(dir.join("kaputt.toml"), "[gate]\nx = 1").unwrap();
        let e = load(&dir.join("kaputt.toml")).unwrap_err();
        assert!(e.contains("kaputt.toml") && e.contains("[gate] x"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_preset_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("tiu-audio-ducker-start-{}", std::process::id()));
        let f = dir.join("start-preset.txt");
        assert_eq!(read_start(&f), None);
        let file = Start::File(dir.join("Presets/Mein Preset.toml"));
        write_start(&f, Some(&file)).unwrap();
        assert_eq!(read_start(&f), Some(file));
        write_start(&f, Some(&Start::Builtin(Preset::Radio))).unwrap();
        assert_eq!(read_start(&f), Some(Start::Builtin(Preset::Radio)));
        write_start(&f, None).unwrap();
        assert_eq!(read_start(&f), None);
        write_start(&f, None).unwrap();
        std::fs::write(&f, "builtin:gibtsnicht\n").unwrap();
        assert_eq!(read_start(&f), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_folder_is_moved_once() {
        let base =
            std::env::temp_dir().join(format!("tiu-audio-ducker-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old = base.join("Ducked Audio");
        let new = base.join("TIU Audio Ducker");
        std::fs::create_dir_all(old.join("Presets")).unwrap();
        std::fs::write(old.join("Presets/a.toml"), "name = \"a\"\n").unwrap();
        let start = old.join("start-preset.txt");
        write_start(&start, Some(&Start::File(old.join("Presets/a.toml")))).unwrap();
        assert!(migrate(&old, &new).unwrap());
        assert!(!old.exists());
        assert_eq!(list(&new.join("Presets")).len(), 1);
        assert_eq!(
            read_start(&new.join("start-preset.txt")),
            Some(Start::File(new.join("Presets/a.toml")))
        );
        // zweites Mal: nichts zu tun
        assert!(!migrate(&old, &new).unwrap());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_labels_are_safe() {
        assert_eq!(folder_label("Sprecher B"), "Sprecher-B");
        assert_eq!(folder_label("a/b\\c:d"), "a-b-c-d");
        assert_eq!(folder_label(" ?? "), "preset");
        assert_eq!(folder_label("Hörbuch_2"), "Hörbuch_2");
    }

    #[test]
    fn user_dir_exists_on_this_system() {
        assert!(user_dir().is_some());
    }
}
