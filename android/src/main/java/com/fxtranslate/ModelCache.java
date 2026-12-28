package com.fxtranslate;

import java.io.File;

/**
 * Manages a directory of downloaded models, laid out as one
 * {@code <src>-<trg>/} folder per language pair (see
 * {@link Translator#fromCache}).
 *
 * <p>{@link #download} and {@link #availablePairs} talk to Mozilla's model
 * catalog and only work when the library was built with the {@code net}
 * feature ({@link #hasNetwork()}). That hosting is provisioned for Firefox,
 * not third-party apps: for a shipped app, mirror the model files on your own
 * server, download them with your own HTTP client into this layout, and load
 * them with {@link Translator#fromCache} or {@link Translator#fromFiles}.
 *
 * <p>All methods do disk or network I/O: call them off the main thread.
 */
public final class ModelCache {
    static {
        NativeLibrary.load();
    }

    private ModelCache() {}

    /** The cached pairs, as {@code "<src>-<trg>"} names sorted alphabetically. */
    public static String[] listCached(File cacheDir) {
        return nativeListCached(Translator.requireNonNull(cacheDir, "cacheDir").getAbsolutePath());
    }

    /** Delete a cached pair such as {@code "en-uk"}. Returns false if it was not there. */
    public static boolean remove(File cacheDir, String pair) {
        return nativeRemove(Translator.requireNonNull(cacheDir, "cacheDir").getAbsolutePath(),
                Translator.requireNonNull(pair, "pair"));
    }

    /** Whether this build can download models ({@code net} feature). */
    public static boolean hasNetwork() {
        return nativeHasNetwork();
    }

    /**
     * Download and hash-verify the models needed for {@code src -> trg} into
     * {@code cacheDir}, both legs if the pair goes through a pivot language.
     * Files already cached are not downloaded again. Requires the INTERNET
     * permission.
     *
     * @return the pivot language if two models were needed, else null
     */
    public static String download(File cacheDir, String src, String trg) {
        return nativeDownload(Translator.requireNonNull(cacheDir, "cacheDir").getAbsolutePath(),
                Translator.requireNonNull(src, "src"), Translator.requireNonNull(trg, "trg"));
    }

    /** Pairs with a direct model in the remote catalog, as {@code "<src>-<trg>"}. */
    public static String[] availablePairs() {
        return nativeAvailablePairs();
    }

    private static native String[] nativeListCached(String cacheDir);

    private static native boolean nativeRemove(String cacheDir, String pair);

    private static native boolean nativeHasNetwork();

    private static native String nativeDownload(String cacheDir, String src, String trg);

    private static native String[] nativeAvailablePairs();
}
