package com.fxtranslate;

import java.lang.ref.PhantomReference;
import java.lang.ref.ReferenceQueue;
import java.util.Collections;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Frees a translator's native model when its {@link Translator} is garbage
 * collected without {@code close()}: the same mechanism as
 * {@code java.lang.ref.Cleaner}, which Android only has from API 33.
 *
 * <p>Each translator registers a phantom reference holding the translator's
 * native ID (never the translator itself, which would keep it alive). When
 * the GC finds the translator unreachable it enqueues the reference, and a
 * daemon thread frees the ID. Explicit {@code close()} and this cleanup share
 * one {@link AtomicLong}, so the native model is released exactly once
 * whichever comes first; a late or duplicate free is also harmless natively,
 * because unknown IDs are ignored.
 */
final class NativeCleaner {
    /** Frees a native ID. */
    interface Freer {
        void free(long id);
    }

    private static final ReferenceQueue<Object> QUEUE = new ReferenceQueue<>();
    /** Strong references to the phantom references, so they are not collected first. */
    private static final Set<Ref> PENDING = Collections.newSetFromMap(new ConcurrentHashMap<Ref, Boolean>());
    private static boolean started;

    private NativeCleaner() {}

    /** A registration: close it to free the native ID now. */
    static final class Ref extends PhantomReference<Object> {
        private final AtomicLong id;
        private final Freer freer;
        private final String what;

        private Ref(Object owner, long id, Freer freer, String what) {
            super(owner, QUEUE);
            this.id = new AtomicLong(id);
            this.freer = freer;
            this.what = what;
        }

        /** The native ID, or 0 once freed. */
        long id() {
            return id.get();
        }

        /** Free now (explicit close). Returns false if it was already freed. */
        boolean close() {
            return release(false);
        }

        private boolean release(boolean collected) {
            long h = id.getAndSet(0);
            PENDING.remove(this);
            clear();
            if (h == 0) return false;
            if (collected) {
                // Like StrictMode's "resource was acquired but never released".
                System.err.println("fxtranslate: a " + what + " was garbage collected without close(); "
                        + "its native memory was freed late. Call close() when done with it.");
            }
            freer.free(h);
            return true;
        }
    }

    /** Track {@code owner}; its native {@code id} is freed when it is collected. */
    static Ref register(Object owner, long id, Freer freer, String what) {
        startThread();
        Ref ref = new Ref(owner, id, freer, what);
        PENDING.add(ref);
        return ref;
    }

    private static synchronized void startThread() {
        if (started) return;
        Thread t = new Thread(NativeCleaner::run, "fxtranslate-cleaner");
        t.setDaemon(true);
        t.start();
        started = true;
    }

    private static void run() {
        while (true) {
            try {
                Ref ref = (Ref) QUEUE.remove();
                ref.release(true);
            } catch (InterruptedException e) {
                // Daemon thread: keep serving; the process exits without us.
            } catch (Throwable t) {
                // Never let one failure stop cleanup of everything else.
                System.err.println("fxtranslate: cleanup failed: " + t);
            }
        }
    }
}
