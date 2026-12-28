package com.fxtranslate;

import android.content.Context;
import android.content.res.AssetManager;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Installs models bundled in the APK ({@code assets/fxtranslate-models/}, made
 * by {@code scripts/fetch-models.sh}) into app storage, where the engine can
 * memory-map them.
 *
 * <pre>{@code
 * // off the main thread, e.g. at app start or before first use:
 * File models = ModelAssets.install(context);
 * Translator t = Translator.fromCache(models, "en", "uk");
 * }</pre>
 *
 * <p>The first call copies the files (about 36 MB per pair); later calls only
 * compare against the bundled index and return at once. After an app update
 * that changes the bundled models, only the changed files are copied again.
 * Bundled files that were deleted are restored. Pairs downloaded at runtime
 * into the same directory are left untouched.
 */
public final class ModelAssets {
    /** Asset folder written by scripts/fetch-models.sh. */
    public static final String ASSET_DIR = "fxtranslate-models";
    private static final String INDEX = "fxtranslate-index.txt";
    /** Copy of the index of what is installed. A dot-name, so the model cache ignores it. */
    private static final String INSTALLED_INDEX = ".fxtranslate-installed";

    private ModelAssets() {}

    /** Install into {@code <filesDir>/fxtranslate-models} and return that directory. */
    public static File install(Context context) throws IOException {
        File target = new File(context.getFilesDir(), ASSET_DIR);
        install(context, ASSET_DIR, target);
        return target;
    }

    /**
     * Copy the models under {@code assetDir} into {@code targetDir}, skipping
     * files already installed. Safe to call on every start, and from several
     * threads (calls are serialized).
     */
    public static synchronized void install(Context context, String assetDir, File targetDir) throws IOException {
        AssetManager assets = context.getAssets();
        Map<String, Entry> bundled;
        try {
            bundled = readIndex(assets.open(assetDir + "/" + INDEX));
        } catch (FileNotFoundException e) {
            throw new FileNotFoundException("no " + assetDir + "/" + INDEX
                    + " in assets; run scripts/fetch-models.sh");
        }
        File installedIndex = new File(targetDir, INSTALLED_INDEX);
        Map<String, Entry> installed = installedIndex.isFile()
                ? readIndex(new FileInputStream(installedIndex))
                : new LinkedHashMap<String, Entry>();

        boolean changed = false;
        byte[] buffer = new byte[256 * 1024];
        for (Entry e : bundled.values()) {
            File dest = new File(targetDir, e.path);
            Entry have = installed.get(e.path);
            boolean upToDate = dest.isFile() && dest.length() == e.size
                    && have != null && have.sha256.equals(e.sha256);
            if (upToDate) continue;
            copy(assets, assetDir + "/" + e.path, dest, e.size, buffer);
            changed = true;
        }
        if (changed || !installedIndex.isFile()) {
            // Written last: if the copy is interrupted, the next call resumes it.
            copy(assets, assetDir + "/" + INDEX, installedIndex, -1, buffer);
        }
    }

    /** The {@code <src>-<trg>} pairs bundled in the APK. */
    public static String[] bundledPairs(Context context) throws IOException {
        Map<String, Boolean> pairs = new LinkedHashMap<>();
        for (Entry e : readIndex(context.getAssets().open(ASSET_DIR + "/" + INDEX)).values()) {
            pairs.put(e.path.substring(0, e.path.indexOf('/')), true);
        }
        return pairs.keySet().toArray(new String[0]);
    }

    /** Copy through a temp file and rename, so a crash never leaves a truncated model. */
    private static void copy(AssetManager assets, String asset, File dest, long expectedSize, byte[] buffer)
            throws IOException {
        File dir = dest.getParentFile();
        if (dir != null && !dir.isDirectory() && !dir.mkdirs()) {
            throw new IOException("cannot create " + dir);
        }
        File tmp = new File(dir, "." + dest.getName() + ".tmp");
        long written = 0;
        try (InputStream in = assets.open(asset, AssetManager.ACCESS_STREAMING);
             OutputStream out = new FileOutputStream(tmp)) {
            int n;
            while ((n = in.read(buffer)) > 0) {
                out.write(buffer, 0, n);
                written += n;
            }
        }
        if (expectedSize >= 0 && written != expectedSize) {
            tmp.delete();
            throw new IOException(asset + ": copied " + written + " bytes, expected " + expectedSize);
        }
        if (!tmp.renameTo(dest)) {
            tmp.delete();
            throw new IOException("cannot move " + tmp + " to " + dest);
        }
    }

    private static Map<String, Entry> readIndex(InputStream stream) throws IOException {
        Map<String, Entry> entries = new LinkedHashMap<>();
        try (BufferedReader r = new BufferedReader(new InputStreamReader(stream, StandardCharsets.UTF_8))) {
            String line;
            while ((line = r.readLine()) != null) {
                String[] parts = line.trim().split(" ");
                if (parts.length != 3) continue;
                if (parts[0].contains("..") || parts[0].startsWith("/")) {
                    throw new IOException("bad path in model index: " + parts[0]);
                }
                entries.put(parts[0], new Entry(parts[0], Long.parseLong(parts[1]), parts[2]));
            }
        }
        return entries;
    }

    private static final class Entry {
        final String path;
        final long size;
        final String sha256;

        Entry(String path, long size, String sha256) {
            this.path = path;
            this.size = size;
            this.sha256 = sha256;
        }
    }
}
