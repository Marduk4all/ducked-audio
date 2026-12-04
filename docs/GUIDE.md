# TIU Audio Ducker / tiu-audio-ducker – User guide

**English** · [Deutsch](ANLEITUNG.md)

TIU Audio Ducker (desktop app) and `tiu-audio-ducker` (command line) mix a voice recording with a music track and duck the music under the voice automatically, offline and without any further installation:

```
voice ──► speech detection (Silero VAD) ──► segments ──► ducking automation ─┐
  │                                                                          ▼
  └──► speech gate ──────────────────────────────────────► mix ◄── music (bed level, ducked)
                                                            │
                          loudness normalization ──► true-peak limiter ──► check ──► output
```

- **Speech detection:** An in-house implementation of the Silero VAD v5 neural network finds the speech in a 16 kHz analysis copy of the voice. Hysteresis, a minimum length and an energy gate keep wind, clicks, breathing and distant voices out.
- **Ducking:** The music gets quieter while someone speaks, with pre-roll, smooth fades and bridged short pauses. It is a pure broadband volume change; the music's sound is not filtered.
- **Depth:** By default the depth per sentence is calculated so that the voice sits 20 LU above the music beneath it.
- **Music bed:** Un-ducked music is set 6 LU below the voice (only lowered, never raised).
- **Speech gate:** Lowers the voice track between sentences by 25 dB against wind and room noise.
- **Normalization and limiter:** The mix hits the loudness target (measured on the speech) and stays below the true-peak ceiling.
- **Check:** Every result is checked (loudness, true peak, clipping, voice-to-music distance, music down before each sentence).

Input files are never modified.

> **Language:** The desktop app can be switched between English and German. The command-line tool's messages and the check report are in German; this guide explains them where needed.

---

## 1. Installation

Download the archive for your system from the [releases page](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest) and unpack it:

| Your computer | Archive |
|---|---|
| Mac (any model, Apple Silicon or Intel) | `tiu-audio-ducker-<version>-macos.tar.gz` |
| Windows 10/11 (64-bit Intel/AMD) | `tiu-audio-ducker-<version>-windows-x64.zip` |
| Windows 11 on ARM | `tiu-audio-ducker-<version>-windows-arm64.zip` |
| Linux desktop (Ubuntu, Fedora, Debian …) | `tiu-audio-ducker-<version>-linux-x64.tar.gz` |
| Linux server / Docker, command line only | `tiu-audio-ducker-<version>-linux-x64-cli-only.tar.gz` |

