//! Eigene Presets als Textdatei (gültiges TOML, kleine Teilmenge, eigener Leser ohne Crate).
//!
//! Die Datei enthält alle Einstellungen außer dem Sprach-Offset (der gehört zur Eingabe).
//! Fehlende Schlüssel behalten die Standardwerte (Preset „podcast“); unbekannte Abschnitte
//! oder Schlüssel sind ein Fehler, damit Tippfehler nicht still ignoriert werden.
//!
//! ```toml
//! name = "Mein Preset"
//! [ducking]
//! mode = "target"
//! gap_lu = 12.0
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::align::LengthMode;
use crate::automation::envelope::{EnvelopeParams, PauseMode};
use crate::automation::gate::GateParams;
use crate::automation::target::LoudnessTarget;
use crate::dsp::limiter::LimiterParams;
use crate::pipeline::{Depth, Settings};
use crate::wav::SampleFormat;

/// Dateiendung eigener Presets.
pub const EXTENSION: &str = "toml";

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PresetError {
    #[error("Zeile {line}: {msg}")]
    Syntax { line: usize, msg: String },
    #[error("[{section}] {key}: {msg}")]
    Value {
        section: String,
        key: String,
        msg: String,
    },
    #[error("unbekannter Schlüssel [{section}] {key}")]
    UnknownKey { section: String, key: String },
}

/// Inhalt einer Preset-Datei.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetFile {
    pub name: String,
    pub settings: Settings,
    /// Ausgabeformat des Mixes (fehlt es, gilt die Vorgabe des Programms).
    pub format: Option<SampleFormat>,
}

// ------------------------------------------------------------------ Schreiben

fn f64s(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn f32s(v: f32) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e7 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04X}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn format_name(f: SampleFormat) -> &'static str {
    match f {
        SampleFormat::Int16 => "int16",
        SampleFormat::Int24 => "int24",
        SampleFormat::Float32 => "float32",
    }
}

