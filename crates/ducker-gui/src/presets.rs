//! Eigene Presets der Oberfläche: Ordner im Benutzerprofil, Liste, Laden und Speichern.
//! Das Dateiformat steckt im Kern (`ducker_core::preset`), die CLI liest dieselben Dateien.

use std::path::{Path, PathBuf};

use ducker_core::preset::{self, PresetFile};

/// Ordner für eigene Presets (wird beim Speichern angelegt).
/// macOS: `~/Library/Application Support/VoiceOver Ducker/Presets`,
/// Windows: `%APPDATA%\VoiceOver Ducker\Presets`, sonst `$XDG_CONFIG_HOME/voiceover-ducker/presets`.
pub fn user_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/VoiceOver Ducker/Presets"))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join("VoiceOver Ducker").join("Presets"))
    } else {
        env("XDG_CONFIG_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".config")))
            .map(|c| c.join("voiceover-ducker").join("presets"))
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
    use ducker_core::pipeline::Settings;
    use ducker_core::wav::SampleFormat;

    #[test]
    fn save_list_and_load() {
        let dir = std::env::temp_dir().join(format!("ducker-presets-{}", std::process::id()));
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
