//! Translators handed to Java, behind opaque IDs instead of raw pointers.
//!
//! Java holds a `long` that is only a key into this table. A stale, doubled or
//! made-up key is rejected with an error, never dereferenced, so a bug in the
//! app (or in the Java wrapper) cannot cause a use-after-free or double free.
//! Lookups hand out an `Arc`, so a translation running on one thread keeps its
//! model alive even if another thread closes the translator meanwhile; the
//! model is freed when the last user is done with it.
//!
//! IDs count up from 1 and are never reused (an `i64` does not wrap in
//! practice), so a closed ID can never come to mean a different translator.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use crate::translator::Translator;

/// A translator that may be moved to, and dropped on, any thread.
pub struct Shared(Translator);

// SAFETY: the only part of `Translator` that is not `Send` is fxtranslate's
// `gemm::PreparedB` (feature `simd`), which owns a raw pointer to weights
// packed by the C++ shim. They are allocated with `aligned_alloc`/`new` and
// released in `gemmology_free_b` with `free`/`delete` plus a relaxed atomic
// counter update; none of that is tied to the allocating thread (no
// thread-locals, no thread affinity), so dropping it on another thread is
// sound. Shared access across threads is already allowed: `Translator: Sync`
// is checked at compile time in `translator.rs`, and below.
#[allow(unsafe_code)]
unsafe impl Send for Shared {}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Shared>();
    assert_send_sync::<Arc<Shared>>();
};

impl Shared {
    pub fn new(translator: Translator) -> Shared {
        Shared(translator)
    }
}

impl std::ops::Deref for Shared {
    type Target = Translator;

    fn deref(&self) -> &Translator {
        &self.0
    }
}

/// A key Java holds. Never 0, which Java uses for "closed".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(i64);

impl Handle {
    /// Wrap a raw value from Java. Validity is checked on lookup.
    pub fn from_raw(raw: i64) -> Handle {
        Handle(raw)
    }

    pub fn into_raw(self) -> i64 {
        self.0
    }
}

/// A table of shared values keyed by never-reused IDs. Generic so the logic
/// can be tested without a model; the JNI layer uses the [`TRANSLATORS`] one.
pub struct Registry<T> {
    next: AtomicI64,
    table: Mutex<HashMap<Handle, Arc<T>>>,
}

impl<T> Registry<T> {
    pub fn new() -> Registry<T> {
        Registry {
            next: AtomicI64::new(1),
            table: Mutex::new(HashMap::new()),
        }
    }

    fn table(&self) -> MutexGuard<'_, HashMap<Handle, Arc<T>>> {
        // The map has no invariant a panicking holder could break (each
        // operation is a single insert/get/remove), so recover from poisoning.
        self.table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Register a value and return the key for Java.
    pub fn insert(&self, value: T) -> Handle {
        let handle = Handle(self.next.fetch_add(1, Ordering::Relaxed));
        self.table().insert(handle, Arc::new(value));
        handle
    }

    /// The value behind `handle`, if it is open. The lock is held only for the
    /// lookup, never while the caller uses the value.
    pub fn get(&self, handle: Handle) -> Option<Arc<T>> {
        self.table().get(&handle).cloned()
    }

    /// Unregister `handle`. Returns false if it was unknown or already removed.
    /// The value is dropped now, or when the last outstanding `Arc` goes.
    pub fn remove(&self, handle: Handle) -> bool {
        // The guard is a temporary of this statement, so the lock is released
        // before `removed` (possibly a large model) is dropped.
        let removed = self.table().remove(&handle);
        removed.is_some()
    }

    /// Number of open entries, for leak checks.
    pub fn len(&self) -> usize {
        self.table().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Registry::new()
    }
}

/// The translators currently open in Java.
pub static TRANSLATORS: LazyLock<Registry<Shared>> = LazyLock::new(Registry::new);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_stale_handles_are_rejected() {
        let reg = Registry::new();
        for raw in [0, -1, 1, i64::MAX, i64::MIN] {
            assert!(reg.get(Handle::from_raw(raw)).is_none());
        }
        let h = reg.insert("model".to_string());
        assert_eq!(reg.get(h).as_deref().map(String::as_str), Some("model"));
        assert!(reg.remove(h));
        assert!(reg.get(h).is_none(), "use after close is rejected");
        assert!(!reg.remove(h), "double close is a no-op");
        assert!(reg.is_empty());
    }

    #[test]
    fn ids_are_never_reused_or_zero() {
        let reg = Registry::new();
        let a = reg.insert(1);
        reg.remove(a);
        let b = reg.insert(2);
        assert!(a.into_raw() > 0 && b.into_raw() > a.into_raw());
        assert!(reg.get(a).is_none());
    }

    #[test]
    fn in_flight_users_keep_the_value_alive() {
        struct DropFlag(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reg = Registry::new();
        let h = reg.insert(DropFlag(dropped.clone()));
        let in_flight = reg.get(h).unwrap(); // a translation holding the model
        assert!(reg.remove(h)); // close() from another thread
        assert!(!dropped.load(Ordering::SeqCst), "freed while in use");
        drop(in_flight);
        assert!(dropped.load(Ordering::SeqCst), "freed after last user");
    }

    #[test]
    fn concurrent_insert_get_remove() {
        let reg = Arc::new(Registry::new());
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let reg = reg.clone();
                std::thread::spawn(move || {
                    for i in 0..1000 {
                        let h = reg.insert(t * 1000 + i);
                        assert_eq!(*reg.get(h).unwrap(), t * 1000 + i);
                        assert!(reg.remove(h));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(reg.is_empty());
    }
}
