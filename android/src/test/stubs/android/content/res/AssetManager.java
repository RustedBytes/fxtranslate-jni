// Minimal host stand-in for the Android class, for scripts/jvm-test.sh only.
package android.content.res;
/** Host stub: serves assets from a directory. */
public class AssetManager {
    public static final int ACCESS_STREAMING = 2;
    private final java.io.File root;
    public AssetManager(java.io.File root) { this.root = root; }
    public java.io.InputStream open(String name) throws java.io.IOException { return open(name, ACCESS_STREAMING); }
    public java.io.InputStream open(String name, int mode) throws java.io.IOException {
        return new java.io.FileInputStream(new java.io.File(root, name));
    }
}
