package com.fxtranslate;

import java.io.File;
import java.util.concurrent.locks.ReentrantReadWriteLock;

/**
 * An on-device translation model for one language pair, backed by the
 * fxtranslate engine (Firefox Translations models).
 *
 * <p>Loading and translating are CPU-bound and can take from milliseconds to
 * seconds: call them from a background thread, never the main thread. A
 * translator is thread-safe; several threads may translate at once. Call
 * {@link #close()} to free the native memory when done (or use
 * try-with-resources / Kotlin {@code use}).
 *
 * <pre>{@code
 * File models = new File(context.getFilesDir(), "models");
 * try (Translator t = Translator.fromCache(models, "en", "uk")) {
 *     String out = t.translateLong("The weather is nice today. Let's go outside.");
 * }
 * }</pre>
 */
public final class Translator implements AutoCloseable {
    static {
        NativeLibrary.load();
    }

    /** Settings applied when building a translator. */
    public static final class Options {
        boolean useShortlist = true;
        int threads = 1;

        /**
         * Use the pair's lexical shortlist when one is provided (default on):
         * faster decoding, the same setup Firefox uses.
         */
        public Options useShortlist(boolean use) {
            this.useShortlist = use;
            return this;
        }

        /**
         * Worker threads for {@link #translateBatch} (0 = one per core). Only
         * takes effect when the library was built with the {@code threads} feature.
         */
        public Options threads(int threads) {
            if (threads < 0) throw new IllegalArgumentException("threads < 0");
            this.threads = threads;
            return this;
        }
    }

    private final ReentrantReadWriteLock lock = new ReentrantReadWriteLock();
    private long handle;

    private Translator(long handle) {
        this.handle = handle;
    }

    // ---- loading ---------------------------------------------------------------

    /**
     * Load a model from files on disk (memory-mapped, so it stays light on RAM).
     * For pairs with a shared vocabulary pass the same file for both vocabs.
     *
     * @param shortlistPath the {@code lex.*.s2t.bin} shortlist, or null if none
     */
    public static Translator fromFiles(String modelPath, String srcVocabPath, String trgVocabPath,
                                       String shortlistPath, Options options) {
        Options o = options != null ? options : new Options();
        return new Translator(nativeLoadFiles(requireNonNull(modelPath, "modelPath"),
                requireNonNull(srcVocabPath, "srcVocabPath"), requireNonNull(trgVocabPath, "trgVocabPath"),
                shortlistPath, o.useShortlist, o.threads));
    }

    public static Translator fromFiles(String modelPath, String srcVocabPath, String trgVocabPath,
                                       String shortlistPath) {
        return fromFiles(modelPath, srcVocabPath, trgVocabPath, shortlistPath, null);
    }

    /**
     * Load a model from memory, e.g. bytes read from APK assets. The data is
     * copied into the engine, so the arrays may be dropped afterwards.
     *
     * @param shortlist the shortlist bytes, or null if none
     */
    public static Translator fromBytes(byte[] model, byte[] srcVocab, byte[] trgVocab, byte[] shortlist,
                                       Options options) {
        Options o = options != null ? options : new Options();
        return new Translator(nativeLoadBytes(requireNonNull(model, "model"), requireNonNull(srcVocab, "srcVocab"),
                requireNonNull(trgVocab, "trgVocab"), shortlist, o.useShortlist, o.threads));
    }

    public static Translator fromBytes(byte[] model, byte[] srcVocab, byte[] trgVocab, byte[] shortlist) {
        return fromBytes(model, srcVocab, trgVocab, shortlist, null);
    }

