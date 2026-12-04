//! Bedienung ohne Fenster: Dateien setzen, Vorschau abwarten, exportieren, Ergebnis prüfen.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tiu_audio_ducker_core::AudioBuf;
use tiu_audio_ducker_core::testsignals as ts;
use tiu_audio_ducker_core::wav::{self, WriteOptions};
use tiu_audio_ducker_gui::app::App;
use tiu_audio_ducker_gui::i18n::Lang;

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "tiu-audio-ducker-gui-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wait(h: &mut Harness<'_, App>, done: impl Fn(&App) -> bool) {
    let t0 = Instant::now();
    while !done(h.state()) && t0.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(30));
        h.step();
    }
    assert!(done(h.state()), "Zeitüberschreitung");
}

#[test]
fn preview_export_and_result() {
    let dir = temp_dir("flow");
    let sr = 16_000;
    let speech = dir.join("sprecher.wav");
    let music = dir.join("musik.wav");
    wav::write(
        &speech,
        &AudioBuf::mono(sr, ts::pseudo_speech(sr, 4.0, 140.0, -22.0, 1)),
        WriteOptions::default(),
    )
    .unwrap();
    wav::write(
        &music,
        &AudioBuf::mono(sr, ts::pink_noise(sr, 6.0, -18.0, 2)),
        WriteOptions::default(),
    )
    .unwrap();

    let files = vec![speech.clone(), music.clone()];
    let mut h = Harness::builder()
        .with_size(egui::vec2(760.0, 1400.0))
        .allow_missing_glyphs()
        .build_eframe(move |cc| {
            let mut app = App::new_default(cc);
            app.lang = Lang::De;
            app.add_files(files.clone());
            app
        });
    h.run_steps(2);
    assert_eq!(h.state().speech, vec![speech.clone()]);
    assert_eq!(h.state().music, Some(music.clone()));
    wait(&mut h, |a| a.preview_ready());
    h.run_steps(2);
    assert!(h.query_by_label("Vorschau").is_some());
    assert!(h.query_by_label("Laden…").is_some());
    assert!(h.query_by_label("Speichern…").is_some());
    // Abhören bereit (ohne zu spielen: CI-Rechner haben kein Ausgabegerät)
    assert!(h.query_by_label("▶ Abhören").is_some());
    assert!(h.query_by_label("Ohne Ducking").is_some());
    // Strg + Mausrad über der Grafik zoomt hinein, Umschalt + Mausrad verschiebt
    let v0 = h.state().view_range().unwrap();
    h.get_by_label("Vorschaugrafik").hover();
    h.run();
    for (delta, modifiers) in [
        (egui::vec2(0.0, 300.0), egui::Modifiers::CTRL),
        (egui::vec2(0.0, -200.0), egui::Modifiers::SHIFT),
    ] {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers,
        });
        h.run_steps(30);
        let v = h.state().view_range().unwrap();
        if modifiers == egui::Modifiers::CTRL {
            assert!(
                v.1 - v.0 < (v0.1 - v0.0) * 0.8,
                "Strg+Rad zoomt nicht: {v0:?} → {v:?}"
            );
        } else {
            assert!(
                v.0 > v0.0 + 0.01 || v.1 < v0.1 - 0.01,
                "Umschalt+Rad verschiebt nicht: {v:?}"
            );
        }
    }
    // Zoomen per Knopf und zurück
    h.get_by_label("+").click();
    h.run();
    h.get_by_label("−").click();
    h.get_by_label("Sprachbereich").click();
    h.run();

    h.get_by_label("▶ Exportieren").click();
    h.run_steps(2);
    wait(&mut h, |a| a.is_finished());
    h.run_steps(4);
    assert!(h.query_by_label("Status: fertig ✔").is_some());
    let out = dir.join("sprecher-ducked-podcast");
    for f in ["mix.wav", "speech.wav", "music_ducked.wav", "report.txt"] {
        assert!(out.join(f).exists(), "{f}");
    }

    // Zweiter Export: Rückfrage, Abbrechen ändert nichts
    h.get_by_label("▶ Exportieren").click();
    h.run_steps(2);
    h.get_by_label("Abbrechen").click();
    h.run_steps(2);
    assert!(!h.state().is_running());
    let _ = std::fs::remove_dir_all(&dir);
}
