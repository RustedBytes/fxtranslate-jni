#!/usr/bin/env bash
# Build libfxtranslate_jni.so for Android and place it in android/src/main/jniLibs/.
#
# Requirements: the Android NDK (ANDROID_NDK_HOME), cargo-ndk
# (`cargo install cargo-ndk`) and the Rust targets
# (`rustup target add aarch64-linux-android x86_64-linux-android ...`).
#
# Environment:
#   ABIS       space-separated ABIs (default: "arm64-v8a x86_64")
#              valid: arm64-v8a armeabi-v7a x86_64 x86
#   FEATURES   extra cargo features, e.g. "net" or "net threads"
#   I8MM=0     skip the arm64 SIMD variant (libfxtranslate_jni_i8mm.so)
#   API        minimum Android API level (default 24)
#   OUT        output dir (default android/src/main/jniLibs)
set -euo pipefail

cd "$(dirname "$0")/.."
ABIS=${ABIS:-"arm64-v8a x86_64"}
FEATURES=${FEATURES:-}
I8MM=${I8MM:-1}
API=${API:-24}
OUT=${OUT:-android/src/main/jniLibs}

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    echo "ANDROID_NDK_HOME is not set" >&2
    exit 1
fi

# Link libc++ statically when the SIMD (C++) kernel is compiled in, so the app
# does not need to ship libc++_shared.so.
export CXXSTDLIB=c++_static

target_dir=target

for abi in $ABIS; do
    echo "==> $abi (portable)"
    cargo ndk --platform "$API" -t "$abi" -o "$OUT" build --release \
        ${FEATURES:+--features "$FEATURES"}
done

if [[ "$I8MM" == "1" && " $ABIS " == *" arm64-v8a "* ]]; then
    echo "==> arm64-v8a (i8mm SIMD variant)"
    # The SIMD shim needs aligned_alloc (API 28+). Every i8mm CPU ships with
    # Android 12+, and the Java loader falls back to the portable build if this
    # one fails to load.
    i8mm_api=$(( API > 28 ? API : 28 ))
    # A separate target dir keeps the two builds from overwriting each other.
    CARGO_TARGET_DIR="$target_dir/i8mm" FXTRANSLATE_REQUIRE_SIMD=1 \
        cargo ndk --platform "$i8mm_api" -t arm64-v8a build --release \
        --features "simd${FEATURES:+ $FEATURES}"
    cp "$target_dir/i8mm/aarch64-linux-android/release/libfxtranslate_jni.so" \
        "$OUT/arm64-v8a/libfxtranslate_jni_i8mm.so"
fi

# cargo-ndk also copies the upstream crate's own cdylib (libfxtranslate.so);
# the app only needs libfxtranslate_jni*.so.
find "$OUT" -name 'libfxtranslate.so' -delete

echo
find "$OUT" -name '*.so' -exec ls -lh {} \;
