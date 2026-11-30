//! Kopfzeile der App (FRAMEWORK.md §6): Icon, Name mit Version, Untertitel, Website, Sprache.
//! Herkunft: Vorlage `Dokumentation/vorlagen/gui/src/header.rs` bzw. Compressed JPG,
//! `crates/compressed-jpg-gui/src/header.rs` (MIT OR Apache-2.0); Flaggen wie bisher.

use eframe::egui::{self, RichText, vec2};

use crate::app::{APP_NAME, VERSION, WEBSITE};
use crate::i18n::Lang;
use crate::theme;

pub fn header(
    ui: &mut egui::Ui,
    lang: &mut Lang,
    logo: &mut Option<(f32, egui::TextureHandle)>,
    flags: &mut Option<[egui::TextureHandle; 2]>,
) {
    let l = *lang;
    egui::Panel::top("top").show(ui, |ui| {
        ui.horizontal(|ui| {
            // 1. App-Icon, 56 pt. Das 1024-px-Original wird einmal exakt auf die
            // Bildschirmpixel verkleinert und 1:1 mit „nächstes Pixel“ angezeigt –
            // weder GPU-Skalierung noch Mipmaps; bei anderer Pixeldichte neu erzeugt.
            const ICON_PT: f32 = 56.0;
            let ppp = ui.ctx().pixels_per_point();
            if logo.as_ref().is_none_or(|(p, _)| *p != ppp) {
                let px = (ICON_PT * ppp).round().max(1.0) as usize;
                let img = icon_image(px);
                *logo = Some((
                    ppp,
                    ui.ctx()
                        .load_texture("app-icon", img, egui::TextureOptions::NEAREST),
                ));
            }
            if let Some((_, tex)) = logo.as_ref() {
                ui.add(egui::Image::new(tex).fit_to_exact_size(tex.size_vec2() / ppp));
            }
            ui.add_space(4.0);

            // 2. Name fett mit Version, 3. Untertitel darunter, Erklärung beim Darüberfahren
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    bold_text(ui, APP_NAME, 28.0, theme::ACCENT);
                    ui.label(RichText::new(format!("v{VERSION}")).small().weak())
                        .on_hover_text(l.t("Programmversion", "Program version"));
                });
                ui.label(
                    RichText::new(l.t("Neuronales Sprach-Ducking", "Neural voice ducking"))
                        .size(15.0)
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
            });

            // 4. Rechts: Website-Link, Trenner, Sprachumschaltung mit Flaggen
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let flags = flags.get_or_insert_with(|| {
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
                    for (lg, label, tip, tex) in [
                        (Lang::De, "DE", "Deutsch", &flags[0]),
                        (Lang::En, "EN", "English", &flags[1]),
                    ] {
                        let h = 12.0;
                        let img = egui::Image::new(tex)
                            .fit_to_exact_size(vec2(h * crate::flags::aspect(lg), h))
                            .corner_radius(2.0);
                        if ui
                            .add(egui::Button::selectable(*lang == lg, (img, label)))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            *lang = lg;
                        }
                    }
                    ui.separator();
                    // Deutsche Seite unter /de/, englische unter der Wurzel.
                    let url = match *lang {
                        Lang::De => format!("{WEBSITE}de/"),
                        Lang::En => WEBSITE.to_string(),
                    };
                    ui.hyperlink_to(egui::RichText::new("Website").color(theme::ACCENT), &url)
                        .on_hover_text(&url);
                });
        });
    });
}

/// Fetter Text. Die eingebaute egui-Schrift gibt es nur als „Ubuntu Light“;
/// statt eine weitere Schrift einzubetten, wird der Text mit kleinem
/// waagerechtem Versatz mehrfach gezeichnet (künstliches Fett).
fn bold_text(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32) {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
    let extra = size * 0.06;
    let (rect, resp) =
        ui.allocate_exact_size(galley.size() + egui::vec2(extra, 0.0), egui::Sense::hover());
    let steps = 4;
    for k in 0..=steps {
        let dx = extra * k as f32 / steps as f32;
        ui.painter()
            .galley(rect.min + egui::vec2(dx, 0.0), galley.clone(), color);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// Programm-Icon in exakt `px` × `px` Pixeln: flächengewichtete Verkleinerung
/// des 1024-px-Originals (jedes Quellpixel zählt mit seinem Flächenanteil),
/// mit vormultipliziertem Alpha, damit an den Rändern keine dunklen Säume entstehen.
pub fn icon_image(px: usize) -> egui::ColorImage {
    let Ok(d) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png"))
    else {
        return egui::ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]);
    };
    let (sw, sh) = (d.width as usize, d.height as usize);
    // vormultipliziert, als Gleitkomma
    let src: Vec<[f32; 4]> = d
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as f32 / 255.0;
            [
                p[0] as f32 * a,
                p[1] as f32 * a,
                p[2] as f32 * a,
                p[3] as f32,
            ]
        })
        .collect();
    // Gewichte je Zielpixel einer Achse: (Quellindex, Anteil)
    let weights = |n_src: usize, n_dst: usize| -> Vec<Vec<(usize, f32)>> {
        let scale = n_src as f32 / n_dst as f32;
        (0..n_dst)
            .map(|i| {
                let (a, b) = (i as f32 * scale, (i + 1) as f32 * scale);
                let mut v = Vec::new();
                let mut k = a.floor() as usize;
                while (k as f32) < b && k < n_src {
                    let w = (b.min(k as f32 + 1.0) - a.max(k as f32)) / scale;
                    if w > 0.0 {
                        v.push((k, w));
                    }
                    k += 1;
                }
                v
            })
            .collect()
    };
    let (wx, wy) = (weights(sw, px), weights(sh, px));
    // erst waagerecht, dann senkrecht
    let mut tmp = vec![[0f32; 4]; px * sh];
    for y in 0..sh {
        for (x, ws) in wx.iter().enumerate() {
            let mut acc = [0f32; 4];
            for &(k, w) in ws {
                let s = src[y * sw + k];
                for c in 0..4 {
                    acc[c] += s[c] * w;
                }
            }
            tmp[y * px + x] = acc;
        }
    }
    let mut out = Vec::with_capacity(px * px);
    for ws in &wy {
        for x in 0..px {
            let mut acc = [0f32; 4];
            for &(k, w) in ws {
                let s = tmp[k * px + x];
                for c in 0..4 {
                    acc[c] += s[c] * w;
                }
            }
            let q = |v: f32| v.round().clamp(0.0, 255.0) as u8;
            out.push(egui::Color32::from_rgba_premultiplied(
                q(acc[0]),
                q(acc[1]),
                q(acc[2]),
                q(acc[3]),
            ));
        }
    }
    egui::ColorImage::new([px, px], out)
}
