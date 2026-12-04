//! Eigener Argument-Parser: Unterbefehl, Positionsargumente, `--name wert` / `--name=wert`, Schalter.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Parsed {
    pub positional: Vec<String>,
    values: HashMap<String, String>,
    flags: Vec<String>,
}

/// `value_opts`: Optionen mit Wert; `flag_opts`: Schalter ohne Wert. Kurzform `-o` = `--out`.
pub fn parse(args: &[String], value_opts: &[&str], flag_opts: &[&str]) -> Result<Parsed, String> {
    let mut p = Parsed::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let name = if a == "-o" {
            Some("out".to_string())
        } else {
            a.strip_prefix("--").map(str::to_string)
        };
        let Some(name) = name else {
            p.positional.push(a.clone());
            continue;
        };
        let (name, inline) = match name.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (name, None),
        };
        if flag_opts.contains(&name.as_str()) {
            if inline.is_some() {
                return Err(format!("--{name} erwartet keinen Wert"));
            }
            p.flags.push(name);
        } else if value_opts.contains(&name.as_str()) {
            let v = match inline {
                Some(v) => v,
                None => it
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("--{name} erwartet einen Wert"))?,
            };
            if p.values.insert(name.clone(), v).is_some() {
                return Err(format!("--{name} mehrfach angegeben"));
            }
        } else {
            return Err(format!(
                "unbekannte Option --{name} (siehe tiu-audio-ducker --help)"
            ));
        }
    }
    Ok(p)
}

impl Parsed {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    /// Zahl oder `None`, wenn nicht angegeben.
    pub fn num(&self, name: &str) -> Result<Option<f64>, String> {
        self.get(name).map(|v| number(name, v)).transpose()
    }

    /// Zahl, `aus`/`off` → `Some(None)`; nicht angegeben → `None`.
    pub fn num_or_off(&self, name: &str) -> Result<Option<Option<f64>>, String> {
        match self.get(name) {
            None => Ok(None),
            Some("aus" | "off") => Ok(Some(None)),
            Some(v) => number(name, v).map(|x| Some(Some(x))),
        }
    }
}

/// Zahl mit Punkt oder Komma als Dezimaltrenner.
pub fn number(name: &str, v: &str) -> Result<f64, String> {
    v.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("--{name}: {v:?} ist keine Zahl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn values_flags_positionals() {
        let p = parse(
            &s(&[
                "a.wav",
                "--offset",
                "3,5",
                "b.wav",
                "-o",
                "out",
                "--gate=aus",
                "--debug",
            ]),
            &["offset", "out", "gate"],
            &["debug"],
        )
        .unwrap();
        assert_eq!(p.positional, ["a.wav", "b.wav"]);
        assert_eq!(p.num("offset").unwrap(), Some(3.5));
        assert_eq!(p.get("out"), Some("out"));
        assert_eq!(p.num_or_off("gate").unwrap(), Some(None));
        assert_eq!(p.num_or_off("offset").unwrap(), Some(Some(3.5)));
        assert!(p.flag("debug") && !p.flag("x"));
        // negative Zahlen als Wert
        let p = parse(&s(&["--target", "-16"]), &["target"], &[]).unwrap();
        assert_eq!(p.num("target").unwrap(), Some(-16.0));
    }

    #[test]
    fn errors() {
        assert!(parse(&s(&["--nope"]), &[], &[]).is_err());
        assert!(parse(&s(&["--offset"]), &["offset"], &[]).is_err());
        assert!(parse(&s(&["--a", "1", "--a", "2"]), &["a"], &[]).is_err());
        assert!(parse(&s(&["--debug=1"]), &[], &["debug"]).is_err());
        let p = parse(&s(&["--offset", "x"]), &["offset"], &[]).unwrap();
        assert!(p.num("offset").is_err());
    }
}
