# TIU Audio Ducker – Implementierungsplan (Entwurf zur Freigabe)

Stand: 2026-11-27

## 0. Entscheidungen & Annahmen

Festgelegt:
- **Ducking = reine Breitband-Lautstärkereduktion.** Kein spektrales Ducking, kein dynamischer EQ, keine M/S-Bearbeitung.
- **Trigger muss Sprache erkennen**, nicht Pegel: Wind, Knacken, Rascheln, Atmer auf der Informationsspur dürfen nicht auslösen.

Annahmen (Defaults aus der Rückfrage – bitte widersprechen, wo falsch):
- Dateilängen bis ca. 1 h in Phase 1 (in-memory), Streaming für längere Dateien in Phase 3.
- Sprachspur wird unverändert gemischt (keine Nivellierung).
- Musik läuft in voller Länge; Sprache startet am einstellbaren Offset. Optionale Fades an Anfang/Ende.
- Ausgabe: Samplerate der Sprachspur, 24 Bit (16 Bit mit TPDF-Dither, 32 float optional).
- Segment-Import (CSV / Audacity-Labels) als manueller Override schon in Phase 1.
- Nur Eigengebrauch, keine signierten Installer.

## 1. Was am Konzept geändert wurde

| Ursprünglich | Neu | Grund |
|---|---|---|
| Spektrales Ducking, Masking-Modell | entfällt | Wunsch: nur Lautstärke; zugleich größtes Artefakt- und Aufwandsrisiko |
| M/S-Absenkung | entfällt (evtl. später als Option) | ist keine reine Lautstärkereduktion |
| VAD aus Handmerkmalen | **Hybrid: ML-VAD (Silero) + Plausibilitätsmerkmale** | Wind und Knacken sind mit Energie-/Bandmerkmalen allein schwer zuverlässig zu trennen |
| Musik-Gain folgt Short-Term-LUFS laufend | **ein Ziel pro Sprachsegment**, optional sehr träge nachgeführt | verhindert, dass die Musik unter Sprache komprimiert wirkt/pumpt |
| Sprachlautheit momentan | **sprachgegatete Lautheit** (nur VAD-aktive Blöcke) | Musik soll nicht der Sprachdynamik folgen |
| Onset-ausgerichtetes Release | optional, Phase 3 | kleiner Nutzen, viel Tuning |

## 2. Architektur

Cargo-Workspace:

```
tiu-audio-ducker/
├── crates/
│   ├── tiu-audio-ducker-core/      # Library: gesamte DSP-Logik, keine CLI/GUI-Abhängigkeiten
│   │   ├── io/           # WAV lesen/schreiben, Formatkonvertierung, Dither
│   │   ├── resample.rs   # rubato-Wrapper
│   │   ├── analysis/
│   │   │   ├── precond.rs    # Analysekopie: Mono, 16 kHz, Hochpass, Click-Unterdrückung
│   │   │   ├── vad_ml.rs     # Silero-VAD (Feature "ml-vad")
│   │   │   ├── vad_feat.rs   # merkmalsbasierte VAD (Fallback + Plausibilität)
│   │   │   ├── fusion.rs     # Kombination, Hysterese, Segmentierung
│   │   │   └── loudness.rs   # K-Weighting, gegatete Lautheit (ebur128)
│   │   ├── automation/
│   │   │   ├── segments.rs   # Segment-Typ, Merge, Import/Export
│   │   │   ├── target.rs     # Absenkungstiefe pro Segment aus Lautheitsabstand
│   │   │   └── envelope.rs   # Gain-Kurve: Pre-Roll, Hold, Release, Slew-Limit
│   │   ├── render/
│   │   │   ├── apply.rs      # Gain auf Musik, Mix mit Offset
│   │   │   ├── normalize.rs  # Loudness-Normalisierung
│   │   │   └── limiter.rs    # True-Peak-Limiter (4× Oversampling, Lookahead)
│   │   ├── params.rs, presets.rs
│   │   ├── qa.rs             # Messkriterien (für Tests und `tiu-audio-ducker check`)
│   │   └── testsignals.rs    # synthetische Signale (cfg(test) + dev-Feature)
│   ├── tiu-audio-ducker-cli/       # clap: `process`, `analyze`, `check`, `batch`
│   └── tiu-audio-ducker-gui/       # Phase 4: eframe/egui + cpal
└── assets/models/silero_vad.onnx
```

### Datenfluss

```
speech.wav ─┬─► precond ─► VAD (ML + Merkmale) ─► Segmente ─┐
            │                                                ├─► target ─► envelope ─► GainAutomation ──┐
            └─► gegatete Sprachlautheit ─────────────────────┤                          (JSON/CSV)      │
music.wav ──────► Musiklautheit pro Segment ─────────────────┘                                          ▼
music.wav ───────────────────────────────────────────────────────────────────────► apply gain ─► music_ducked.wav
speech.wav (+Offset) ───────────────────────────────────────────────────────────► mix ─► normalize ─► limiter ─► mix.wav
```

Pass 1 (Analyse) erzeugt `Segments` und `GainAutomation`. Beide sind serialisierbar. Pass 2 (Render) nimmt nur Audio + Automation. Die GUI cached Pass 1 und rechnet bei Parameteränderungen nur `target` + `envelope` neu (Millisekunden).

### Kern-Datentypen

```rust
struct AudioBuf { sr: u32, channels: Vec<Vec<f32>> }          // planar
struct Segment  { start: f64, end: f64, confidence: f32 }     // Sekunden
struct GainAutomation {
    control_rate: u32,       // 1000 Hz (1 ms Auflösung)
    gain_db: Vec<f32>,       // eine Stützstelle pro ms, Zeitbasis = Musik
}
```

Das Rendering interpoliert die 1-ms-Kurve linear im Linear-Gain pro Sample. Damit gibt es keine Zipper-Artefakte, und die Kurve bleibt klein (1 h ≈ 14 MB).

## 3. Kern-Algorithmen (Pseudocode)

### 3.1 Analysekopie der Sprachspur (nur für die Erkennung, nie im Mix)

```
x = downmix_mono(speech)
x = resample(x, 16000)
x = highpass_butterworth(x, fc=120 Hz, order=4)      // entfernt Großteil der Windenergie
for each 2-ms-Block b:
    if peak(b) > k1 * rms(umgebung ±20 ms) and dauer_über_schwelle < 5 ms:
        markiere Click, ersetze Block durch Interpolation  // Knackser verschwinden für die VAD
```