    /**
     * Load {@code src -> trg} from a model cache directory, with no network
     * access. The directory holds one {@code <src>-<trg>/} folder per pair
     * containing {@code model.*}, {@code vocab.*} (or {@code srcvocab.*} and
     * {@code trgvocab.*}) and optionally {@code lex.*} files, the layout
     * {@link ModelCache#download} produces. If there is no direct model but both
     * {@code src -> en} and {@code en -> trg} are cached, the two are chained.
     *
     * @param src BCP-47 language code, e.g. "en", "uk", "zh"
     */
    public static Translator fromCache(File cacheDir, String src, String trg, Options options) {
        Options o = options != null ? options : new Options();
        return new Translator(nativeLoadCached(requireNonNull(cacheDir, "cacheDir").getAbsolutePath(),
                requireNonNull(src, "src"), requireNonNull(trg, "trg"), o.useShortlist, o.threads));
    }

    public static Translator fromCache(File cacheDir, String src, String trg) {
        return fromCache(cacheDir, src, trg, null);
    }

    // ---- translating -------------------------------------------------------------

    /**
     * Translate one sentence. Text longer than the model's context window
     * (~128 tokens) is truncated: use {@link #translateLong} for paragraphs.
     */
    public String translate(String text) {
        requireNonNull(text, "text");
        lock.readLock().lock();
        try {
            return nativeTranslate(liveHandle(), text);
        } finally {
            lock.readLock().unlock();
        }
    }

    /**
     * Translate text of any length: it is split into sentences, each translated,
     * and the original whitespace and line breaks between them are kept.
     */
    public String translateLong(String text) {
        requireNonNull(text, "text");
        lock.readLock().lock();
        try {
            return nativeTranslateLong(liveHandle(), text);
        } finally {
            lock.readLock().unlock();
        }
    }

    /**
     * Translate independent sentences in one batched pass, faster than calling
     * {@link #translate} for each. Like {@code translate}, each item should be
     * a single sentence. Returns one translation per input, in order.
     */
    public String[] translateBatch(String[] texts) {
        requireNonNull(texts, "texts");
        for (String t : texts) requireNonNull(t, "texts element");
        lock.readLock().lock();
        try {
            return nativeTranslateBatch(liveHandle(), texts);
        } finally {
            lock.readLock().unlock();
        }
    }

    /** The intermediate language when this translator chains two models, else null. */
    public String pivot() {
        lock.readLock().lock();
        try {
            return nativePivot(liveHandle());
        } finally {
            lock.readLock().unlock();
        }
    }

    /** Frees the native model. Waits for in-flight translations; safe to call twice. */
    @Override
    public void close() {
        lock.writeLock().lock();
        try {
            if (handle != 0) {
                nativeFree(handle);
                handle = 0;
            }
        } finally {
            lock.writeLock().unlock();
        }
    }

    /**
     * Which matrix-multiply kernel the loaded native library uses: "i8mm+neon64"
     * for the SIMD build, "scalar" for the portable one.
     */
    public static String backend() {
        return nativeBackend();
    }

    /** The native library file that was loaded: "fxtranslate_jni" or "fxtranslate_jni_i8mm". */
    public static String nativeLibrary() {
        return NativeLibrary.variant();
    }

    private long liveHandle() {
        if (handle == 0) throw new IllegalStateException("Translator is closed");
        return handle;
    }

    static <T> T requireNonNull(T value, String name) {
        if (value == null) throw new NullPointerException(name + " is null");
        return value;
    }

    private static native long nativeLoadFiles(String model, String srcVocab, String trgVocab, String shortlist,
                                               boolean useShortlist, int threads);

    private static native long nativeLoadBytes(byte[] model, byte[] srcVocab, byte[] trgVocab, byte[] shortlist,
                                               boolean useShortlist, int threads);

    private static native long nativeLoadCached(String cacheDir, String src, String trg,
                                                boolean useShortlist, int threads);

    private static native void nativeFree(long handle);

    private static native String nativeTranslate(long handle, String text);

    private static native String nativeTranslateLong(long handle, String text);

    private static native String[] nativeTranslateBatch(long handle, String[] texts);

    private static native String nativePivot(long handle);

    private static native String nativeBackend();
}
