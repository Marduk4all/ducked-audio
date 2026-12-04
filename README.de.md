# TIU Audio Ducker

*TIU = „Tools I Use“. Früher Ducked Audio.*

**Automatisches Ducking von Musik unter Sprache: Die Hintergrundmusik wird genau dann leiser, wenn jemand spricht, und kommt in den Pausen wieder hoch. Sprache wird mit einer neuronalen Spracherkennung gefunden, deshalb lösen Wind, Klicks und Atmen nichts aus. Kostenlos, Open Source und offline.**

[![Release](https://img.shields.io/github/v/release/Marduk4all/tiu-audio-ducker)](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest)
[![CI](https://github.com/Marduk4all/tiu-audio-ducker/actions/workflows/ci.yml/badge.svg)](https://github.com/Marduk4all/tiu-audio-ducker/actions/workflows/ci.yml)
[![Lizenz: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#lizenz)
![Plattformen](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)

[English](README.md) · **Deutsch**

Du hast eine Sprachaufnahme und ein Musikstück. TIU Audio Ducker mischt beides in einem Durchgang zu einer fertigen Spur:

- **Musik duckt sich unter die Stimme:** Die Musik wird vor jedem Satz weich abgesenkt und kommt in den Pausen wieder hoch – mit natürlichen Blenden statt Pumpen.
- **Sprache, nicht Geräusche:** Eine eingebaute neuronale Spracherkennung (Silero VAD) entscheidet, was Sprache ist. Wind, Griffgeräusche, Klicks und Atmen lassen die Musik nicht springen.
- **Das richtige Verhältnis:** Die Stimme liegt einen festen Abstand über der Musik (Standard 20 LU), gemessen je Satz. Lautere Musikstellen werden tiefer geduckt, leisere weniger.
- **Leisere Pausen in der Sprachspur:** Ein optionales Sprach-Gate senkt Wind und Raumgeräusche zwischen den Sätzen ab.
- **Lautheit auf Ziel:** Der Mix trifft ein Lautheitsziel in LUFS (−16 für Podcasts, −14 für Streaming, −23 für Rundfunk nach EBU R128), ohne zu übersteuern (True-Peak-Limiter).
- **Stapelbearbeitung:** Viele Sprachdateien mit derselben Musik auf einmal, auf deinem eigenen Computer. Nichts wird hochgeladen, kein Konto, kein Abo.

Es gibt eine **Programmoberfläche** (macOS, Windows, Linux) mit Vorschau zum Abhören und das **Kommandozeilenwerkzeug** `tiu-audio-ducker` für Skripte und automatisierte Abläufe.

<p align="center">
  <img src="docs/images/gui-preview-de.png" width="420" alt="TIU Audio Ducker: Sprache und Musik geladen, Preset podcast, Vorschau mit Sprach-Wellenform, Musik vor und nach dem Ducking und goldener Gain-Kurve">
  <img src="docs/images/gui-result-de.png" width="420" alt="TIU Audio Ducker nach dem Export: Ergebnistabelle mit Lautheit (LUFS), True Peak, Limiter und bestandener Prüfung">
</p>

<p align="center">
  <a href="https://github.com/Marduk4all/tiu-audio-ducker/releases/latest"><b>⬇ Neueste Version herunterladen</b></a> ·
  <a href="https://marduk4all.github.io/tiu-audio-ducker/de/">Website</a> ·
  <a href="docs/ANLEITUNG.md">Bedienungsanleitung</a> ·
  <a href="#schnellstart">Schnellstart</a>
</p>

---

## Einsatzbereiche

### 🎬 Videoproduktion (YouTube, Erklärvideos, Unternehmensfilme, Social Media)
- **Sprechertext mit Musikbett:** Die Musik bleibt in den Lücken präsent und macht Platz, sobald gesprochen wird.
- **Außenaufnahmen:** Wind und Griffgeräusche am Ansteckmikrofon lösen kein Ducking aus, und das Sprach-Gate senkt sie zwischen den Sätzen ab.
- **Lieferziele:** −14 LUFS für YouTube und Streaming (Preset `video`), −23 LUFS für Rundfunk (Preset `radio`).

### 🎙 Podcasts
- **Intro- und Outro-Musik unter der Moderation** oder ein Musikbett für die ganze Folge.
- **Standard −16 LUFS,** wie es die meisten Podcast-Plattformen empfehlen.
- **Viele Folgen, gleiche Musik:** eine ganze Staffel in einem Stapel.

### 📚 Hörbücher und Erzählungen
- **Musik weit im Hintergrund:** Preset `hoerbuch` hält die Musik 18 LU unter der Stimme und blendet sie langsam zurück.

### 📻 Radio und Rundfunk
- **EBU R128:** Preset `radio` (−23 LUFS) mit sanftem, spätem Zurückblenden.
- **Prüfbericht:** Jeder Export wird automatisch geprüft (Lautheit, True Peak, Übersteuerung, Abstand Sprache/Musik, Musik vor jedem Satz unten).

### 🎓 Kurse, Präsentationen, Tutorials
- **Bildschirmaufnahmen mit Hintergrundmusik:** eine Musik unter vielen Lektionen, jede mit eigenem Startversatz.

---

## Funktionen

| | |
|---|---|
| **Spracherkennung** | Eigene Implementierung des neuronalen Netzes Silero VAD v5 (keine Laufzeitumgebung, kein Download) plus Energie-Gate gegen ferne Stimmen. Hysterese und Mindestlänge verhindern Flackern. |
| **Ducking** | Reine Breitband-Lautstärkeabsenkung der Musik. Keine Filter, keine spektralen Tricks – die Musik behält ihren Klang. |
| **Tiefe aus dem Lautheitsabstand** | Die Tiefe je Satz wird so berechnet, dass die Stimme einen festen Abstand über der Musik hat (BS.1770-Lautheit). Grenzen: mindestens 3 dB, höchstens 24 dB. Alternativ eine feste Tiefe. |
| **Natürliches Timing** | Vorlauf (Musik ist vor dem ersten Wort unten), Absenken, Halten und Zurückblenden mit Raised-Cosine-Kurven und Geschwindigkeitsbegrenzung. Kurze Pausen werden überbrückt. |
| **Pausen-Stile** | *Voll:* Musik kommt in jeder längeren Pause zurück. *Zweistufig:* bleibt in Pausen innerhalb eines Blocks halb unten. *Langsam:* spätes, weiches Zurückblenden. |
| **Musik-Grundpegel** | Die ungeduckte Musik liegt einen festen Abstand unter der Stimme (Standard −6 LU; nur leiser, nie lauter). |
| **Sprach-Gate** | Senkt die Sprachspur zwischen den Sätzen ab (Standard 25 dB) gegen Wind, Atmen und Raumgeräusche, mit weicher Schließzeit von 1,2 s. |
| **Blenden und Länge** | Einblenden am Anfang, Ausblenden, wenn die Musik abgeschnitten wird; volle Länge oder „Sprachende + Nachlauf“. |
| **Lautheit und True Peak** | Normalisierung gemessen an den Sprachstellen (oder über den ganzen Mix), True-Peak-Limiter mit 8-fachem Oversampling, Standard −1 dBTP. |
| **Vorschau und Abhören** | Wellenformen, Gain-Kurve und erkannte Sprache in der Oberfläche; Ergebnis, Mix ohne Ducking oder nur Musik abhören; zoomen und scrollen. |
| **Presets** | `podcast` (Standard), `video`, `radio`, `hoerbuch` und eigene Presets (TOML), die Oberfläche und Kommandozeile gemeinsam nutzen. |
| **Ergebnisse** | `mix.wav`, Einzelspuren auf Mix-Pegel (`speech.wav`, `music_ducked.wav`), erkannte Segmente (CSV und Audacity-Labels), Gain-Automation und Prüfbericht. |
| **Formate** | Eingabe WAV, RF64 und BW64. Ausgabe 16 Bit (mit Dither), 24 Bit oder 32 Bit Float; RF64 über 4 GB. Unterschiedliche Abtastraten und Kanalzahlen werden automatisch angeglichen. |
| **Keine Abhängigkeiten** | Eine Datei je Programm. Unter Windows keine VC++-Laufzeit, unter Linux eine vollständig statische Kommandozeile, unter macOS nur Systembibliotheken. |

**Verarbeitungskette:** Sprachanalyse (Silero VAD, 16-kHz-Analysekopie) → Sprache und Musik angleichen (Rate, Kanäle, Versatz, Länge) → Musik-Grundpegel → Sprach-Gate → Ducking-Automation → Rendern → Mischen → Lautheitsnormalisierung → True-Peak-Limiter → Prüfung.

### Presets im Überblick

| Preset | Lautheit | Stimme über Musik | Musik-Grundpegel | Pausen | Typischer Einsatz |
|---|---|---|---|---|---|
| `podcast` (Standard) | −16 LUFS | 20 LU | −6 LU | voll | Podcasts, Sprechertexte |
| `video` | −14 LUFS | 12 LU | −6 LU | zweistufig | YouTube, Streaming |
| `radio` | −23 LUFS | 10 LU | −6 LU | langsam | Rundfunk (EBU R128) |
| `hoerbuch` | −18 LUFS | 18 LU | −10 LU | langsam | Hörbücher, Erzählungen |

Die Empfehlungen der Plattformen ändern sich; prüfe die aktuellen Lieferspezifikationen deiner Plattform.

---

## Schnellstart

### Welche Datei brauche ich?

| Dein Computer | Dateiname endet auf |
|---|---|
| Mac (jedes Modell) | `-macos.tar.gz` |
| Windows 10/11 (Intel/AMD) | `-windows-x64.zip` |
| Windows 11 auf ARM | `-windows-arm64.zip` |
| Linux-Desktop | `-linux-x64.tar.gz` |
| Linux-Server / Docker, nur Kommandozeile | `-linux-x64-cli-only.tar.gz` |

### Programmoberfläche

1. **Herunterladen:** das Archiv für dein System von der [neuesten Version](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest) und entpacken.
   - **macOS:** `TIU Audio Ducker.app` in den Ordner Programme ziehen. Beim ersten Start blockiert macOS die App, weil sie nicht notarisiert ist – einmal freigeben, siehe [macOS: erster Start](#macos-erster-start).
   - **Windows:** `tiu-audio-ducker-gui.exe` starten. Warnt SmartScreen: „Weitere Informationen“ → „Trotzdem ausführen“.
   - **Linux:** `tiu-audio-ducker-gui` starten.
2. **Hinzufügen:** eine oder mehrere Sprachaufnahmen und eine Musikdatei, oder ins Fenster ziehen. Dateien mit „musik“ oder „music“ im Namen werden zur Musik.
3. **Einstellen,** wo die Sprache in der Musik beginnt („Sprache beginnt bei“), Preset wählen und die **Vorschau** prüfen. **▶ Abhören** (oder Leertaste) spielt das Ergebnis; zum Vergleich „Ohne Ducking“.
4. **Exportieren.** Neben jeder Sprachdatei entsteht ein Ordner `Name-ducked-<Preset>/` mit `mix.wav`, den Einzelspuren und einem Prüfbericht. Vor dem Überschreiben fragt die App nach.

Die Oberfläche startet auf Englisch. Oben rechts mit **EN | DE** (mit Flaggen) auf Deutsch umschalten; daneben führt **Website** zur Projektseite.

### macOS: erster Start

Die Programme sind nicht von Apple notarisiert (keine kostenpflichtige Entwicklersignatur), deshalb blockiert macOS sie beim ersten Start. Gib die App einmal frei, auf einem der beiden Wege:

- **Systemeinstellungen** (ab macOS 15): App öffnen und die Warnung mit *Fertig* schließen. Dann *Systemeinstellungen → Datenschutz & Sicherheit* öffnen, neben dem Hinweis zu TIU Audio Ducker auf *Dennoch öffnen* klicken und mit Passwort oder Touch ID bestätigen. Bis macOS 14: Rechtsklick auf die App → *Öffnen* → *Öffnen*.
- **Terminal:** Quarantäne-Markierung entfernen:

```bash
xattr -dr com.apple.quarantine "/Applications/TIU Audio Ducker.app"
xattr -d com.apple.quarantine ./tiu-audio-ducker      # Kommandozeile, im entpackten Ordner
```

### Kommandozeile

```bash
# Sprechertext mit Musik, die Sprache beginnt 3 s nach Musikbeginn
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --offset 3

# YouTube-Video mit −14 LUFS
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --preset video

# Rundfunk (EBU R128, −23 LUFS), 16 Bit mit Dither
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --preset radio --format 16

# Eigenes, in der Oberfläche gespeichertes Preset
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --preset-file "mein preset.toml"

# Viele Sprachdateien mit derselben Musik
tiu-audio-ducker batch --music musik.wav -o fertig/ folge01.wav folge02.wav folge03.wav

# Nur Sprache erkennen und Segmente schreiben (z. B. zum Korrigieren in Audacity)
tiu-audio-ducker analyze sprache.wav -o segmente/

# Korrigierte Segmente statt automatischer Erkennung
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --segments segmente/segments_audacity.txt

# Ergebnisordner prüfen (Exit-Code 2 = nicht bestanden)
tiu-audio-ducker check fertig/
```

Alle Optionen erklärt die [Bedienungsanleitung](docs/ANLEITUNG.md#3-kommandozeile).

### Video-Ablauf mit ffmpeg

TIU Audio Ducker liest und schreibt WAV. Bei einem Video zuerst die Sprache herausholen und danach den Mix wieder einsetzen:

```bash
# 1. Sprache als 24-Bit-WAV herausholen
ffmpeg -i video.mp4 -vn -c:a pcm_s24le sprache.wav

# 2. Musik darunter ducken, −14 LUFS
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --preset video

# 3. Mix wieder einsetzen (Video wird kopiert, nicht neu kodiert)
ffmpeg -i video.mp4 -i fertig/mix.wav -map 0:v -map 1:a -c:v copy -c:a aac -b:a 192k video-ducked.mp4
```

Bei geschnittenen Projekten die Dialogspur aus dem Schnittprogramm (DaVinci Resolve, Premiere Pro, Final Cut Pro …) als WAV exportieren und `mix.wav` oder die Einzelspuren wieder in die Timeline holen.

---

## Dokumentation

- **[Website](https://marduk4all.github.io/tiu-audio-ducker/de/):** Überblick, Einsatzbereiche und Download.
- **[Bedienungsanleitung (Deutsch)](docs/ANLEITUNG.md):** Installation, Oberfläche, alle Einstellungen mit Empfehlungen, Presets, Ausgabedateien, Prüfbericht, häufige Fragen.
- **[User guide (English)](docs/GUIDE.md)**
- **[Entwicklungsplan](PLAN.md):** Entwurfsentscheidungen, Hörtests, Messungen, Ausblick.

## Aus dem Quellcode bauen

Du brauchst [Rust](https://rustup.rs) (stable, Edition 2024).

```bash
cargo build --release
scripts/macos-app.sh        # nur macOS: baut und erzeugt target/release/TIU Audio Ducker.app
```

Die Programme liegen dann in `target/release/` (`tiu-audio-ducker`, `tiu-audio-ducker-gui`).

Für ein Release einen Tag pushen (`git tag v0.1.0 && git push origin v0.1.0`). Der Workflow baut macOS (Universal), Windows (x64 und ARM64) und Linux, prüft die Programme und veröffentlicht sie mit `SHA256SUMS.txt`. Die Versionshinweise kommen aus `docs/releases/<tag>.md`.

## Entwicklung

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all
```

Screenshots, Programm-Icon und Vorschaubild für geteilte Links neu erzeugen:

```bash
cargo run --release -p tiu-audio-ducker-gui --example screenshots -- sprache.wav musik.wav docs/images
scripts/make-icon.py 1024 assets/icon.png && scripts/make-icon.py 256 assets/icon-256.png
swift scripts/social-preview.swift          # nur macOS: docs/images/social-preview.png
```

Fehlerberichte und Ideen gerne als [Issue](https://github.com/Marduk4all/tiu-audio-ducker/issues), Fragen in den [Discussions](https://github.com/Marduk4all/tiu-audio-ducker/discussions). Siehe [CONTRIBUTING.md](CONTRIBUTING.md).

TIU Audio Ducker ist ein Schwesterprojekt von [TIU Audio Leveler](https://github.com/Marduk4all/tiu-audio-leveler) (automatisches Leveling, Rauschreduktion und Lautheit für Sprache) – mit gleichem Aussehen und Ablauf.

Weitere Projekte desselben Autors: [TIU Compressed PDF](https://marduk4all.github.io/tiu-compressed-pdf/de/) · [TIU Compressed JPG](https://marduk4all.github.io/tiu-compressed-jpg/de/)

## Lizenz

Wahlweise unter [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE). Das eingebettete Silero-VAD-Modell steht unter MIT; die Programmoberfläche bettet Schriften unter eigenen Lizenzen ein. Siehe [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) und [licenses/](licenses/).
