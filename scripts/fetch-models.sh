#!/usr/bin/env bash
# Download language pairs to pre-install with the app.
#
#   ./scripts/fetch-models.sh en-uk uk-en en-de
#   OUT=app/src/main/assets/fxtranslate-models ./scripts/fetch-models.sh en-uk
#
# Pairs without a direct model are fetched as two legs through English.
# At runtime ModelAssets.install(context) copies them into app storage.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=${OUT:-android/src/main/assets/fxtranslate-models}
# Start clean, so pairs dropped from the list don't stay in the APK.
rm -rf "$OUT"
cargo run --quiet --release --features net --example fetch_models -- "$OUT" "$@"