/// Schreibt ein Preset (mit erklärenden Kommentaren).
pub fn to_toml(p: &PresetFile) -> String {
    let s = &p.settings;
    let mut o = String::new();
    let mut line = |t: &str| {
        o.push_str(t);
        o.push('\n');
    };
    line("# TIU Audio Ducker – Preset");
    line(
        "# Laden: in der Oberfläche „Laden…“ bzw. tiu-audio-ducker process --preset-file <datei>.",
    );
    line(
        "# Fehlende Werte nehmen die Vorgabe (Preset „podcast“). Der Sprach-Offset gehört nicht dazu.",
    );
    line(&format!("name = {}", quote(&p.name)));
    line("");

    line("[ducking]");
    line("# target = Tiefe je Segment aus dem Lautheitsabstand, fixed = feste Absenkung");
    let t = match s.depth {
        Depth::Target(t) => {
            line("mode = \"target\"");
            t
        }
        Depth::Fixed(db) => {
            line("mode = \"fixed\"");
            line(&format!("fixed_db = {}", f32s(db)));
            LoudnessTarget::default()
        }
    };
    line(&format!(
        "gap_lu = {}          # Sprache so viele LU über der Musik",
        f64s(t.gap_lu)
    ));
    line(&format!("min_depth_db = {}", f64s(t.min_depth_db)));
    line(&format!("max_depth_db = {}", f64s(t.max_depth_db)));
    line("");

    let e = &s.envelope;
    line("[envelope]");
    line("# Zeiten in Sekunden, Raten in dB/s; pauses = \"two_stage\" (zweistufig) oder \"full\"");
    match e.pause {
        PauseMode::Full => line("pauses = \"full\""),
        PauseMode::TwoStage {
            block_gap,
            pause_fraction,
        } => {
            line("pauses = \"two_stage\"");
            line(&format!("block_gap = {}", f64s(block_gap)));
            line(&format!("pause_fraction = {}", f32s(pause_fraction)));
        }
    }
    for (k, v) in [
        ("preroll", e.preroll),
        ("attack", e.attack),
        ("hold", e.hold),
        ("release", e.release),
        ("bridge_gap", e.bridge_gap),
    ] {
        line(&format!("{k} = {}", f64s(v)));
    }
    line(&format!("max_down_rate = {}", f32s(e.max_down_rate)));
    line(&format!("max_up_rate = {}", f32s(e.max_up_rate)));
    line("");

    line("[music]");
    line("# bed: ungeduckte Musik auf level_lu relativ zur Sprache bringen");
    line(&format!("bed = {}", s.music_level_lu.is_some()));
    line(&format!(
        "level_lu = {}",
        f64s(s.music_level_lu.unwrap_or(-6.0))
    ));
    line(&format!("fade_in = {}", f64s(s.fade_in)));
    line(&format!("fade_out = {}", f64s(s.fade_out)));
    line("# length: \"longest\", \"music\" oder \"speech\" (Sprachende + tail)");
    match s.length {
        LengthMode::Longest => line("length = \"longest\""),
        LengthMode::Music => line("length = \"music\""),
        LengthMode::Speech { tail } => {
            line("length = \"speech\"");
            line(&format!("tail = {}", f64s(tail)));
        }
    }
    line("");

    let g = s.gate.unwrap_or_default();
    line("[gate]");
    line("# Sprachspur in Sprechpausen um depth_db absenken (Wind, Atmen, Raum)");
    line(&format!("enabled = {}", s.gate.is_some()));
    line(&format!("depth_db = {}", f32s(g.depth_db)));
    for (k, v) in [
        ("preroll", g.preroll),
        ("open", g.open),
        ("hold", g.hold),
        ("close", g.close),
        ("bridge_gap", g.bridge_gap),
    ] {
        line(&format!("{k} = {}", f64s(v)));
    }
    line("");

    let v = &s.vad;
    line("[vad]");
    line("# Silero-Wahrscheinlichkeiten 0…1, Zeiten in Sekunden, Energie-Gate in dBFS");
    line(&format!("threshold = {}", f32s(v.threshold)));
    line(&format!("release = {}", f32s(v.release)));
    line(&format!("merge_gap = {}", f64s(v.merge_gap)));
    line(&format!("min_speech = {}", f64s(v.min_speech)));
    line(&format!("energy_gate = {}", v.min_level_db.is_some()));
    line(&format!(
        "min_level_db = {}",
        f32s(v.min_level_db.unwrap_or(-55.0))
    ));
    line("");

    let f = &s.finish;
    let lim = f.limiter.unwrap_or_default();
    line("[loudness]");
    line(&format!("normalize = {}", f.target_lufs.is_some()));
    line(&format!(
        "target_lufs = {}",
        f64s(f.target_lufs.unwrap_or(-16.0))
    ));
    line("# on_speech: Lautheit an den Sprachstellen messen (sonst über den ganzen Mix)");
    line(&format!("on_speech = {}", s.normalize_on_speech));
    line(&format!("limiter = {}", f.limiter.is_some()));
    line(&format!("ceiling_dbtp = {}", f64s(lim.ceiling_dbtp)));
    line(&format!("lookahead_ms = {}", f64s(lim.lookahead_ms)));
    line(&format!("release_ms = {}", f64s(lim.release_ms)));
    line(&format!("oversampling = {}", lim.oversampling));

    if let Some(fm) = p.format {
        line("");
        line("[output]");
        line("# int16 (mit Dither), int24 oder float32");
        line(&format!("format = \"{}\"", format_name(fm)));
    }
    o
}

// ------------------------------------------------------------------ Lesen

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Str(String),
    Bool(bool),
    /// Zahl als Text (wird je nach Feld als f32 oder f64 gelesen – exakt beim Zurücklesen).
    Num(String),
}

fn syntax(line: usize, msg: impl Into<String>) -> PresetError {
    PresetError::Syntax {
        line,
        msg: msg.into(),
    }
}