The programs need no extra installation. Windows does not need the VC++ redistributable, and the command-line-only Linux archive is statically linked and runs on any distribution. Checksums are in `SHA256SUMS.txt`:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing      # macOS
sha256sum -c SHA256SUMS.txt --ignore-missing          # Linux
```

Put `tiu-audio-ducker` (or `tiu-audio-ducker.exe`) in a folder on your `PATH`, e.g. `/usr/local/bin` or `~/bin`.

**Desktop app:** The archive also contains `tiu-audio-ducker-gui` (Windows: `tiu-audio-ducker-gui.exe`), and on macOS `TIU Audio Ducker.app`. On Linux it is in `…-linux-x64` and needs the graphics and GTK libraries of a normal desktop (X11 or Wayland, GTK 3). Listening to the preview on Linux uses ALSA (`libasound.so.2`, present on every desktop; with PulseAudio or PipeWire it goes through their ALSA plugin). Without it, everything works except listening.

---

### macOS: allow the app on first start

TIU Audio Ducker is free and built automatically on GitHub from the public source code. The programs carry no paid Apple Developer ID signature and are not notarized by Apple. That is why macOS blocks them the first time with a message like *“Apple could not verify ‘TIU Audio Ducker’ is free of malware”* and puts a quarantine flag on everything downloaded from the internet. You only need to allow it once; after that the app starts normally. You can check the download against `SHA256SUMS.txt` first.

**Way 1 – System Settings (no Terminal):**

1. Move `TIU Audio Ducker.app` to Applications and double-click it. Close the warning with **Done** (not *Move to Trash*).
2. Open **System Settings → Privacy & Security** and scroll down to **Security**.
3. Next to *“TIU Audio Ducker” was blocked …* click **Open Anyway**, and confirm with your password or Touch ID.
4. In the next dialog click **Open Anyway** again. From now on the app starts with a double-click.

On macOS 14 Sonoma and earlier it is quicker: Control-click (right-click) the app → **Open** → **Open**.

**Way 2 – Terminal:** remove the quarantine flag.

```bash
# App in the Applications folder
xattr -dr com.apple.quarantine "/Applications/TIU Audio Ducker.app"
# Command-line tool, in the unpacked folder
xattr -d com.apple.quarantine ./tiu-audio-ducker
```

Tip: type `xattr -dr com.apple.quarantine ` (with a space at the end) and drag the app from the Finder into the Terminal window – the path is inserted for you. `xattr -l "/Applications/TIU Audio Ducker.app"` shows whether the flag is gone.

## 2. Quick start

```bash
# Voice and music, voice starts 3 s into the music, preset podcast (−16 LUFS)
tiu-audio-ducker process voice.wav music.wav -o done/ --offset 3
```

The console shows what happened (German):

```
Segmente: 8 (4.7 s Sprache), automatisch, 0 leise verworfen      ← 8 sentences detected
Vorher: Sprache -20.4 LUFS, Musik -12.1 LUFS                     ← input loudness
Musik-Grundpegel -6 LU → -14.4 dB                                ← music bed
Ducking: Abstand 20 LU, Absenkung 5.9–14.3 dB                    ← depth range used
Sprach-Gate: −25 dB in Pausen, Schließen 1.2 s
Finish: Ziel -16.0 LUFS (an den Sprachstellen), Gain +4.4 dB, Limiter max. 0.4 dB
Ergebnis: -16.0 LUFS, True Peak -1.1 dBTP, Dauer 386.8 s

Prüfung:                                                         ← check (section 7)
[OK  ] Lautheit an Sprachstellen    -16.0 LUFS (Ziel -16.0 ±0.5)
[OK  ] True Peak                    -1.10 dBTP (Ceiling -1.0)
…
Gesamt: bestanden                                                ← passed
```

The folder `done/` then contains `mix.wav` and the other files from section 6.

---

## 3. Command line

| Command | Purpose |
|---|---|
| `tiu-audio-ducker process <voice.wav> <music.wav> -o <folder> [options]` | Mix one voice file with music. |
| `tiu-audio-ducker batch --music <music.wav> -o <folder> <voice1.wav> …` | Many voice files with the same music, in parallel. |
| `tiu-audio-ducker batch --list <list.csv> -o <folder>` | Jobs from a list (each with its own music, offset, segments). |
| `tiu-audio-ducker analyze <voice.wav> [-o <folder>]` | Detect speech only and write the segments. |
| `tiu-audio-ducker check <result folder>` | Check a result folder again. Exit code 2 = failed. |
| `tiu-audio-ducker presets` | List the built-in presets. |
| `tiu-audio-ducker --help`, `--version` | Help and version. |

Numbers may use a decimal comma (`--offset 2,5`). Times are in seconds.

### Options for `process` and `batch`

Options override the preset.

| Option | Default | Meaning |
|---|---|---|
| `--preset NAME` | `podcast` | `podcast`, `video`, `radio` or `hoerbuch` (section 5). |
| `--preset-file FILE` | – | Your own preset (`.toml`, e.g. saved in the app). Excludes `--preset`. |
| `--segments FILE` | automatic | Speech segments as Audacity labels or CSV, times relative to the voice file. |
| `--offset SEC` | 0 | Where the voice starts in the music. |
| `--gap LU` | 20 | How far the voice sits above the music beneath it. |
| `--depth DB` | – | Fixed depth instead of the loudness gap. |
| `--music-level LU` | −6 | Un-ducked music this far below the voice, or `aus` (off). |
| `--pauses STYLE` | full | `voll` (full), `zweistufig` (two-stage) or `langsam` (slow). |
| `--gate DB` | 25 | Speech gate depth, or `aus` (off). |
| `--gate-release SEC` | 1.2 | How gently the gate closes after speech. |
| `--tail SEC` | full length | Output ends this long after the last speech. |
| `--fade-in SEC` | 0 | Fade the music in at the start. |
| `--fade-out SEC` | 2 | Fade the music out at the end, if it is cut there. |
| `--target LUFS` | −16 | Loudness target of the mix, or `aus` (no normalization, limiter only). |
| `--norm WHAT` | `sprache` | Measure loudness on the speech (`sprache`) or the whole mix (`mix`). |
| `--format F` | 24 | `24`, `16` (with dither) or `f32` for `mix.wav`. Stems are always 32-bit float. |
| `--debug` | – | Also write `analysis.csv` (VAD probability and gain curves on a 10 ms grid). |
| `--vad-threshold P` | 0.5 | Speech starts at this probability. Lower = more sensitive. |
| `--vad-release P` | 0.35 | Speech ends below this probability. |
| `--min-speech SEC` | 0.2 | Shorter pieces are discarded. |

### Batch

```bash
# Same music for every file, voice starts 2 s in, 4 files in parallel
tiu-audio-ducker batch --music bed.wav -o done/ --offset 2 --jobs 4 lesson*.wav
```

Each job gets its own folder `done/<voice file name>/`. A summary is written to `done/batch.csv`. `--jobs N` sets the number of parallel jobs (default: number of cores, at most 4).

With `--list`, each line of a CSV file describes one job:

```
speech;music;offset;segments
ep01.wav;intro.wav
ep02.wav;intro.wav;2,5
ep03.wav;outro.wav;;ep03_labels.txt
```

Separators `;`, `,` or tab; offset and segment file are optional (`auto` = automatic detection); paths are relative to the list file. A first line starting with `speech` (or `sprache`) is a header; lines starting with `#` are ignored.

