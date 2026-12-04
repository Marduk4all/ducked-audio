# TIU Audio Ducker – Projektregeln

Offline-Ducking von Musik unter Sprache, Rust, Linux/macOS/Windows.
Gesamtplan und Phasen: `PLAN.md` (verbindlich; Abweichungen dort nachtragen).

## Grundsatzentscheidungen
- Ducking = **reine Breitband-Lautstärkereduktion**. Keine spektrale Bearbeitung, kein M/S.
- Zwei Pässe: Analyse → `GainAutomation` (serialisierbares Artefakt) → Render.
- VAD läuft nur auf der Sprachspur, über eine Analysekopie (Mono, 16 kHz). Die Analysekopie wird nie gemischt.
- Sprach-Trigger = **Silero VAD v5, eigene Implementierung** (`analysis::silero`) + merkmalsbasierte Plausibilität.
- **Möglichst wenig fremder Code.** Kern-Abhängigkeiten: nur `rubato` (Resampling) und `thiserror`.
  Neue Abhängigkeiten nur nach Rückfrage; WAV und Silero sind bewusst selbst geschrieben.

## Struktur
- `crates/tiu-audio-ducker-core` – gesamte DSP-Logik, keine CLI-/GUI-Abhängigkeiten.
  Module: `audio` (AudioBuf), `wav` (RIFF/RF64/BW64 lesen, schreiben mit Dither, RF64 > 4 GB),
  `resample` (rubato), `align` (Rate, Kanäle, Offset, Länge), `analysis::silero` (VAD-Netz), `analysis::vad` (Segmentierung: Hysterese, Mindestlänge, Energie-Gate),
  `automation::segments` (Segmente, Import Audacity/CSV, Überbrückung), `automation::gate` (Sprach-Gate in Sprechpausen), `automation::envelope`
  (GainAutomation, 1 ms Raster, Raised Cosine, Slew-Limit nur nach unten, `PauseMode`), `render` (Gain anwenden, Mix),
  `automation::target` (Lautheitsziel: Tiefe je Segment aus LU-Abstand), `analysis::loudness` (eigene BS.1770-Messung: Integrated, Momentary, Short-Term, bereichs-/sprachgegatet, True Peak),
  `dsp` (True-Peak-Limiter + Oversampler aus TIU Audio Leveler), `finish` (Normalisierung + Limiter),
  `pipeline` (Gesamtablauf, Presets, Blenden), `preset` (eigene Presets als TOML-Teilmenge, eigener Leser), `qa` (Prüfkriterien für `tiu-audio-ducker check` und Bericht).
- `crates/tiu-audio-ducker-cli` – Binary `tiu-audio-ducker` (eigener Argument-Parser `args.rs`, bewusst ohne clap).
- `tiu-audio-ducker-core::pipeline` – gesamter Ablauf (`Settings`, `Preset`, `run`), gemeinsame Basis für CLI und GUI.
- `crates/tiu-audio-ducker-gui` – Oberfläche (Phase 4, eframe/egui 0.37 + rfd 0.18 wie TIU Audio Leveler): `app` (Ansicht),
  `export` (Hintergrund-Export, Ordner `<Name>-ducked-<Preset>/` neben der Sprache), `preview` (Vorschau),
  `presets` (Preset-Ordner, Laden/Speichern), `playback` (Abhören: Ergebnis / ohne Ducking / nur Musik, Abspielmarke; Vorschau zoom- und scrollbar),
  `header` (Kopfzeile nach FRAMEWORK.md §6: Icon 56 pt aus `assets/icon.png`, fetter Titel mit Version), `theme` (Farben/Abschnittsköpfe aus TIU Audio Leveler – Design muss zur TIU-Audio-Leveler-GUI passen), `i18n` (EN/DE).
