//! Oberfläche (egui) im Stil von Leveled Audio: ein Fenster, von oben nach unten
//! 1 Eingabe, 2 Einstellungen, 3 Vorschau, 4 Ergebnis; unten die Export-Leiste.
//! Exportiert wird neben die Sprachdateien (`<Name>-ducked-<Preset>/`);
//! vorhandene Ordner nur nach Rückfrage.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::export::{self, Existing, FileOutcome, FileStatus};
use crate::i18n::Lang;
use crate::playback::{Player, Source};
use crate::presets;
use crate::preview::{self, Preview, WavCache};
use crate::theme::{self, section};
use ducked_audio_core::align::LengthMode;
use ducked_audio_core::automation::envelope::{EnvelopeParams, PauseMode};
use ducked_audio_core::automation::gate::GateParams;
use ducked_audio_core::automation::target::LoudnessTarget;
use ducked_audio_core::pipeline::{Depth, PauseStyle, Preset, Settings};
use ducked_audio_core::preset::PresetFile;
use ducked_audio_core::wav::{SampleFormat, WriteOptions};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, vec2};

/// Name des Programms (Fenstertitel, App-Bundle).
pub const APP_NAME: &str = "Ducked Audio";
/// Fenstertitel: Programmname plus Verfahren.
pub const WINDOW_TITLE: &str = "Ducked Audio – Neural Voice Ducking";
/// Projekt-Website (GitHub Pages).
pub const WEBSITE: &str = "https://marduk4all.github.io/ducked-audio/";

/// Wartezeit nach der letzten Änderung, bevor die Vorschau neu rechnet.
const PREVIEW_DELAY: Duration = Duration::from_millis(400);

/// Kleinster sichtbarer Ausschnitt (s); feiner löst die Vorschau (20 ms je Spalte) nicht auf.
const MIN_SPAN: f64 = 2.0;

/// Sichtbarer Ausschnitt der Vorschau.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    /// Bereich um die Sprache (5 s davor, 10 s danach).
    Speech,
    /// Ganze Länge.
    Whole,
    /// Frei gezoomt/verschoben: Start und Ende (s).
    Custom(f64, f64),
}

/// Begrenzt einen Ausschnitt auf die Länge `dur` (Breite mindestens `MIN_SPAN`).
fn clamp_view((a, b): (f64, f64), dur: f64) -> (f64, f64) {
    let span = (b - a).clamp(MIN_SPAN.min(dur), dur.max(1e-3));
    let a = a.clamp(0.0, (dur - span).max(0.0));
    (a, a + span)
}

/// Zoomt um `center` (Faktor > 1: hinein).
fn zoom_view(v: (f64, f64), center: f64, factor: f64, dur: f64) -> (f64, f64) {
    let c = center.clamp(v.0, v.1);
    let f = factor.max(1e-3);
    let mut a = c - (c - v.0) / f;
    let mut b = c + (v.1 - c) / f;
    // an der Mindestbreite: Mitte halten statt verschieben
    if b - a < MIN_SPAN.min(dur) {
        let h = MIN_SPAN.min(dur) / 2.0;
        (a, b) = (c - h, c + h);
    }
    clamp_view((a, b), dur)
}

/// Was die Vorschau gerechnet hat (Sprache, Musik, Einstellungen).
type Key = (PathBuf, PathBuf, Settings);

struct Finished {
    files: Vec<FileOutcome>,
    seconds: f64,
    cancelled: bool,
}

pub struct App {
    pub lang: Lang,
    pub speech: Vec<PathBuf>,
    pub music: Option<PathBuf>,
    pub preset: Preset,
    /// Geladenes bzw. gespeichertes eigenes Preset (Name, Datei); `None` = eingebautes.
    pub own: Option<(String, PathBuf)>,
    pub settings: Settings,
    base: Settings,
    pause_style: PauseStyle,
    base_pause_style: PauseStyle,
    format: SampleFormat,
    pub jobs: usize,
    // Vorschau
    selected: usize,
    /// Sichtbarer Zeitausschnitt der Vorschau.
    zoom: Zoom,
    cache: WavCache,
    preview: Option<(Key, Result<Preview, String>)>,
    preview_job: Option<(Key, JoinHandle<Result<Preview, String>>)>,
    last_change: Instant,
    // Abhören
    player: Player,
    play_error: Option<String>,
    // Export
    running: Option<(export::Running, Instant)>,
    finished: Option<Finished>,
    confirm: Option<Vec<PathBuf>>,
    message: Option<(bool, String)>,
    /// Flaggen der Sprachumschaltung (beim ersten Frame geladen).
    flags: Option<[egui::TextureHandle; 2]>,
    /// Programm-Icon für die Kopfzeile (beim ersten Frame geladen).
    logo: Option<egui::TextureHandle>,
}

fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(4)
}

/// Pausen-Stil, der zu einer (evtl. geladenen) Hüllkurve passt.
fn pause_style_of(env: &EnvelopeParams) -> PauseStyle {
    let all = [PauseStyle::TwoStage, PauseStyle::Slow, PauseStyle::Full];
    all.into_iter()
        .find(|p| p.envelope() == *env)
        .unwrap_or(match env.pause {
            PauseMode::TwoStage { .. } => PauseStyle::TwoStage,
            PauseMode::Full if env.release >= PauseStyle::Slow.envelope().release => {
                PauseStyle::Slow
            }
            PauseMode::Full => PauseStyle::Full,
        })
}

fn default_pause_style(p: Preset) -> PauseStyle {
    pause_style_of(&p.settings().envelope)
}

fn is_wav(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("wav"))
}

/// Dateiname als Musik erkennen („musik“, „music“ im Namen).
fn looks_like_music(p: &Path) -> bool {
    let n = p
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
    n.contains("musik") || n.contains("music")
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
}

/// Zeit als m:ss.
fn clock(t: f64) -> String {
    let t = t.max(0.0);
    format!(
        "{}:{:02}",
        (t / 60.0).floor() as u64,
        (t % 60.0).floor() as u64
    )
}

