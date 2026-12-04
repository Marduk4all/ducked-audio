# Contributing to TIU Audio Ducker

Thanks for your interest! Bug reports, ideas, recordings where the ducking sounds wrong, documentation fixes and code are all welcome. You can write in **English or German**.

## Ways to help

- **Report a bug:** [open an issue](https://github.com/Marduk4all/tiu-audio-ducker/issues/new/choose) with the bug template. Include your operating system, the app version (`tiu-audio-ducker --version`), the preset or settings you used, and `report.txt` from the output folder if you have one.
- **Ducking that doesn't sound right:** describe what you hear (music ducks too late, pumps between words, wind or clicks trigger ducking, music too loud under the voice …) and, if you can, share a short excerpt. Only share recordings you are allowed to share.
- **Questions and ideas:** use [Discussions](https://github.com/Marduk4all/tiu-audio-ducker/discussions), e.g. "Which preset for my explainer video?" or "Would feature X make sense?".
- **Documentation:** the user guide exists in English ([docs/GUIDE.md](docs/GUIDE.md)) and German ([docs/ANLEITUNG.md](docs/ANLEITUNG.md)). Please keep both in sync, or say in the pull request that the other language still needs an update.

## Development setup

You need [Rust](https://rustup.rs) (stable, edition 2024).

On Linux, the desktop app needs a few system packages:

```bash
sudo apt-get install -y libgtk-3-dev libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

Build and run:

```bash
cargo run --release -p tiu-audio-ducker-gui           # desktop app
cargo run --release -p tiu-audio-ducker-cli -- --help  # command line
```

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo deny check
```

CI runs the same checks on Linux, macOS and Windows and also verifies that the binaries run without extra runtimes (static C runtime on Windows, fully static command line on Linux, only system frameworks on macOS).

Guidelines:

- **Keep changes focused:** one topic per pull request.
- **Few dependencies:** the core uses only `rubato` and `thiserror`. WAV I/O, the Silero VAD network, loudness measurement, the preset format and audio output are written in-house on purpose. Please open an issue before adding a crate, and never add one with native C/C++ code.
- **Add a test** for new behavior or a fixed bug. Audio behavior is tested with synthetic signals from `tiu_audio_ducker_core::testsignals` (feature `testsignals`), not with real recordings.
- **Ducking is a broadband volume change only:** no spectral processing, no mid/side tricks.
- **User-facing text:** the desktop app uses `l.t("Deutsch", "English")` for every text.
- **Accessibility:** every control in the desktop app needs a name for screen readers. Link it to its visible label with `.labelled_by(label.id)`. The test `crates/tiu-audio-ducker-gui/tests/accessibility.rs` checks this for all settings in both languages.
- **Screenshots:** if you change the app's look, regenerate them with `cargo run --release -p tiu-audio-ducker-gui --example screenshots -- <speech.wav> <music.wav> docs/images`.
- **Licenses:** after changing dependencies, run `scripts/licenses.sh` to regenerate `THIRD_PARTY_LICENSES.txt`.

## Project layout

| Crate | Purpose |
|---|---|
| `tiu-audio-ducker-core` | all DSP: WAV I/O, resampling, alignment, Silero VAD, segmentation, gain automation, speech gate, loudness (BS.1770), limiter, pipeline, presets, QA checks |
| `tiu-audio-ducker-cli` | command-line tool `tiu-audio-ducker` (own argument parser) and the shared job runner |
| `tiu-audio-ducker-gui` | desktop app (egui), preview with playback, export |
| `tools/silero-ref`, `tools/loudness-ref` | developer tools that compare our Silero and loudness implementations with reference libraries (never shipped) |

Design decisions and measurements are documented in [PLAN.md](PLAN.md) (German), project rules in [CLAUDE.md](CLAUDE.md).

## License of contributions

Unless you state otherwise, any contribution you submit is dual-licensed under MIT OR Apache-2.0, like the project itself, without additional terms.

## Code of conduct

Please be kind and constructive. See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