- `crates/tiu-audio-ducker-cli` ist zugleich Bibliothek (`tiu_audio_ducker_cli::job::run_job`): CLI und GUI nutzen denselben Auftrag.
- `tools/loudness-ref` – Entwicklerwerkzeug mit `ebur128`: prüft unsere Lautheitsmessung (nie ausgeliefert).
- `tools/silero-ref` – Entwicklerwerkzeug mit tract (nicht in `default-members`, wird nie ausgeliefert):
  exportiert Gewichte, erzeugt die Referenz-Fixture, vergleicht mit tract.
- `assets/models/silero_vad_v5_16k.bin` – eingebettete Gewichte (eigenes `SVAD`-Format, 309 633 Parameter),
  erzeugt aus `assets/models/silero_vad.onnx` (Silero VAD v5, MIT, github.com/snakers4/silero-vad,
  SHA-256 `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31`).
- `crates/tiu-audio-ducker-core/tests/fixtures/silero_reference.bin` – tract-Ausgabe für `silero::reference_signal()`.

## Konventionen
- Audio intern: `f32`, planar (`Vec<Vec<f32>>` pro Kanal), Zeit in Sekunden als `f64`.
- Pegel in dB als `f32`; Umrechnung nur über zentrale Helfer.
- Keine `unwrap()` in Library-Code außerhalb von Tests; Fehler über `thiserror`.
- Jede DSP-Funktion bekommt Unit-Tests mit synthetischen Signalen aus `testsignals`
  (Feature `testsignals`, in Tests automatisch verfügbar).
- `testsignals` und `silero::reference_signal()` nicht verändern, ohne die Fixture neu zu erzeugen.
- Kommentare und Doku auf Deutsch, Bezeichner auf Englisch.

## Befehle
- Build: `cargo build` · Tests: `cargo test` (nur Kern + CLI) · alles: `cargo test --workspace`
- Lint: `cargo clippy --workspace --all-targets --all-features -- -D warnings` · Format: `cargo fmt --all`
- Lizenzen: `cargo deny check` und `scripts/licenses.sh`
- VAD-Spike: `cargo run -p tiu-audio-ducker-core --release --example vad_spike --features testsignals -- [sprache.wav]`
- Ducken: `cargo run --release -p tiu-audio-ducker-cli -- process <sprache.wav> <musik.wav> -o <ordner> [--preset podcast --offset 3 --gate 20 --debug …]`
  (`tiu-audio-ducker --help`, `tiu-audio-ducker presets`, `tiu-audio-ducker analyze <sprache.wav> -o <ordner>`,
  `tiu-audio-ducker batch --music m.wav -o <ordner> a.wav b.wav` bzw. `--list liste.csv`, `tiu-audio-ducker check <ergebnisordner>`)
- GUI: `cargo run --release -p tiu-audio-ducker-gui` · macOS-Programm: `scripts/macos-app.sh` · Icon: `scripts/make-icon.py`
- GUI-Screenshots: `cargo run --release -p tiu-audio-ducker-gui --example screenshots -- <sprache.wav> <musik.wav> [ordner]`
- Lautheit gegen ebur128 prüfen: `cargo run --release -p loudness-ref -- [datei.wav …]`
- Silero-Werkzeug (`M=assets/models/silero_vad.onnx`):
  `cargo run --release -p silero-ref -- export $M assets/models/silero_vad_v5_16k.bin`
  `cargo run --release -p silero-ref -- reference $M crates/tiu-audio-ducker-core/tests/fixtures/silero_reference.bin`
  `cargo run --release -p silero-ref -- compare $M <datei.wav>`

## Silero-Implementierung
- Netz: STFT als Faltung (Reflect-Pad 64, Kernel 256, Hop 128 → 129 × 4) → 4 × Conv1d+ReLU
  (Strides 1,2,2,1) → LSTM-Zelle 128 (Gates i,f,g,o) → ReLU → Linear → Sigmoid.