impl App {
    /// Programmstart: mit dem gespeicherten Start-Preset.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        presets::migrate_legacy();
        let mut app = Self::new_default(cc);
        if let Some(start) = presets::start_file().and_then(|f| presets::read_start(&f)) {
            app.apply_start(&start);
        }
        app
    }

    /// Ohne Start-Preset (eingebaute Vorgabe) – für Tests und Screenshots.
    pub fn new_default(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(theme::visuals());
        Self::with_lang(Lang::default())
    }

    /// Wählt das Start-Preset (eingebaut oder Datei); Fehler erscheinen als Meldung.
    pub fn apply_start(&mut self, start: &presets::Start) {
        match start {
            presets::Start::Builtin(p) => self.select_builtin(*p),
            presets::Start::File(path) => {
                self.load_preset(path);
                // „Preset geladen“ beim Start nicht melden, Fehler schon
                if matches!(self.message, Some((false, _))) {
                    self.message = None;
                }
            }
        }
    }

    /// Das aktuell gewählte Preset als Start-Preset.
    pub fn current_start(&self) -> presets::Start {
        match &self.own {
            Some((_, path)) => presets::Start::File(path.clone()),
            None => presets::Start::Builtin(self.preset),
        }
    }

    fn select_builtin(&mut self, p: Preset) {
        let offset = self.settings.offset;
        self.own = None;
        self.preset = p;
        self.settings = Settings {
            offset,
            ..p.settings()
        };
        self.base = self.settings;
        self.pause_style = default_pause_style(p);
        self.base_pause_style = self.pause_style;
        self.changed();
    }

    /// Zustand ohne egui-Kontext (für Tests).
    pub fn with_lang(lang: Lang) -> Self {
        let preset = Preset::Podcast;
        let settings = preset.settings();
        App {
            lang,
            speech: Vec::new(),
            music: None,
            preset,
            own: None,
            settings,
            base: settings,
            pause_style: default_pause_style(preset),
            base_pause_style: default_pause_style(preset),
            format: SampleFormat::Int24,
            jobs: default_jobs(),
            selected: 0,
            zoom: Zoom::Speech,
            cache: WavCache::default(),
            preview: None,
            preview_job: None,
            last_change: Instant::now(),
            player: Player::default(),
            play_error: None,
            running: None,
            finished: None,
            confirm: None,
            message: None,
            flags: None,
            logo: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn is_finished(&self) -> bool {
        self.finished.is_some()
    }

    /// Hat die Vorschau ein Ergebnis für den aktuellen Stand?
    pub fn preview_ready(&self) -> bool {
        matches!((&self.preview, self.key()), (Some((k, Ok(_))), Some(cur)) if *k == cur)
    }

    /// Dateien hinzufügen (Dialog oder Ziehen ins Fenster). Nicht-WAV wird ignoriert;
    /// Namen mit „musik“/„music“ werden zur Musik, alles andere zur Sprache.
    pub fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths.into_iter().filter(|p| is_wav(p)) {
            if looks_like_music(&p) {
                self.music = Some(p);
            } else if !self.speech.contains(&p) {
                self.speech.push(p);
            }
        }
        self.changed();
    }

    /// Lädt ein eigenes Preset (der Sprach-Offset bleibt).
    pub fn load_preset(&mut self, path: &Path) {
        match presets::load(path) {
            Ok(p) => {
                self.apply_preset_file(p, path.to_path_buf());
                self.message = Some((
                    false,
                    format!(
                        "{}: {}",
                        self.lang.t("Preset geladen", "Preset loaded"),
                        path.display()
                    ),
                ));
            }
            Err(e) => self.message = Some((true, e)),
        }
    }

    /// Speichert die aktuellen Einstellungen als eigenes Preset (Name = Dateiname).
    pub fn save_preset(&mut self, path: &Path) {
        let p = PresetFile {
            name: String::new(),
            settings: self.settings,
            format: Some(self.format),
        };
        match presets::save(path, p) {
            Ok(p) => {
                self.base = self.settings;
                self.base_pause_style = self.pause_style;
                self.own = Some((p.name, path.to_path_buf()));
                self.message = Some((
                    false,
                    format!(
                        "{}: {}",
                        self.lang.t("Preset gespeichert", "Preset saved"),
                        path.display()
                    ),
                ));
            }
            Err(e) => self.message = Some((true, e)),
        }
    }

    fn apply_preset_file(&mut self, p: PresetFile, path: PathBuf) {
        let offset = self.settings.offset;
        self.settings = Settings {
            offset,
            ..p.settings
        };
        self.base = self.settings;
        self.pause_style = pause_style_of(&self.settings.envelope);
        self.base_pause_style = self.pause_style;
        if let Some(f) = p.format {
            self.format = f;
        }
        self.own = Some((p.name, path));
        self.changed();
    }

    pub fn set_music(&mut self, p: PathBuf) {
        self.music = Some(p);
        self.changed();
    }

    fn changed(&mut self) {
        self.last_change = Instant::now();
        self.selected = self.selected.min(self.speech.len().saturating_sub(1));
    }

    fn label(&self) -> String {
        match &self.own {
            Some((name, _)) => presets::folder_label(name),
            None => self.preset.name().to_string(),
        }
    }

    fn write_options(&self) -> WriteOptions {
        WriteOptions {
            format: self.format,
            dither: self.format == SampleFormat::Int16,
            ..Default::default()
        }
    }

    fn key(&self) -> Option<Key> {
        Some((
            self.speech.get(self.selected)?.clone(),
            self.music.clone()?,
            self.settings,
        ))
    }

    // ------------------------------------------------------------ Vorschau

    fn poll_preview(&mut self, ctx: &egui::Context) {
        if let Some((_, h)) = &self.preview_job
            && h.is_finished()
            && let Some((k, h)) = self.preview_job.take()
        {
            let r = h
                .join()
                .unwrap_or_else(|_| Err("Vorschau abgestürzt".into()));
            self.player
                .set_clip(r.as_ref().ok().and_then(|p| p.audio.clone()));
            self.preview = Some((k, r));
        }
        let Some(key) = self.key() else {
            return;
        };
        let current = self.preview.as_ref().is_some_and(|(k, _)| *k == key);
        let pending = self.preview_job.as_ref().is_some_and(|(k, _)| *k == key);
        if current || pending || self.running.is_some() {
            return;
        }
        if self.preview_job.is_some() {
            // Alte Rechnung läuft noch – danach neu starten.
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let wait = PREVIEW_DELAY.saturating_sub(self.last_change.elapsed());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        let cache = self.cache.clone();
        let (sp, mu, s) = key.clone();
        let c = ctx.clone();
        let h = std::thread::spawn(move || {
            let r = preview::compute(&cache, &sp, &mu, &s);
            c.request_repaint();
            r
        });
        self.preview_job = Some((key, h));
    }

    // ------------------------------------------------------------ Export

    fn start(&mut self) {
        self.message = None;
        let ex = export::existing(&self.speech, &self.label());
        if ex.is_empty() {
            self.launch(Existing::Overwrite);
        } else {
            self.confirm = Some(ex);
        }
    }

    fn launch(&mut self, existing: Existing) {
        self.confirm = None;
        let Some(music) = self.music.clone() else {
            return;
        };
        self.finished = None;
        let req = export::Request {
            speech: self.speech.clone(),
            music,
            settings: self.settings,
            label: self.label(),
            write: self.write_options(),
            jobs: self.jobs,
            existing,
            notify: None,
        };
        self.running = Some((export::start(req), Instant::now()));
    }

    fn poll_export(&mut self, ctx: &egui::Context) {
        let Some((r, _)) = &self.running else {
            return;
        };
        if !r.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(150));
            return;
        }
        if let Some((r, started)) = self.running.take() {
            let cancelled = r.cancel.load(std::sync::atomic::Ordering::Relaxed);
            self.finished = Some(Finished {
                files: r.finish(),
                seconds: started.elapsed().as_secs_f64(),
                cancelled,
            });
        }
    }

    // ---------------------------------------------------------------- UI

    fn ui_input(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        // Sprache
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(l.t("Sprache", "Speech"))
                    .strong()
                    .color(theme::ACCENT),
            );
            if ui
                .button(l.t("Sprachdateien hinzufügen…", "Add speech files…"))
                .clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter("WAV", &["wav", "WAV"])
                    .pick_files()
            {
                for f in files {
                    if !self.speech.contains(&f) {
                        self.speech.push(f);
                    }
                }
                self.changed();
            }
            if !self.speech.is_empty() && ui.button(l.t("Alle entfernen", "Remove all")).clicked() {
                self.speech.clear();
                self.changed();
            }
        });
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("speech")
            .max_height(110.0)
            .show(ui, |ui| {
                for (i, p) in self.speech.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text(l.t("Entfernen", "Remove"))
                            .clicked()
                        {
                            remove = Some(i);
                        }
                        ui.label(format!("🎤 {}", file_name(p)))
                            .on_hover_text(p.display().to_string());
                    });
                }
            });
        if let Some(i) = remove {
            self.speech.remove(i);
            self.changed();
        }
        // Musik
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(l.t("Musik", "Music"))
                    .strong()
                    .color(theme::ACCENT),
            );
            if ui.button(l.t("Musik wählen…", "Choose music…")).clicked()
                && let Some(f) = rfd::FileDialog::new()
                    .add_filter("WAV", &["wav", "WAV"])
                    .pick_file()
            {
                self.set_music(f);
            }
            match &self.music {
                Some(m) => {
                    ui.label(format!("🎵 {}", file_name(m)))
                        .on_hover_text(m.display().to_string());
                }
                None => {
                    ui.label(egui::RichText::new(l.t("keine gewählt", "none chosen")).weak());
                }
            }
        });
        // Offset
        ui.horizontal(|ui| {
            let name = ui
                .label(l.t("Sprache beginnt bei", "Speech starts at"))
                .on_hover_text(l.t(
                    "Start der Sprache relativ zum Musikbeginn",
                    "Start of the speech relative to the start of the music",
                ));
            if ui
                .add(num_slider(
                    l,
                    &mut self.settings.offset,
                    0.0..=120.0,
                    "s",
                    1,
                ))
                .labelled_by(name.id)
                .changed()
            {
                self.changed();
            }
        });
        ui.label(
            egui::RichText::new(l.t(
                "Dateien lassen sich auch ins Fenster ziehen. Namen mit „musik“ oder „music“ werden zur Musik.",
                "You can also drag files into the window. Names containing “music” or “musik” become the music.",
            ))
            .weak(),
        );
        let n = self.speech.len();
        if n > 0 && self.music.is_some() {
            ui.label(
                egui::RichText::new(match l {
                    Lang::De => format!("{n} Sprachdatei(en) mit Musik"),
                    Lang::En => format!("{n} speech file(s) with music"),
                })
                .strong()
                .color(theme::TEAL),
            );
        } else {
            ui.label(
                egui::RichText::new(l.t(
                    "Mindestens eine Sprachdatei und eine Musik wählen",
                    "Choose at least one speech file and a music file",
                ))
                .weak(),
            );
        }
    }

    fn ui_presets(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui.horizontal_wrapped(|ui| {
            let name = ui.label("Preset");
            let mut chosen = None;
            let mut chosen_own: Option<PathBuf> = None;
            let current = match &self.own {
                Some((n, _)) => n.clone(),
                None => self.preset.name().to_string(),
            };
            egui::ComboBox::from_id_salt("preset")
                .selected_text(current)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for p in Preset::ALL {
                        if ui
                            .selectable_label(self.own.is_none() && self.preset == p, p.name())
                            .on_hover_text(preset_text(l, p))
                            .clicked()
                        {
                            chosen = Some(p);
                        }
                    }
                    let own = presets::user_dir().map(|d| presets::list(&d)).unwrap_or_default();
                    if !own.is_empty() {
                        ui.separator();
                        ui.label(egui::RichText::new(l.t("Eigene", "Custom")).small().weak());
                        for (n, path) in own {
                            let sel = self.own.as_ref().is_some_and(|(_, p)| *p == path);
                            if ui
                                .selectable_label(sel, &n)
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                chosen_own = Some(path);
                            }
                        }
                    }
                })
                .response
                .labelled_by(name.id);
            if let Some(path) = chosen_own {
                self.load_preset(&path);
            }
            if ui
                .button(l.t("Laden…", "Load…"))
                .on_hover_text(l.t(
                    "Eigenes Preset aus einer Datei laden (.toml)",
                    "Load a custom preset from a file (.toml)",
                ))
                .clicked()
            {
                let mut d = rfd::FileDialog::new().add_filter("Preset", &["toml"]);
                if let Some(dir) = presets::user_dir().filter(|d| d.is_dir()) {
                    d = d.set_directory(dir);
                }
                if let Some(path) = d.pick_file() {
                    self.load_preset(&path);
                }
            }
            if ui
                .button(l.t("Speichern…", "Save…"))
                .on_hover_text(l.t(
                    "Aktuelle Einstellungen als eigenes Preset speichern; im Preset-Ordner gespeicherte erscheinen in der Auswahl",
                    "Save the current settings as a custom preset; presets in the preset folder appear in the list",
                ))
                .clicked()
            {
                let mut d = rfd::FileDialog::new()
                    .add_filter("Preset", &["toml"])
                    .set_file_name(format!("{}.toml", self.label()));
                if let Some(dir) = presets::user_dir()
                    && std::fs::create_dir_all(&dir).is_ok()
                {
                    d = d.set_directory(dir);
                }
                if let Some(path) = d.save_file() {
                    let path = if path.extension().is_none() {
                        path.with_extension("toml")
                    } else {
                        path
                    };
                    self.save_preset(&path);
                }
            }
            if let Some(p) = chosen {
                self.select_builtin(p);
            }
            if ui
                .button(l.t("Zurücksetzen", "Reset"))
                .on_hover_text(l.t(
                    "Alle Werte auf das gewählte bzw. geladene Preset zurücksetzen",
                    "Reset all values to the selected or loaded preset",
                ))
                .clicked()
            {
                let offset = self.settings.offset;
                self.settings = Settings {
                    offset,
                    ..self.base
                };
                self.pause_style = self.base_pause_style;
                self.changed();
            }
            if let Some(file) = presets::start_file() {
                let cur = self.current_start();
                let saved = presets::read_start(&file);
                let default = presets::Start::Builtin(Preset::Podcast);
                let mut on = saved.as_ref().unwrap_or(&default) == &cur;
                if ui
                    .checkbox(&mut on, l.t("Beim Start", "On start"))
                    .on_hover_text(l.t(
                        "Mit diesem Preset startet die App (gespeicherter Stand, ohne spätere Änderungen). Aus: wieder „podcast“.",
                        "The app starts with this preset (saved state, without later changes). Off: back to “podcast”.",
                    ))
                    .changed()
                {
                    let r = presets::write_start(&file, on.then_some(&cur).filter(|c| **c != default));
                    if let Err(e) = r {
                        self.message = Some((true, e));
                    }
                }
            }
        });
        let mut text = match &self.own {
            Some((_, path)) => format!(
                "{} · {}",
                l.t("Eigenes Preset", "Custom preset"),
                path.display()
            ),
            None => preset_text(l, self.preset).to_string(),
        };
        let modified = Settings {
            offset: self.base.offset,
            ..self.settings
        } != self.base;
        if modified {
            text.push_str(l.t(" – angepasst", " – modified"));
        }
        ui.label(egui::RichText::new(text).weak());
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let before = (self.settings, self.pause_style, self.format);
        let s = &mut self.settings;

        group(ui, l, l.t("Ducking", "Ducking"), "g-duck", |ui, fine| {
            let mut fixed = matches!(s.depth, Depth::Fixed(_));
            let mode = row(ui, l.t("Art", "Mode"), l.t(
                "Lautheitsabstand: Tiefe je Segment so, dass die Sprache den Abstand über der Musik hat. Fest: immer gleich tief.",
                "Loudness gap: depth per segment so that speech sits this far above the music. Fixed: always the same depth.",
            ));
            egui::ComboBox::from_id_salt("depth-mode")
                .selected_text(if fixed {
                    l.t("feste Absenkung", "fixed depth")
                } else {
                    l.t("Lautheitsabstand", "loudness gap")
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut fixed, false, l.t("Lautheitsabstand", "loudness gap"));
                    ui.selectable_value(&mut fixed, true, l.t("feste Absenkung", "fixed depth"));
                })
                .response
                .labelled_by(mode);
            ui.end_row();
            if fixed != matches!(s.depth, Depth::Fixed(_)) {
                s.depth = if fixed {
                    Depth::Fixed(12.0)
                } else {
                    Depth::Target(LoudnessTarget::default())
                };
            }
            match &mut s.depth {
                Depth::Target(t) => {
                    if fine {
                        f64_row(
                            ui,
                            l,
                            l.t("Mindestens absenken", "Minimum depth"),
                            l.t(
                                "Auch bei leiser Musik mindestens so tief",
                                "At least this deep, even with quiet music",
                            ),
                            &mut t.min_depth_db,
                            0.0..=20.0,
                            "dB",
                            1,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Höchstens absenken", "Maximum depth"),
                            l.t("Nie tiefer als dies", "Never deeper than this"),
                            &mut t.max_depth_db,
                            6.0..=40.0,
                            "dB",
                            1,
                        );
                    } else {
                        f64_row(
                            ui,
                            l,
                            l.t("Abstand Sprache über Musik", "Speech above music"),
                            l.t(
                                "Wie weit die Sprache lauter ist als die Musik unter ihr",
                                "How much louder the speech is than the music beneath it",
                            ),
                            &mut t.gap_lu,
                            3.0..=30.0,
                            "LU",
                            1,
                        );
                    }
                }
                Depth::Fixed(d) => {
                    if !fine {
                        f32_row(
                            ui,
                            l,
                            l.t("Absenkung", "Depth"),
                            l.t(
                                "Musik während der Sprache um so viel leiser",
                                "Music this much quieter during speech",
                            ),
                            d,
                            1.0..=40.0,
                            "dB",
                            1,
                        );
                    }
                }
            }
        });

        group(ui, l, l.t("Pausen", "Pauses"), "g-pause", |ui, fine| {
            let env = &mut s.envelope;
            if fine {
                f64_row(
                    ui,
                    l,
                    l.t("Vorlauf", "Pre-roll"),
                    l.t(
                        "So lange vor Sprachbeginn ist die Musik ganz unten",
                        "The music is fully down this long before speech starts",
                    ),
                    &mut env.preroll,
                    0.0..=2.0,
                    "s",
                    2,
                );
                f64_row(
                    ui,
                    l,
                    l.t("Absenken", "Attack"),
                    l.t("Dauer des Absenkens", "Duration of the fade down"),
                    &mut env.attack,
                    0.05..=2.0,
                    "s",
                    2,
                );
                f64_row(
                    ui,
                    l,
                    l.t("Halten", "Hold"),
                    l.t("Haltezeit nach Sprachende", "Hold time after speech ends"),
                    &mut env.hold,
                    0.0..=3.0,
                    "s",
                    2,
                );
                f64_row(
                    ui,
                    l,
                    l.t("Zurückblenden", "Release"),
                    l.t("Dauer des Zurückblendens", "Duration of the fade back up"),
                    &mut env.release,
                    0.1..=6.0,
                    "s",
                    2,
                );
                f64_row(
                    ui,
                    l,
                    l.t("Pausen überbrücken bis", "Bridge pauses up to"),
                    l.t(
                        "Kürzere Sprechpausen lassen die Musik unten",
                        "Shorter pauses keep the music down",
                    ),
                    &mut env.bridge_gap,
                    0.0..=10.0,
                    "s",
                    1,
                );
                if let PauseMode::TwoStage {
                    block_gap,
                    pause_fraction,
                } = &mut env.pause
                {
                    f64_row(
                        ui,
                        l,
                        l.t("Block-Lücke", "Block gap"),
                        l.t(
                            "Sätze mit kürzeren Lücken bilden einen Block",
                            "Sentences with shorter gaps form a block",
                        ),
                        block_gap,
                        1.0..=30.0,
                        "s",
                        1,
                    );
                    let mut pct = *pause_fraction as f64 * 100.0;
                    if f64_row(ui, l, l.t("Tiefe in Pausen", "Depth in pauses"),
                        l.t("Anteil der Sprachabsenkung, der in Pausen innerhalb eines Blocks bleibt", "Share of the speech depth kept during pauses within a block"),
                        &mut pct, 0.0..=100.0, "%", 0) {
                        *pause_fraction = (pct / 100.0) as f32;
                    }
                }
            } else {
                let name = row(ui, l.t("Pausen-Stil", "Pause style"), l.t(
                    "Zweistufig: in Pausen halb abgesenkt. Langsam zurück: weiches, spätes Zurückblenden. Voll: Musik kommt in jeder Pause ganz zurück.",
                    "Two-stage: half depth in pauses. Slow: late, gentle return. Full: music comes fully back in every pause.",
                ));
                let mut st = self.pause_style;
                egui::ComboBox::from_id_salt("pause-style")
                    .selected_text(pause_text(l, st))
                    .show_ui(ui, |ui| {
                        for p in [PauseStyle::TwoStage, PauseStyle::Slow, PauseStyle::Full] {
                            ui.selectable_value(&mut st, p, pause_text(l, p));
                        }
                    })
                    .response
                    .labelled_by(name);
                ui.end_row();
                if st != self.pause_style {
                    self.pause_style = st;
                    *env = st.envelope();
                }
            }
        });

        group(ui, l, l.t("Musik", "Music"), "g-music", |ui, fine| {
            if fine {
                let mut cut = matches!(s.length, LengthMode::Speech { .. });
                let name = row(
                    ui,
                    l.t("Länge", "Length"),
                    l.t(
                        "Volle Länge oder Ende kurz nach der Sprache",
                        "Full length or end shortly after the speech",
                    ),
                );
                egui::ComboBox::from_id_salt("length")
                    .selected_text(if cut {
                        l.t("bis Sprachende + Nachlauf", "speech end + tail")
                    } else {
                        l.t("volle Länge", "full length")
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut cut, false, l.t("volle Länge", "full length"));
                        ui.selectable_value(
                            &mut cut,
                            true,
                            l.t("bis Sprachende + Nachlauf", "speech end + tail"),
                        );
                    })
                    .response
                    .labelled_by(name);
                ui.end_row();
                if cut != matches!(s.length, LengthMode::Speech { .. }) {
                    s.length = if cut {
                        LengthMode::Speech { tail: 5.0 }
                    } else {
                        LengthMode::Longest
                    };
                }
                if let LengthMode::Speech { tail } = &mut s.length {
                    f64_row(
                        ui,
                        l,
                        l.t("Nachlauf", "Tail"),
                        l.t(
                            "So lange läuft die Musik nach der Sprache weiter",
                            "How long the music continues after the speech",
                        ),
                        tail,
                        0.0..=30.0,
                        "s",
                        1,
                    );
                }
                f64_row(
                    ui,
                    l,
                    l.t("Ausblenden", "Fade out"),
                    l.t(
                        "Am Ende ausblenden, wenn die Musik dort abgeschnitten wird",
                        "Fade out at the end if the music is cut there",
                    ),
                    &mut s.fade_out,
                    0.0..=15.0,
                    "s",
                    1,
                );
            } else {
                opt_row(
                    ui,
                    l,
                    l.t("Musik leiser stellen", "Lower the music"),
                    l.t(
                        "Ungeduckte Musik so weit unter der Sprache (wird nur leiser, nie lauter)",
                        "Un-ducked music this far below the speech (only lowers, never raises)",
                    ),
                    &mut s.music_level_lu,
                    -6.0,
                    -30.0..=0.0,
                    "LU",
                    1,
                );
                f64_row(
                    ui,
                    l,
                    l.t("Einblenden", "Fade in"),
                    l.t(
                        "Musik am Anfang einblenden",
                        "Fade the music in at the start",
                    ),
                    &mut s.fade_in,
                    0.0..=10.0,
                    "s",
                    1,
                );
            }
        });

        group(
            ui,
            l,
            l.t("Sprach-Gate", "Speech gate"),
            "g-gate",
            |ui, fine| {
                if fine {
                    if let Some(g) = &mut s.gate {
                        f64_row(
                            ui,
                            l,
                            l.t("Vorlauf", "Pre-roll"),
                            l.t(
                                "So lange vor Sprachbeginn ist das Gate ganz offen",
                                "The gate is fully open this long before speech",
                            ),
                            &mut g.preroll,
                            0.0..=1.0,
                            "s",
                            2,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Öffnen", "Open"),
                            l.t("Dauer des Öffnens", "Opening time"),
                            &mut g.open,
                            0.01..=1.0,
                            "s",
                            2,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Halten", "Hold"),
                            l.t("Haltezeit nach Sprachende", "Hold time after speech ends"),
                            &mut g.hold,
                            0.0..=2.0,
                            "s",
                            2,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Pausen offen bis", "Stay open for pauses up to"),
                            l.t(
                                "Kürzere Pausen bleiben offen (kein Pumpen zwischen Wörtern)",
                                "Shorter pauses stay open (no pumping between words)",
                            ),
                            &mut g.bridge_gap,
                            0.0..=3.0,
                            "s",
                            1,
                        );
                    } else {
                        ui.label(egui::RichText::new(l.t("Gate ist aus", "Gate is off")).weak());
                        ui.end_row();
                    }
                } else {
                    let mut on = s.gate.is_some();
                    let name = row(
                        ui,
                        l.t("Gate an", "Gate on"),
                        l.t(
                            "Senkt die Sprachspur zwischen den Sätzen ab (Wind, Rauschen)",
                            "Lowers the speech track between sentences (wind, noise)",
                        ),
                    );
                    ui.checkbox(&mut on, "").labelled_by(name);
                    ui.end_row();
                    if on != s.gate.is_some() {
                        s.gate = on.then(GateParams::default);
                    }
                    if let Some(g) = &mut s.gate {
                        f32_row(
                            ui,
                            l,
                            l.t("Absenkung", "Depth"),
                            l.t(
                                "So viel leiser in Sprechpausen",
                                "This much quieter in speech pauses",
                            ),
                            &mut g.depth_db,
                            3.0..=40.0,
                            "dB",
                            0,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Schließzeit", "Release"),
                            l.t(
                                "Wie weich das Gate nach der Sprache schließt",
                                "How gently the gate closes after speech",
                            ),
                            &mut g.close,
                            0.1..=5.0,
                            "s",
                            1,
                        );
                    }
                }
            },
        );

        group(
            ui,
            l,
            l.t("Spracherkennung", "Speech detection"),
            "g-vad",
            |ui, fine| {
                let v = &mut s.vad;
                if fine {
                    f64_row(
                        ui,
                        l,
                        l.t("Lücken schließen bis", "Close gaps up to"),
                        l.t(
                            "Kürzere Lücken zwischen erkannten Stücken werden geschlossen",
                            "Shorter gaps between detected pieces are closed",
                        ),
                        &mut v.merge_gap,
                        0.0..=1.0,
                        "s",
                        2,
                    );
                    let mut gate = v.min_level_db.map(f64::from);
                    if opt_row(
                        ui,
                        l,
                        l.t("Mindestpegel", "Minimum level"),
                        l.t(
                            "Leisere Segmente gelten nicht als Sprache (ferne Stimmen)",
                            "Quieter segments don't count as speech (distant voices)",
                        ),
                        &mut gate,
                        -55.0,
                        -80.0..=-20.0,
                        "dBFS",
                        0,
                    ) {
                        v.min_level_db = gate.map(|x| x as f32);
                    }
                } else {
                    f32_row(ui, l, l.t("Empfindlichkeit", "Threshold"),
                    l.t("Sprache beginnt ab dieser Wahrscheinlichkeit (Silero). Kleiner = empfindlicher.", "Speech starts at this probability (Silero). Lower = more sensitive."),
                    &mut v.threshold, 0.1..=0.95, "", 2);
                    let max = v.threshold;
                    f32_row(
                        ui,
                        l,
                        l.t("Ende unter", "Ends below"),
                        l.t(
                            "Sprache endet unter dieser Wahrscheinlichkeit",
                            "Speech ends below this probability",
                        ),
                        &mut v.release,
                        0.05..=max,
                        "",
                        2,
                    );
                    f64_row(
                        ui,
                        l,
                        l.t("Mindestlänge", "Minimum length"),
                        l.t(
                            "Kürzere Stücke werden verworfen",
                            "Shorter pieces are discarded",
                        ),
                        &mut v.min_speech,
                        0.0..=1.0,
                        "s",
                        2,
                    );
                }
            },
        );

        group(
            ui,
            l,
            l.t("Lautheit und Limiter", "Loudness and limiter"),
            "g-loud",
            |ui, fine| {
                if fine {
                    if let Some(lim) = &mut s.finish.limiter {
                        f64_row(
                            ui,
                            l,
                            l.t("Vorausschau", "Lookahead"),
                            l.t("Vorausschau des Limiters", "Limiter lookahead"),
                            &mut lim.lookahead_ms,
                            1.0..=20.0,
                            "ms",
                            1,
                        );
                        f64_row(
                            ui,
                            l,
                            l.t("Rücklaufzeit", "Release"),
                            l.t("Rücklaufzeit des Limiters", "Limiter release time"),
                            &mut lim.release_ms,
                            10.0..=500.0,
                            "ms",
                            0,
                        );
                    }
                } else {
                    opt_row(
                        ui,
                        l,
                        l.t("Lautheitsziel", "Loudness target"),
                        l.t(
                            "−16 Podcast, −14 Streaming, −23 Rundfunk",
                            "−16 podcast, −14 streaming, −23 broadcast",
                        ),
                        &mut s.finish.target_lufs,
                        -16.0,
                        -30.0..=-8.0,
                        "LUFS",
                        1,
                    );
                    let name = row(ui, l.t("Gemessen", "Measured"), l.t(
                    "An den Sprachstellen: die Sprache trifft das Ziel. Ganzer Mix: inklusive Musikteile.",
                    "On speech: the speech hits the target. Whole mix: including music-only parts.",
                ));
                    let on_speech = l.t("an den Sprachstellen", "on speech");
                    let whole = l.t("ganzer Mix", "whole mix");
                    egui::ComboBox::from_id_salt("norm")
                        .selected_text(if s.normalize_on_speech {
                            on_speech
                        } else {
                            whole
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.normalize_on_speech, true, on_speech);
                            ui.selectable_value(&mut s.normalize_on_speech, false, whole);
                        })
                        .response
                        .labelled_by(name);
                    ui.end_row();
                    if let Some(lim) = &mut s.finish.limiter {
                        f64_row(
                            ui,
                            l,
                            l.t("Ceiling", "Ceiling"),
                            l.t(
                                "Höchster True Peak des Mixes",
                                "Highest true peak of the mix",
                            ),
                            &mut lim.ceiling_dbtp,
                            -6.0..=0.0,
                            "dBTP",
                            1,
                        );
                    }
                }
            },
        );

        let format = &mut self.format;
        group(ui, l, l.t("Ausgabe", "Output"), "g-out", |ui, fine| {
            if fine {
                ui.label(egui::RichText::new(l.t(
                    "Je Sprachdatei ein Ordner daneben: mix.wav, speech.wav, music_ducked.wav, Segmente, Automation, report.txt",
                    "One folder per speech file next to it: mix.wav, speech.wav, music_ducked.wav, segments, automation, report.txt",
                )).weak());
                ui.end_row();
                return;
            }
            let name = row(
                ui,
                l.t("Format", "Format"),
                l.t(
                    "Format von mix.wav (Einzelspuren immer 32 Bit Float)",
                    "Format of mix.wav (stems always 32-bit float)",
                ),
            );
            egui::ComboBox::from_id_salt("format")
                .selected_text(format_text(*format))
                .show_ui(ui, |ui| {
                    for f in [
                        SampleFormat::Int24,
                        SampleFormat::Int16,
                        SampleFormat::Float32,
                    ] {
                        ui.selectable_value(format, f, format_text(f));
                    }
                })
                .response
                .labelled_by(name);
            ui.end_row();
        });

        if (self.settings, self.pause_style, self.format) != before {
            self.changed();
        }
    }

    fn ui_preview(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let view = self.view_range();
        let dur = match &self.preview {
            Some((_, Ok(p))) => Some(p.duration),
            _ => None,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(l.t("Ausschnitt", "View"));
            if ui
                .selectable_label(self.zoom == Zoom::Speech, l.t("Sprachbereich", "Speech region"))
                .clicked()
            {
                self.zoom = Zoom::Speech;
            }
            if ui
                .selectable_label(self.zoom == Zoom::Whole, l.t("Gesamt", "Whole"))
                .clicked()
            {
                self.zoom = Zoom::Whole;
            }
            if let (Some(v), Some(d)) = (view, dur) {
                // um die Abspielmarke zoomen, wenn sie sichtbar ist, sonst um die Mitte
                let t = self.player.position();
                let c = if self.player.has_clip() && t >= v.0 && t <= v.1 {
                    t
                } else {
                    (v.0 + v.1) / 2.0
                };
                let span = v.1 - v.0;
                if ui
                    .add_enabled(span > d.min(MIN_SPAN) + 1e-6, egui::Button::new("+"))
                    .on_hover_text(l.t("Hineinzoomen", "Zoom in"))
                    .clicked()
                {
                    let (a, b) = zoom_view(v, c, 2.0, d);
                    self.zoom = Zoom::Custom(a, b);
                }
                if ui
                    .add_enabled(span < d - 1e-6, egui::Button::new("−"))
                    .on_hover_text(l.t("Herauszoomen", "Zoom out"))
                    .clicked()
                {
                    let (a, b) = zoom_view(v, c, 0.5, d);
                    self.zoom = Zoom::Custom(a, b);
                }
                ui.label(
                    egui::RichText::new(l.t(
                        "Zoom: Pinch oder Strg/⌘ + Mausrad · Verschieben: seitlich wischen, Umschalt + Mausrad oder Leiste",
                        "Zoom: pinch or Ctrl/⌘ + wheel · Pan: swipe sideways, Shift + wheel or the bar",
                    ))
                    .small()
                    .weak(),
                );
            }
        });
        self.ui_listen(ui);
        if self.speech.len() > 1 {
            ui.horizontal(|ui| {
                let name = ui.label(l.t("Datei", "File"));
                let mut sel = self.selected;
                egui::ComboBox::from_id_salt("preview-file")
                    .selected_text(file_name(&self.speech[sel]))
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, p) in self.speech.iter().enumerate() {
                            ui.selectable_value(&mut sel, i, file_name(p));
                        }
                    })
                    .response
                    .labelled_by(name.id);
                if sel != self.selected {
                    self.selected = sel;
                    self.player.stop();
                    self.player.seek(0.0);
                    self.last_change = Instant::now() - PREVIEW_DELAY;
                }
            });
        }
        let busy = self.preview_job.is_some() || !self.preview_ready();
        match &self.preview {
            Some((_, Ok(p))) => {
                let range = view.unwrap_or((0.0, p.duration));
                let playhead = self.player.has_clip().then(|| self.player.position());
                let act = draw_preview(ui, l, p, range, busy, playhead);
                if let Some(t) = act.seek {
                    self.player.seek(t);
                }
                if let Some((a, b)) = act.view {
                    self.zoom = Zoom::Custom(a, b);
                }
                ui.horizontal_wrapped(|ui| {
                    let f = |v: Option<f64>| v.map_or("–".into(), |x| l.num(x, 1));
                    ui.label(format!(
                        "{} {} LUFS · True Peak {} dBTP · Limiter {} dB · {} {} dB · {} {}",
                        l.t("Sprache", "Speech"),
                        f(p.output_lufs),
                        l.num(p.true_peak_dbtp, 1),
                        l.num(p.limiter_db, 1),
                        l.t("Musik-Grundpegel", "Music bed"),
                        l.num(p.music_bed_db, 1),
                        p.segments.len(),
                        l.t("Segmente", "segments"),
                    ));
                });
                qa_lines(ui, l, &p.qa, false);
            }
            Some((_, Err(e))) => {
                ui.colored_label(theme::ERROR, e);
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(theme::ACCENT));
                    ui.label(l.t("Vorschau wird berechnet …", "Computing preview …"));
                });
            }
        }
    }

    /// Abhören: Start/Stopp, Quelle (geduckt / ohne Ducking / nur Musik), Position.
    fn ui_listen(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let range = self.view_range();
        let ready = self.player.has_clip() && range.is_some();
        let playing = self.player.is_playing();
        ui.horizontal_wrapped(|ui| {
            let text = if playing {
                l.t("■ Stopp", "■ Stop")
            } else {
                l.t("▶ Abhören", "▶ Listen")
            };
            let b = ui
                .add_enabled(ready, egui::Button::new(text).min_size(vec2(96.0, 0.0)))
                .on_hover_text(l.t(
                    "Leertaste: Start/Stopp · in die Grafik klicken: Position setzen",
                    "Space: start/stop · click the graph to set the position",
                ));
            if b.clicked() {
                self.toggle_play(range);
            }
            ui.label(l.t("Quelle", "Source"));
            let mut src = self.player.source();
            for (v, de, en, tip_de, tip_en) in [
                (
                    Source::Mix,
                    "Ergebnis",
                    "Result",
                    "fertiger Mix: geduckt, normalisiert, limitiert",
                    "final mix: ducked, normalised, limited",
                ),
                (
                    Source::Unducked,
                    "Ohne Ducking",
                    "Without ducking",
                    "Sprache und Musik ohne Absenkung (gleicher Pegel, ohne Limiter) – zum Vergleich",
                    "speech and music without ducking (same level, no limiter) – for comparison",
                ),
                (
                    Source::Music,
                    "Nur Musik",
                    "Music only",
                    "nur die geduckte Musik",
                    "only the ducked music",
                ),
            ] {
                ui.selectable_value(&mut src, v, l.t(de, en))
                    .on_hover_text(l.t(tip_de, tip_en));
            }
            if src != self.player.source() {
                self.player.set_source(src);
            }
            if let Some(Some((_, Ok(p)))) = ready.then_some(&self.preview) {
                let t = self.player.position();
                ui.label(
                    egui::RichText::new(format!(
                        "{},{} / {}",
                        clock(t),
                        (t.fract() * 10.0).floor() as u32,
                        clock(p.duration)
                    ))
                    .monospace(),
                );
            }
        });
        if let Some(e) = &self.play_error {
            ui.colored_label(
                theme::ERROR,
                format!(
                    "{}: {e}",
                    l.t("Abhören nicht möglich", "Playback unavailable")
                ),
            );
        }
    }

    /// Sichtbarer Zeitausschnitt der Vorschau.
    pub fn view_range(&self) -> Option<(f64, f64)> {
        match &self.preview {
            Some((_, Ok(p))) => Some(match self.zoom {
                Zoom::Speech => p.speech_range(),
                Zoom::Whole => (0.0, p.duration),
                Zoom::Custom(a, b) => clamp_view((a, b), p.duration),
            }),
            _ => None,
        }
    }

    /// Läuft die Abspielmarke rechts aus dem Ausschnitt, blättert er weiter (gleiche Breite).
    fn follow_playhead(&mut self) {
        let (Some((a, b)), Some((_, Ok(p)))) = (self.view_range(), &self.preview) else {
            return;
        };
        let t = self.player.position();
        if t > b && t < p.duration && b < p.duration {
            let span = b - a;
            let (a, b) = clamp_view((t - span * 0.05, t + span * 0.95), p.duration);
            self.zoom = Zoom::Custom(a, b);
        }
    }

    /// Start/Stopp; außerhalb des sichtbaren Ausschnitts beginnt die Wiedergabe an dessen Anfang.
    fn toggle_play(&mut self, range: Option<(f64, f64)>) {
        if self.player.is_playing() {
            self.player.stop();
            return;
        }
        if let Some((a, b)) = range {
            let t = self.player.position();
            if t < a || t >= b - 0.05 {
                self.player.seek(a);
            }
        }
        self.play_error = self.player.play().err();
    }

    /// Rückfrage, wenn Ergebnisordner schon existieren.
    fn ui_confirm(&mut self, ctx: &egui::Context) {
        let Some(list) = &self.confirm else {
            return;
        };
        let l = self.lang;
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("overwrite")).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.label(
                egui::RichText::new(l.t("Ordner überschreiben?", "Overwrite folders?"))
                    .heading()
                    .strong()
                    .color(theme::ACCENT),
            );
            ui.label(format!(
                "{} {}",
                list.len(),
                l.t(
                    "Ergebnisordner gibt es schon:",
                    "result folder(s) already exist:"
                )
            ));
            for p in list.iter().take(8) {
                ui.monospace(file_name(p));
            }
            if list.len() > 8 {
                ui.label(format!("… {} {}", l.t("und", "and"), list.len() - 8));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(l.t("Überschreiben", "Overwrite"))
                                .color(Color32::WHITE),
                        )
                        .fill(theme::ACCENT),
                    )
                    .clicked()
                {
                    choice = Some(Some(Existing::Overwrite));
                }
                if ui
                    .button(l.t("Vorhandene überspringen", "Skip existing"))
                    .clicked()
                {
                    choice = Some(Some(Existing::Skip));
                }
                if ui.button(l.t("Abbrechen", "Cancel")).clicked() {
                    choice = Some(None);
                }
            });
        });
        match choice {
            Some(Some(e)) => self.launch(e),
            Some(None) => self.confirm = None,
            None => {}
        }
    }

    fn ui_run(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        if let Some((r, started)) = &self.running {
            let done = r.done.load(std::sync::atomic::Ordering::Relaxed);
            let cancelling = r.cancel.load(std::sync::atomic::Ordering::Relaxed);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(theme::ACCENT));
                let (text, color) = if cancelling {
                    (
                        l.t("Status: wird abgebrochen …", "Status: cancelling …")
                            .to_string(),
                        theme::GOLD,
                    )
                } else {
                    (
                        match l {
                            Lang::De => format!(
                                "Status: in Arbeit – {done} von {} Dateien fertig ({:.0} s)",
                                r.total,
                                started.elapsed().as_secs_f64()
                            ),
                            Lang::En => format!(
                                "Status: working – {done} of {} files done ({:.0} s)",
                                r.total,
                                started.elapsed().as_secs_f64()
                            ),
                        },
                        theme::ACCENT,
                    )
                };
                ui.label(egui::RichText::new(text).strong().color(color));
            });
            ui.horizontal(|ui| {
                let active = r.active.lock().map(|a| a.join(", ")).unwrap_or_default();
                ui.add(
                    egui::ProgressBar::new(done as f32 / r.total.max(1) as f32)
                        .text(if active.is_empty() {
                            format!("{done} {} {}", l.t("von", "of"), r.total)
                        } else {
                            active
                        })
                        .fill(theme::ACCENT)
                        .desired_width(320.0),
                );
                if !cancelling && ui.button(l.t("Abbrechen", "Cancel")).clicked() {
                    r.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
        } else {
            let ok = !self.speech.is_empty() && self.music.is_some();
            ui.horizontal_wrapped(|ui| {
                let enabled = ok && self.confirm.is_none();
                if ui
                    .add_enabled(
                        enabled,
                        theme::primary_button(l.t("▶ Exportieren", "▶ Export"), enabled),
                    )
                    .on_hover_text(format!(
                        "{}: Name{}{}/",
                        l.t(
                            "Schreibt neben jede Sprachdatei einen Ordner",
                            "Writes a folder next to each speech file"
                        ),
                        export::SUFFIX,
                        self.label()
                    ))
                    .clicked()
                {
                    self.start();
                }
                let jobs_label = ui.label(l.t("Parallele Dateien", "Parallel files"));
                ui.add(egui::Slider::new(&mut self.jobs, 1..=8))
                    .labelled_by(jobs_label.id);
                let weak = ui.visuals().weak_text_color();
                let (text, color) = match &self.finished {
                    _ if !ok => (
                        l.t(
                            "Status: bereit, sobald Sprache und Musik gewählt sind",
                            "Status: ready once speech and music are chosen",
                        )
                        .to_string(),
                        weak,
                    ),
                    None => (
                        l.t("Status: bereit", "Status: ready").to_string(),
                        theme::TEAL,
                    ),
                    Some(f) if f.cancelled => (
                        l.t("Status: abgebrochen", "Status: cancelled").to_string(),
                        theme::GOLD,
                    ),
                    Some(f) => {
                        let err = f
                            .files
                            .iter()
                            .filter(|o| matches!(o.status, FileStatus::Failed(_)))
                            .count();
                        if err > 0 {
                            (
                                match l {
                                    Lang::De => format!("Status: fertig, {err} Fehler"),
                                    Lang::En => format!("Status: done, {err} error(s)"),
                                },
                                theme::ERROR,
                            )
                        } else {
                            (
                                l.t("Status: fertig ✔", "Status: done ✔").to_string(),
                                theme::OK,
                            )
                        }
                    }
                };
                ui.label(egui::RichText::new(text).strong().color(color));
            });
        }
        if let Some((err, m)) = &self.message {
            let color = if *err { theme::ERROR } else { theme::OK };
            ui.colored_label(color, m);
        }
    }

    fn ui_result(&mut self, ui: &mut egui::Ui) {
        let Some(f) = &self.finished else {
            return;
        };
        let l = self.lang;
        let count =
            |pred: fn(&FileStatus) -> bool| f.files.iter().filter(|o| pred(&o.status)).count();
        let ok = count(|s| matches!(s, FileStatus::Done(_)));
        let err = count(|s| matches!(s, FileStatus::Failed(_)));
        ui.label(format!(
            "{}{ok} ok, {err} {}, {} {} – {} s",
            if f.cancelled {
                l.t("Abgebrochen. ", "Cancelled. ")
            } else {
                ""
            },
            l.t("Fehler", "errors"),
            f.files.len(),
            l.t("gesamt", "total"),
            l.num(f.seconds, 1),
        ));
        egui::Grid::new("result")
            .striped(true)
            .num_columns(7)
            .spacing([18.0, 6.0])
            .show(ui, |ui| {
                for h in [
                    l.t("Datei", "File"),
                    "Status",
                    l.t("Segmente", "Segments"),
                    "LUFS",
                    "dBTP",
                    "Limiter",
                    l.t("Prüfung", "Check"),
                ] {
                    ui.label(egui::RichText::new(h).strong());
                }
                ui.end_row();
                for o in &f.files {
                    ui.label(file_name(&o.speech))
                        .on_hover_text(o.out.display().to_string());
                    match &o.status {
                        FileStatus::Done(j) => {
                            ui.label("ok");
                            ui.label(j.segments.to_string());
                            ui.label(j.output_lufs.map_or("–".into(), |v| l.num(v, 1)));
                            ui.label(l.num(j.true_peak_dbtp, 1));
                            ui.label(format!("{} dB", l.num(j.limiter_db, 1)));
                            if j.qa.passed() {
                                ui.colored_label(theme::OK, l.t("bestanden ✔", "passed ✔"));
                            } else {
                                ui.colored_label(theme::GOLD, l.t("Hinweise", "notes"));
                            }
                        }
                        other => {
                            let (t, c) = match other {
                                FileStatus::Skipped => {
                                    (l.t("übersprungen", "skipped").to_string(), theme::GOLD)
                                }
                                FileStatus::Cancelled => {
                                    (l.t("abgebrochen", "cancelled").to_string(), theme::GOLD)
                                }
                                FileStatus::Failed(e) => {
                                    (format!("{}: {e}", l.t("Fehler", "error")), theme::ERROR)
                                }
                                FileStatus::Done(_) => (String::new(), theme::OK),
                            };
                            ui.colored_label(c, t);
                            for _ in 0..5 {
                                ui.label("");
                            }
                        }
                    }
                    ui.end_row();
                }
            });
        egui::CollapsingHeader::new(l.t("Prüfberichte", "Check reports"))
            .id_salt("qa-reports")
            .show(ui, |ui| {
                for o in &f.files {
                    if let FileStatus::Done(j) = &o.status {
                        ui.label(egui::RichText::new(file_name(&o.speech)).strong());
                        qa_lines(ui, l, &j.qa, true);
                        ui.add_space(4.0);
                    }
                }
            });
        let first = f
            .files
            .iter()
            .find(|o| o.out.exists())
            .map(|o| o.out.clone());
        if let Some(dir) = first
            && ui.button(l.t("Ordner öffnen", "Open folder")).clicked()
        {
            open_folder(&dir);
        }
    }
}