### 3.2 VAD-Fusion (Frames à 32 ms = 512 Samples @ 16 kHz)

```
p_ml[f]   = silero(frame f)                          // 0..1, robust gegen Wind/Geräusch
e[f]      = energie(frame f, Band 250–4000 Hz) in dB
floor[f]  = adaptive Rauschschwelle (Minimum-Statistik über 1,5 s)
snr[f]    = e[f] - floor[f]
wind[f]   = lowband_ratio(<300 Hz vor HPF) hoch && spectral_flatness hoch
periodic[f] = autokorrelations-Periodizität im F0-Bereich 70–400 Hz

score[f] = p_ml[f]
if snr[f] < 6 dB:          score[f] *= 0.3            // zu leise, um relevant zu sein
if wind[f] && !periodic[f]: score[f] *= 0.5

// ohne ML-Feature: score = gewichtete Kombination aus snr, periodic, (1-flatness)
```

### 3.3 Segmentierung

```
active = hysterese(score, on=0.6, off=0.35)
segmente = zusammenhängende aktive Bereiche
entferne Segmente < 200 ms, außer mittlere Konfidenz > 0.9   // Clicks/Atmer
verbinde Segmente mit Lücke < bridge_gap (Default 1,5 s)
confidence = mittel(score) je Segment
segmente += importierte manuelle Segmente; entferne Sperrbereiche
```

### 3.4 Absenkungstiefe pro Segment (Lautheitsziel)

```
for seg in segmente:
    L_speech = gegatete Lautheit (BS.1770, 400-ms-Blöcke, nur VAD-aktive Blöcke in seg)
    L_music  = Lautheit der Musik in [seg.start - preroll, seg.end]
    noetig   = L_music - (L_speech - target_gap)          // target_gap z. B. 12 LU
    seg.depth_db = clamp(noetig, min_duck, max_duck)      // z. B. 4..20 dB

Option "slow follow" für Segmente > 10 s:
    depth über gleitende 4-s-Fenster berechnen, Tiefpass (τ ≈ 3 s), Änderungsrate ≤ 1 dB/s
```

### 3.5 Hüllkurve

```
g = Nullkurve (0 dB) über Musiklänge, 1-ms-Raster
for seg in segmente:
    a0 = seg.start - preroll - attack;   a1 = seg.start - preroll   // Absenkung vor dem 1. Wort
    r0 = seg.end + hold;                 r1 = r0 + release
    kurve(t):
        t in [a0,a1]: -depth * s((t-a0)/attack)
        t in [a1,r0]: -depth
        t in [r0,r1]: -depth * (1 - s((t-r0)/release))
    g = min(g, kurve)                     // Überlappungen: tiefere Absenkung gewinnt
s(x) = 0.5 - 0.5*cos(pi*x)                // Raised Cosine im dB-Bereich
g = slew_limit(g, max_db_per_s_down, max_db_per_s_up)
```

Defaults (Preset „Video-Voiceover“): Pre-Roll 400 ms, Attack 300 ms, Hold 300 ms, Release 1200 ms, Abstand 12 LU, Absenkung 4–20 dB.

### 3.6 Render & Finish

```
music_d  = music * db_to_lin(interp(g))   // pro Sample
mix      = music_d + delay(speech, offset)
if normalize: gain = target_lufs - integrated(mix); mix *= gain
mix      = truepeak_limiter(mix, ceiling=-1 dBTP, lookahead=5 ms, release=80 ms, oversample=4)
schreibe mix.wav, music_ducked.wav, automation.json/.csv, (debug) analysis.csv
```

## 4. Risiken

| Risiko | Gegenmaßnahme |
|---|---|
| ML-Runtime (`ort`) baut nicht sauber auf allen 3 Plattformen | Spike in Phase 0; Alternative `tract` (pure Rust) prüfen; merkmalsbasierte VAD bleibt immer als Fallback |
| Starker Wind maskiert leise Sprache (Fehl-Negativ) | lieber zu früh als zu spät ducken: Pre-Roll + Bridge; manuelle Segmente als Override |
| Lautes Knacken direkt vor Sprache verschiebt Segmentstart | Click-Unterdrückung in der Analysekopie; Mindestdauer |
| Lautheitsziel erzeugt bei Musik mit großen Dynamiksprüngen hörbare Stufen zwischen Segmenten | Clamp, Slew-Limit, Option „fixe Tiefe“ |
| Speicher bei langen Dateien | Phase 1 in-memory (~1 h), Phase 3 Streaming/Blockverarbeitung |
| „Natürlich“ ist nicht messbar | Referenzset echter Dateien + Hörnotizen je Meilenstein |

## 5. Phasenplan

Jeder Meilenstein endet mit grünen Tests und einem Commit.

### Phase 0 – Setup & Spike (klein)
- 0.1 Workspace, `CLAUDE.md` (Konventionen, Testbefehle), `testsignals.rs` (Sinus-Bursts mit Obertönen als Pseudo-Sprache, weißes/rosa Rauschen, tieffrequentes Windrauschen, Click-Folgen, Pausenmuster).
- 0.2 **ML-Spike:** Silero-VAD per `ort` auf macOS laden und auf einer echten Datei laufen lassen; Ergebnis entscheidet `ort` vs. `tract`.

### Phase 1 – nutzbares CLI-MVP (mittel)
- **1.1 I/O:** WAV 16/24/32f lesen, Mono/Stereo, Resampling, Offset, Längenregeln, Schreiben mit Dither. *Test:* Roundtrip-Genauigkeit, Kanal-/Ratenkombinationen.
- **1.2 Automation aus Segmenten:** Segment-Typ, CSV/Audacity-Import, Hüllkurve, Render, Mix. *Bereits nutzbar mit manuellen Segmenten.* *Test:* Pre-Roll eingehalten, Slew-Limit nie überschritten, Lücken < 1,5 s bleiben unten, keine Clips.
- **1.3 Merkmals-VAD + Analysekopie:** HPF, Click-Unterdrückung, Rauschschwelle, Periodizität, Hysterese. *Test:* Pseudo-Sprache erkannt; Wind, Clicks, Rauschen allein lösen nicht aus.
- **1.4 Silero-VAD + Fusion** (Feature `ml-vad`, Default an). *Test:* Frame-Precision/Recall gegen deine gelabelten Echtdateien; Ziel ≥ 95 % Recall, Fehlauslösungen auf Wind-/Click-Stellen = 0.
- **1.5 Lautheitsziel:** gegatete Sprachlautheit, Musiklautheit, Tiefe pro Segment. *Test:* Abstand während Sprache im Zielbereich ±1,5 LU (sofern nicht geclampt).
- **1.6 CLI:** `tiu-audio-ducker process --speech a.wav --music b.wav --preset podcast -o out/`, alle Parameter überschreibbar, Presets (Podcast, Radio, Video-VO, Hörbuch), `--debug` schreibt analysis.csv, `--segments` Import, Automation-Export.

