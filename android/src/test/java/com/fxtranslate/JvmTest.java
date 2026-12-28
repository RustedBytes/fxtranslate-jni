package com.fxtranslate;

// Runs the Java wrappers against the real native library on a desktop JVM:
// translation, argument validation, lifecycle, close-under-concurrency,
// garbage-collection cleanup, and ModelAssets install/verification.
// Run with scripts/jvm-test.sh.

import java.io.File;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

public class JvmTest {
    static int failures = 0;
    static void check(boolean ok, String what) {
        System.out.println((ok ? "  ok   " : "  FAIL ") + what);
        if (!ok) failures++;
    }
    interface Body { void run() throws Exception; }
    static void expect(Class<? extends Throwable> type, String what, Body body) {
        try { body.run(); check(false, what + " (no exception)"); }
        catch (Throwable t) { check(type.isInstance(t), what + " -> " + t.getClass().getSimpleName() + ": " + t.getMessage()); }
    }

    public static void main(String[] args) throws Exception {
        File models = new File(args[0]);       // has en-es and de-en
        File assetsRoot = new File(args[1]);   // contains fxtranslate-models/ (same models)
        File work = new File(args[2]);

        System.out.println("library: " + Translator.nativeLibrary() + ", backend: " + Translator.backend());

        System.out.println("translate");
        try (Translator t = Translator.fromCache(models, "en", "es")) {
            check(t.translate("The weather is nice today.").equals("El clima es agradable hoy."), "translate");
            check(t.translateLong("Good morning.\n\nThank you.").contains("\n\n"), "translateLong keeps breaks");
            check(t.translateBatch(new String[]{"Hello.", "Thank you very much."}).length == 2, "translateBatch");
            check(t.translateBatch(new String[0]).length == 0, "empty batch");
            check(t.pivot() == null, "direct pair has no pivot");
        }
        try (Translator t = Translator.fromCache(models, "de", "es")) {
            check("en".equals(t.pivot()), "de->es pivots via en: " + t.translate("Guten Morgen."));
        }

        System.out.println("argument validation");
        expect(IllegalArgumentException.class, "path traversal lang code", () -> Translator.fromCache(models, "../../etc", "es"));
        expect(IllegalArgumentException.class, "bad pair name", () -> ModelCache.remove(models, "../en-es"));
        expect(IllegalArgumentException.class, "negative threads", () -> new Translator.Options().threads(-1));
        expect(NullPointerException.class, "null text", () -> { try (Translator t = Translator.fromCache(models, "en", "es")) { t.translate(null); } });
        expect(NullPointerException.class, "null batch element", () -> { try (Translator t = Translator.fromCache(models, "en", "es")) { t.translateBatch(new String[]{"a", null}); } });
        expect(TranslatorException.class, "missing model", () -> Translator.fromCache(models, "fr", "it"));
        expect(TranslatorException.class, "garbage model bytes", () -> Translator.fromBytes(new byte[]{1, 2, 3}, new byte[]{4}, new byte[]{4}, null));
        check(Arrays.asList(ModelCache.listCached(models)).contains("en-es"), "listCached");

        System.out.println("lifecycle");
        Translator t = Translator.fromCache(models, "en", "es");
        check(Translator.openCount() == 1, "openCount == 1 while open");
        t.close();
        check(t.isClosed(), "isClosed after close");
        t.close();
        check(true, "second close is a no-op");
        expect(IllegalStateException.class, "translate after close", () -> t.translate("Hello."));
        check(Translator.openCount() == 0, "openCount == 0 after close");

        System.out.println("close while other threads translate");
        Translator shared = Translator.fromCache(models, "en", "es");
        ExecutorService pool = Executors.newFixedThreadPool(4);
        AtomicInteger done = new AtomicInteger(), rejected = new AtomicInteger(), other = new AtomicInteger();
        List<Future<?>> fs = new ArrayList<>();
        for (int i = 0; i < 40; i++) fs.add(pool.submit(() -> {
            try { shared.translateLong("The weather is nice today. We will go to the park."); done.incrementAndGet(); }
            catch (IllegalStateException e) { rejected.incrementAndGet(); }
            catch (Throwable e) { other.incrementAndGet(); e.printStackTrace(); }
        }));
        Thread.sleep(50);
        shared.close();
        for (Future<?> f : fs) f.get();
        pool.shutdown();
        check(other.get() == 0 && done.get() + rejected.get() == 40,
              "every call finished or got IllegalStateException (done=" + done + ", rejected=" + rejected + ")");
        check(Translator.openCount() == 0, "model freed after last in-flight call");

        System.out.println("garbage collection frees unclosed translators");
        for (int i = 0; i < 3; i++) leak(models);
        check(Translator.openCount() == 3, "3 leaked translators open");
        long deadline = System.currentTimeMillis() + 10_000;
        while (Translator.openCount() > 0 && System.currentTimeMillis() < deadline) {
            System.gc();
            Thread.sleep(50);
        }
        check(Translator.openCount() == 0, "all freed by the cleaner after GC");

        System.out.println("model assets");
        File target = new File(work, "installed");
        android.content.Context ctx = context(assetsRoot, work);
        ModelAssets.install(ctx, ModelAssets.ASSET_DIR, target);
        check(new File(target, "en-es/vocab.enes.spm").isFile(), "installed files");
        try (Translator ti = Translator.fromCache(target, "de", "es")) {
            check(!ti.translate("Danke.").isEmpty(), "translate from installed models");
        }
        long before = new File(target, "en-es/model.enes.intgemm.alphas.bin").lastModified();
        Thread.sleep(1100);
        ModelAssets.install(ctx, ModelAssets.ASSET_DIR, target);
        check(new File(target, "en-es/model.enes.intgemm.alphas.bin").lastModified() == before, "second install copies nothing");
        new File(target, "en-es/vocab.enes.spm").delete();
        ModelAssets.install(ctx, ModelAssets.ASSET_DIR, target);
        check(new File(target, "en-es/vocab.enes.spm").isFile(), "deleted file restored");

        // Tampered bundle: same size, different bytes.
        File evil = new File(work, "evil-assets");
        Path evilModels = evil.toPath().resolve(ModelAssets.ASSET_DIR);
        copyTree(new File(assetsRoot, ModelAssets.ASSET_DIR).toPath().toRealPath(), evilModels);
        Path vocab = evilModels.resolve("en-es/vocab.enes.spm");
        byte[] b = Files.readAllBytes(vocab); b[100] ^= 1; Files.write(vocab, b);
        File evilTarget = new File(work, "evil-installed");
        expect(java.io.IOException.class, "tampered file rejected", () -> ModelAssets.install(context(evil, work), ModelAssets.ASSET_DIR, evilTarget));
        check(!new File(evilTarget, "en-es/vocab.enes.spm").exists(), "tampered file not installed");

        // Index with a path traversal entry.
        Path idx = evilModels.resolve("fxtranslate-index.txt");
        Files.write(idx, ("../../escape/x.bin 1 " + "0".repeat(64) + "\n").getBytes());
        expect(java.io.IOException.class, "traversal in index rejected", () -> ModelAssets.install(context(evil, work), ModelAssets.ASSET_DIR, new File(work, "t2")));

        System.out.println(failures == 0 ? "ALL PASSED" : failures + " FAILED");
        System.exit(failures == 0 ? 0 : 1);
    }

    static void leak(File models) { Translator.fromCache(models, "en", "es"); }

    static android.content.Context context(File assets, File files) {
        return new android.content.Context() {
            public File getFilesDir() { return files; }
            public android.content.res.AssetManager getAssets() { return new android.content.res.AssetManager(assets); }
        };
    }

    static void copyTree(Path from, Path to) throws java.io.IOException {
        try (java.util.stream.Stream<Path> s = Files.walk(from)) {
            for (Path p : (Iterable<Path>) s::iterator) {
                Path d = to.resolve(from.relativize(p).toString());
                if (Files.isDirectory(p)) Files.createDirectories(d); else Files.copy(p, d);
            }
        }
    }
}