// ------------------------------------------------------------ Bausteine

fn preset_text(l: Lang, p: Preset) -> &'static str {
    match (l, p) {
        (Lang::De, _) => p.description(),
        (Lang::En, Preset::Podcast) => "−16 LUFS, gap 20 LU, music −6 LU, full pauses, gate 25 dB",
        (Lang::En, Preset::Video) => "−14 LUFS, gap 12 LU, music −6 LU, two-stage pauses",
        (Lang::En, Preset::Radio) => "−23 LUFS, gap 10 LU, music −6 LU, slow return",
        (Lang::En, Preset::Audiobook) => "−18 LUFS, gap 18 LU, music −10 LU, slow return",
    }
}

fn pause_text(l: Lang, p: PauseStyle) -> &'static str {
    match p {
        PauseStyle::TwoStage => l.t("zweistufig", "two-stage"),
        PauseStyle::Slow => l.t("langsam zurück", "slow return"),
        PauseStyle::Full => l.t("voll zurück", "full return"),
    }
}

fn format_text(f: SampleFormat) -> &'static str {
    match f {
        SampleFormat::Int24 => "24 Bit",
        SampleFormat::Int16 => "16 Bit (Dither)",
        SampleFormat::Float32 => "32 Bit Float",
    }
}

/// Einklappbare Gruppe mit Grundeinstellungen und „Feineinstellungen“ (wie Leveled Audio).
fn group(
    ui: &mut egui::Ui,
    l: Lang,
    title: &str,
    id: &str,
    mut body: impl FnMut(&mut egui::Ui, bool),
) {
    egui::CollapsingHeader::new(title)
        .id_salt(id)
        .default_open(false)
        .show(ui, |ui| {
            egui::Grid::new(format!("{id}-p"))
                .num_columns(2)
                .spacing([12.0, 4.0])
                .show(ui, |ui| body(ui, false));
            egui::CollapsingHeader::new(l.t("Feineinstellungen", "Fine tuning"))
                .id_salt(format!("{id}-fein"))
                .show(ui, |ui| {
                    egui::Grid::new(format!("{id}-f"))
                        .num_columns(2)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| body(ui, true));
                });
        });
}

