#!/usr/bin/env bash
# Erzeugt THIRD_PARTY_LICENSES.txt: Rust-Crates (cargo-about) + Silero VAD.
# Bei jeder Änderung der Abhängigkeiten neu ausführen und das Ergebnis mit ausliefern.
set -euo pipefail
cd "$(dirname "$0")/.."
out=THIRD_PARTY_LICENSES.txt
{
  echo "VoiceOver Ducker – Lizenzen von Drittkomponenten"
  echo "================================================"
  echo
  echo "Dieses Programm enthält folgende Komponenten Dritter."
  echo
  echo "SILERO VAD (eingebettetes Modell)"
  echo "================================="
  echo "Quelle: https://github.com/snakers4/silero-vad"
  echo
  cat licenses/silero-vad-LICENSE.txt
  echo
  echo "LEVELED AUDIO (True-Peak-Limiter, Oversampler)"
  echo "=============================================="
  echo "Quelle: https://github.com/Marduk4all/leveled-audio (MIT OR Apache-2.0)"
  echo
  cat licenses/leveled-audio-LICENSE-MIT.txt
  echo
  # Nur was ausgeliefert wird: der Kern (ab Meilenstein 1.6 auf crates/ducker-cli umstellen).
  # Das Entwicklerwerkzeug tools/silero-ref (tract) wird nicht ausgeliefert.
  cargo about generate -m crates/ducker-core/Cargo.toml about.hbs
} > "$out"
echo "geschrieben: $out ($(wc -c < "$out" | tr -d ' ') Bytes)"
