# fxtranslate-jni

Android (JNI) bindings for [fxtranslate](https://crates.io/crates/fxtranslate), the
Rust port of the Firefox Translations engine: offline, CPU-only machine translation
with Mozilla's small int8 models (~20–30 MB per language pair).

```
src/lib.rs            JNI entry points (panics/errors -> TranslatorException)
src/translator.rs     plain-Rust layer over fxtranslate (host-testable)
android/src/main/java/com/fxtranslate/
  Translator.java     load a model, translate (thread-safe, AutoCloseable)
  ModelCache.java     list/remove cached pairs, optional download
  ModelAssets.java    installs models bundled in the APK's assets
  NativeLibrary.java  picks the i8mm SIMD build at runtime when the CPU has it
scripts/build-android.sh   build the .so files
scripts/fetch-models.sh    download chosen pairs into the app's assets
```

## Prebuilt releases

Each [release](https://github.com/RustedBytes/fxtranslate-jni/releases) has zips with
the `.so` files for arm64-v8a, armeabi-v7a, x86_64 and x86, plus the Java wrappers:

- `fxtranslate-jni-<version>-android.zip`: for apps that ship or bundle their own models
- `fxtranslate-jni-<version>-android-net.zip`: adds `ModelCache.download`, for development

Copy `jniLibs/` to `app/src/main/jniLibs/` and `java/` to `app/src/main/java/`.

To cut a release, bump `version` in `Cargo.toml`, commit, then
`git tag v0.1.0 && git push origin v0.1.0`. The tag must match the `Cargo.toml` version.
You can build the same zip locally with `./scripts/package-release.sh v0.1.0 [offline|net]`.

## Build

Requires the Android NDK, `cargo install cargo-ndk`, and
`rustup target add aarch64-linux-android x86_64-linux-android`.

```console
$ export ANDROID_NDK_HOME=/path/to/ndk
$ ./scripts/build-android.sh                         # arm64-v8a + x86_64
$ FEATURES="net threads" ./scripts/build-android.sh  # with built-in downloader + batch threads
$ ABIS="arm64-v8a armeabi-v7a x86_64" ./scripts/build-android.sh   build the .so files
scripts/fetch-models.sh    download chosen pairs into the app's assets
```

Output goes to `android/src/main/jniLibs/<abi>/`:

| file | what |
|---|---|
| `libfxtranslate_jni.so` | portable scalar kernel, runs on every device |
| `arm64-v8a/libfxtranslate_jni_i8mm.so` | SIMD kernel for ARMv8.6 i8mm CPUs (Snapdragon 8 Gen 1+, Tensor G2+, Dimensity 9000+), much faster |

The i8mm build crashes with SIGILL on CPUs without the extension, so it cannot be the
only arm64 library. `NativeLibrary` reads `/proc/cpuinfo` and loads it only when the
CPU supports it, otherwise the portable one. Skip it with `I8MM=0`.

The libraries link libc++ statically (no `libc++_shared.so` needed) and are 16 KB
page-aligned, as Google Play requires for Android 15+ targets.

Cargo features: `icu` (default: Unicode sentence splitting for `translateLong`),
`net` (built-in HTTPS downloader), `threads` (parallel `translateBatch`), `simd`
(used by the build script for the i8mm variant only).

## Use in the app

Copy `android/src/main/java/com/fxtranslate/` and `jniLibs/` into your app module
(or keep `android/` as a library module). Everything is CPU or I/O bound: run it off
the main thread.

```kotlin
val models = File(context.filesDir, "models")   // <models>/en-uk/{model.*, vocab.*, lex.*}

withContext(Dispatchers.Default) {
    Translator.fromCache(models, "en", "uk").use { t ->
        t.translate("The weather is nice today.")      // one sentence
        t.translateLong(articleText)                    // paragraphs, keeps line breaks
        t.translateBatch(arrayOf("Hello.", "Thanks."))  // many short sentences, batched
        t.pivot()                                       // "en" if chained through English
    }
}
```

Other ways to load:

- `Translator.fromFiles(model, srcVocab, trgVocab, shortlistOrNull)`: explicit paths.
  The model is memory-mapped, which keeps RAM use low. Pass the same vocab twice for
  shared-vocab pairs.
- `Translator.fromBytes(...)`: from memory, e.g. model files read from APK assets.
- `Translator.fromCache(dir, src, trg)`: a direct pair, or `src→en→trg` when both legs
  are cached.

Keep one `Translator` per pair alive and reuse it: loading costs far more than a
translation. It is safe to share across threads, and `close()` is safe even while
other threads are translating. Failures throw `com.fxtranslate.TranslatorException`
(unchecked); bad arguments throw `IllegalArgumentException` (see [Safety](#safety)).

## Pre-installed models

Pick the pairs at build time:

```console
$ ./scripts/fetch-models.sh en-uk uk-en de-uk
en-uk: direct model
uk-en: direct model
de-uk: via en (de-en + en-uk)
...
```

This writes `android/src/main/assets/fxtranslate-models/<src>-<trg>/` plus
`fxtranslate-index.txt` (path, size, SHA-256 of each file). Set `OUT=` to put it in
your app module's `src/main/assets/fxtranslate-models` instead. Pairs with no direct
model come as two models through English. Each run replaces the folder, so the APK
holds exactly the pairs you listed.

At runtime, install them once and load from app storage:

```kotlin
val models = withContext(Dispatchers.IO) { ModelAssets.install(context) }  // filesDir/fxtranslate-models
val t = Translator.fromCache(models, "de", "uk")                              // pivots via en
ModelAssets.bundledPairs(context)                                             // ["de-en", "en-uk", "uk-en"]
```

`install` copies the files on first launch, then returns at once on later launches.
After an app update it copies only files whose hash changed, and it restores bundled
files that were deleted. The copy goes through a temp file, so an interrupted copy
never leaves a broken model. Models are copied out of the APK because the engine
memory-maps model files by path, which keeps RAM use low; the cost is disk space
for both the APK copy and the installed one. Pairs downloaded at runtime can live in
the same directory: `install` leaves them alone.

Size: one pair is about 36 MB on disk and about 25 MB compressed in the APK. Google
Play caps the compressed base download at 200 MB. For more pairs, move
`fxtranslate-models/` into an install-time asset pack (Play Asset Delivery). Its
files are read through the same `AssetManager`, so `ModelAssets.install` works
unchanged.

## Safety

- **No pointers in Java.** A `Translator` holds an opaque ID into a native
  registry. Using a closed translator throws `IllegalStateException`; closing
  twice is a no-op; stale or made-up IDs are rejected, never dereferenced.
- **Close is safe under concurrency.** A running translation keeps its model
  alive, so `close()` on another thread never frees memory in use.
- **Forgotten translators are freed.** A `Translator` that is garbage collected
  without `close()` has its model freed by a background cleaner, on every API
  level (`java.lang.ref.Cleaner` needs API 33, so it is built on
  `PhantomReference`), and a warning is logged. Still call `close()`: the GC does
  not see native memory and may run late. `Translator.openCount()` helps spot leaks.
- **`unsafe` is denied crate-wide.** The exceptions are `#[unsafe(no_mangle)]` on
  the JNI exports and one documented `unsafe impl Send` in `src/handles.rs`; CI
  fails on any other `unsafe` code.
- **Checked JNI signatures.** JNI binds by name only, so a type mismatch between
  Java and Rust would corrupt memory. `scripts/check-jni.py` (run in CI)
  compares every native method's parameter and return types.
- **Validated inputs.** Language codes and pair names are parsed into types that
  cannot contain `.`, `/` or `\`, so they can never escape the model directory.
  Thread counts are range-checked.
- **Errors, not crashes.** Panics and errors become Java exceptions:
  `IllegalArgumentException`, `NullPointerException`, `IllegalStateException`, or
  `TranslatorException`.
- **Verified model files.** `ModelAssets` checks every file's SHA-256 while
  copying, and only moves verified files into place. Files are always replaced,
  never rewritten in place, since rewriting a memory-mapped model would crash
  with SIGBUS. The same holds for the `net` downloader.

## Getting models

Models are the Firefox Translations models (see the
[model list](https://mozilla.github.io/translations/firefox-models/)). The upstream
crate asks that shipped products **not** depend on Mozilla's hosting: mirror the
files you need on your own server, download them with your HTTP client (OkHttp,
WorkManager, ...) into `<dir>/<src>-<trg>/`, and load with `fromCache` or `fromFiles`.
Keep the file name prefixes: `model.*`, `vocab.*` (or `srcvocab.*` + `trgvocab.*`),
`lex.*`.

For development, a build with `--features net` can fetch them directly:

```kotlin
ModelCache.download(models, "en", "uk")   // returns the pivot language or null
ModelCache.availablePairs()               // ["en-uk", "uk-en", ...]
ModelCache.listCached(models); ModelCache.remove(models, "en-uk")
```

## Test

```console
$ cargo test
$ ./scripts/jvm-test.sh   # Java wrappers + native library on a desktop JVM (JDK 11+)
$ FXT_TEST_CACHE=/tmp/fxt-models cargo test --release --features net --test end_to_end download -- --ignored
$ OUT=/tmp/fxt-bundle ./scripts/fetch-models.sh en-es de-es
$ FXT_BUNDLE_DIR=/tmp/fxt-bundle cargo test --release --features net --test end_to_end bundled -- --ignored
```

## License

MPL-2.0, like fxtranslate.