/// Bezeichnung in der linken Spalte (mit Hilfetext); liefert die Id für `labelled_by`.
fn row(ui: &mut egui::Ui, label: &str, help: &str) -> egui::Id {
    ui.label(label).on_hover_text(help).id
}

fn num_slider<'a>(
    l: Lang,
    v: &'a mut f64,
    range: std::ops::RangeInclusive<f64>,
    unit: &str,
    decimals: usize,
) -> egui::Slider<'a> {
    let suffix = if unit.is_empty() {
        String::new()
    } else {
        format!(" {unit}")
    };
    egui::Slider::new(v, range)
        .suffix(suffix)
        .fixed_decimals(decimals)
        .clamping(egui::SliderClamping::Always)
        .custom_formatter(move |x, _| l.num(x, decimals))
        .custom_parser(|s| s.trim().replace(',', ".").parse().ok())
}

#[allow(clippy::too_many_arguments)]
fn f64_row(
    ui: &mut egui::Ui,
    l: Lang,
    label: &str,
    help: &str,
    v: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    unit: &str,
    decimals: usize,
) -> bool {
    let name = row(ui, label, help);
    let c = ui
        .add(num_slider(l, v, range, unit, decimals))
        .on_hover_text(help)
        .labelled_by(name)
        .changed();
    ui.end_row();
    c
}

