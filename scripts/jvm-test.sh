#!/usr/bin/env bash
# Test the Java wrappers against the native library on a desktop JVM (JDK 11+).
# Builds the host library, fetches en-es and de-en once (~70 MB) into
# target/test-models, then runs android/src/test/java/com/fxtranslate/JvmTest.java.
set -euo pipefail
cd "$(dirname "$0")/.."

ASSETS=target/test-models
MODELS=$ASSETS/fxtranslate-models
if [[ ! -f $MODELS/fxtranslate-index.txt ]]; then
    OUT=$MODELS ./scripts/fetch-models.sh en-es de-es
fi

cargo build --release --lib

OUT_DIR=target/jvm-test
WORK=$OUT_DIR/work
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/classes" "$WORK"

sources=(android/src/main/java/com/fxtranslate/*.java
         android/src/test/java/com/fxtranslate/*.java
         android/src/test/stubs/android/content/Context.java
         android/src/test/stubs/android/content/res/AssetManager.java)
if command -v javac >/dev/null; then
    javac -Xlint:all -Werror -d "$OUT_DIR/classes" "${sources[@]}"
else
    # JRE with the jdk.compiler module but no javac launcher.
    cat > "$OUT_DIR/Javac.java" <<'JAVA'
public class Javac {
    public static void main(String[] a) {
        System.exit(javax.tools.ToolProvider.getSystemJavaCompiler().run(null, null, null, a));
    }
}
JAVA
    java "$OUT_DIR/Javac.java" -Xlint:all -Werror -d "$OUT_DIR/classes" "${sources[@]}"
fi

java -Xcheck:jni -Djava.library.path=target/release -cp "$OUT_DIR/classes" \
    com.fxtranslate.JvmTest "$MODELS" "$ASSETS" "$WORK"
