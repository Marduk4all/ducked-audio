//! Grafische Oberfläche des TIU Audio Duckers (Phase 4), im Stil von TIU Audio Leveler.
//!
//! `export`, `preview` und `playback` (eigene Audioausgabe) enthalten die Logik ohne Oberfläche (testbar),
//! `app` die egui-Ansicht, `theme` Farben und Abschnittsköpfe.

pub mod app;
pub mod export;
pub mod flags;
pub mod header;
pub mod i18n;
pub mod playback;
pub mod presets;
pub mod preview;
pub mod theme;
