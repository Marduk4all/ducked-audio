# TIU Audio Ducker

*TIU = “Tools I Use”. Formerly Ducked Audio.*

**Automatic music ducking under voice-over: the background music gets quieter exactly while someone speaks, and comes back up in the pauses. Speech is detected with a neural voice detector, so wind, clicks and breathing don't trigger it. Free, open source and offline.**

[![Release](https://img.shields.io/github/v/release/Marduk4all/tiu-audio-ducker)](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest)
[![CI](https://github.com/Marduk4all/tiu-audio-ducker/actions/workflows/ci.yml/badge.svg)](https://github.com/Marduk4all/tiu-audio-ducker/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)

**English** · [Deutsch](README.de.md)

You have a voice recording and a music track. TIU Audio Ducker mixes them into a finished track in one pass:

- **Music ducks under the voice:** the music is lowered smoothly before each sentence and comes back up in the pauses, with natural fades instead of pumping.
- **Speech, not noise:** a built-in neural speech detector (Silero VAD) decides what is speech. Wind, handling noise, clicks and breathing do not make the music jump.
- **The right balance:** the voice sits a set distance above the music (20 LU by default), measured per sentence. Louder music passages are ducked deeper, quieter ones less.
- **Quieter pauses in the voice track:** an optional speech gate lowers wind and room noise between sentences.
- **Loudness on target:** the mix hits a loudness target in LUFS (−16 for podcasts, −14 for streaming, −23 for EBU R128 broadcast) without clipping (true-peak limiter).
- **Batch processing:** many voice files with the same music at once, on your own computer. Nothing is uploaded, and there is no account and no subscription.

You can use it as a **desktop app** (macOS, Windows, Linux) with a preview you can listen to, or as the **command-line tool** `tiu-audio-ducker` for scripts and automated workflows.

<p align="center">
  <img src="docs/images/gui-preview-en.png" width="420" alt="TIU Audio Ducker desktop app: speech and music loaded, preset podcast, preview with speech waveform, music before and after ducking and the gold gain curve">
  <img src="docs/images/gui-result-en.png" width="420" alt="TIU Audio Ducker desktop app after export: result table with loudness (LUFS), true peak, limiter and passed check">
</p>

<p align="center">
  <a href="https://github.com/Marduk4all/tiu-audio-ducker/releases/latest"><b>⬇ Download the latest release</b></a> ·
  <a href="https://marduk4all.github.io/tiu-audio-ducker/">Website</a> ·
  <a href="docs/GUIDE.md">User guide</a> ·
  <a href="#quick-start">Quick start</a>
</p>

---

## Use cases

### 🎬 Video production (YouTube, explainer videos, corporate video, social media)
- **Voice-over with a music bed:** the music stays present in the gaps and makes room as soon as the narrator speaks.
- **Outdoor recordings:** wind and handling noise on a lavalier microphone don't trigger the ducking, and the speech gate lowers them between sentences.
- **Delivery targets:** −14 LUFS for YouTube and streaming (preset `video`), −23 LUFS for broadcast (preset `radio`).

### 🎙 Podcasts
- **Intro and outro music under the host,** or a music bed for the whole episode.
- **−16 LUFS by default,** as most podcast platforms recommend.
- **Many episodes, same music:** process a whole season in one batch.

### 📚 Audiobooks and narration
- **Music far in the background:** preset `hoerbuch` (audiobook) keeps the music 18 LU below the voice and returns it slowly.

### 📻 Radio and broadcast
- **EBU R128:** preset `radio` (−23 LUFS) with a gentle, late return of the music.
- **Check report:** every export is checked automatically (loudness, true peak, clipping, voice-to-music distance, music down before each sentence).

### 🎓 Courses, presentations, tutorials
- **Screen recordings with background music:** one music track under many lesson recordings, each with its own start offset.

---

## Features

| | |
|---|---|
| **Speech detection** | Own implementation of the Silero VAD v5 neural network (no runtime, no download), plus an energy gate for distant voices. Hysteresis and a minimum length avoid flicker. |
| **Ducking** | Pure broadband volume reduction of the music. No filtering or spectral tricks, so the music keeps its sound. |
| **Depth from a loudness gap** | The depth per sentence is calculated so that the voice sits a set distance above the music (BS.1770 loudness). Limits: at least 3 dB, at most 24 dB. Or a fixed depth. |
| **Natural timing** | Pre-roll (music is down before the first word), attack, hold and release with raised-cosine curves and a slew limit. Short pauses are bridged. |
| **Pause styles** | *Full:* the music comes back in every longer pause. *Two-stage:* stays half down in pauses within a block. *Slow:* late, gentle return. |
| **Music bed** | Un-ducked music is set a fixed amount below the voice (−6 LU by default; only lowered, never raised). |
| **Speech gate** | Lowers the voice track between sentences (25 dB by default) against wind, breathing and room noise, with a soft 1.2 s release. |
| **Fades and length** | Fade in at the start, fade out when the music is cut; full length or "speech end + tail". |
| **Loudness and true peak** | Normalization measured on the speech (or the whole mix), true-peak limiter with 8× oversampling, default −1 dBTP. |
| **Preview and listening** | Waveforms, gain curve and detected speech in the app; listen to the result, the mix without ducking, or the music alone; zoom and scroll. |
| **Presets** | `podcast` (default), `video`, `radio`, `hoerbuch`, plus your own presets (TOML) that the app and the command line share. |
| **Results** | `mix.wav`, stems at mix level (`speech.wav`, `music_ducked.wav`), detected segments (CSV and Audacity labels), gain automation, and a check report. |
| **Formats** | WAV, RF64 and BW64 input. Output 16-bit (with dither), 24-bit or 32-bit float; RF64 above 4 GB. Different sample rates and channel counts are matched automatically. |
| **No dependencies** | One file per program. No VC++ runtime on Windows, a fully static command line on Linux, only system frameworks on macOS. |

**Processing chain:** speech analysis (Silero VAD, 16 kHz analysis copy) → align voice and music (rate, channels, offset, length) → music bed → speech gate → ducking automation → render → mix → loudness normalization → true-peak limiter → check.

### Presets at a glance

| Preset | Loudness | Voice above music | Music bed | Pauses | Typical use |
|---|---|---|---|---|---|
| `podcast` (default) | −16 LUFS | 20 LU | −6 LU | full | podcasts, voice-over |
| `video` | −14 LUFS | 12 LU | −6 LU | two-stage | YouTube, streaming |
| `radio` | −23 LUFS | 10 LU | −6 LU | slow | broadcast (EBU R128) |
| `hoerbuch` | −18 LUFS | 18 LU | −10 LU | slow | audiobooks, narration |

Platform recommendations change over time, so check your platform's current delivery specification.

---

## Quick start

### Which file do I need?

| Your computer | File name ends in |
|---|---|
| Mac (any model) | `-macos.tar.gz` |
| Windows 10/11 (Intel/AMD) | `-windows-x64.zip` |
| Windows 11 on ARM | `-windows-arm64.zip` |
| Linux desktop | `-linux-x64.tar.gz` |
| Linux server / Docker, command line only | `-linux-x64-cli-only.tar.gz` |

### Desktop app

1. **Download** the archive for your system from the [latest release](https://github.com/Marduk4all/tiu-audio-ducker/releases/latest) and unpack it.
   - **macOS:** move `TIU Audio Ducker.app` to Applications. The first time, macOS blocks the app because it is not notarized – allow it once, see [macOS: first start](#macos-first-start).
   - **Windows:** start `tiu-audio-ducker-gui.exe`. If SmartScreen warns, click "More info" → "Run anyway".
   - **Linux:** start `tiu-audio-ducker-gui`.
2. **Add** one or more voice recordings and one music file, or drag them into the window. Files with "music" or "musik" in the name become the music.
3. **Set where the voice starts** in the music ("Speech starts at"), pick a preset and check the **preview**. Press **▶ Listen** (or the space bar) to hear the result, compare with "Without ducking".
4. **Click Export.** Each voice file gets a folder next to it, `name-ducked-<preset>/`, with `mix.wav`, the stems and a check report. The app asks before overwriting.

The app starts in English. Use **EN | DE** (with flags) at the top right to switch to German; **Website** next to it opens the project page.

### macOS: first start

The apps are not notarized by Apple (no paid developer signature), so macOS blocks them the first time. Allow the app once, either way:

- **System Settings** (macOS 15 and later): open the app and close the warning with *Done*. Then go to *System Settings → Privacy & Security*, click *Open Anyway* next to the message about TIU Audio Ducker and confirm with your password or Touch ID. On macOS 14 and earlier: right-click the app → *Open* → *Open*.
- **Terminal:** remove the quarantine flag:

```bash
xattr -dr com.apple.quarantine "/Applications/TIU Audio Ducker.app"
xattr -d com.apple.quarantine ./tiu-audio-ducker      # command-line tool, in the unpacked folder
```

### Command line

```bash
# Voice-over with music, voice starts 3 s into the music
tiu-audio-ducker process voice.wav music.wav -o done/ --offset 3

# YouTube video at −14 LUFS
tiu-audio-ducker process voice.wav music.wav -o done/ --preset video

# Broadcast (EBU R128, −23 LUFS), 16 bit with dither
tiu-audio-ducker process voice.wav music.wav -o done/ --preset radio --format 16

# Your own preset saved in the app
tiu-audio-ducker process voice.wav music.wav -o done/ --preset-file "my preset.toml"

# Many voice files with the same music
tiu-audio-ducker batch --music music.wav -o done/ ep01.wav ep02.wav ep03.wav

# Only detect speech and write the segments (e.g. to correct them in Audacity)
tiu-audio-ducker analyze voice.wav -o segments/

# Use corrected segments instead of automatic detection
tiu-audio-ducker process voice.wav music.wav -o done/ --segments segments/segments_audacity.txt

# Check a result folder (exit code 2 = failed)
tiu-audio-ducker check done/
```

The command-line tool's messages are in German. All options are explained in the [user guide](docs/GUIDE.md#3-command-line).

### Video workflow with ffmpeg

TIU Audio Ducker reads and writes WAV. For a video, take the voice out first and put the mix back afterwards:

```bash
# 1. Extract the voice as 24-bit WAV
ffmpeg -i video.mp4 -vn -c:a pcm_s24le voice.wav

# 2. Duck the music under it, −14 LUFS
tiu-audio-ducker process voice.wav music.wav -o done/ --preset video

# 3. Put the mix back (video stream is copied, not re-encoded)
ffmpeg -i video.mp4 -i done/mix.wav -map 0:v -map 1:a -c:v copy -c:a aac -b:a 192k video-ducked.mp4
```

For edited projects, export the dialogue stem from your editor (DaVinci Resolve, Premiere Pro, Final Cut Pro …) as WAV, and import `mix.wav` or the stems back into the timeline.

---

## Documentation

- **[Website](https://marduk4all.github.io/tiu-audio-ducker/):** overview, use cases and download.
- **[User guide (English)](docs/GUIDE.md):** installation, the app, every setting with recommendations, presets, output files, check report, FAQ.
- **[Bedienungsanleitung (Deutsch)](docs/ANLEITUNG.md)**
- **[Development plan](PLAN.md)** (German): design decisions, listening tests, measurements, roadmap.

## Build from source

You need [Rust](https://rustup.rs) (stable, edition 2024).

```bash
cargo build --release
scripts/macos-app.sh        # macOS only: builds and creates target/release/TIU Audio Ducker.app
```

The binaries are then in `target/release/` (`tiu-audio-ducker`, `tiu-audio-ducker-gui`).

To create a release, push a tag (`git tag v0.1.0 && git push origin v0.1.0`). The workflow builds macOS (universal), Windows (x64 and ARM64) and Linux, checks the binaries and publishes them together with `SHA256SUMS.txt`. Release notes are taken from `docs/releases/<tag>.md`.

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all
```

To regenerate the screenshots, the app icon and the social preview image:

```bash
cargo run --release -p tiu-audio-ducker-gui --example screenshots -- voice.wav music.wav docs/images
scripts/make-icon.py 1024 assets/icon.png && scripts/make-icon.py 256 assets/icon-256.png
swift scripts/social-preview.swift          # macOS only: docs/images/social-preview.png
```

Bug reports and ideas are welcome as [issues](https://github.com/Marduk4all/tiu-audio-ducker/issues), questions in [Discussions](https://github.com/Marduk4all/tiu-audio-ducker/discussions). See [CONTRIBUTING.md](CONTRIBUTING.md).

TIU Audio Ducker is a sister project of [TIU Audio Leveler](https://github.com/Marduk4all/tiu-audio-leveler) (automatic leveling, noise reduction and loudness for speech), with the same look and workflow.

More projects by the same author: [TIU Compressed PDF](https://marduk4all.github.io/tiu-compressed-pdf/) · [TIU Compressed JPG](https://marduk4all.github.io/tiu-compressed-jpg/)

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The embedded Silero VAD model is MIT-licensed; the desktop app embeds fonts under their own licenses. See [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) and [licenses/](licenses/).
