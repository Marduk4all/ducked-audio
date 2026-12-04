# TIU Audio Ducker / tiu-audio-ducker – Bedienungsanleitung

[English](GUIDE.md) · **Deutsch**

TIU Audio Ducker (Programmoberfläche) und `tiu-audio-ducker` (Kommandozeile) mischen eine Sprachaufnahme mit einer Musik und ducken die Musik automatisch unter die Sprache – offline und ohne weitere Installation:

```
Sprache ──► Spracherkennung (Silero VAD) ──► Segmente ──► Ducking-Automation ─┐
  │                                                                           ▼
  └──► Sprach-Gate ──────────────────────────────────────► Mix ◄── Musik (Grundpegel, geduckt)
                                                             │
                        Lautheitsnormalisierung ──► True-Peak-Limiter ──► Prüfung ──► Ausgabe
```

- **Spracherkennung:** Eine eigene Implementierung des neuronalen Netzes Silero VAD v5 findet die Sprache in einer 16-kHz-Analysekopie der Sprachspur. Hysterese, Mindestlänge und Energie-Gate halten Wind, Klicks, Atmen und ferne Stimmen heraus.
- **Ducking:** Die Musik wird leiser, solange gesprochen wird – mit Vorlauf, weichen Blenden und überbrückten kurzen Pausen. Es ist eine reine Breitband-Lautstärkeänderung; der Klang der Musik wird nicht gefiltert.
- **Tiefe:** Standardmäßig wird die Tiefe je Satz so berechnet, dass die Stimme 20 LU über der Musik darunter liegt.
- **Musik-Grundpegel:** Die ungeduckte Musik liegt 6 LU unter der Stimme (nur leiser, nie lauter).
- **Sprach-Gate:** Senkt die Sprachspur zwischen den Sätzen um 25 dB ab, gegen Wind und Raumgeräusche.
- **Normalisierung und Limiter:** Der Mix trifft das Lautheitsziel (gemessen an den Sprachstellen) und bleibt unter dem True-Peak-Ceiling.
- **Prüfung:** Jedes Ergebnis wird geprüft (Lautheit, True Peak, Übersteuerung, Abstand Sprache/Musik, Musik vor jedem Satz unten).

Eingabedateien werden nie verändert.

---

## 1. Installation

Lade das Archiv für dein System von der [Release-Seite](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest) und entpacke es:

| Dein Computer | Archiv |
|---|---|
| Mac (jedes Modell, Apple Silicon oder Intel) | `tiu-audio-ducker-<version>-macos.tar.gz` |
| Windows 10/11 (64 Bit, Intel/AMD) | `tiu-audio-ducker-<version>-windows-x64.zip` |
| Windows 11 auf ARM | `tiu-audio-ducker-<version>-windows-arm64.zip` |
| Linux-Desktop (Ubuntu, Fedora, Debian …) | `tiu-audio-ducker-<version>-linux-x64.tar.gz` |
| Linux-Server / Docker, nur Kommandozeile | `tiu-audio-ducker-<version>-linux-x64-cli-only.tar.gz` |