### Phase 2 – Finish & QA (gering–mittel)
- 2.1 Loudness-Normalisierung (−16 / −23 LUFS) + True-Peak-Limiter. *Test:* Ziel ±0,5 LU, kein Sample > Ceiling (TP-gemessen).
- 2.2 Intro/Outro-Fades, Längenoptionen.
- 2.3 `tiu-audio-ducker check`: misst alle QA-Kriterien an einem Ergebnis und gibt einen Bericht aus.
- 2.4 `tiu-audio-ducker batch` (Ordner/CSV-Liste, rayon-parallel).

### Phase 3 – Robustheit (mittel, teils optional)
- 3.1 Streaming/Blockverarbeitung für lange Dateien, Performance-Messung.
- 3.2 Sperrbereiche, Konfidenz-abhängige Tiefe (unsichere Segmente flacher ducken).
- 3.3 *Optional:* Release auf Musik-Onsets ausrichten.

### Phase 4 – GUI (hoch)
- 4.1 Laden, Wellenform beider Spuren (Min/Max-Pyramide), Segmente und Gain-Kurve als Overlay (nur anzeigen).
- 4.2 Wiedergabe (eigene Ausgabe statt cpal, siehe §23), Playhead, A/B (Original vs. geduckt), Solo Musik.
- 4.3 Parameter live ändern → Neuberechnung von Ziel + Hüllkurve aus gecachter Analyse.
- 4.4 Segmente per Maus verschieben/löschen/hinzufügen, Export.

## 6. Aufwandsschätzung (relativ, Pro-Plan)

| Phase | Anteil am Gesamtaufwand | Bemerkung |
|---|---|---|
| 0 Setup + Spike | ~5 % | Spike vermeidet teure Fehlentscheidung |
| 1 CLI-MVP | ~30 % | davon VAD (1.3/1.4) etwa die Hälfte, plus Tuning-Runden mit Echtmaterial |
| 2 Finish & QA | ~12 % | |
| 3 Robustheit | ~13 % | ohne 3.3 ca. 8 % |
| 4 GUI | ~40 % | viele kleine UI-Iterationen, Audio-Threading |

Spartipps:
- Implementierung pro Meilenstein in einer eigenen, kurzen Sitzung; `CLAUDE.md` + dieser Plan als Kontext genügen.
- Tuning nach Gehör machst du mit `--debug`-CSV und Presets selbst; mich brauchst du nur für Codeänderungen.
- Die GUI erst angehen, wenn das CLI-Ergebnis klanglich überzeugt.

## 7. Was ich von dir brauche

1. Freigabe bzw. Korrekturen zu den Annahmen in Abschnitt 0.
2. **Testmaterial:** 3–5 Sprach/Musik-Paare, davon mindestens 2 mit Wind und Knacken. Dazu grobe Sprachmarkierungen als Audacity-Labels (Start/Ende je Satz) für die VAD-Messung in 1.4.
3. Dein Rust-/DSP-Hintergrund und wie detailliert du reviewen möchtest.

## 8. Ergebnis Phase 0 (2026-11-27)

- Workspace (`tiu-audio-ducker-core`, `tiu-audio-ducker-cli`), `CLAUDE.md`, Testsignal-Generator mit 7 Tests: fertig.
- **ML-Spike erfolgreich, Entscheidung: `ort` (=2.0.0-rc.15), kein `tract` nötig.** ONNX Runtime wird
  statisch gelinkt, das Binary läuft ohne zusätzliche Bibliothek (macOS arm64 geprüft; Linux/Windows offen).
- Silero-VAD, gemessen mit synthetischen Störungen und deutscher TTS-Sprache (macOS `say`):
  - Stille, Rauschen, Wind (bis -15 dBFS), Knackser (bis 20/s, -3 dBFS), Wind + Knackser: **0 % Fehlauslösung**.
  - Sprache + Wind gleich laut: 97,3 % Übereinstimmung mit der sauberen Sprache; + Knackser 98,6 %;
    + rosa Rauschen 96,2 %.
  - Laufzeit: RTF ≈ 0,003 (1 h Sprache ≈ 11 s), Modell lädt in < 50 ms.
- Konsequenz: Silero ist der primäre Trigger. Die Merkmals-VAD wird schlanker (Fallback ohne ML +
  Energie-Gate gegen leise Fehlerkennungen); Wind-/Click-Vorverarbeitung nur, falls Echtmaterial es verlangt.
- Synthetische Pseudo-Sprache wird von Silero (erwartungsgemäß) nicht als Sprache erkannt. Tests der
  ML-VAD brauchen echte Sprachaufnahmen als Fixtures → Testmaterial aus Abschnitt 7 nötig.

## 9. Stand Phase 1.1 (2026-11-27)

- I/O fertig: `wav` (lesen 8/16/24/32 Int + 32 Float; schreiben 16 Bit mit TPDF-Dither, 24 Bit, 32 Float;
  Clipping wird gezählt), `resample` (rubato 5, FFT; Länge, Tonhöhe, Pegel und Zeitlage getestet),
  `align` (Samplerate, Mono/Stereo, Offset inkl. negativ, Längenmodi Longest/Music/Speech+Tail).
- Silero-Modell ist ins Binary eingebettet; das Programm braucht zur Laufzeit keine Zusatzdateien.
- Lizenzen: `cargo deny check` (nur permissive Lizenzen), `scripts/licenses.sh` erzeugt
  `THIRD_PARTY_LICENSES.txt` (Rust-Crates + ONNX Runtime 1.31.0 inkl. Drittkomponenten + Silero).
