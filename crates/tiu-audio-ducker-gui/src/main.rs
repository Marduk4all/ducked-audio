//! TIU Audio Ducker – Oberfläche: Dateien wählen, einstellen, Vorschau, exportieren.
// Unter Windows kein Konsolenfenster öffnen.
#![cfg_attr(windows, windows_subsystem = "windows")]

use tiu_audio_ducker_gui::app::{APP_NAME, App, VERSION, WINDOW_TITLE};

fn main() -> eframe::Result {
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(format!("{WINDOW_TITLE} · v{VERSION}"))
        .with_inner_size([760.0, 720.0])
        .with_min_inner_size([520.0, 420.0])
        .with_drag_and_drop(true);
    // Fenster-Icon aus dem 1024-px-Original; das System verkleinert selbst.
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png"))
    {
        viewport = viewport.with_icon(icon);
    }
    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
