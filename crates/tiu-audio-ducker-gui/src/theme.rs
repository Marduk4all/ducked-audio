//! Farben und Abschnittsköpfe – übernommen aus TIU Audio Leveler (gleiche Familie).
//! Herkunft: github.com/Marduk4all/tiu-audio-leveler, `crates/tiu-audio-leveler-gui/src/app.rs`
//! (MIT OR Apache-2.0).

use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

/// Indigo (Icon oben).
pub const ACCENT: Color32 = Color32::from_rgb(0x4C, 0x3B, 0xCF);
/// Türkis (Icon unten).
pub const TEAL: Color32 = Color32::from_rgb(0x0E, 0x8F, 0x84);
pub const GOLD: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x1A);
pub const OK: Color32 = Color32::from_rgb(0x1B, 0x8A, 0x4B);
pub const ERROR: Color32 = Color32::from_rgb(0xC6, 0x28, 0x28);
/// Hintergrund der Export-Leiste.
pub const BAR: Color32 = Color32::from_rgb(0xEC, 0xEA, 0xFB);
/// Musik vor dem Ducking in der Vorschau (zartes Lavendel).
pub const GHOST: Color32 = Color32::from_rgb(0xD9, 0xD5, 0xF5);

pub fn visuals() -> Visuals {
    let mut v = Visuals::light();
    v.panel_fill = Color32::from_rgb(0xF7, 0xF7, 0xFC);
    v.window_fill = Color32::WHITE;
    v.faint_bg_color = Color32::from_rgb(0xF0, 0xEF, 0xFA);
    v.extreme_bg_color = Color32::WHITE;
    v.hyperlink_color = ACCENT;
    v.error_fg_color = ERROR;
    v.warn_fg_color = GOLD;
    v.selection.bg_fill = Color32::from_rgb(0xC9, 0xC3, 0xF5);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    let r = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.inactive.weak_bg_fill = Color32::from_rgb(0xE6, 0xE4, 0xF7);
    w.inactive.bg_fill = Color32::from_rgb(0xD9, 0xD5, 0xF5);
    w.hovered.weak_bg_fill = Color32::from_rgb(0xD6, 0xD1, 0xF6);
    w.hovered.bg_fill = Color32::from_rgb(0xC9, 0xC3, 0xF5);
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.weak_bg_fill = Color32::from_rgb(0xB8, 0xB0, 0xF0);
    w.active.bg_fill = ACCENT;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = r;
    }
    v.slider_trailing_fill = true;
    v
}

/// Abschnittsüberschrift mit farbiger Nummer.
pub fn section(ui: &mut egui::Ui, nr: &str, title: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(ACCENT)
            .corner_radius(egui::CornerRadius::same(11))
            .inner_margin(egui::Margin::symmetric(7, 1))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(nr).strong().color(Color32::WHITE));
            });
        ui.label(egui::RichText::new(title).heading().strong().color(ACCENT));
    });
    ui.add_space(2.0);
}

/// Hauptknopf (Indigo, weiße Schrift), wenn aktiv.
pub fn primary_button(text: &str, enabled: bool) -> egui::Button<'static> {
    let label = egui::RichText::new(text.to_string()).strong().size(15.0);
    let b = if enabled {
        egui::Button::new(label.color(Color32::WHITE)).fill(ACCENT)
    } else {
        egui::Button::new(label)
    };
    b.min_size([130.0, 30.0].into())
        .corner_radius(egui::CornerRadius::same(8))
}
