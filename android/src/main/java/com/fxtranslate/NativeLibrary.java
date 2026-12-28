package com.fxtranslate;

import java.io.BufferedReader;
import java.io.FileReader;
import java.io.IOException;

/**
 * Loads the native library once. On arm64 devices whose CPU has the ARMv8.6
 * int8 matrix-multiply extension (i8mm: Snapdragon 8 Gen 1+, Tensor G2+,
 * Dimensity 9000+, ...) it prefers {@code libfxtranslate_jni_i8mm.so}, the
 * SIMD build, if the app ships it; every other device gets the portable
 * {@code libfxtranslate_jni.so}. The i8mm build would crash with SIGILL on
 * CPUs without the extension, which is why the choice is made at runtime.
 */
final class NativeLibrary {
    private static final String PORTABLE = "fxtranslate_jni";
    private static final String I8MM = "fxtranslate_jni_i8mm";

    private static boolean loaded;
    private static String variant;

    private NativeLibrary() {}

    static synchronized void load() {
        if (loaded) return;
        if (cpuHasI8mm()) {
            try {
                System.loadLibrary(I8MM);
                variant = I8MM;
                loaded = true;
                return;
            } catch (UnsatisfiedLinkError ignored) {
                // The i8mm variant is optional; fall back to the portable build.
            }
        }
        System.loadLibrary(PORTABLE);
        variant = PORTABLE;
        loaded = true;
    }

    /** The library that was loaded, for diagnostics. */
    static synchronized String variant() {
        load();
        return variant;
    }

    /**
     * Linux reports per-system CPU features in /proc/cpuinfo; on big.LITTLE
     * SoCs it lists only the features every core supports, so a thread
     * migrating between cores is safe.
     */
    private static boolean cpuHasI8mm() {
        String arch = System.getProperty("os.arch", "");
        if (!arch.equals("aarch64") && !arch.startsWith("arm64")) return false;
        try (BufferedReader r = new BufferedReader(new FileReader("/proc/cpuinfo"))) {
            String line;
            while ((line = r.readLine()) != null) {
                if (line.startsWith("Features")) {
                    for (String f : line.substring(line.indexOf(':') + 1).trim().split("\\s+")) {
                        if (f.equals("i8mm")) return true;
                    }
                    return false;
                }
            }
        } catch (IOException | RuntimeException ignored) {
            // Unreadable cpuinfo: stay on the safe build.
        }
        return false;
    }
}