#[allow(clippy::too_many_arguments)]
fn f32_row(
    ui: &mut egui::Ui,
    l: Lang,
    label: &str,
    help: &str,
    v: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    unit: &str,
    decimals: usize,
) -> bool {
    let mut x = *v as f64;
    let r = (*range.start() as f64)..=(*range.end() as f64);
    let c = f64_row(ui, l, label, help, &mut x, r, unit, decimals);
    if c {
        *v = x as f32;
    }
    c
}

/// Schalter plus Regler für einen optionalen Wert.
#[allow(clippy::too_many_arguments)]
fn opt_row(
    ui: &mut egui::Ui,
    l: Lang,
    label: &str,
    help: &str,
    v: &mut Option<f64>,
    default: f64,
    range: std::ops::RangeInclusive<f64>,
    unit: &str,
    decimals: usize,
) -> bool {
    let name = row(ui, label, help);
    let mut changed = false;
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui
            .checkbox(&mut on, "")
            .on_hover_text(help)
            .labelled_by(name)
            .changed()
        {
            *v = on.then_some(default);
            changed = true;
        }
        if let Some(x) = v {
            changed |= ui
                .add(num_slider(l, x, range, unit, decimals))
                .on_hover_text(help)
                .labelled_by(name)
                .changed();
        } else {
            ui.label(egui::RichText::new(l.t("aus", "off")).weak());
        }
    });
    ui.end_row();
    changed
}