- Tests: 26 (mit ML) bzw. 24 (ohne ML), alle grün.
- Nächster Schritt: 1.2 Automation aus Segmenten (Segment-Typ, CSV/Audacity-Import, Hüllkurve, Render, Mix).

## 10. Plattformunabhängigkeit (2026-11-27)

Anforderung: läuft auf Linux, macOS und Windows ohne nachzuinstallierende Abhängigkeiten.

- **ONNX Runtime (`ort`) ersetzt durch tract** (reines Rust). Gründe: kein vorkompilierter `ort`-Build für
  Intel-Macs; Windows-Builds linken DirectML/D3D12; Linux/macOS brauchen libstdc++/libc++; Build lädt
  Binärdateien von einem Fremd-CDN. tract: identische Silero-Ergebnisse (max. Abweichung 8,4e-7, 0 abweichende
  Entscheidungen), Laufzeit RTF ≈ 0,016 (1 h Sprache ≈ 1 min) – für Offline-Betrieb ausreichend.
- Nebeneffekt: Lizenzlage einfacher (nur MIT/Apache-2.0/Unicode/zlib, kein MPL mehr), Lizenzdatei 102 KB statt 393 KB.
- Windows: C-Runtime statisch (`.cargo/config.toml`). Linux: musl-Build, vollständig statisch.
  macOS: Universal-Binary arm64 + x86_64.
- Lokal geprüft: macOS arm64 und x86_64 (Rosetta): Tests grün, Binary linkt nur Systembibliotheken.
- Noch offen: Linux und Windows auf echten Rechnern → `.github/workflows/ci.yml` (braucht GitHub-Repo).
- Phase 4 (GUI): egui/cpal brauchen unter Linux X11/Wayland/OpenGL bzw. ALSA – auf Desktop-Systemen
  vorhanden, aber dynamisch geladen; wird vor Phase 4 gesondert bewertet.

## 11. Eigene Implementierungen statt Fremdcode (2026-11-27)

- **Silero VAD selbst implementiert** (`analysis::silero`, ~250 Zeilen ohne Tests). Gewichte aus dem
  ONNX-Modell exportiert und eingebettet. Abgleich mit tract: ≤ 1e-5, keine abweichende Entscheidung bei
  echter Sprache; 3× schneller als tract (1 h Sprache ≈ 25 s). tract bleibt nur im Entwicklerwerkzeug
  `tools/silero-ref`.
- **WAV selbst implementiert**: liest RIFF/RF64/BW64, PCM 8–32 Bit, Float 32/64, EXTENSIBLE, überspringt
  unbekannte Chunks, toleriert abgeschnittene Dateien; schreibt 16/24/32f, automatisch RF64 über 4 GB.
  Gegenprüfung mit macOS Core Audio (afinfo/afconvert) in beide Richtungen bestanden.
- Kern-Abhängigkeiten: **106 → 23 Crates** (nur noch rubato mit Unterbau und thiserror).
  Lizenzdatei 27 KB. Das Feature `ml-vad` entfällt (Silero ist immer dabei).
- Tests: 36, grün auf macOS arm64 und x86_64 (Rosetta).

## 12. Stand Meilenstein 1.2 (2026-11-27)

- `automation::segments`: Segment-Typ, Import von Audacity-Labels und CSV (auch `;` + Dezimalkomma),
  Export CSV/Audacity, Normalisieren, Überbrücken kurzer Pausen, Verschieben auf die Musik-Zeitachse.
- `automation::envelope`: `GainAutomation` (1-ms-Raster) mit Pre-Roll, Attack, Hold, Release
  (Raised Cosine im dB-Bereich), Überlappung per Minimum, individuelle Tiefe pro Segment (`DuckSegment`,
  vorbereitet für 1.5), Slew-Limit, das nur absenkt (volle Tiefe zu Sprachbeginn bleibt garantiert).
- `render`: Gain pro Sample interpoliert anwenden, Mischen mit Peak-/Übersteuerungsbericht.
- Beispielprogramm `duck` (Vorläufer des CLI): manuelle Segmente oder `auto` (vorläufig: Silero mit
  Hysterese 0,5/0,35 und 200 ms Mindestlänge). Mit echter Sprache geprüft: Pre-Roll, Pausenüberbrückung,
  weiches Release wie spezifiziert.
- Tests: 58 (u. a. Pre-Roll, Slew-Grenzen auch bei harten Kanten, Pausen < 1,5 s bleiben unten,
  keine Zipper-Sprünge, Pegel während Sprache).
- Beobachtung: Der Mix kann nahe 0 dBFS kommen → Normalisierung + True-Peak-Limiter (Phase 2) nötig.
- Nächster Schritt: 1.3/1.4 robuste Segmentierung (Silero + Plausibilität, Hysterese, Mindestlängen).

## 13. Hörtest mit Echtmaterial (2026-11-27)

- Testmaterial des Auftraggebers: 3 Sprachaufnahmen (Mono, 44,1 kHz/24 Bit, 17–42 s, starker
  Tieffrequenzanteil durch Wind/Rumpeln) + Musikbett (6:27 min). Liegt außerhalb des Repos.
- Silero erkennt nur 3–13 % der Dauer als Sprache; Hochpass oder Pegelanhebung ändern das kaum.
- Hörvergleich: **automatisches Ducking (Silero, Hysterese 0,5/0,35, ≥ 200 ms) klingt richtig**;
  Ducking über die gesamte Aufnahme ist falsch. Silero trennt Sprache und Wind auf diesem Material korrekt.
- Folgen für 1.3/1.4:
  - Silero ist der Trigger, die vorläufige Segmentierung ist eine gute Basis.
  - Die merkmalsbasierte Fallback-VAD entfällt: Silero ist selbst implementiert, es gibt keinen
    Grund mehr für einen ML-freien Betrieb. Übrig bleibt ein schlankes Energie-Gate gegen
    Fehlauslösungen bei sehr leisen Stellen.
  - Hochpass/Click-Unterdrückung in der Analysekopie nur, wenn Messungen einen Nutzen zeigen.
  - Mix-Pegel: Musik ist laut, ohne Normalisierung/Limiter übersteuert der Mix → Phase 2 wichtig.