### Correcting segments by hand

1. `tiu-audio-ducker analyze voice.wav -o seg/` writes `seg/segments_audacity.txt`.
2. In Audacity, open the voice and import the file as a label track (File → Import → Labels). Move, delete or add labels.
3. Export the labels (File → Export → Export Labels) and use them: `tiu-audio-ducker process voice.wav music.wav -o done/ --segments labels.txt`.

---

## 4. Desktop app „TIU Audio Ducker“ (`tiu-audio-ducker-gui`)

**Starting without a terminal:**
- **macOS:** Drag `TIU Audio Ducker.app` into Applications and start it from there, Launchpad or the Dock. The first time, allow it once – see [macOS: allow the app on first start](#macos-allow-the-app-on-first-start). To build it yourself: `scripts/macos-app.sh` (builds and creates `target/release/TIU Audio Ducker.app`).
- **Windows:** Double-click `tiu-audio-ducker-gui.exe`; no console window opens.
- **Linux:** Start `tiu-audio-ducker-gui` from the file manager or create a launcher (`.desktop` file).

The app uses the same processing as the command line, so the same settings produce the same files.

**Language:** The app starts in English. Use `EN` / `DE` (with flags) at the top right to switch at any time; **Website** next to it opens the project page in your browser.

<p align="center">
  <img src="images/gui-preview-en.png" width="420" alt="Input, settings and preview">
  <img src="images/gui-result-en.png" width="420" alt="Result after export">
</p>

The window is laid out from top to bottom:

1. **Input**
   - "Add speech files…" (several at once) and "Choose music…", or drag files into the window. Files with "music" or "musik" in the name become the music.
   - "Speech starts at": where the voice starts in the music (the same as `--offset`).
2. **Settings**
   - **Preset:** choose a built-in preset or one of your own ("Custom", see section 5). "Load…" opens any preset file, "Save…" stores the current values. "Reset" restores the selected or loaded preset; "– modified" shows that you changed something.
   - **On start:** the app starts with the selected preset next time.
   - Below are the setting groups (section 5). Each group shows the important controls; the rest are under "Fine tuning". Hover over a control for a short explanation.
3. **Preview** – calculated automatically 0.4 s after each change:
   - **Graph:** speech waveform (teal), music before (light) and after ducking (indigo), the music gain (gold line) and the detected speech (gold background). Hover to see time and gain.
   - **View:** "Speech region" (5 s before to 10 s after the speech) or "Whole". Zoom with pinch or Ctrl/⌘ + mouse wheel (around the pointer) or the + / − buttons; scroll sideways with a swipe, Shift + mouse wheel or the bar below the graph.
   - **Listen:** "▶ Listen" or the space bar starts and stops. Click or drag in the graph to set the position. Source: **Result** (final mix), **Without ducking** (same levels, music not ducked) or **Music only**. When you change a setting, playback continues at the same position with the new result, so you can hear the difference directly.
   - Below the graph: loudness, true peak, limiter reduction, music bed, number of segments and the check result.
   - With several voice files, "File" selects which one is previewed.
4. **Export** (bottom bar), with "Parallel files" (1–8) and the status.
   - Each voice file gets a folder **next to it**: `interview.wav` → `interview-ducked-podcast/` (with your own preset, its name is used).
   - If folders already exist, a dialog asks: "Overwrite", "Skip existing" or "Cancel". Originals are never modified.
5. **Result:** a table with status, segments, LUFS, true peak, limiter and check for each file, "Check reports" (the full report per file) and "Open folder".

---

## 5. Settings and presets

### Built-in presets

| Preset | Loudness | Voice above music | Music bed | Pauses | Gate | Fade out | Use |
|---|---|---|---|---|---|---|---|
| `podcast` (default) | −16 LUFS | 20 LU | −6 LU | full | 25 dB | 2 s | podcasts, voice-over |
| `video` | −14 LUFS | 12 LU | −6 LU | two-stage | 20 dB | 3 s | YouTube, streaming |
| `radio` | −23 LUFS | 10 LU | −6 LU | slow | 20 dB | 3 s | broadcast (EBU R128) |
| `hoerbuch` | −18 LUFS | 18 LU | −10 LU | slow | 20 dB | 3 s | audiobooks |

### All settings

The groups are the same in the app and in a preset file (section in brackets).

**Ducking** `[ducking]`

| Setting | Default | Effect and recommendation |
|---|---|---|
| Mode `mode` | loudness gap (`target`) | Depth per sentence from the loudness gap, or a fixed depth (`fixed`). |
| Speech above music `gap_lu` | 20 LU | Higher = music further back. 10–12 LU still sounds "together", 18–20 LU clearly separated. |
| Minimum depth `min_depth_db` | 3 dB | The music always makes at least this much room, even when it is quiet. |
| Maximum depth `max_depth_db` | 24 dB | The music never disappears completely. |
| Depth `fixed_db` | 12 dB | Only in fixed mode. |

**Pauses** `[envelope]`

| Setting | Default | Effect and recommendation |
|---|---|---|
| Pause style `pauses` | full | *Full* (`full`): music comes back in every pause longer than "bridge pauses". *Two-stage* (`two_stage`): within a block of sentences the music stays partly down. *Slow* (app and `--pauses langsam`): full with hold 1 s, release 3 s and bridge 3 s; a preset file stores it as `full` with these times. |
| Pre-roll `preroll` | 0.2 s | The music is fully down this long before the first word. |
| Attack `attack` | 0.7 s | Duration of the fade down. Shorter = more abrupt. |
| Hold `hold` | 0.3 s | Wait after the end of speech before coming back up. |
| Release `release` | 1.2 s | Duration of the fade back up. Longer = calmer, less "pumping". |
| Bridge pauses up to `bridge_gap` | 1.5 s | Shorter speech pauses keep the music down. |
| Block gap `block_gap` | 10 s | Two-stage only: sentences with shorter gaps form a block. |
| Depth in pauses `pause_fraction` | 50 % | Two-stage only: share of the depth kept in pauses within a block. |
| `max_down_rate`, `max_up_rate` | 80 / 20 dB/s | Speed limits of the gain (preset file only). |

**Music** `[music]`

| Setting | Default | Effect |
|---|---|---|
| Lower the music `bed`, `level_lu` | on, −6 LU | Un-ducked music this far below the voice. Only lowers, never raises. |
| Fade in `fade_in` | 0 s | Fade in at the start. |
| Fade out `fade_out` | 2 s | Fade out at the end, only if the music is cut there. |
| Length `length` | full length (`longest`) | Full length; `music` (exactly the music's length); or speech end + tail (`speech`). |
| Tail `tail` | 5 s | With "speech end + tail": how long the music continues after the speech. |

**Speech gate** `[gate]`

| Setting | Default | Effect |
|---|---|---|
| Gate on `enabled` | on | Lowers the voice track between sentences. |
| Depth `depth_db` | 25 dB | How much quieter in pauses. 15–20 dB keeps more room tone, 25–30 dB is very clean. |
| Release `close` | 1.2 s | How gently the gate closes after speech. Short values sound choppy. |
| Pre-roll / Open `preroll`, `open` | 0.15 / 0.15 s | The gate is fully open before the first word. |
| Hold `hold` | 0.4 s | Wait after the end of speech. |
| Stay open for pauses up to `bridge_gap` | 1.0 s | No pumping between words. |

**Speech detection** `[vad]`

| Setting | Default | Effect |
|---|---|---|
| Threshold `threshold` | 0.5 | Speech starts at this probability. Lower = more sensitive (whispering), higher = stricter (noisy outdoor recordings). |
| Ends below `release` | 0.35 | Must be ≤ threshold. |
| Minimum length `min_speech` | 0.2 s | Shorter pieces are discarded. |
| Close gaps up to `merge_gap` | 0 s | Joins detected pieces with shorter gaps. |
| Minimum level `energy_gate`, `min_level_db` | on, −55 dBFS | Quieter segments don't count as speech (distant voices, bleed). |

**Loudness and limiter** `[loudness]`

| Setting | Default | Effect |
|---|---|---|
| Loudness target `normalize`, `target_lufs` | on, −16 LUFS | −16 podcast, −14 streaming, −23 broadcast. |
| Measured `on_speech` | on the speech | The speech hits the target. "Whole mix" includes the music-only parts. |
| Ceiling `limiter`, `ceiling_dbtp` | on, −1 dBTP | Highest true peak of the mix. |
| Lookahead, release `lookahead_ms`, `release_ms` | 5 ms, 100 ms | Limiter timing. |
| `oversampling` | 8 | True-peak detection (1, 2, 4 or 8). |

**Output** `[output]`: format of `mix.wav` (`int16` with dither, `int24`, `float32`).

### Your own presets

- **In the app:** "Save…" stores the current settings as a `.toml` file. By default it goes to the preset folder, and every preset there appears in the preset list under "Custom":
  - macOS: `~/Library/Application Support/TIU Audio Ducker/Presets`
  - Windows: `%APPDATA%\TIU Audio Ducker\Presets`
  - Linux: `~/.config/tiu-audio-ducker/presets`
- **On the command line:** `--preset-file my.toml`. Other options still override it.
- **The format** is plain, commented TOML. Missing values take the default (`podcast`). Unknown keys, wrong types and values out of range are reported with the line or key, so typos are not silently ignored. The voice offset is not part of a preset.

```toml
name = "Explainer video"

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

## 6. Output files

Each job writes into its own folder:

| File | Content |
|---|---|
| `mix.wav` | The finished mix (normalized, limited), in the chosen format. |
| `speech.wav` | Voice track with speech gate, at mix level, before the limiter (32-bit float). |
| `music_ducked.wav` | Ducked music (bed level, ducking, fades), at mix level, before the limiter (32-bit float). `speech.wav + music_ducked.wav` gives the mix before the limiter, so you can rebalance in your editor. |
| `segments.csv` | Detected speech: `start,end,confidence` (seconds on the music timeline). |
| `segments_audacity.txt` | The same as an Audacity label track. |
| `automation.csv` | Music gain over time (`time_s,gain_db`, 10 ms). |
| `speech_gate.csv` | Gate gain of the voice track over time. |
| `levels.csv` | Per sentence: speech and music loudness, wanted and applied depth. |
| `report.txt` | Summary and check report. |
| `analysis.csv` | Only with `--debug`: VAD probability and gain curves. |

`analyze` writes `segments.csv`, `segments_audacity.txt` and `vad.csv` (VAD probability every 32 ms).

---

## 7. Check report

`report.txt`, the console, the app and `tiu-audio-ducker check` show the same checks (German names in brackets):

| Check | Passes when |
|---|---|
| Loudness on speech (Lautheit an Sprachstellen) | within ±0.5 LU of the target |
| True peak | at or below the ceiling |
| Clipped samples (Übersteuerte Samples) | none |
| Voice/music distance (Abstand Sprache/Musik) | no sentence more than 1.5 LU below the wanted gap. Segments shorter than 0.8 s are not rated, because loudness can't be measured reliably on them. |
| Music down before speech (Musik vor Sprachbeginn unten) | the music is ducked at the start of every segment |
| Voice track in pauses (Sprachspur in Pausen) | information only: level of the voice track between sentences |

`tiu-audio-ducker check <folder> [--target LUFS|aus] [--gap LU|aus] [--ceiling DBTP]` checks an existing folder again, e.g. after editing `mix.wav`.

---

## 8. Safety and exit codes

- Input files are never modified. An output folder is only created when processing succeeded.
- A broken input file in a batch does not stop the others. It appears as an error in the summary.
- The same input, settings and program give the same result.

| Exit code | Meaning |
|---|---|
| 0 | everything ok |
| 1 | error (wrong option, unreadable file, at least one batch job failed) |
| 2 | `check`: the result did not pass |

---

## 9. Formats and limits

- **Input:** WAV, RF64 and BW64; PCM 16/24/32-bit int and 32-bit float; mono, stereo and more channels. Voice and music may have different sample rates and channel counts; they are matched automatically.
- **Output:** `mix.wav` 16-bit (with dither), 24-bit or 32-bit float; stems always 32-bit float. Above 4 GB, RF64 is written automatically.
- **Speed:** on a current computer about 45× real time (a 6½-minute stereo mix at 48 kHz in about 8 s). Speech detection alone runs at well over 100× real time.
- **Memory:** voice and music are processed in memory as a whole. Files of normal length (minutes up to about an hour) are no problem; for files lasting several hours, plan several GB of RAM.
- **Listening:** the preview plays through the system's default output device (macOS CoreAudio, Windows WASAPI, Linux ALSA). Nothing is recorded.
- **Known limits:**
  - Singing in the voice track counts as speech.
  - Music with vocals in the *music* track does not matter; only the voice track is analyzed.

---

## 10. Frequently asked questions

**The music ducks too late or the first syllable is covered.**
Increase "Pre-roll" (e.g. 0.4 s) or shorten "Attack" (e.g. 0.4 s).

**The music pumps between words.**
Increase "Bridge pauses up to" (e.g. 2.5 s) or use the two-stage or slow pause style. A longer "Release" also helps.

**Wind or handling noise still triggers ducking.**
Raise "Threshold" (e.g. 0.6) and "Minimum length" (e.g. 0.3 s). Check the detected segments in the preview (gold background) or correct them in Audacity (section 3).

**Quiet or whispered speech is not detected.**
Lower "Threshold" (e.g. 0.4) and the "Minimum level" (e.g. −65 dBFS).

**The music is too loud / too quiet under the voice.**
Change "Speech above music" (gap). For the music between sentences, change "Lower the music" (bed).

**The voice track sounds choppy at sentence ends.**
Lengthen the gate "Release" (e.g. 1.5–2 s) or reduce its depth.

**The check says "Abstand Sprache/Musik" failed.**
The music is so loud at some places that even the maximum depth is not enough. Raise "Maximum depth" or lower the music bed.

**Can I use MP3, AAC or video files?**
Not directly. Convert them to WAV first, e.g. with ffmpeg (see the README's video workflow).