/// Prüfpunkte farbig (✔ grün, ✗ rot, Info grau).
fn qa_lines(ui: &mut egui::Ui, l: Lang, q: &ducked_audio_core::qa::QaReport, all: bool) {
    for i in &q.items {
        let (mark, color) = match i.pass {
            Some(true) => ("✔", theme::OK),
            Some(false) => ("✗", theme::ERROR),
            None => ("·", ui.visuals().weak_text_color()),
        };
        if !all && i.pass != Some(false) {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(color, mark);
            ui.label(egui::RichText::new(qa_name(l, i.name)).strong());
            ui.label(egui::RichText::new(&i.detail).weak());
        });
    }
    if !all && q.passed() {
        ui.colored_label(theme::OK, l.t("Prüfung bestanden ✔", "Check passed ✔"));
    }
}

fn qa_name(l: Lang, de: &'static str) -> &'static str {
    match (l, de) {
        (Lang::De, _) => de,
        (_, "Lautheit an Sprachstellen") => "Loudness on speech",
        (_, "Lautheit") => "Loudness",
        (_, "Übersteuerte Samples") => "Clipped samples",
        (_, "Abstand Sprache/Musik") => "Speech/music gap",
        (_, "Musik vor Sprachbeginn unten") => "Music down before speech",
        (_, "Sprachspur in Pausen") => "Speech track in pauses",
        _ => de,
    }
}

/// Text mit hellem Hintergrund (Beschriftung über der Wellenform).
fn tag(painter: &egui::Painter, pos: Pos2, text: &str, font: &egui::FontId, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    let r = Rect::from_min_size(pos, galley.size()).expand2(vec2(4.0, 1.0));
    painter.rect_filled(r, 4.0, Color32::WHITE.gamma_multiply(0.85));
    painter.galley(pos, galley, color);
}

/// Zeitachse mit Sprache (oben), Musik vorher/nachher (unten), Gain-Kurve (gold)
/// und Sprachsegmenten (goldener Hintergrund), im Zeitbereich `range`.
/// Was in der Grafik bedient wurde.
#[derive(Default)]
struct PreviewAction {
    /// Angeklickte Zeit (Abspielposition setzen).
    seek: Option<f64>,
    /// Neuer Ausschnitt (gezoomt oder verschoben).
    view: Option<(f64, f64)>,
}

/// Zeichnet die Vorschau samt Scrollleiste und wertet Klick, Zoom und Verschieben aus.
fn draw_preview(
    ui: &mut egui::Ui,
    l: Lang,
    p: &Preview,
    range: (f64, f64),
    busy: bool,
    playhead: Option<f64>,
) -> PreviewAction {
    let (t0, t1) = (range.0, range.1.max(range.0 + 0.1));
    let w = ui.available_width().max(200.0);
    let h = 210.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), egui::Sense::click_and_drag());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Image,
            true,
            l.t("Vorschaugrafik", "Preview graph"),
        )
    });
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, Color32::WHITE);
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.25)),
        egui::StrokeKind::Inside,
    );
    let pad = 10.0;
    let axis = 16.0;
    let top = 18.0;
    let inner = Rect::from_min_max(rect.min + vec2(pad, top), rect.max - vec2(pad, pad + axis));
    let split = inner.top() + inner.height() * 0.42;
    let sp_rect = Rect::from_min_max(inner.min, Pos2::new(inner.right(), split - 6.0));
    let mu_rect = Rect::from_min_max(Pos2::new(inner.left(), split + 6.0), inner.max);
    let x_of = |t: f64| inner.left() + ((t - t0) / (t1 - t0)) as f32 * inner.width();
    let t_of = |x: f32| t0 + ((x - inner.left()) / inner.width()) as f64 * (t1 - t0);

    // Sprachsegmente
    for s in &p.segments {
        if s.end < t0 || s.start > t1 {
            continue;
        }
        let r = Rect::from_min_max(
            Pos2::new(x_of(s.start.max(t0)), inner.top()),
            Pos2::new(
                x_of(s.end.min(t1)).max(x_of(s.start.max(t0)) + 1.0),
                inner.bottom(),
            ),
        );
        painter.rect_filled(r, 0.0, theme::GOLD.gamma_multiply(0.16));
    }

    // Pegel in dB → Höhe (−48 … 0 dBFS)
    let mag = |v: f32| ((20.0 * v.max(1e-6).log10() + 48.0) / 48.0).clamp(0.0, 1.0);
    let cols = inner.width().max(1.0) as usize;
    let span = |c: usize| {
        let a = p.col(t_of(inner.left() + c as f32));
        let e = p.col(t_of(inner.left() + c as f32 + 1.0)).max(a + 1);
        (a, e.min(p.gain_db.len()))
    };
    let col_max = |data: &[f32], (a, e): (usize, usize)| {
        data[a.min(e)..e].iter().copied().fold(0.0f32, f32::max)
    };
    let mut gain_pts = Vec::with_capacity(cols);
    let gy = |g: f32| mu_rect.top() + (-g / 36.0).clamp(0.0, 1.0) * mu_rect.height();
    for c in 0..cols {
        let x = inner.left() + c as f32 + 0.5;
        let sp = span(c);
        // Sprache: symmetrisch um die Mitte
        let m = (mag(col_max(&p.speech, sp)) * sp_rect.height() / 2.0).max(0.5);
        let cy = sp_rect.center().y;
        painter.line_segment(
            [Pos2::new(x, cy - m), Pos2::new(x, cy + m)],
            Stroke::new(1.0, theme::TEAL),
        );
        // Musik: von unten, vorher (Lavendel) und nachher (Indigo)
        let b = mag(col_max(&p.music_before, sp)) * mu_rect.height();
        let a = mag(col_max(&p.music_after, sp)) * mu_rect.height();
        let y0 = mu_rect.bottom();
        painter.line_segment(
            [Pos2::new(x, y0), Pos2::new(x, y0 - b)],
            Stroke::new(1.0, theme::GHOST),
        );
        painter.line_segment(
            [Pos2::new(x, y0), Pos2::new(x, y0 - a)],
            Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.85)),
        );
        // Gain: tiefster Wert der Spalte
        let g = p.gain_db[sp.0.min(sp.1)..sp.1]
            .iter()
            .copied()
            .fold(0.0f32, f32::min);
        gain_pts.push(Pos2::new(x, gy(g)));
    }
    painter.add(egui::Shape::line(gain_pts, Stroke::new(2.0, theme::GOLD)));

    // Beschriftung
    let font = egui::FontId::proportional(11.0);
    let weak = ui.visuals().weak_text_color();
    tag(
        &painter,
        rect.left_top() + vec2(pad, 3.0),
        l.t("Sprache", "Speech"),
        &font,
        theme::TEAL,
    );
    tag(
        &painter,
        Pos2::new(inner.left(), split - 6.0),
        l.t(
            "Musik (hell: vor dem Ducking) · Gain (gold)",
            "Music (light: before ducking) · gain (gold)",
        ),
        &font,
        theme::ACCENT,
    );
    // Zeitachse
    let dur = t1 - t0;
    let step = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0]
        .into_iter()
        .find(|s| dur / s <= 10.0)
        .unwrap_or(600.0);
    let mut t = (t0 / step).ceil() * step;
    while t <= t1 + 1e-9 {
        let x = x_of(t);
        painter.line_segment(
            [
                Pos2::new(x, inner.bottom()),
                Pos2::new(x, inner.bottom() + 3.0),
            ],
            Stroke::new(1.0, weak),
        );
        let align = if x - inner.left() < 16.0 {
            egui::Align2::LEFT_TOP
        } else if inner.right() - x < 16.0 {
            egui::Align2::RIGHT_TOP
        } else {
            egui::Align2::CENTER_TOP
        };
        painter.text(
            Pos2::new(x, inner.bottom() + 4.0),
            align,
            clock(t),
            font.clone(),
            weak,
        );
        t += step;
    }
    if busy {
        painter.text(
            rect.right_top() + vec2(-10.0, 3.0),
            egui::Align2::RIGHT_TOP,
            l.t("wird aktualisiert …", "updating …"),
            font.clone(),
            theme::ACCENT,
        );
    }
    // Abspielposition
    if let Some(t) = playhead.filter(|t| *t >= t0 && *t <= t1) {
        let x = x_of(t);
        painter.line_segment(
            [
                Pos2::new(x, inner.top() - 4.0),
                Pos2::new(x, inner.bottom()),
            ],
            Stroke::new(2.0, theme::ACCENT),
        );
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(x - 5.0, inner.top() - 9.0),
                Pos2::new(x + 5.0, inner.top() - 9.0),
                Pos2::new(x, inner.top() - 3.0),
            ],
            theme::ACCENT,
            Stroke::NONE,
        ));
    }
    let mut act = PreviewAction {
        seek: resp
            .interact_pointer_pos()
            .filter(|_| resp.is_pointer_button_down_on() || resp.clicked())
            .map(|pos| t_of(pos.x.clamp(inner.left(), inner.right())).clamp(0.0, p.duration)),
        view: None,
    };
    // Zoom (Pinch, Strg/⌘ + Rad) um die Maus, Verschieben mit seitlichem Scrollen
    if let Some(pos) = resp.hover_pos() {
        let (zoom, dx) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.x));
        let mut v = (t0, t1);
        if (zoom - 1.0).abs() > 1e-4 {
            v = zoom_view(v, t_of(pos.x), zoom as f64, p.duration);
        }
        if dx != 0.0 {
            let shift = -(dx / inner.width()) as f64 * (v.1 - v.0);
            v = clamp_view((v.0 + shift, v.1 + shift), p.duration);
        }
        if v != (t0, t1) {
            act.view = Some(v);
        }
    }
    // Maus: Zeit und Gain
    if let Some(pos) = resp.hover_pos()
        && inner.x_range().contains(pos.x)
    {
        painter.line_segment(
            [
                Pos2::new(pos.x, inner.top()),
                Pos2::new(pos.x, inner.bottom()),
            ],
            Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.5)),
        );
        let t = t_of(pos.x);
        let speech = p.segments.iter().any(|s| s.start <= t && t <= s.end);
        resp.on_hover_text(format!(
            "{} · {} {} dB{}\n{}",
            clock(t) + &format!(",{}", ((t.fract() * 10.0).floor() as u32)),
            l.t("Musik", "music"),
            l.num(p.gain_db[p.col(t)] as f64, 1),
            if speech {
                l.t(" · Sprache", " · speech")
            } else {
                ""
            },
            l.t("Klicken: hier abhören", "Click: listen from here"),
        ));
    }
    if let Some(v) = scrollbar(ui, l, (t0, t1), p.duration) {
        act.view = Some(v);
    }
    act
}