## 14. Pausen-Stile (2026-11-27)

Hörtest mit drei Mittelwegen zwischen „Musik kommt in jeder Pause hoch“ (A) und „Musik bleibt die
ganze Aufnahme unten“ (B). Dem Auftraggeber gefallen je nach Situation zwei davon, daher als Option:

- `PauseMode::TwoStage` / `EnvelopeParams::two_stage()` – **zweistufig** (Variante D): Sätze mit Lücken
  < 10 s bilden einen Block; in Pausen innerhalb des Blocks kommt die Musik nur bis −6 dB hoch,
  zwischen Blöcken ganz. Pausentiefe wird nie größer als die Sprachabsenkung.
- `EnvelopeParams::slow_release()` – **langsam zurück** (Variante E): Pausen bis 3 s überbrückt,
  1 s Hold, 3 s Release.
- `PauseMode::Full` mit Standardwerten bleibt als „voll“ (Variante A) erhalten.
- Eingebaute Stile reproduzieren die gehörten Varianten exakt (≤ 0,0005 dB, CSV-Rundung).
- CLI (1.6) und GUI (Phase 4) bekommen dafür einen Schalter; vorläufig: 8. Argument des `duck`-Beispiels.

## 15. Phase 2 (Kern): Lautheit, Normalisierung, Limiter (2026-11-27)

- **True-Peak-Limiter + Oversampler aus Leveled Audio übernommen** (unverändert bis auf Importpfade,
  inkl. Tests; Herkunft im Quelltext und in THIRD_PARTY_LICENSES).
- **Eigene LUFS-Messung** (`analysis::loudness`, BS.1770-4): Integrated mit Gating, Momentary, Short-Term,
  Lautheit über ausgewählte Blöcke (für sprachgegatete Messung in 1.5), True Peak. EBU-Tech-3341-Fälle 1–4
  auf ±0,1 LU bei 44,1/48/96 kHz. Abgleich mit `ebur128` (Werkzeug `tools/loudness-ref`): 0,000 LU
  Abweichung auf synthetischen Signalen und allen Echt-Dateien, True Peak ≤ 0,03 dB.
- `finish`: Normalisierung auf Ziel (Podcast −16, Streaming −14, Rundfunk −23 LUFS) + Limiter −1 dBTP,
  mit einmaliger Nachführung, falls der Limiter Lautheit kostet. Report vorher/nachher.
- Echtmaterial: Musik.wav liegt bei −12,1 LUFS und +0,45 dBTP (übersteuert schon in der Quelle).
  Fertige Mixe treffen −16,0 LUFS / −1,1 dBTP.
- **Befund für 1.5:** Mit fester Absenkung (12 dB) liegt die Musik während der Sprache nur 4,9 LU unter
  der Sprache (Sprache −22,3, Musik −27,2 LUFS). Ziel laut Konzept: 10–15 LU. Das lautheitsbasierte Ziel
  (1.5) ist damit der nächste wichtige Schritt; die Messbausteine dafür sind jetzt vorhanden.
- Tests: 82.

## 16. Meilenstein 1.5: Lautheitsziel (2026-11-28)

- `automation::target::duck_segments`: Tiefe je (überbrücktem) Sprachsegment =
  clamp(L_Musik − (L_Sprache − Abstand), min, max); Default Abstand 12 LU, 3–24 dB.
  Sprache gegatet im Segment, Musik inkl. Pre-Roll; Segmente < 400 ms mit erweitertem Messfenster;
  stille Musik → Mindestabsenkung. Report je Segment (`SegmentLevel`, `levels.csv`).
- `GainAutomation::build`: Automation aus Segmenten mit individueller Tiefe; verschmolzene Segmente
  bekommen die größte Tiefe. Zweistufiger Pausen-Stil jetzt **relativ** (`pause_fraction` 0,5 = halbe
  Tiefe; bei 12 dB identisch zur gehörten Variante D).
- Echtmaterial (alle drei Aufnahmen im Musikbett): Abstand Sprache/Musik **12,6 LU** (vorher 4,9 LU mit
  fester Absenkung), je Segment 9,7–12,8 LU (unter 12 nur dort, wo 24 dB Höchstabsenkung greift).
  Absenkung je Segment 15,5–24 dB.
- Beobachtung: Die Normalisierung misst den ganzen Mix inkl. reiner Musikteile. Bei langen, lauten
  Musikpassagen landet die Sprache dadurch leiser als das Ziel. Option für später: Normalisierung auf
  die Sprachanteile („Dialog-Normalisierung“).
- Offen aus dem Plan: „slow follow“ (Tiefe innerhalb langer Segmente langsam nachführen) – erst bei Bedarf.
- Alle Werte (Abstand, min/max, Pausentiefe, Ziel-LUFS) sind Parameter → später GUI-Regler.
- Tests: 89.

## 17. Musik-Grundpegel und Dialog-Normalisierung (2026-11-28)

Wunsch: Musik generell leiser, damit die Sprache nach Normalisierung nicht zu leise klingt.
- `target::music_bed_gain_db`: Die ungeduckte Musik wird relativ zur sprachgegateten Sprachlautheit
  eingestellt (z. B. −6 LU), nur absenkend. Wirkt vor dem Ducking → weniger Ducking nötig.
- `finish::finish_on(…, Some(segmente))`: Normalisierung auf die Sprachstellen („Dialog-Normalisierung“).
  Die Sprache trifft das Ziel unabhängig vom Musikanteil. `speech_lufs` misst bevorzugt Blöcke,
  die vollständig in Sprache liegen. Nachführung bis 4 Runden (Limiter kostet Lautheit).
- Echtmaterial (alle drei Aufnahmen): Sprache exakt −16,0 LUFS; ganzer Mix −18,6 (Musik −6 LU) bzw.
  −19,3 LUFS (Musik −10 LU). Mit Normalisierung über den ganzen Mix lag die Sprache bei −17,1.
- Beobachtung: Der Limiter greift an Sprachspitzen bis 4,7 dB (Rohaufnahmen haben hohe Spitzen).
  Abhilfe: Sprach-Leveling/Kompressor vor dem Mix – vorhanden in Leveled Audio (`compressor.rs`,
  `leveler.rs`), Übernahme möglich.
