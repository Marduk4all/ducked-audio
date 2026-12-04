//! Kleine Flaggen für die Sprachumschaltung, selbst gezeichnet (egui hat
//! keine Emoji-Flaggen in seinen Schriften). 4×4-Überabtastung glättet die
//! Kanten; erzeugt mit dreifacher Auflösung für hochauflösende Bildschirme.

use eframe::egui::{Color32, ColorImage};

use crate::i18n::Lang;

/// Seitenverhältnis Breite/Höhe der Flagge.
pub fn aspect(lang: Lang) -> f32 {
    match lang {
        Lang::De => 5.0 / 3.0,
        Lang::En => 2.0,
    }
}

/// Farbe an Position (u, v) in Flaggen-Einheiten.
fn sample(lang: Lang, u: f32, v: f32) -> [f32; 3] {
    match lang {
        // Schwarz-Rot-Gold, Fläche 5 × 3
        Lang::De => match v {
            v if v < 1.0 => [0.0, 0.0, 0.0],
            v if v < 2.0 => [221.0, 0.0, 0.0],
            _ => [255.0, 206.0, 0.0],
        },
        // Union Jack, Fläche 60 × 30 (vereinfacht: rote Diagonalen mittig)
        Lang::En => {
            let (blue, white, red) = (
                [1.0, 33.0, 105.0],
                [255.0, 255.0, 255.0],
                [200.0, 16.0, 46.0],
            );
            let (dx, dy) = ((u - 30.0).abs(), (v - 15.0).abs());
            if dx < 3.0 || dy < 3.0 {
                return red;
            }
            if dx < 5.0 || dy < 5.0 {
                return white;
            }
            let s5 = 5f32.sqrt();
            let d = ((u - 2.0 * v).abs() / s5).min((u - 2.0 * (30.0 - v)).abs() / s5);
            if d < 1.2 {
                red
            } else if d < 3.0 {
                white
            } else {
                blue
            }
        }
    }
}

/// Flagge als Bild mit `height` Pixeln Höhe.
pub fn image(lang: Lang, height: usize) -> ColorImage {
    let (fw, fh) = match lang {
        Lang::De => (5.0, 3.0),
        Lang::En => (60.0, 30.0),
    };
    let width = (height as f32 * aspect(lang)).round() as usize;
    let mut px = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut acc = [0.0f32; 3];
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = (x as f32 + (sx as f32 + 0.5) / 4.0) / width as f32 * fw;
                    let v = (y as f32 + (sy as f32 + 0.5) / 4.0) / height as f32 * fh;
                    let c = sample(lang, u, v);
                    for i in 0..3 {
                        acc[i] += c[i] / 16.0;
                    }
                }
            }
            px.push(Color32::from_rgb(
                acc[0].round() as u8,
                acc[1].round() as u8,
                acc[2].round() as u8,
            ));
        }
    }
    ColorImage::new([width, height], px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_have_expected_colors() {
        let de = image(Lang::De, 30);
        assert_eq!(de.size, [50, 30]);
        assert_eq!(de.pixels[0], Color32::from_rgb(0, 0, 0));
        assert_eq!(de.pixels[29 * 50], Color32::from_rgb(255, 206, 0));
        let en = image(Lang::En, 30);
        assert_eq!(en.size, [60, 30]);
        // Mitte rotes Kreuz, Feld oben rechts zwischen Kreuz und Diagonale blau
        assert_eq!(en.pixels[15 * 60 + 30], Color32::from_rgb(200, 16, 46));
        assert_eq!(en.pixels[4 * 60 + 40], Color32::from_rgb(1, 33, 105));
    }
}
