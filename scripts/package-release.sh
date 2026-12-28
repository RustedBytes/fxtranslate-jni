#!/usr/bin/env bash
# Build all Android ABIs and pack them with the Java wrappers into a zip.
#
#   ./scripts/package-release.sh <version> [flavor]
#
# flavor: "offline" (default): models come from files/assets only
#         "net": adds the built-in model downloader (ModelCache.download)
# Output: dist/fxtranslate-jni-<version>-android[-net].zip
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=${1:?usage: package-release.sh <version> [offline|net]}
FLAVOR=${2:-offline}
case "$FLAVOR" in
    offline) features="threads"; suffix="" ;;
    net) features="net threads"; suffix="-net" ;;
    *) echo "unknown flavor: $FLAVOR" >&2; exit 1 ;;
esac

name="fxtranslate-jni-$VERSION-android$suffix"
stage="dist/$name"
rm -rf "$stage" "dist/$name.zip"
mkdir -p "$stage"

ABIS=${ABIS:-"arm64-v8a armeabi-v7a x86_64 x86"} FEATURES="$features" OUT="$stage/jniLibs" \
    ./scripts/build-android.sh

mkdir -p "$stage/java"
cp -r android/src/main/java/com "$stage/java/"
cp README.md LICENSE "$stage/"
cat > "$stage/INSTALL.txt" <<TXT
fxtranslate-jni $VERSION ($FLAVOR build)

Copy into your Android app module:
  jniLibs/  -> app/src/main/jniLibs/
  java/     -> app/src/main/java/

arm64-v8a ships two libraries: libfxtranslate_jni.so (runs everywhere) and
libfxtranslate_jni_i8mm.so (fast SIMD, used automatically on CPUs with i8mm).
Keep both. Drop ABIs you don't need (e.g. x86, armeabi-v7a) to save space.
$( [[ "$FLAVOR" == net ]] && echo "
This build can download models from Mozilla's servers (ModelCache.download),
meant for development; ship your own or bundled models in production." )
See README.md for usage.
TXT

(cd dist && zip -qr "$name.zip" "$name")
echo "dist/$name.zip"