- `duck`-Beispiel auf benannte Optionen umgestellt (`offset=… musik=… norm=…`).
- Tests: 92.

## 18. Sprach-Gate (2026-11-28)

Wunsch: In Sprechpausen sind auf der Sprachspur Wind und Hintergrundgeräusche zu hören.
- `automation::gate::speech_gate`: Breitband-Absenkung der Sprachspur außerhalb der Segmente
  (gespiegelte Ducking-Hüllkurve). Öffnet 150 ms vor dem Segment (50 ms Blende), hält 250 ms,
  schließt über 400 ms; Pausen < 0,6 s bleiben offen. Tiefe einstellbar (`GateParams`), 0 = aus.
- `duck`-Beispiel: `gate=12` (Default `aus`).
- Echtmaterial: Hörbeispiele mit 0/6/12/20 dB. Ganzer Mix 2–3 LU leiser (die Pausen waren laut);
  der Limiter greift nur noch bis 2,4 dB statt 4,7 dB – die stärksten Spitzen lagen also in den Pausen.
- Risiko: Leise Sprache, die Silero nicht erkennt, wird mit abgesenkt → Tiefe moderat wählen.
- Tests: 96.
- Hörtest: Je nach Situation klingt **20 dB** am besten → `GateParams::default()` = 20 dB.
  Bleibt einstellbar (später GUI-Regler); im `duck`-Beispiel weiterhin `gate=aus` als Default.
- Hörtest: Gate darf nicht ruckartig arbeiten → weichere Standardzeiten: Öffnen 150 ms (fertig 150 ms
  vor Sprachbeginn), Halten 400 ms, **Schließen 1,2 s** (Raised Cosine, max. ~26 dB/s bei 20 dB),
  Pausen < 1 s bleiben offen. Schließzeit einstellbar (`duck`: `gate_release=…`).
- Musik-Grundpegel: Hörtest → **−6 LU** ist Standard im `duck`-Beispiel (`musik=aus` schaltet ab).
- Hörtest bestätigt: Schließzeit **1,2 s** passt (bleibt Standard).

## 19. Meilenstein 1.3/1.4: Sprachsegmentierung im Kern (2026-11-28)

- `analysis::vad::detect(&AudioBuf, &VadParams) -> Detection` ersetzt die vorläufige Segmentierung
  aus den Beispielen. Analysekopie Mono/16 kHz → Silero → Hysterese (0,5/0,35) → Lücken schließen
  (`merge_gap`, Default 0) → Mindestlänge 200 ms → Energie-Gate (Segment-RMS < −55 dBFS fällt weg).
- `Detection`: Wahrscheinlichkeiten je Frame (für die GUI-Anzeige), Segmente, verworfene Segmente,
  Sprachanteil. Alle Schwellen sind Parameter (später GUI/Presets).
- Tests: Hysterese, Mindestlänge, Lückenschluss, Energie-Gate; Wind (−15 dBFS), Knackser (−3 dBFS),
  Rauschen und Stille lösen bei 44,1 kHz Stereo kein Segment aus.
- Echtmaterial: Segmente identisch mit der hörgetesteten Vorversion (8/4/2 Segmente, 3–11 % Sprache).
  Leisestes Sprachsegment −32 dBFS → Energie-Gate hat 23 dB Abstand, verwirft nichts.
- Merkmals-VAD entfällt endgültig (siehe §13). Frame-Recall gegen Labels (ursprünglich 1.4) nicht
  gemessen: Es gibt keine handgesetzten Labels; der Hörtest ersetzt die Messung.
- Tests: 102.

## 20. Meilenstein 1.6: CLI `tiu-audio-ducker` (2026-11-28)

- `tiu_audio_ducker_core::pipeline`: `Settings` (alle Parameter), `Preset` (podcast, video, radio, hoerbuch),
  `run(sprache, musik, SegmentSource, &Settings) -> Output` – derselbe Ablauf wie das bisherige
  `duck`-Beispiel (das entfällt). Grundlage für die GUI.
- Standard = Preset podcast = Hörtest-Ergebnisse: −16 LUFS an den Sprachstellen, Abstand 12 LU,
  Musik −6 LU, Pausen zweistufig, Sprach-Gate 20 dB / 1,2 s.
- Abweichung vom Plan: **kein clap**. Eigener Parser (`tiu-audio-ducker-cli/src/args.rs`, ~100 Zeilen, getestet),
  passend zur Vorgabe „möglichst wenig fremder Code“. Das Binary hängt nur von `tiu-audio-ducker-core` ab.
- Befehle: `process` (alle Parameter überschreibbar, `--segments` Import, `--debug` → analysis.csv),
  `analyze` (nur Segmentierung + vad.csv), `presets`, `--help`, `--version`.
- Ausgabe: mix.wav, music_ducked.wav, segments.csv, segments_audacity.txt, automation.csv,
  speech_gate.csv, levels.csv, report.txt (Zahlen dürfen Dezimalkomma haben).
- Echtmaterial (001, Offset 3 s): 53 s Mix in 1,3 s; Sprache −16,0 LUFS, −1,1 dBTP, Limiter nur noch
  0,2 dB (mit Gate). Binary 2,5 MB, linkt nur libSystem.
- CI prüft jetzt das echte Binary `tiu-audio-ducker` (statisch/System-DLLs/Universal), `licenses.sh` erzeugt aus
  `crates/tiu-audio-ducker-cli`.
- Offen für Phase 2: Batch, JSON-Export, Intro-/Outro-Blenden, `tiu-audio-ducker check`.
- Tests: 111.

## 21. Phase 2: Blenden, Prüfung, Batch (2026-11-28)

- **2.1** war schon mit §17 erledigt (Normalisierung an den Sprachstellen + True-Peak-Limiter).
- **2.2 Blenden:** `pipeline::apply_fades` – Raised Cosine auf der Amplitude, in die Musik-Automation
  eingerechnet (`automation.csv` zeigt sie). `fade_in` Standard 0; `fade_out` Standard 3 s, aber nur,
  wenn die Musik im Ergebnis abgeschnitten wird (z. B. `--tail`). CLI: `--fade-in`, `--fade-out`.
- **Stems:** `speech.wav` (mit Gate) und `music_ducked.wav` liegen jetzt auf Mix-Pegel (Finish-Gain
  eingerechnet, vor dem Limiter) und werden immer als 32 Bit Float geschrieben. Summe = Mix vor Limiter.
