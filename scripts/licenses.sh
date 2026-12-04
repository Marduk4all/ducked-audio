#!/usr/bin/env bash
# Erzeugt THIRD_PARTY_LICENSES.txt: Rust-Crates (cargo-about), Silero VAD, TIU Audio Leveler, Schriften.
# Bei jeder Änderung der Abhängigkeiten neu ausführen und das Ergebnis mit ausliefern.
set -euo pipefail
cd "$(dirname "$0")/.."
out=THIRD_PARTY_LICENSES.txt
{
  echo "TIU Audio Ducker – Lizenzen von Drittkomponenten"
  echo "============================================"
  echo
  echo "Dieses Programm enthält folgende Komponenten Dritter."
  echo
  echo "SILERO VAD (eingebettetes Modell)"
  echo "================================="
  echo "Quelle: https://github.com/snakers4/silero-vad"
  echo
  cat licenses/silero-vad-LICENSE.txt
  echo
  echo "TIU AUDIO LEVELER (True-Peak-Limiter, Oversampler)"
  echo "=================================================="
  echo "Quelle: https://github.com/Marduk4all/tiu-audio-leveler (MIT OR Apache-2.0)"
  echo
  cat licenses/leveled-audio-LICENSE-MIT.txt
  echo
  echo "SCHRIFTEN DER OBERFLÄCHE (nur tiu-audio-ducker-gui, eingebettet über egui)"
  echo "======================================================================"
  echo "Hack, Noto Emoji – SIL Open Font License 1.1:"
  echo
  cat licenses/OFL-1.1-Hack-Noto.txt
  echo
  echo "Ubuntu Light – Ubuntu Font Licence 1.0:"
  echo
  cat licenses/Ubuntu-font-1.0.txt
  echo
  # Nur was ausgeliefert wird: tiu-audio-ducker (Kommandozeile) und tiu-audio-ducker-gui. Die GUI enthält
  # alle Abhängigkeiten der Kommandozeile, daher genügt ihr Manifest.
  # Die Entwicklerwerkzeuge (tools/, tract, ebur128) und Testabhängigkeiten werden nicht ausgeliefert.
  cargo about generate -m crates/tiu-audio-ducker-gui/Cargo.toml about.hbs
} > "$out"
echo "geschrieben: $out ($(wc -c < "$out" | tr -d ' ') Bytes)"