Die Programme brauchen keine weitere Installation. Windows braucht kein VC++-Redistributable, und das reine Kommandozeilen-Archiv für Linux ist statisch gelinkt und läuft auf jeder Distribution. Prüfsummen stehen in `SHA256SUMS.txt`:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing      # macOS
sha256sum -c SHA256SUMS.txt --ignore-missing          # Linux
```

Lege `tiu-audio-ducker` (bzw. `tiu-audio-ducker.exe`) in einen Ordner im `PATH`, z. B. `/usr/local/bin` oder `~/bin`.

**Programmoberfläche:** Das Archiv enthält außerdem `tiu-audio-ducker-gui` (Windows: `tiu-audio-ducker-gui.exe`), unter macOS `TIU Audio Ducker.app`. Unter Linux liegt sie in `…-linux-x64` und braucht die Grafik- und GTK-Bibliotheken eines normalen Desktops (X11 oder Wayland, GTK 3). Das Abhören der Vorschau nutzt unter Linux ALSA (`libasound.so.2`, auf jedem Desktop vorhanden; bei PulseAudio oder PipeWire über deren ALSA-Plugin). Ohne ALSA funktioniert alles außer dem Abhören.

---

### macOS: App beim ersten Start freigeben

TIU Audio Ducker ist kostenlos und wird auf GitHub automatisch aus dem öffentlichen Quellcode gebaut. Die Programme haben keine kostenpflichtige Apple-Entwicklersignatur (Developer ID) und sind nicht von Apple notarisiert. Deshalb blockiert macOS sie beim ersten Start mit einer Meldung wie *„Apple konnte nicht überprüfen, ob „TIU Audio Ducker“ frei von Schadsoftware ist“* und markiert alles, was aus dem Internet geladen wurde, mit einer Quarantäne-Markierung. Freigeben musst du die App nur einmal, danach startet sie normal. Den Download kannst du vorher mit `SHA256SUMS.txt` prüfen.

**Weg 1 – Systemeinstellungen (ohne Terminal):**

1. `TIU Audio Ducker.app` in den Ordner Programme ziehen und per Doppelklick starten. Die Warnung mit **Fertig** schließen (nicht *In den Papierkorb legen*).
2. **Systemeinstellungen → Datenschutz & Sicherheit** öffnen und nach unten zu **Sicherheit** scrollen.
3. Neben *„TIU Audio Ducker“ wurde blockiert …* auf **Dennoch öffnen** klicken und mit Passwort oder Touch ID bestätigen.
4. Im nächsten Dialog noch einmal **Dennoch öffnen** wählen. Ab jetzt startet die App per Doppelklick.

Bis macOS 14 Sonoma geht es schneller: Die App mit gedrückter ctrl-Taste anklicken (Rechtsklick) → **Öffnen** → **Öffnen**.

**Weg 2 – Terminal:** Quarantäne-Markierung entfernen.

```bash
# App im Ordner Programme
xattr -dr com.apple.quarantine "/Applications/TIU Audio Ducker.app"
# Kommandozeilenprogramm, im entpackten Ordner
xattr -d com.apple.quarantine ./tiu-audio-ducker
```

Tipp: `xattr -dr com.apple.quarantine ` (mit Leerzeichen am Ende) eintippen und die App aus dem Finder ins Terminalfenster ziehen – der Pfad wird eingesetzt. `xattr -l "/Applications/TIU Audio Ducker.app"` zeigt, ob die Markierung weg ist.

## 2. Schnellstart

```bash
# Sprache und Musik, Sprache beginnt 3 s nach Musikbeginn, Preset podcast (−16 LUFS)
tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --offset 3
```

Die Konsole zeigt, was passiert ist:

```
Segmente: 8 (4.7 s Sprache), automatisch, 0 leise verworfen
Vorher: Sprache -20.4 LUFS, Musik -12.1 LUFS
Musik-Grundpegel -6 LU → -14.4 dB
Ducking: Abstand 20 LU, Absenkung 5.9–14.3 dB
Sprach-Gate: −25 dB in Pausen, Schließen 1.2 s
Finish: Ziel -16.0 LUFS (an den Sprachstellen), Gain +4.4 dB, Limiter max. 0.4 dB
Ergebnis: -16.0 LUFS, True Peak -1.1 dBTP, Dauer 386.8 s