- **2.3 Prüfung:** `tiu_audio_ducker_core::qa::check` + `tiu-audio-ducker check <ordner>` (Exit-Code 2 = nicht bestanden);
  `process` hängt den Prüfbericht an `report.txt` an. Kriterien: Lautheit an Sprachstellen ±0,5 LU,
  True Peak ≤ Ceiling, keine übersteuerten Samples, Abstand Sprache/Musik je Segment ≥ Ziel − 1,5 LU,
  Musik bei jedem Sprachbeginn schon abgesenkt; Info: Pegel der Sprachspur in Pausen.
  Segmente < 0,8 s gehen nicht in die Abstandsprüfung ein: Ihre Lautheit hängt an der Wahl der
  400-ms-Blöcke (Beispiel 001: ein 224-ms-Wort ergab je nach Fenster 8,8 oder 12 LU).
- **2.4 Batch:** `tiu-audio-ducker batch --music m.wav -o ordner a.wav b.wav …` oder `--list liste.csv`
  (`sprache;musik[;offset[;segmente]]`, Pfade relativ zur Liste). Parallel mit `std::thread::scope`
  statt rayon (keine neue Abhängigkeit), Standard min(Kerne, 4), `--jobs N`. Übersicht in `batch.csv`.
- Echtmaterial: alle drei Aufnahmen im Batch (Fade-in 2 s, Nachlauf 6 s) in 2,5 s, alle bestanden.
- Tests: 116.

## 22. Phase 4: GUI im Stil von Leveled Audio (2026-11-28)

Wunsch: gleiche Ansätze und gleiches Aussehen wie Leveled Audio („aus einer Hand“).
- **Technik wie Leveled Audio:** eframe/egui 0.37, rfd 0.18 (gleiche Versionen), egui_kittest für Tests
  und Screenshots (nur Entwicklung). Neue Abhängigkeiten nur im Crate `tiu-audio-ducker-gui`; Kern und CLI unverändert.
- **Design übernommen:** Farbschema (Indigo/Türkis/Gold, Lavendel-Flächen, 6-px-Rundungen), Kopfzeile mit
  Programmnamen und 🌐 EN/DE (Standard Englisch wie Leveled Audio), nummerierte Abschnitte, einklappbare
  Gruppen mit „Feineinstellungen“, Export-Leiste unten mit „▶ Exportieren“, „Parallele Dateien“ und Statuszeile,
  Rückfrage-Dialog beim Überschreiben (Überschreiben / Vorhandene überspringen / Abbrechen), Ergebnistabelle,
  „Ordner öffnen“. Icon im selben Stil (`scripts/make-icon.py`, Verlauf Indigo → Türkis, goldene Gain-Kurve).
- **Workflow:** 1 Eingabe (Sprachdateien, Musik, Start der Sprache; Ziehen ins Fenster, Namen mit
  „musik/music“ werden zur Musik) → 2 Einstellungen (Preset + 7 Gruppen) → 3 Vorschau → 4 Ergebnis.
  Export je Sprachdatei in `<Name>-ducked-<Preset>/` neben dem Original (wie Leveled Audio neben das Original).
- **Neu gegenüber Leveled Audio: Vorschau.** Rechnet nach jeder Änderung automatisch (400 ms Verzögerung,
  Hintergrund-Thread, WAV-Cache): Sprache, Musik vor/nach dem Ducking, goldene Gain-Kurve, Segmente,
  Ausschnitt „Sprachbereich“ oder „Gesamt“, Maus zeigt Zeit und Gain; darunter Messwerte und Prüfung.
- CLI ist jetzt auch Bibliothek (`tiu_audio_ducker_cli::job`); GUI-Export = `run_job` wie `tiu-audio-ducker process`.
  Dabei behoben: Ordner wurde bei defekter Eingabe schon vor dem Lesen angelegt.
- Tests: Export (ok + Fehler + Überspringen), Vorschau-Verdichtung, Barrierefreiheit (alle Bedienelemente
  mit Namen, beide Sprachen, alles aufgeklappt), Bedienablauf ohne Fenster (Vorschau → Export → Status →
  Rückfrage). Gesamt 122.
- Plattformen: macOS nur Systemframeworks (geprüft), App-Bundle per `scripts/macos-app.sh`; Windows statische
  C-Laufzeit; Linux glibc mit Desktop-Bibliotheken (Ausnahme wie bei Leveled Audio). CI baut und prüft alle.
- Lizenzen: zusätzlich BSL-1.0, OFL-1.1, Ubuntu-font-1.0, Unlicense, MIT-0 erlaubt (wie Leveled Audio);
  Schriftlizenzen in `licenses/`, `THIRD_PARTY_LICENSES.txt` aus dem GUI-Manifest.
- Noch nicht: manuelle Segmentdatei in der GUI (nur CLI), README/Anleitung mit Screenshots.

## 23. Abhören in der Vorschau (2026-11-28)
- Entscheidung: eigene Audioausgabe statt cpal (keine neue Abhängigkeit). Modul `tiu-audio-ducker-gui::playback`:
  - macOS: AudioUnit „Default Output“ (AudioToolbox), Render-Callback; Rate wandelt die AudioUnit um.
  - Windows: WASAPI Shared Mode über rohe COM-Vtables (ole32), `AUTOCONVERTPCM`, 100-ms-Puffer, eigener Thread.
  - Linux: ALSA „default“ (`snd_pcm_set_params`, Float, Plug-Resampling), `libasound.so.2` per `dlopen` –
    Build und Start brauchen die Bibliothek nicht.
  - Immer Stereo-`f32` in der Mix-Rate; Gerät nur während des Abspielens offen.
- Quellen: **Ergebnis** (fertiger Mix), **Ohne Ducking** (Sprache + Musik mit herausgerechnetem Gain, gleiche
  Verstärkung, ohne Limiter, auf ±1 begrenzt), **Nur Musik** (geduckt). Wechsel mit 5-ms-Überblendung,
  Start/Stopp/Sprung mit 5-ms-Rampe (kein Knacken).
