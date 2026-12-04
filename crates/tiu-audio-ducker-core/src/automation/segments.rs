//! Sprachsegmente: Zeitbereiche, in denen die Informationsspur aktiv ist.
//!
//! Quellen: VAD (Phase 1.3/1.4) oder manuell – Audacity-Labels bzw. CSV.
//! Zeiten in Sekunden; die Zeitbasis (Sprachdatei oder Musik-Zeitachse) legt
//! der Aufrufer fest, `shift` verschiebt zwischen beiden.

use std::fmt::Write as _;

/// Ein Sprachsegment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    /// 0..1; manuelle Segmente haben 1.0.
    pub confidence: f32,
}

impl Segment {
    pub fn new(start: f64, end: f64) -> Self {
        Self {
            start,
            end,
            confidence: 1.0,
        }
    }

    pub fn duration(&self) -> f64 {
        self.end - self.start
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SegmentError {
    #[error("Zeile {line}: {msg}")]
    Parse { line: usize, msg: String },
}

/// Sortiert nach Start und verschmilzt überlappende Segmente.
pub fn normalize(mut segs: Vec<Segment>) -> Vec<Segment> {
    segs.retain(|s| s.end > s.start);
    segs.sort_by(|a, b| a.start.total_cmp(&b.start));
    bridge(segs, 0.0)
}

/// Verschmilzt Segmente, deren Lücke kleiner als `max_gap` Sekunden ist
/// (Satzpausen: die Musik bleibt unten). Erwartet sortierte Segmente.
/// Die Konfidenz des Ergebnisses ist das längengewichtete Mittel.
pub fn bridge(segs: Vec<Segment>, max_gap: f64) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::with_capacity(segs.len());
    for s in segs {
        match out.last_mut() {
            Some(last) if s.start - last.end < max_gap || s.start <= last.end => {
                let (la, sa) = (last.duration().max(0.0), s.duration().max(0.0));
                if la + sa > 0.0 {
                    last.confidence = ((last.confidence as f64 * la + s.confidence as f64 * sa)
                        / (la + sa)) as f32;
                }
                last.end = last.end.max(s.end);
            }
            _ => out.push(s),
        }
    }
    out
}

/// Entfernt Segmente kürzer als `min_len` Sekunden.
pub fn drop_short(segs: Vec<Segment>, min_len: f64) -> Vec<Segment> {
    segs.into_iter()
        .filter(|s| s.duration() >= min_len)
        .collect()
}

/// Verschiebt alle Segmente um `offset` Sekunden (z. B. Sprach-Offset auf die Musik-Zeitachse).
pub fn shift(segs: &[Segment], offset: f64) -> Vec<Segment> {
    segs.iter()
        .map(|s| Segment {
            start: s.start + offset,
            end: s.end + offset,
            ..*s
        })
        .collect()
}

/// Liest eine Zahl; akzeptiert Dezimalpunkt und Dezimalkomma.
fn num(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// Liest Segmente aus Text. Erkannte Formate (automatisch):
/// - Audacity-Labels: `start<TAB>end<TAB>text`; Frequenzzeilen (`\t…`) werden ignoriert.
/// - CSV: `start,end[,confidence]` oder mit `;` als Trenner (dann Dezimalkomma erlaubt).
///
/// Kopfzeilen, Leerzeilen und `#`-Kommentare werden übersprungen. Punkt-Labels
/// (Start = Ende) werden ignoriert. Ergebnis ist sortiert und überlappungsfrei.
pub fn parse(text: &str) -> Result<Vec<Segment>, SegmentError> {
    let mut segs = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || line.starts_with('\t')
            || line.starts_with('\\')
        {
            continue;
        }
        let sep = if line.contains('\t') {
            '\t'
        } else if line.contains(';') {
            ';'
        } else {
            ','
        };
        let fields: Vec<&str> = line.split(sep).collect();
        let err = |msg: &str| SegmentError::Parse {
            line: i + 1,
            msg: msg.to_string(),
        };
        let (Some(start), Some(end)) = (
            fields.first().and_then(|f| num_for_sep(f, sep)),
            fields.get(1).and_then(|f| num_for_sep(f, sep)),
        ) else {
            // Kopfzeile nur in der ersten Datenzeile tolerieren
            if segs.is_empty() && fields.first().is_some_and(|f| num(f).is_none()) {
                continue;
            }
            return Err(err("Start und Ende müssen Zahlen sein"));
        };
        if start < 0.0 || end < start {
            return Err(err("Ende vor Start oder negative Zeit"));
        }
        let confidence = match (sep, fields.get(2)) {
            ('\t', _) | (_, None) => 1.0,
            (_, Some(c)) => num_for_sep(c, sep)
                .filter(|c| (0.0..=1.0).contains(c))
                .ok_or_else(|| err("Konfidenz muss zwischen 0 und 1 liegen"))?
                as f32,
        };
        if end > start {
            segs.push(Segment {
                start,
                end,
                confidence,
            });
        }
    }
    Ok(normalize(segs))
}

/// Bei `,` als Trenner ist das Komma kein Dezimalzeichen.
fn num_for_sep(s: &str, sep: char) -> Option<f64> {
    if sep == ',' {
        s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
    } else {
        num(s)
    }
}

/// Liest eine Segmentdatei (siehe [`parse`]).
pub fn read(
    path: impl AsRef<std::path::Path>,
) -> Result<Vec<Segment>, Box<dyn std::error::Error + Send + Sync>> {
    Ok(parse(&std::fs::read_to_string(path)?)?)
}

/// CSV mit Kopfzeile `start,end,confidence` (Punkt als Dezimalzeichen).
pub fn to_csv(segs: &[Segment]) -> String {
    let mut s = String::from("start,end,confidence\n");
    for seg in segs {
        let _ = writeln!(s, "{:.3},{:.3},{:.3}", seg.start, seg.end, seg.confidence);
    }
    s
}

/// Audacity-Labelspur (in Audacity über „Datei → Importieren → Textmarken“).
pub fn to_audacity(segs: &[Segment]) -> String {
    let mut s = String::new();
    for (i, seg) in segs.iter().enumerate() {
        let _ = writeln!(s, "{:.6}\t{:.6}\tSprache {}", seg.start, seg.end, i + 1);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn se(a: f64, b: f64) -> Segment {
        Segment::new(a, b)
    }

    #[test]
    fn bridge_merges_short_gaps_only() {
        let segs = vec![se(0.0, 1.0), se(2.0, 3.0), se(5.0, 6.0)];
        let b = bridge(segs, 1.5);
        assert_eq!(b, vec![se(0.0, 3.0), se(5.0, 6.0)]);
    }

    #[test]
    fn bridge_weights_confidence_by_length() {
        let segs = vec![
            Segment {
                start: 0.0,
                end: 3.0,
                confidence: 1.0,
            },
            Segment {
                start: 3.5,
                end: 4.5,
                confidence: 0.6,
            },
        ];
        let b = bridge(segs, 1.0);
        assert_eq!(b.len(), 1);
        assert!((b[0].confidence - 0.9).abs() < 1e-6);
    }

    #[test]
    fn normalize_sorts_and_merges_overlaps() {
        let n = normalize(vec![se(5.0, 6.0), se(0.0, 2.0), se(1.0, 3.0), se(4.0, 4.0)]);
        assert_eq!(n, vec![se(0.0, 3.0), se(5.0, 6.0)]);
    }

    #[test]
    fn drop_short_and_shift() {
        let s = drop_short(vec![se(0.0, 0.1), se(1.0, 2.0)], 0.2);
        assert_eq!(shift(&s, 0.5), vec![se(1.5, 2.5)]);
    }

    #[test]
    fn parses_audacity_labels() {
        let txt = "1.500000\t3.250000\tSprecher A\n\\\t200.0\t4000.0\n4.000000\t4.000000\tPunkt\n0.250000\t1.000000\t\n";
        assert_eq!(parse(txt).unwrap(), vec![se(0.25, 1.0), se(1.5, 3.25)]);
    }

    #[test]
    fn parses_csv_variants() {
        let en = "start,end,confidence\n# Kommentar\n1.0,2.5,0.8\n\n3,4\n";
        let p = parse(en).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].start, p[0].end, p[0].confidence), (1.0, 2.5, 0.8));
        assert_eq!(p[1].confidence, 1.0);
        // Deutsches Excel: Semikolon und Dezimalkomma, Windows-Zeilenenden
        let de = "Start;Ende\r\n1,5;2,75\r\n";
        assert_eq!(parse(de).unwrap(), vec![se(1.5, 2.75)]);
    }

    #[test]
    fn reports_errors_with_line_numbers() {
        let e = parse("start,end\n1.0,2.0\n3.0,abc\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("Zeile 3"), "{e}");
        assert!(parse("2.0,1.0\n").is_err());
        assert!(parse("1.0,2.0,1.5\n").is_err());
    }

    #[test]
    fn csv_and_audacity_roundtrip() {
        let segs = vec![
            Segment {
                start: 0.5,
                end: 1.25,
                confidence: 0.75,
            },
            se(2.0, 3.0),
        ];
        assert_eq!(parse(&to_csv(&segs)).unwrap(), segs);
        let a: Vec<_> = parse(&to_audacity(&segs)).unwrap();
        assert_eq!(
            a.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(),
            vec![(0.5, 1.25), (2.0, 3.0)]
        );
    }
}