/// Horizontale Scrollleiste unter der Vorschau; gibt einen neuen Ausschnitt zurück.
fn scrollbar(ui: &mut egui::Ui, l: Lang, (t0, t1): (f64, f64), dur: f64) -> Option<(f64, f64)> {
    let w = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 12.0), egui::Sense::click_and_drag());
    let resp = resp.on_hover_text(l.t("Ziehen: Ausschnitt verschieben", "Drag: move the view"));
    let painter = ui.painter_at(rect);
    let track = rect.shrink2(vec2(10.0, 2.0));
    painter.rect_filled(track, 4.0, theme::GHOST.gamma_multiply(0.6));
    let x = |t: f64| track.left() + (t / dur.max(1e-9)) as f32 * track.width();
    let thumb = Rect::from_min_max(
        Pos2::new(x(t0), track.top()),
        Pos2::new(x(t1).max(x(t0) + 8.0), track.bottom()),
    );
    let active = resp.hovered() || resp.dragged();
    painter.rect_filled(
        thumb,
        4.0,
        theme::ACCENT.gamma_multiply(if active { 0.8 } else { 0.5 }),
    );
    // Ziehen oder Klick: Mitte des Ausschnitts unter den Zeiger
    let pos = resp
        .interact_pointer_pos()
        .filter(|_| resp.dragged() || resp.clicked())?;
    let t = ((pos.x - track.left()) / track.width()) as f64 * dur;
    let half = (t1 - t0) / 2.0;
    let v = clamp_view((t - half, t + half), dur);
    (v != (t0, t1)).then_some(v)
}