- Bedienung: ▶ Abhören / ■ Stopp, Leertaste, Klick oder Ziehen in der Grafik setzt die Position, Abspielmarke.
  Start außerhalb des sichtbaren Ausschnitts springt an dessen Anfang. Neue Einstellungen → neue Vorschau,
  die Wiedergabe läuft an derselben Stelle mit dem neuen Ergebnis weiter (direkter Hörvergleich).
- Zoom/Scrollen der Vorschau: Pinch oder Strg/⌘ + Mausrad zoomt um die Maus, seitliches Wischen bzw.
  Umschalt + Mausrad verschiebt, Scrollleiste unter der Grafik, Knöpfe +/− (um die Abspielmarke).
  Kleinster Ausschnitt 2 s (Vorschau-Raster 20 ms). Beim Abspielen blättert der Ausschnitt mit.
- Tests: Zustandslogik ohne Gerät (Quellen, Rampen, Ende, Überblendung, Clip-Wechsel); Gerätetest `--ignored`
  (lokal auf macOS bestanden). Windows/Linux-Ausgabe: in der CI übersetzt, am Gerät noch ungetestet.

## 24. Eigene Presets (2026-11-28)
- Format: gültiges TOML (Teilmenge), eigener Leser/Schreiber in `tiu-audio-ducker-core::preset` – kein serde/toml-Crate.
  Abschnitte `[ducking] [envelope] [music] [gate] [vad] [loudness] [output]`, kommentiert geschrieben.
  Fehlende Schlüssel = Vorgabe (podcast); unbekannte Schlüssel, falsche Typen und Werte außerhalb sinnvoller
  Bereiche sind Fehler mit Zeile bzw. Schlüssel. Der Sprach-Offset gehört zur Eingabe und wird nicht gespeichert.
  Ein/Aus-Werte als eigene Schalter (`bed`, `enabled`, `energy_gate`, `normalize`, `limiter`).
- GUI wie Leveled Audio: „Laden…“ / „Speichern…“ neben der Preset-Auswahl (Dateidialog). Gespeichert wird
  standardmäßig in den Preset-Ordner (macOS `~/Library/Application Support/TIU Audio Ducker/Presets`,
  Windows `%APPDATA%\TIU Audio Ducker\Presets`, Linux `~/.config/tiu-audio-ducker/presets`); Presets
  dort erscheinen in der Auswahl unter „Eigene“. Name = Dateiname, Export-Ordner `<Sprache>-ducked-<Name>`.
- CLI: `--preset-file DATEI` (schließt `--preset` aus); weitere Optionen überschreiben, `[output] format`
  gilt ohne `--format`.

## 25. Neue Vorgabe „music ducking“ und Start-Preset (2026-11-28)
- Auf Wunsch des Nutzers ist sein gespeichertes Preset „music ducking“ die eingebaute Vorgabe
  (`Settings::default()` = Preset „podcast“): Abstand 20 LU (statt 12), Pausen voll mit Vorlauf 0,2 s,
  Absenken 0,7 s, Halten 0,3 s, Zurück 1,2 s, Überbrücken 1,5 s; Gate 25 dB (statt 20); Ausblenden 2 s (statt 3).
  Unverändert: Musik −6 LU, −16 LUFS, Limiter −1 dBTP, VAD. Datei als Test-Fixture
  `crates/tiu-audio-ducker-core/tests/fixtures/music_ducking.toml` (Test: Datei == Vorgabe).
- „video“ behält die früheren Hörtest-Werte (zweistufig, 12 LU, Gate 20 dB, 3 s), nur −14 LUFS.
  „radio“ und „hoerbuch“ ebenfalls unverändert (Gate 20 dB und 3 s Ausblenden fest im Preset).
- Start-Preset der GUI: Schalter „Beim Start“ neben der Preset-Auswahl, gespeichert in
  `start-preset.txt` neben dem Preset-Ordner (`builtin:<name>` bzw. `file:<pfad>`). Aus = „podcast“.
  Tests und Screenshots starten ohne Start-Preset (`App::new_default`).

## 26. Doku, Website und Metadaten (2026-11-28)
- Nach dem Vorbild von Leveled Audio: README EN/DE, Anleitung EN/DE (`docs/GUIDE.md`, `docs/ANLEITUNG.md`),
  Projektseite `site/` (EN/DE) mit SEO (Title/Description/Keywords, Canonical, hreflang, Open Graph, Twitter Card,
  JSON-LD `SoftwareApplication` + `FAQPage`, `robots.txt`, `sitemap.xml`), Social-Preview-Bild, Release-Workflow
  (macOS Universal, Windows x64 + ARM64, Linux glibc + musl), Versionshinweise v0.1.0, CONTRIBUTING, SECURITY,
  Verhaltenskodex, Issue-/PR-Vorlagen.
- Lizenz wie Leveled Audio: MIT OR Apache-2.0 (vorher nur MIT im Manifest, ohne Lizenzdatei).
- Cargo-Metadaten: authors, repository, homepage, keywords, categories, englische Beschreibungen.
- `tiu-audio-ducker check` prüft ohne `--gap` jetzt gegen 20 LU (die neue Vorgabe, §25).
- Vergleich auf der Website bewusst allgemein („pegelgesteuertes Auto-Ducking“), ohne Aussagen über einzelne Produkte.

## 27. Umbenennung in „TIU Audio Ducker“ (2026-12-04)
- Neuer Name für Programm, Projekt und Repo; TIU = „Tools I Use“. Version 0.2.0.
- Crates und Programme: `tiu-audio-ducker-{core,cli,gui}`, `tiu-audio-ducker`, `tiu-audio-ducker-gui`;
  Bundle-ID `org.tiuaudioducker.gui`; Website https://marduk4all.github.io/tiu-audio-ducker/.
- Eigene Presets und Start-Preset werden beim ersten Start aus den Ordnern „Ducked Audio“
  bzw. „VoiceOver Ducker“ übernommen.
- Unverändert: Exportordner `<Name>-ducked-<Preset>/`, Datei `music_ducked.wav`, Versionshinweise v0.1.x.
- Die alte Pages-Adresse wird von GitHub nicht weitergeleitet (Repo-Links schon).
- CI und Release bauen macOS auf `macos-15-intel`, weil GitHub keine ARM-Runner zuteilte (wie Compressed PDF).
  arm64 wird dort nur mitgebaut, nicht ausgeführt; lokal auf Apple Silicon mit `cargo test --workspace` prüfen.