/// Liest einen Wert ab Zeilenrest `t`; gibt Wert und Rest (Kommentar o. Ä.) zurück.
fn parse_value(t: &str, ln: usize) -> Result<(Value, &str), PresetError> {
    if let Some(rest) = t.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Ok((Value::Str(out), &rest[i + 1..])),
                '\\' => match chars.next() {
                    Some((_, '"')) => out.push('"'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((j, 'u')) => {
                        let hex = rest
                            .get(j + 1..j + 5)
                            .ok_or_else(|| syntax(ln, "\\u ohne 4 Ziffern"))?;
                        let c = u32::from_str_radix(hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or_else(|| syntax(ln, "ungültiges \\u"))?;
                        out.push(c);
                        for _ in 0..4 {
                            chars.next();
                        }
                    }
                    _ => return Err(syntax(ln, "ungültige Escape-Sequenz")),
                },
                c => out.push(c),
            }
        }
        return Err(syntax(ln, "Zeichenkette nicht abgeschlossen"));
    }
    let end = t
        .find(|c: char| c.is_whitespace() || c == '#')
        .unwrap_or(t.len());
    let (tok, rest) = t.split_at(end);
    match tok {
        "true" => Ok((Value::Bool(true), rest)),
        "false" => Ok((Value::Bool(false), rest)),
        "" => Err(syntax(ln, "Wert fehlt")),
        _ => {
            let clean = tok.replace('_', "");
            if clean.parse::<f64>().is_ok_and(f64::is_finite) {
                Ok((Value::Num(clean), rest))
            } else {
                Err(syntax(ln, format!("ungültiger Wert {tok:?}")))
            }
        }
    }
}

type Table = BTreeMap<(String, String), (Value, usize)>;

fn parse(text: &str) -> Result<Table, PresetError> {
    let mut section = String::new();
    let mut table = Table::new();
    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix('[') {
            let (name, after) = rest
                .split_once(']')
                .ok_or_else(|| syntax(ln, "„]“ fehlt"))?;
            let after = after.trim();
            if !(after.is_empty() || after.starts_with('#')) {
                return Err(syntax(ln, "Text nach dem Abschnitt"));
            }
            section = name.trim().to_string();
            continue;
        }
        let (key, val) = t
            .split_once('=')
            .ok_or_else(|| syntax(ln, "„schlüssel = wert“ erwartet"))?;
        let key = key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(syntax(ln, format!("ungültiger Schlüssel {key:?}")));
        }
        let (v, rest) = parse_value(val.trim_start(), ln)?;
        let rest = rest.trim();
        if !(rest.is_empty() || rest.starts_with('#')) {
            return Err(syntax(ln, "Text nach dem Wert"));
        }
        if table
            .insert((section.clone(), key.to_string()), (v, ln))
            .is_some()
        {
            return Err(syntax(ln, format!("{key} doppelt")));
        }
    }
    Ok(table)
}

/// Zugriff auf die gelesenen Werte; merkt sich, was verwendet wurde.
struct Reader {
    table: Table,
}

impl Reader {
    fn take(&mut self, sec: &str, key: &str) -> Option<Value> {
        self.table
            .remove(&(sec.to_string(), key.to_string()))
            .map(|(v, _)| v)
    }

    fn err(sec: &str, key: &str, msg: impl Into<String>) -> PresetError {
        PresetError::Value {
            section: sec.into(),
            key: key.into(),
            msg: msg.into(),
        }
    }

    fn num<T: std::str::FromStr>(
        &mut self,
        sec: &str,
        key: &str,
        t: &mut T,
    ) -> Result<(), PresetError> {
        match self.take(sec, key) {
            None => Ok(()),
            Some(Value::Num(n)) => {
                *t = n
                    .parse()
                    .map_err(|_| Self::err(sec, key, format!("ungültige Zahl {n}")))?;
                Ok(())
            }
            Some(_) => Err(Self::err(sec, key, "Zahl erwartet")),
        }
    }

    /// Zahl im Bereich `lo..=hi`.
    fn range<T>(&mut self, sec: &str, key: &str, t: &mut T, lo: T, hi: T) -> Result<(), PresetError>
    where
        T: std::str::FromStr + PartialOrd + std::fmt::Display + Copy,
    {
        self.num(sec, key, t)?;
        if *t < lo || *t > hi {
            return Err(Self::err(
                sec,
                key,
                format!("{} liegt nicht in {lo} … {hi}", *t),
            ));
        }
        Ok(())
    }

    fn bool(&mut self, sec: &str, key: &str, b: &mut bool) -> Result<(), PresetError> {
        match self.take(sec, key) {
            None => Ok(()),
            Some(Value::Bool(v)) => {
                *b = v;
                Ok(())
            }
            Some(_) => Err(Self::err(sec, key, "true oder false erwartet")),
        }
    }