Prüfung:
[OK  ] Lautheit an Sprachstellen    -16.0 LUFS (Ziel -16.0 ±0.5)
[OK  ] True Peak                    -1.10 dBTP (Ceiling -1.0)
…
Gesamt: bestanden
```

Im Ordner `fertig/` liegen dann `mix.wav` und die übrigen Dateien aus Abschnitt 6.

---

## 3. Kommandozeile

| Befehl | Zweck |
|---|---|
| `tiu-audio-ducker process <sprache.wav> <musik.wav> -o <ordner> [optionen]` | Eine Sprachdatei mit Musik mischen. |
| `tiu-audio-ducker batch --music <musik.wav> -o <ordner> <sprache1.wav> …` | Viele Sprachdateien mit derselben Musik, parallel. |
| `tiu-audio-ducker batch --list <liste.csv> -o <ordner>` | Aufträge aus einer Liste (je eigene Musik, Versatz, Segmente). |
| `tiu-audio-ducker analyze <sprache.wav> [-o <ordner>]` | Nur Sprache erkennen und Segmente schreiben. |
| `tiu-audio-ducker check <ergebnisordner>` | Einen Ergebnisordner erneut prüfen. Exit-Code 2 = nicht bestanden. |
| `tiu-audio-ducker presets` | Eingebaute Presets auflisten. |
| `tiu-audio-ducker --help`, `--version` | Hilfe und Version. |

Zahlen dürfen ein Dezimalkomma haben (`--offset 2,5`). Zeiten in Sekunden.

### Optionen für `process` und `batch`

Optionen überschreiben das Preset.

| Option | Standard | Bedeutung |
|---|---|---|
| `--preset NAME` | `podcast` | `podcast`, `video`, `radio` oder `hoerbuch` (Abschnitt 5). |
| `--preset-file DATEI` | – | Eigenes Preset (`.toml`, z. B. aus der Oberfläche). Schließt `--preset` aus. |
| `--segments DATEI` | automatisch | Sprachsegmente als Audacity-Labels oder CSV, Zeiten relativ zur Sprachdatei. |
| `--offset SEK` | 0 | Wo die Sprache in der Musik beginnt. |
| `--gap LU` | 20 | Wie weit die Stimme über der Musik darunter liegt. |
| `--depth DB` | – | Feste Absenkung statt Lautheitsabstand. |
| `--music-level LU` | −6 | Ungeduckte Musik so weit unter der Stimme, oder `aus`. |
| `--pauses STIL` | voll | `voll`, `zweistufig` oder `langsam`. |
| `--gate DB` | 25 | Tiefe des Sprach-Gates, oder `aus`. |
| `--gate-release SEK` | 1,2 | Wie weich das Gate nach der Sprache schließt. |
| `--tail SEK` | volle Länge | Ausgabe endet so lange nach der letzten Sprache. |
| `--fade-in SEK` | 0 | Musik am Anfang einblenden. |
| `--fade-out SEK` | 2 | Musik am Ende ausblenden, wenn sie dort abgeschnitten wird. |
| `--target LUFS` | −16 | Lautheitsziel des Mixes, oder `aus` (keine Normalisierung, nur Limiter). |
| `--norm ART` | `sprache` | Lautheit an den Sprachstellen (`sprache`) oder über den ganzen Mix (`mix`) messen. |
| `--format F` | 24 | `24`, `16` (mit Dither) oder `f32` für `mix.wav`. Einzelspuren immer 32 Bit Float. |
| `--debug` | – | Zusätzlich `analysis.csv` (VAD-Wahrscheinlichkeit und Gain-Verläufe im 10-ms-Raster). |
| `--vad-threshold P` | 0,5 | Sprache beginnt ab dieser Wahrscheinlichkeit. Kleiner = empfindlicher. |
| `--vad-release P` | 0,35 | Sprache endet unter dieser Wahrscheinlichkeit. |
| `--min-speech SEK` | 0,2 | Kürzere Stücke werden verworfen. |

### Stapelbearbeitung

```bash
# Gleiche Musik für alle Dateien, Sprache beginnt bei 2 s, 4 Dateien parallel
tiu-audio-ducker batch --music bett.wav -o fertig/ --offset 2 --jobs 4 lektion*.wav
```

Jeder Auftrag bekommt einen eigenen Ordner `fertig/<Name der Sprachdatei>/`. Eine Übersicht steht in `fertig/batch.csv`. `--jobs N` legt die Zahl paralleler Aufträge fest (Standard: Zahl der Kerne, höchstens 4).

Mit `--list` beschreibt jede Zeile einer CSV-Datei einen Auftrag:

```
sprache;musik;offset;segmente
folge01.wav;intro.wav
folge02.wav;intro.wav;2,5
folge03.wav;outro.wav;;folge03_labels.txt
```

Trennzeichen `;`, `,` oder Tab; Versatz und Segmentdatei sind optional (`auto` = automatische Erkennung); Pfade relativ zur Liste. Eine erste Zeile, die mit `sprache` (oder `speech`) beginnt, ist die Kopfzeile; Zeilen mit `#` am Anfang werden übersprungen.

