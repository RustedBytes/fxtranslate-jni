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
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.regex.Pattern;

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
 *
 * <p>Every file is checked against the SHA-256 in the bundled index while it
 * is copied, and only a verified copy is moved into place, so the engine never
 * memory-maps a truncated or corrupted model. Index paths must be plain
 * {@code <pair>/<file>} names and must resolve inside the target directory.
 */
public final class ModelAssets {
    /** Asset folder written by scripts/fetch-models.sh. */
    public static final String ASSET_DIR = "fxtranslate-models";
    private static final String INDEX = "fxtranslate-index.txt";
    /** Copy of the index of what is installed. A dot-name, so the model cache ignores it. */
    private static final String INSTALLED_INDEX = ".fxtranslate-installed";
    /** {@code <pair>/<file>}: no dot-names, no separators beyond the one, no "..". */
    private static final Pattern INDEX_PATH =
            Pattern.compile("[A-Za-z][A-Za-z0-9_-]{2,32}/[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}");
    private static final Pattern SHA256 = Pattern.compile("[0-9a-f]{64}");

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
        String root = targetDir.getCanonicalPath() + File.separator;
        for (Entry e : bundled.values()) {
            File dest = new File(targetDir, e.path);
            if (!dest.getCanonicalPath().startsWith(root)) {
                throw new IOException("model index path escapes " + targetDir + ": " + e.path);
            }
            Entry have = installed.get(e.path);
            boolean upToDate = dest.isFile() && dest.length() == e.size
                    && have != null && have.sha256.equals(e.sha256);
            if (upToDate) continue;
            copy(assets, assetDir + "/" + e.path, dest, e.size, e.sha256, buffer);
            changed = true;
        }
        if (changed || !installedIndex.isFile()) {
            // Written last: if the copy is interrupted, the next call resumes it.
            copy(assets, assetDir + "/" + INDEX, installedIndex, -1, null, buffer);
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

    /**
     * Copy through a temp file, verify size and hash, then rename into place.
     * A crash or a corrupt asset never leaves a bad file under the final name,
     * and a model the engine already has mapped is replaced, never rewritten in
     * place (rewriting a mapped file would crash the app with SIGBUS).
     */
    private static void copy(AssetManager assets, String asset, File dest, long expectedSize,
                             String expectedSha256, byte[] buffer) throws IOException {
        File dir = dest.getParentFile();
        if (dir != null && !dir.isDirectory() && !dir.mkdirs()) {
            throw new IOException("cannot create " + dir);
        }
        File tmp = new File(dir, "." + dest.getName() + ".tmp");
        MessageDigest sha = sha256();
        long written = 0;
        try (InputStream in = assets.open(asset, AssetManager.ACCESS_STREAMING);
             FileOutputStream out = new FileOutputStream(tmp)) {
            int n;
            while ((n = in.read(buffer)) > 0) {
                out.write(buffer, 0, n);
                sha.update(buffer, 0, n);
                written += n;
            }
            out.getFD().sync();
        } catch (IOException e) {
            tmp.delete();
            throw e;
        }
        if (expectedSize >= 0 && written != expectedSize) {
            tmp.delete();
            throw new IOException(asset + ": copied " + written + " bytes, expected " + expectedSize);
        }
        if (expectedSha256 != null) {
            String got = hex(sha.digest());
            if (!got.equals(expectedSha256)) {
                tmp.delete();
                throw new IOException(asset + ": SHA-256 " + got + ", expected " + expectedSha256);
            }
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
                line = line.trim();
                if (line.isEmpty()) continue;
                String[] parts = line.split(" ");
                if (parts.length != 3 || !INDEX_PATH.matcher(parts[0]).matches()
                        || !SHA256.matcher(parts[2]).matches()) {
                    throw new IOException("bad line in model index: " + line);
                }
                long size;
                try {
                    size = Long.parseLong(parts[1]);
                } catch (NumberFormatException e) {
                    throw new IOException("bad size in model index: " + line);
                }
                if (size < 0) throw new IOException("bad size in model index: " + line);
                entries.put(parts[0], new Entry(parts[0], size, parts[2]));
            }
        }
        return entries;
    }

    private static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError("SHA-256 is always available on Android", e);
        }
    }

    private static String hex(byte[] bytes) {
        char[] digits = "0123456789abcdef".toCharArray();
        char[] out = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            out[2 * i] = digits[(bytes[i] >> 4) & 0xf];
            out[2 * i + 1] = digits[bytes[i] & 0xf];
        }
        return new String(out);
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