    fn word(&mut self, sec: &str, key: &str) -> Result<Option<String>, PresetError> {
        match self.take(sec, key) {
            None => Ok(None),
            Some(Value::Str(s)) => Ok(Some(s)),
            Some(_) => Err(Self::err(sec, key, "Text in \"…\" erwartet")),
        }
    }
}

/// Liest ein Preset. `fallback_name` gilt, wenn die Datei keinen Namen enthält.
pub fn from_toml(text: &str, fallback_name: &str) -> Result<PresetFile, PresetError> {
    let mut r = Reader {
        table: parse(text)?,
    };
    let mut s = Settings::default();
    let name = r
        .word("", "name")?
        .unwrap_or_else(|| fallback_name.to_string());

    // [ducking]
    let d = "ducking";
    let mode = r.word(d, "mode")?;
    let mut t = match s.depth {
        Depth::Target(t) => t,
        Depth::Fixed(_) => LoudnessTarget::default(),
    };
    r.range(d, "gap_lu", &mut t.gap_lu, 0.0, 40.0)?;
    r.range(d, "min_depth_db", &mut t.min_depth_db, 0.0, 60.0)?;
    r.range(d, "max_depth_db", &mut t.max_depth_db, 0.0, 60.0)?;
    let mut fixed = 12.0f32;
    r.range(d, "fixed_db", &mut fixed, 0.0, 60.0)?;
    s.depth = match mode.as_deref() {
        None | Some("target") => Depth::Target(t),
        Some("fixed") => Depth::Fixed(fixed),
        Some(o) => {
            return Err(Reader::err(
                d,
                "mode",
                format!("{o:?} – \"target\" oder \"fixed\""),
            ));
        }
    };

    // [envelope]
    let e = "envelope";
    let pauses = r.word(e, "pauses")?;
    let mut env: EnvelopeParams = s.envelope;
    let (mut block_gap, mut fraction) = match env.pause {
        PauseMode::TwoStage {
            block_gap,
            pause_fraction,
        } => (block_gap, pause_fraction),
        PauseMode::Full => (10.0, 0.5),
    };
    r.range(e, "block_gap", &mut block_gap, 0.0, 60.0)?;
    r.range(e, "pause_fraction", &mut fraction, 0.0, 1.0)?;
    env.pause = match pauses.as_deref() {
        None => match env.pause {
            PauseMode::TwoStage { .. } => PauseMode::TwoStage {
                block_gap,
                pause_fraction: fraction,
            },
            PauseMode::Full => PauseMode::Full,
        },
        Some("two_stage") => PauseMode::TwoStage {
            block_gap,
            pause_fraction: fraction,
        },
        Some("full") => PauseMode::Full,
        Some(o) => {
            return Err(Reader::err(
                e,
                "pauses",
                format!("{o:?} – \"two_stage\" oder \"full\""),
            ));
        }
    };
    r.range(e, "preroll", &mut env.preroll, 0.0, 10.0)?;
    r.range(e, "attack", &mut env.attack, 0.0, 10.0)?;
    r.range(e, "hold", &mut env.hold, 0.0, 30.0)?;
    r.range(e, "release", &mut env.release, 0.0, 30.0)?;
    r.range(e, "bridge_gap", &mut env.bridge_gap, 0.0, 60.0)?;
    r.range(e, "max_down_rate", &mut env.max_down_rate, 0.1, 1000.0)?;
    r.range(e, "max_up_rate", &mut env.max_up_rate, 0.1, 1000.0)?;
    s.envelope = env;

    // [music]
    let m = "music";
    let mut bed = s.music_level_lu.is_some();
    let mut level = s.music_level_lu.unwrap_or(-6.0);
    r.bool(m, "bed", &mut bed)?;
    r.range(m, "level_lu", &mut level, -60.0, 20.0)?;
    s.music_level_lu = bed.then_some(level);
    r.range(m, "fade_in", &mut s.fade_in, 0.0, 60.0)?;
    r.range(m, "fade_out", &mut s.fade_out, 0.0, 60.0)?;
    let mut tail = match s.length {
        LengthMode::Speech { tail } => tail,
        _ => 5.0,
    };
    r.range(m, "tail", &mut tail, 0.0, 600.0)?;
    s.length = match r.word(m, "length")?.as_deref() {
        None => s.length,
        Some("longest") => LengthMode::Longest,
        Some("music") => LengthMode::Music,
        Some("speech") => LengthMode::Speech { tail },
        Some(o) => {
            return Err(Reader::err(
                m,
                "length",
                format!("{o:?} – \"longest\", \"music\" oder \"speech\""),
            ));
        }
    };

    // [gate]
    let g = "gate";
    let mut on = s.gate.is_some();
    let mut gp: GateParams = s.gate.unwrap_or_default();
    r.bool(g, "enabled", &mut on)?;
    r.range(g, "depth_db", &mut gp.depth_db, 0.0, 80.0)?;
    r.range(g, "preroll", &mut gp.preroll, 0.0, 10.0)?;
    r.range(g, "open", &mut gp.open, 0.0, 10.0)?;
    r.range(g, "hold", &mut gp.hold, 0.0, 30.0)?;
    r.range(g, "close", &mut gp.close, 0.0, 30.0)?;
    r.range(g, "bridge_gap", &mut gp.bridge_gap, 0.0, 60.0)?;
    s.gate = on.then_some(gp);

    // [vad]
    let v = "vad";
    r.range(v, "threshold", &mut s.vad.threshold, 0.0, 1.0)?;
    r.range(v, "release", &mut s.vad.release, 0.0, 1.0)?;
    if s.vad.release > s.vad.threshold {
        return Err(Reader::err(v, "release", "muss ≤ threshold sein"));
    }
    r.range(v, "merge_gap", &mut s.vad.merge_gap, 0.0, 10.0)?;
    r.range(v, "min_speech", &mut s.vad.min_speech, 0.0, 10.0)?;
    let mut energy = s.vad.min_level_db.is_some();
    let mut min_level = s.vad.min_level_db.unwrap_or(-55.0);
    r.bool(v, "energy_gate", &mut energy)?;
    r.range(v, "min_level_db", &mut min_level, -120.0, 0.0)?;
    s.vad.min_level_db = energy.then_some(min_level);

    // [loudness]
    let l = "loudness";
    let mut normalize = s.finish.target_lufs.is_some();
    let mut target = s.finish.target_lufs.unwrap_or(-16.0);
    r.bool(l, "normalize", &mut normalize)?;
    r.range(l, "target_lufs", &mut target, -60.0, 0.0)?;
    s.finish.target_lufs = normalize.then_some(target);
    r.bool(l, "on_speech", &mut s.normalize_on_speech)?;
    let mut limiter = s.finish.limiter.is_some();
    let mut lp: LimiterParams = s.finish.limiter.unwrap_or_default();
    r.bool(l, "limiter", &mut limiter)?;
    r.range(l, "ceiling_dbtp", &mut lp.ceiling_dbtp, -20.0, 0.0)?;
    r.range(l, "lookahead_ms", &mut lp.lookahead_ms, 0.5, 50.0)?;
    r.range(l, "release_ms", &mut lp.release_ms, 1.0, 5000.0)?;
    r.num(l, "oversampling", &mut lp.oversampling)?;
    if ![1, 2, 4, 8].contains(&lp.oversampling) {
        return Err(Reader::err(l, "oversampling", "1, 2, 4 oder 8"));
    }
    s.finish.limiter = limiter.then_some(lp);

    // [output]
    let format = match r.word("output", "format")?.as_deref() {
        None => None,
        Some("int16") => Some(SampleFormat::Int16),
        Some("int24") => Some(SampleFormat::Int24),
        Some("float32") => Some(SampleFormat::Float32),
        Some(o) => {
            return Err(Reader::err(
                "output",
                "format",
                format!("{o:?} – \"int16\", \"int24\" oder \"float32\""),
            ));
        }
    };

    if let Some(((section, key), _)) = r.table.into_iter().next() {
        return Err(PresetError::UnknownKey { section, key });
    }
    Ok(PresetFile {
        name,
        settings: s,
        format,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{PauseStyle, Preset};

    fn roundtrip(p: &PresetFile) -> PresetFile {
        let text = to_toml(p);
        from_toml(&text, "x").unwrap_or_else(|e| panic!("{e}\n{text}"))
    }

    #[test]
    fn default_is_the_saved_music_ducking_preset() {
        let p = from_toml(include_str!("../tests/fixtures/music_ducking.toml"), "x").unwrap();
        assert_eq!(p.name, "music ducking");
        assert_eq!(p.settings, Settings::default());
        assert_eq!(p.settings, Preset::Podcast.settings());
        assert_eq!(p.format, Some(SampleFormat::Int24));
    }

    #[test]
    fn builtin_presets_roundtrip_exactly() {
        for pr in Preset::ALL {
            let p = PresetFile {
                name: pr.name().into(),
                settings: pr.settings(),
                format: None,
            };
            assert_eq!(roundtrip(&p), p, "{}", pr.name());
        }
    }

    #[test]
    fn changed_and_disabled_values_roundtrip() {
        let mut s = Preset::Radio.settings();
        s.depth = Depth::Fixed(9.5);
        s.envelope = PauseStyle::Full.envelope();
        s.envelope.max_up_rate = 7.3;
        s.music_level_lu = None;
        s.gate = None;
        s.vad.threshold = 0.61;
        s.vad.release = 0.27;
        s.vad.min_level_db = None;
        s.finish.target_lufs = None;
        s.finish.limiter = None;
        s.normalize_on_speech = false;
        s.length = LengthMode::Speech { tail: 4.25 };
        s.fade_in = 0.3;
        let p = PresetFile {
            name: "Mein \"Test\" – Ö\\".into(),
            settings: s,
            format: Some(SampleFormat::Float32),
        };
        assert_eq!(roundtrip(&p), p);
    }

    #[test]
    fn missing_values_keep_defaults_and_offset_is_not_stored() {
        let p = from_toml("[gate]\ndepth_db = 12 # leiser\n", "datei").unwrap();
        assert_eq!(p.name, "datei");
        assert_eq!(p.settings.gate.unwrap().depth_db, 12.0);
        assert_eq!(p.settings.gate.unwrap().close, 1.2);
        assert_eq!(p.settings.finish, Settings::default().finish);
        assert_eq!(p.format, None);
        let s = Settings {
            offset: 3.0,
            ..Default::default()
        };
        let text = to_toml(&PresetFile {
            name: "a".into(),
            settings: s,
            format: None,
        });
        assert!(!text.contains("offset"));
        assert_eq!(from_toml(&text, "a").unwrap().settings.offset, 0.0);
    }

    #[test]
    fn errors_name_the_place() {
        let e = |t: &str| from_toml(t, "x").unwrap_err().to_string();
        assert_eq!(
            e("[gate]\ndepht_db = 3"),
            "unbekannter Schlüssel [gate] depht_db"
        );
        assert_eq!(
            e("[gaet]\ndepth_db = 3"),
            "unbekannter Schlüssel [gaet] depth_db"
        );
        assert!(e("[gate]\ndepth_db = \"laut\"").contains("Zahl erwartet"));
        assert!(e("[gate]\ndepth_db = 300").contains("nicht in"));
        assert!(e("name = \"offen").starts_with("Zeile 1"));
        assert!(e("\n[vad]\nthreshold = 0.3\nrelease = 0.5").contains("≤ threshold"));
        assert!(e("[music]\nlength = \"kurz\"").contains("longest"));
        assert!(e("[gate]\nclose = 1\nclose = 2").contains("doppelt"));
        assert!(e("[gate]\nenabled = ja").contains("ungültiger Wert"));
    }

    #[test]
    fn accepts_plain_toml_forms() {
        let p = from_toml("# Kommentar\nname = 'x'\n", "f");
        assert!(
            p.is_err(),
            "einfache Anführungszeichen gehören nicht zur Teilmenge"
        );
        let p = from_toml(
            "name = \"Sprecher A\"  # Kommentar\n\n[ loudness ]\ntarget_lufs = -23\nlimiter = false\n[envelope]\nhold = 1_0.0\n",
            "f",
        )
        .unwrap();
        assert_eq!(p.name, "Sprecher A");
        assert_eq!(p.settings.finish.target_lufs, Some(-23.0));
        assert_eq!(p.settings.finish.limiter, None);
        assert_eq!(p.settings.envelope.hold, 10.0);
    }
}
