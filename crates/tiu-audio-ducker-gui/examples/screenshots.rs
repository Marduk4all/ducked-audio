//! Screenshots der Oberfläche (Englisch und Deutsch), wie bei TIU Audio Leveler.
//!
//! Rendert die echte GUI ohne Fenster (egui_kittest + wgpu) und schreibt PNGs.
//!
//! Aufruf:
//!   cargo run --release -p tiu-audio-ducker-gui --example screenshots -- <sprache.wav> <musik.wav> [Zielordner]
//! Exportiert in einen Ordner neben der Sprachdatei. Zielordner Standard: `docs/images`.
//! Achtung: Nur Aufnahmen mit klarer Lizenz für veröffentlichte Screenshots verwenden.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tiu_audio_ducker_gui::app::App;
use tiu_audio_ducker_gui::i18n::Lang;

const SIZE: [f32; 2] = [760.0, 900.0];
const SCALE: f32 = 2.0;

fn save(h: &mut Harness<'_, App>, path: &Path) {
    h.event(egui::Event::PointerGone);
    steps(h, 4);
    let img = h.render().expect("Rendern");
    img.save(path).expect("PNG schreiben");
    println!("{}", path.display());
}

fn steps(h: &mut Harness<'_, App>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    let t0 = Instant::now();
    while !done(h.state()) && t0.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(50));
        h.step();
    }
    assert!(done(h.state()), "{what} nicht fertig");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let speech = PathBuf::from(args.next().expect("Sprachdatei angeben"));
    let music = PathBuf::from(args.next().expect("Musikdatei angeben"));
    let out = PathBuf::from(args.next().unwrap_or_else(|| "docs/images".into()));
    std::fs::create_dir_all(&out).expect("Zielordner");

    for (lang, tag) in [(Lang::En, "en"), (Lang::De, "de")] {
        let (sp, mu) = (speech.clone(), music.clone());
        let mut h = Harness::builder()
            .with_size(SIZE)
            .with_pixels_per_point(SCALE)
            .wgpu()
            .with_accessibility_check(false)
            .build_eframe(move |cc| {
                cc.egui_ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                let mut app = App::new_default(cc);
                app.lang = lang;
                app.speech = vec![sp.clone()];
                app.set_music(mu.clone());
                app.settings.offset = 3.0;
                app
            });
        steps(&mut h, 3);
        wait(&mut h, "Vorschau", |a| a.preview_ready());
        let group = if lang == Lang::En {
            "Speech gate"
        } else {
            "Sprach-Gate"
        };
        h.get_by_label(group).click();
        steps(&mut h, 8);
        save(&mut h, &out.join(format!("gui-preview-{tag}.png")));

        h.get_by_label(group).click();
        steps(&mut h, 4);
        // hineingezoomt (zweimal „+“)
        for _ in 0..2 {
            h.get_by_label("+").click();
            steps(&mut h, 2);
        }
        save(&mut h, &out.join(format!("gui-zoom-{tag}.png")));
        let whole = if lang == Lang::En {
            "Speech region"
        } else {
            "Sprachbereich"
        };
        h.get_by_label(whole).click();
        steps(&mut h, 2);
        let export = if lang == Lang::En {
            "▶ Export"
        } else {
            "▶ Exportieren"
        };
        h.get_by_label(export).click();
        steps(&mut h, 4);
        // Rückfrage beim zweiten Lauf (Ordner existiert schon): überschreiben
        let overwrite = if lang == Lang::En {
            "Overwrite"
        } else {
            "Überschreiben"
        };
        if let Some(b) = h.query_by_label(overwrite) {
            b.click();
            steps(&mut h, 2);
        }
        wait(&mut h, "Export", |a| a.is_finished());
        // höher, damit die Ergebnistabelle unter der Vorschau ganz zu sehen ist
        h.set_size(egui::vec2(SIZE[0], SIZE[1] + 150.0));
        steps(&mut h, 8);
        save(&mut h, &out.join(format!("gui-result-{tag}.png")));
    }
}