### Segmente von Hand korrigieren

1. `tiu-audio-ducker analyze sprache.wav -o seg/` schreibt `seg/segments_audacity.txt`.
2. In Audacity die Sprache öffnen und die Datei als Textmarken-Spur importieren (Datei → Importieren → Textmarken). Marken verschieben, löschen oder ergänzen.
3. Marken exportieren (Datei → Exportieren → Textmarken exportieren) und verwenden: `tiu-audio-ducker process sprache.wav musik.wav -o fertig/ --segments marken.txt`.

---

## 4. Programmoberfläche „TIU Audio Ducker“ (`tiu-audio-ducker-gui`)

**Ohne Terminal starten:**
- **macOS:** `TIU Audio Ducker.app` in den Ordner Programme ziehen und dort, im Launchpad oder im Dock starten. Beim ersten Start einmal freigeben – siehe [macOS: App beim ersten Start freigeben](#macos-app-beim-ersten-start-freigeben). Selbst bauen: `scripts/macos-app.sh` (baut und erzeugt `target/release/TIU Audio Ducker.app`).
- **Windows:** `tiu-audio-ducker-gui.exe` doppelklicken; es öffnet sich kein Konsolenfenster.
- **Linux:** `tiu-audio-ducker-gui` aus dem Dateimanager starten oder einen Starter anlegen (`.desktop`-Datei).

Die Oberfläche nutzt dieselbe Verarbeitung wie die Kommandozeile; gleiche Einstellungen ergeben dieselben Dateien.

**Sprache:** Die Oberfläche startet auf Englisch. Oben rechts mit `EN` / `DE` (mit Flaggen) jederzeit umschalten; **Website** daneben öffnet die Projektseite im Browser.

<p align="center">
  <img src="images/gui-preview-de.png" width="420" alt="Eingabe, Einstellungen und Vorschau">
  <img src="images/gui-result-de.png" width="420" alt="Ergebnis nach dem Export">
</p>

Das Fenster ist von oben nach unten aufgebaut:

1. **Eingabe**
   - „Sprachdateien hinzufügen…“ (mehrere auf einmal) und „Musik wählen…“, oder Dateien ins Fenster ziehen. Dateien mit „musik“ oder „music“ im Namen werden zur Musik.
   - „Sprache beginnt bei“: wo die Sprache in der Musik beginnt (entspricht `--offset`).
2. **Einstellungen**
   - **Preset:** eingebautes oder eigenes Preset wählen („Eigene“, siehe Abschnitt 5). „Laden…“ öffnet eine beliebige Preset-Datei, „Speichern…“ sichert die aktuellen Werte. „Zurücksetzen“ stellt das gewählte bzw. geladene Preset wieder her; „– angepasst“ zeigt, dass du etwas geändert hast.
   - **Beim Start:** Die App startet beim nächsten Mal mit dem gewählten Preset.
   - Darunter die Gruppen der Einstellungen (Abschnitt 5). Jede Gruppe zeigt die wichtigen Regler; der Rest steht unter „Feineinstellungen“. Fährst du mit der Maus über einen Regler, erscheint eine kurze Erklärung.
3. **Vorschau** – wird 0,4 s nach jeder Änderung automatisch berechnet:
   - **Grafik:** Sprach-Wellenform (türkis), Musik vor (hell) und nach dem Ducking (indigo), der Musik-Gain (goldene Linie) und die erkannte Sprache (goldener Hintergrund). Mit der Maus darüber siehst du Zeit und Gain.
   - **Ausschnitt:** „Sprachbereich“ (5 s vor bis 10 s nach der Sprache) oder „Gesamt“. Zoomen mit Pinch oder Strg/⌘ + Mausrad (um den Mauszeiger) oder mit + / −; seitlich verschieben durch Wischen, Umschalt + Mausrad oder die Leiste unter der Grafik.
   - **Abhören:** „▶ Abhören“ oder Leertaste startet und stoppt. Klicken oder Ziehen in der Grafik setzt die Position. Quelle: **Ergebnis** (fertiger Mix), **Ohne Ducking** (gleiche Pegel, Musik nicht geduckt) oder **Nur Musik**. Änderst du eine Einstellung, spielt die Vorschau an derselben Stelle mit dem neuen Ergebnis weiter – so hörst du den Unterschied direkt.
   - Unter der Grafik: Lautheit, True Peak, Limiter-Absenkung, Musik-Grundpegel, Zahl der Segmente und das Prüfergebnis.
   - Bei mehreren Sprachdateien wählt „Datei“, welche in der Vorschau gezeigt wird.
4. **Exportieren** (Leiste unten), mit „Parallele Dateien“ (1–8) und Status.
   - Jede Sprachdatei bekommt einen Ordner **daneben**: `interview.wav` → `interview-ducked-podcast/` (bei eigenem Preset mit dessen Namen).
   - Gibt es die Ordner schon, fragt ein Dialog: „Überschreiben“, „Vorhandene überspringen“ oder „Abbrechen“. Originale werden nie verändert.
5. **Ergebnis:** eine Tabelle mit Status, Segmenten, LUFS, True Peak, Limiter und Prüfung je Datei, „Prüfberichte“ (der vollständige Bericht je Datei) und „Ordner öffnen“.

---

## 5. Einstellungen und Presets

### Eingebaute Presets

| Preset | Lautheit | Stimme über Musik | Grundpegel | Pausen | Gate | Ausblenden | Einsatz |
|---|---|---|---|---|---|---|---|
| `podcast` (Standard) | −16 LUFS | 20 LU | −6 LU | voll | 25 dB | 2 s | Podcasts, Sprechertexte |
| `video` | −14 LUFS | 12 LU | −6 LU | zweistufig | 20 dB | 3 s | YouTube, Streaming |
| `radio` | −23 LUFS | 10 LU | −6 LU | langsam | 20 dB | 3 s | Rundfunk (EBU R128) |
| `hoerbuch` | −18 LUFS | 18 LU | −10 LU | langsam | 20 dB | 3 s | Hörbücher |

### Alle Einstellungen

Die Gruppen sind in der Oberfläche und in einer Preset-Datei gleich (Abschnitt in eckigen Klammern).

**Ducking** `[ducking]`

| Einstellung | Standard | Wirkung und Empfehlung |
|---|---|---|
| Art `mode` | Lautheitsabstand (`target`) | Tiefe je Satz aus dem Lautheitsabstand, oder feste Absenkung (`fixed`). |
| Abstand Sprache über Musik `gap_lu` | 20 LU | Höher = Musik weiter hinten. 10–12 LU klingt noch „zusammen“, 18–20 LU deutlich getrennt. |
| Mindestens absenken `min_depth_db` | 3 dB | Die Musik macht immer mindestens so viel Platz, auch wenn sie leise ist. |
| Höchstens absenken `max_depth_db` | 24 dB | Die Musik verschwindet nie ganz. |
| Absenkung `fixed_db` | 12 dB | Nur bei fester Absenkung. |

**Pausen** `[envelope]`

| Einstellung | Standard | Wirkung und Empfehlung |
|---|---|---|
| Pausen-Stil `pauses` | voll | *Voll* (`full`): Musik kommt in jeder Pause zurück, die länger ist als „Pausen überbrücken bis“. *Zweistufig* (`two_stage`): Innerhalb eines Satzblocks bleibt die Musik teilweise unten. *Langsam* (Oberfläche und `--pauses langsam`): voll mit 1 s Halten, 3 s Zurückblenden und 3 s Überbrücken; eine Preset-Datei speichert das als `full` mit diesen Zeiten. |
| Vorlauf `preroll` | 0,2 s | So lange vor dem ersten Wort ist die Musik ganz unten. |
| Absenken `attack` | 0,7 s | Dauer des Absenkens. Kürzer = abrupter. |
| Halten `hold` | 0,3 s | Wartezeit nach Sprachende, bevor die Musik zurückkommt. |
| Zurückblenden `release` | 1,2 s | Dauer des Zurückblendens. Länger = ruhiger, weniger „Pumpen“. |
| Pausen überbrücken bis `bridge_gap` | 1,5 s | Kürzere Sprechpausen lassen die Musik unten. |
| Block-Lücke `block_gap` | 10 s | Nur zweistufig: Sätze mit kürzeren Lücken bilden einen Block. |
| Tiefe in Pausen `pause_fraction` | 50 % | Nur zweistufig: Anteil der Absenkung, der in Pausen innerhalb eines Blocks bleibt. |
| `max_down_rate`, `max_up_rate` | 80 / 20 dB/s | Geschwindigkeitsgrenzen des Gains (nur in der Preset-Datei). |

**Musik** `[music]`

| Einstellung | Standard | Wirkung |
|---|---|---|
| Musik leiser stellen `bed`, `level_lu` | an, −6 LU | Ungeduckte Musik so weit unter der Stimme. Nur leiser, nie lauter. |
| Einblenden `fade_in` | 0 s | Am Anfang einblenden. |
| Ausblenden `fade_out` | 2 s | Am Ende ausblenden, nur wenn die Musik dort abgeschnitten wird. |
| Länge `length` | volle Länge (`longest`) | Volle Länge; `music` (genau so lang wie die Musik); oder Sprachende + Nachlauf (`speech`). |
| Nachlauf `tail` | 5 s | Bei „Sprachende + Nachlauf“: so lange läuft die Musik nach der Sprache weiter. |

**Sprach-Gate** `[gate]`

| Einstellung | Standard | Wirkung |
|---|---|---|
| Gate an `enabled` | an | Senkt die Sprachspur zwischen den Sätzen ab. |
| Absenkung `depth_db` | 25 dB | So viel leiser in Pausen. 15–20 dB lässt mehr Raumklang, 25–30 dB ist sehr sauber. |
| Schließzeit `close` | 1,2 s | Wie weich das Gate nach der Sprache schließt. Kurze Werte klingen abgehackt. |
| Vorlauf / Öffnen `preroll`, `open` | 0,15 / 0,15 s | Das Gate ist vor dem ersten Wort ganz offen. |
| Halten `hold` | 0,4 s | Wartezeit nach Sprachende. |
| Pausen offen bis `bridge_gap` | 1,0 s | Kein Pumpen zwischen Wörtern. |

**Spracherkennung** `[vad]`

| Einstellung | Standard | Wirkung |
|---|---|---|
| Empfindlichkeit `threshold` | 0,5 | Sprache beginnt ab dieser Wahrscheinlichkeit. Kleiner = empfindlicher (Flüstern), größer = strenger (laute Außenaufnahmen). |
| Ende unter `release` | 0,35 | Muss ≤ Empfindlichkeit sein. |
| Mindestlänge `min_speech` | 0,2 s | Kürzere Stücke werden verworfen. |
| Lücken schließen bis `merge_gap` | 0 s | Verbindet erkannte Stücke mit kürzeren Lücken. |
| Mindestpegel `energy_gate`, `min_level_db` | an, −55 dBFS | Leisere Segmente gelten nicht als Sprache (ferne Stimmen, Übersprechen). |

**Lautheit und Limiter** `[loudness]`

| Einstellung | Standard | Wirkung |
|---|---|---|
| Lautheitsziel `normalize`, `target_lufs` | an, −16 LUFS | −16 Podcast, −14 Streaming, −23 Rundfunk. |
| Gemessen `on_speech` | an den Sprachstellen | Die Sprache trifft das Ziel. „Ganzer Mix“ bezieht die reinen Musikteile ein. |
| Ceiling `limiter`, `ceiling_dbtp` | an, −1 dBTP | Höchster True Peak des Mixes. |
| Vorausschau, Rücklaufzeit `lookahead_ms`, `release_ms` | 5 ms, 100 ms | Zeitverhalten des Limiters. |
| `oversampling` | 8 | True-Peak-Erkennung (1, 2, 4 oder 8). |

**Ausgabe** `[output]`: Format von `mix.wav` (`int16` mit Dither, `int24`, `float32`).

### Eigene Presets

- **In der Oberfläche:** „Speichern…“ legt die aktuellen Einstellungen als `.toml`-Datei ab. Standardmäßig landet sie im Preset-Ordner, und jedes Preset dort erscheint in der Auswahl unter „Eigene“:
  - macOS: `~/Library/Application Support/TIU Audio Ducker/Presets`
  - Windows: `%APPDATA%\TIU Audio Ducker\Presets`
  - Linux: `~/.config/tiu-audio-ducker/presets`
- **Auf der Kommandozeile:** `--preset-file mein.toml`. Weitere Optionen überschreiben es.
- **Das Format** ist schlichtes, kommentiertes TOML. Fehlende Werte nehmen die Vorgabe (`podcast`). Unbekannte Schlüssel, falsche Typen und Werte außerhalb des Bereichs werden mit Zeile bzw. Schlüssel gemeldet, damit Tippfehler nicht still übergangen werden. Der Sprach-Versatz gehört nicht zum Preset.

```toml
name = "Erklärvideo"

[ducking]
mode = "target"
gap_lu = 16.0

[envelope]
pauses = "full"
release = 1.5

[gate]
enabled = true
depth_db = 20.0

[loudness]
target_lufs = -14.0

[output]
format = "int24"
```

---

## 6. Ausgabedateien

Jeder Auftrag schreibt in einen eigenen Ordner:

| Datei | Inhalt |
|---|---|
| `mix.wav` | Der fertige Mix (normalisiert, limitiert) im gewählten Format. |
| `speech.wav` | Sprachspur mit Sprach-Gate, auf Mix-Pegel, vor dem Limiter (32 Bit Float). |
| `music_ducked.wav` | Geduckte Musik (Grundpegel, Ducking, Blenden), auf Mix-Pegel, vor dem Limiter (32 Bit Float). `speech.wav + music_ducked.wav` ergibt den Mix vor dem Limiter – so kannst du im Schnittprogramm nachjustieren. |
| `segments.csv` | Erkannte Sprache: `start,end,confidence` (Sekunden auf der Musik-Zeitachse). |
| `segments_audacity.txt` | Dasselbe als Audacity-Textmarken. |
| `automation.csv` | Musik-Gain über die Zeit (`time_s,gain_db`, 10 ms). |
| `speech_gate.csv` | Gate-Gain der Sprachspur über die Zeit. |
| `levels.csv` | Je Satz: Lautheit von Sprache und Musik, gewünschte und angewendete Absenkung. |
| `report.txt` | Zusammenfassung und Prüfbericht. |
| `analysis.csv` | Nur mit `--debug`: VAD-Wahrscheinlichkeit und Gain-Verläufe. |

`analyze` schreibt `segments.csv`, `segments_audacity.txt` und `vad.csv` (VAD-Wahrscheinlichkeit alle 32 ms).

---

## 7. Prüfbericht

`report.txt`, Konsole, Oberfläche und `tiu-audio-ducker check` zeigen dieselben Prüfpunkte:

| Prüfpunkt | Bestanden, wenn |
|---|---|
| Lautheit an Sprachstellen | höchstens ±0,5 LU vom Ziel entfernt |
| True Peak | höchstens beim Ceiling |
| Übersteuerte Samples | keine |
| Abstand Sprache/Musik | kein Satz mehr als 1,5 LU unter dem gewünschten Abstand. Segmente unter 0,8 s werden nicht bewertet, weil sich Lautheit dort nicht verlässlich messen lässt. |
| Musik vor Sprachbeginn unten | die Musik ist am Anfang jedes Segments abgesenkt |
| Sprachspur in Pausen | nur zur Information: Pegel der Sprachspur zwischen den Sätzen |

`tiu-audio-ducker check <ordner> [--target LUFS|aus] [--gap LU|aus] [--ceiling DBTP]` prüft einen vorhandenen Ordner erneut, z. B. nachdem `mix.wav` bearbeitet wurde.

---

## 8. Sicherheit und Exit-Codes

- Eingabedateien werden nie verändert. Ein Ausgabeordner entsteht erst, wenn die Verarbeitung geklappt hat.
- Eine defekte Eingabedatei im Stapel hält die anderen nicht auf; sie erscheint als Fehler in der Übersicht.
- Gleiche Eingabe, Einstellungen und Programmversion ergeben dasselbe Ergebnis.

| Exit-Code | Bedeutung |
|---|---|
| 0 | alles in Ordnung |
| 1 | Fehler (falsche Option, unlesbare Datei, mindestens ein Stapel-Auftrag fehlgeschlagen) |
| 2 | `check`: Ergebnis nicht bestanden |

---

## 9. Formate und Grenzen

- **Eingabe:** WAV, RF64 und BW64; PCM 16/24/32 Bit Integer und 32 Bit Float; Mono, Stereo und mehr Kanäle. Sprache und Musik dürfen unterschiedliche Abtastraten und Kanalzahlen haben; sie werden automatisch angeglichen.
- **Ausgabe:** `mix.wav` 16 Bit (mit Dither), 24 Bit oder 32 Bit Float; Einzelspuren immer 32 Bit Float. Über 4 GB wird automatisch RF64 geschrieben.
- **Geschwindigkeit:** auf einem aktuellen Computer etwa 45-fache Echtzeit (ein 6½-minütiger Stereo-Mix mit 48 kHz in etwa 8 s). Die Spracherkennung allein läuft mit deutlich über 100-facher Echtzeit.
- **Speicher:** Sprache und Musik werden als Ganzes im Arbeitsspeicher verarbeitet. Dateien üblicher Länge (Minuten bis etwa eine Stunde) sind kein Problem; für mehrstündige Dateien mehrere GB RAM einplanen.
- **Abhören:** Die Vorschau spielt über das Standard-Ausgabegerät des Systems (macOS CoreAudio, Windows WASAPI, Linux ALSA). Es wird nichts aufgenommen.
- **Bekannte Grenzen:**
  - Gesang in der Sprachspur zählt als Sprache.
  - Gesang in der *Musik* spielt keine Rolle; analysiert wird nur die Sprachspur.

---

## 10. Häufige Fragen

**Die Musik geht zu spät herunter oder die erste Silbe wird verdeckt.**
„Vorlauf“ erhöhen (z. B. 0,4 s) oder „Absenken“ verkürzen (z. B. 0,4 s).

**Die Musik pumpt zwischen den Wörtern.**
„Pausen überbrücken bis“ erhöhen (z. B. 2,5 s) oder den Pausen-Stil zweistufig oder langsam wählen. Ein längeres „Zurückblenden“ hilft ebenfalls.

**Wind oder Griffgeräusche lösen trotzdem Ducking aus.**
„Empfindlichkeit“ erhöhen (z. B. 0,6) und „Mindestlänge“ (z. B. 0,3 s). Die erkannten Segmente in der Vorschau prüfen (goldener Hintergrund) oder in Audacity korrigieren (Abschnitt 3).

**Leise oder geflüsterte Sprache wird nicht erkannt.**
„Empfindlichkeit“ senken (z. B. 0,4) und den „Mindestpegel“ (z. B. −65 dBFS).

**Die Musik ist unter der Stimme zu laut / zu leise.**
„Abstand Sprache über Musik“ ändern. Für die Musik zwischen den Sätzen „Musik leiser stellen“ (Grundpegel).

**Die Sprachspur klingt an Satzenden abgehackt.**
Die „Schließzeit“ des Gates verlängern (z. B. 1,5–2 s) oder seine Absenkung verringern.

**Die Prüfung meldet „Abstand Sprache/Musik“ nicht bestanden.**
Die Musik ist an manchen Stellen so laut, dass selbst die höchste Absenkung nicht reicht. „Höchstens absenken“ erhöhen oder den Musik-Grundpegel senken.

**Kann ich MP3, AAC oder Videodateien verwenden?**
Nicht direkt. Wandle sie zuerst in WAV um, z. B. mit ffmpeg (siehe Video-Ablauf im README).
