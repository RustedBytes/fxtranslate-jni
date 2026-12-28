// Minimal host stand-in for the Android class, for scripts/jvm-test.sh only.
package android.content;
public abstract class Context {
    public abstract java.io.File getFilesDir();
    public abstract android.content.res.AssetManager getAssets();
}