- Eingang je Frame: 64 Kontext-Samples + 512 neue @ 16 kHz; Zustand h, c (je 128).
- Abgleich mit tract: Wahrscheinlichkeit ≤ 1e-5 absolut, Zustand ≤ 1e-5 relativ (c erreicht ~57).
  Echte Sprache: max. 6,5e-6, keine abweichende Entscheidung. 3× schneller als tract (RTF ≈ 0,007).

## Plattformen (Pflicht: läuft ohne nachzuinstallierende Abhängigkeiten)
- Keine Abhängigkeit mit nativem C/C++-Code oder dynamisch geladenen Bibliotheken ohne Rückfrage.
- macOS: Universal-Binary (arm64 + x86_64 via `lipo`), nur `/usr/lib` und `/System/Library` gelinkt, ab macOS 11.
- Windows: `+crt-static` (siehe `.cargo/config.toml`), keine VCRUNTIME/MSVCP/UCRT-DLLs; x64 und ARM64.
- Linux: Release als `x86_64-unknown-linux-musl`, vollständig statisch.
- `.github/workflows/ci.yml` prüft das alles auf echten Runnern. Lokal testbar: Intel-Mac per
  `cargo test -p tiu-audio-ducker-core --target x86_64-apple-darwin` (läuft unter Rosetta).
- GUI-Ausnahme (wie TIU Audio Leveler): Linux-GUI ist glibc und braucht die Desktop-Bibliotheken (GTK3, X11/Wayland, GL);
  macOS/Windows ohne Zusatzinstallation. Die Kommandozeile bleibt statisch.
- Abhören (GUI, `tiu-audio-ducker-gui::playback`): eigene Audioausgabe ohne Crate – macOS AudioUnit (AudioToolbox),
  Windows WASAPI per COM (ole32), Linux ALSA per `dlopen("libasound.so.2")` (fehlt sie: Fehlermeldung, kein Startabbruch).
  Gerätetest lokal: `cargo test -p tiu-audio-ducker-gui --lib -- --ignored` (spielt 0,5 s leisen Ton).

## Doku, Website, Release (wie TIU Audio Leveler)
- `README.md` / `README.de.md`, `docs/GUIDE.md` / `docs/ANLEITUNG.md`: immer beide Sprachen gleich halten.
- `site/` (EN, `site/de/` DE, `style.css` aus TIU Audio Leveler, `robots.txt`, `sitemap.xml`) → GitHub Pages über
  `.github/workflows/pages.yml`: https://marduk4all.github.io/tiu-audio-ducker/ (SEO: Meta/OG, hreflang, JSON-LD).
- Bilder in `docs/images/` (Screenshots per `--example screenshots`, `social-preview` per `scripts/social-preview.swift`).
- Release: Tag `v*` → `.github/workflows/release.yml`; Versionshinweise in `docs/releases/<tag>.md`.
- Community: `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/ISSUE_TEMPLATE/`.

## Lizenzen
- Projekt: MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`), wie TIU Audio Leveler.
- `cargo deny check` muss grün sein (nur permissive Lizenzen erlaubt, siehe `deny.toml`).
- Nach jeder Änderung an Abhängigkeiten: `scripts/licenses.sh` → `THIRD_PARTY_LICENSES.txt` neu erzeugen;
  die Datei wird mit jedem weitergegebenen Binary ausgeliefert (erzeugt aus `crates/tiu-audio-ducker-cli`).
- Keine Audiodateien mit unklarer Lizenz (z. B. macOS-`say`-Ausgaben) ins Repo legen.

## Verwandtes Projekt
- **TIU Audio Leveler** (eigenes Projekt, MIT OR Apache-2.0): https://github.com/Marduk4all/tiu-audio-leveler,
  lokal unter `/Volumes/2TB extern/Claude Projekte/2026 Test`. Quelle für Limiter/Oversampler und
  Vorlage für GUI (Phase 4), Batch, Presets und Report. Code wird kopiert (mit Herkunftsvermerk), nicht verlinkt.