fn open_folder(dir: &Path) {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(cmd).arg(dir).spawn();
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_export(&ctx);
        self.poll_preview(&ctx);
        self.player.tick();
        if self.player.is_playing() {
            ctx.request_repaint_after(Duration::from_millis(30));
            self.follow_playhead();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Space))
            && !ctx.egui_wants_keyboard_input()
            && self.player.has_clip()
        {
            self.toggle_play(self.view_range());
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() && self.running.is_none() {
            self.add_files(dropped);
        }
        let busy = self.running.is_some();
        let bar = egui::Frame::side_top_panel(ui.style())
            .fill(theme::BAR)
            .stroke(Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.35)));
        egui::Panel::bottom("run")
            .min_size(56.0)
            .frame(bar)
            .show(ui, |ui| {
                ui.add_space(6.0);
                self.ui_run(ui);
                ui.add_space(6.0);
            });
        let l = self.lang;
        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                let logo = self.logo.get_or_insert_with(|| {
                    let img = eframe::icon_data::from_png_bytes(include_bytes!(
                        "../../../assets/icon-256.png"
                    ))
                    .map(|d| {
                        egui::ColorImage::from_rgba_unmultiplied(
                            [d.width as usize, d.height as usize],
                            &d.rgba,
                        )
                    })
                    .unwrap_or_else(|_| egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]));
                    ui.ctx()
                        .load_texture("app-icon", img, egui::TextureOptions::LINEAR)
                });
                ui.add(egui::Image::new(&*logo).fit_to_exact_size(vec2(30.0, 30.0)));
                ui.label(
                    egui::RichText::new(APP_NAME)
                        .heading()
                        .strong()
                        .color(theme::ACCENT),
                );
                ui.label(
                    egui::RichText::new(l.t("Neuronales Sprach-Ducking", "Neural voice ducking"))
                        .strong()
                        .color(theme::TEAL),
                )
                .on_hover_text(l.t(
                    "Ein neuronales Netz (Silero VAD) erkennt Sprache Millisekunde für Millisekunde \
                     und unterscheidet sie von Wind, Klicks und Atmern. Nur dort wird die Musik \
                     abgesenkt – so tief, dass die Sprache um den eingestellten Abstand (LU) lauter \
                     bleibt –, mit weichen Blenden, Sprach-Gate in kurzen Pausen und Lautheitsziel \
                     (LUFS) am Ende.",
                    "A neural network (Silero VAD) detects speech millisecond by millisecond and \
                     tells it apart from wind, clicks and breaths. Only there is the music lowered – \
                     just enough that the voice stays louder by the chosen gap (LU) – with smooth \
                     fades, a speech gate in short pauses and a loudness target (LUFS) at the end.",
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let flags = self.flags.get_or_insert_with(|| {
                        let opts = egui::TextureOptions::LINEAR;
                        [
                            ui.ctx().load_texture(
                                "flag-de",
                                crate::flags::image(Lang::De, 36),
                                opts,
                            ),
                            ui.ctx().load_texture(
                                "flag-en",
                                crate::flags::image(Lang::En, 36),
                                opts,
                            ),
                        ]
                    });
                    for (lang, label, tip, tex) in [
                        (Lang::De, "DE", "Deutsch", &flags[0]),
                        (Lang::En, "EN", "English", &flags[1]),
                    ] {
                        let h = 12.0;
                        let img = egui::Image::new(tex)
                            .fit_to_exact_size(vec2(h * crate::flags::aspect(lang), h))
                            .corner_radius(2.0);
                        if ui
                            .add(egui::Button::selectable(self.lang == lang, (img, label)))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.lang = lang;
                        }
                    }
                    ui.separator();
                    // Deutsche Seite unter /de/, englische unter der Wurzel.
                    let url = match self.lang {
                        Lang::De => format!("{WEBSITE}de/"),
                        Lang::En => WEBSITE.to_string(),
                    };
                    ui.hyperlink_to(egui::RichText::new("Website").color(theme::ACCENT), &url)
                        .on_hover_text(&url);
                });
            });
        });
        self.ui_confirm(&ctx);
        let l = self.lang;
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    section(ui, "1", l.t("Eingabe", "Input"));
                    self.ui_input(ui);
                    ui.separator();
                    section(ui, "2", l.t("Einstellungen", "Settings"));
                    self.ui_presets(ui);
                    ui.add_space(4.0);
                    self.ui_settings(ui);
                });
                if self.key().is_some() {
                    ui.separator();
                    section(ui, "3", l.t("Vorschau", "Preview"));
                    self.ui_preview(ui);
                }
                if self.finished.is_some() {
                    ui.separator();
                    section(ui, "4", l.t("Ergebnis", "Result"));
                    self.ui_result(ui);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_files_are_sorted_into_speech_and_music() {
        let mut a = App::with_lang(Lang::De);
        a.add_files([
            PathBuf::from("/x/sprecher.wav"),
            PathBuf::from("/x/Musik.WAV"),
            PathBuf::from("/x/notiz.txt"),
            PathBuf::from("/x/sprecher.wav"),
            PathBuf::from("/x/b.wav"),
        ]);
        assert_eq!(
            a.speech,
            [PathBuf::from("/x/sprecher.wav"), PathBuf::from("/x/b.wav")]
        );
        assert_eq!(a.music, Some(PathBuf::from("/x/Musik.WAV")));
        assert!(a.key().is_some());
    }

    #[test]
    fn zoom_and_pan_stay_inside_the_file() {
        // hinein um die Mitte, heraus bis zur ganzen Länge
        assert_eq!(zoom_view((0.0, 60.0), 30.0, 2.0, 60.0), (15.0, 45.0));
        assert_eq!(zoom_view((15.0, 45.0), 30.0, 0.25, 60.0), (0.0, 60.0));
        // Zoom um einen Punkt am Rand hält diesen Punkt an seiner Stelle
        let (a, b) = zoom_view((0.0, 60.0), 0.0, 3.0, 60.0);
        assert_eq!((a, b), (0.0, 20.0));
        // nie feiner als MIN_SPAN
        let (a, b) = zoom_view((10.0, 14.0), 12.0, 100.0, 60.0);
        assert!((b - a - MIN_SPAN).abs() < 1e-9 && (a - 11.0).abs() < 1e-9);
        // Verschieben über das Ende hinaus wird begrenzt
        assert_eq!(clamp_view((50.0, 70.0), 60.0), (40.0, 60.0));
        assert_eq!(clamp_view((-5.0, 5.0), 60.0), (0.0, 10.0));
        // kürzer als MIN_SPAN: ganze Datei
        assert_eq!(clamp_view((0.2, 0.4), 1.5), (0.0, 1.5));
    }

    #[test]
    fn custom_preset_save_and_load() {
        let dir =
            std::env::temp_dir().join(format!("ducked-audio-app-preset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("Sprecher B.toml");
        let mut a = App::with_lang(Lang::De);
        a.settings.offset = 2.0;
        a.settings.gate.as_mut().unwrap().depth_db = 12.0;
        a.settings.envelope = PauseStyle::Slow.envelope();
        a.pause_style = PauseStyle::Slow;
        a.format = SampleFormat::Float32;
        a.save_preset(&path);
        assert_eq!(a.label(), "Sprecher-B");
        assert!(matches!(a.message, Some((false, _))));

        let mut b = App::with_lang(Lang::De);
        b.settings.offset = 5.0;
        b.load_preset(&path);
        assert_eq!(b.own.as_ref().map(|o| o.0.as_str()), Some("Sprecher B"));
        assert_eq!(b.settings.gate.unwrap().depth_db, 12.0);
        assert_eq!(b.settings.offset, 5.0, "Offset gehört zur Eingabe");
        assert_eq!(b.pause_style, PauseStyle::Slow);
        assert_eq!(b.format, SampleFormat::Float32);
        assert_eq!(b.base, b.settings);

        b.load_preset(&dir.join("fehlt.toml"));
        assert!(matches!(b.message, Some((true, _))));
        assert_eq!(
            b.settings.gate.unwrap().depth_db,
            12.0,
            "Fehler ändert nichts"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_preset_is_applied() {
        let mut a = App::with_lang(Lang::De);
        a.apply_start(&presets::Start::Builtin(Preset::Radio));
        assert_eq!(a.preset, Preset::Radio);
        assert_eq!(a.settings, Preset::Radio.settings());
        assert_eq!(a.pause_style, PauseStyle::Slow);
        assert_eq!(a.current_start(), presets::Start::Builtin(Preset::Radio));
        a.apply_start(&presets::Start::File("/gibt/es/nicht.toml".into()));
        assert!(matches!(a.message, Some((true, _))), "Fehler wird gemeldet");
        assert_eq!(a.preset, Preset::Radio, "Fehler ändert nichts");
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(75.4), "1:15");
    }
}
