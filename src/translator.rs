//! Plain-Rust layer between the JNI entry points and `fxtranslate`: loading
//! engines from files, bytes or the model cache, and translating through a
//! direct pair or a two-model pivot. Kept free of JNI types so it can be tested
//! on the host with `cargo test`.

use std::path::{Path, PathBuf};

use fxtranslate::cache::{Cache, ModelFiles};
use fxtranslate::engine::{Engine, Translation};
use fxtranslate::route::PREFERRED_HUB;

/// How an engine is built.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Attach the pair's lexical shortlist when one is available. It restricts
    /// the output vocabulary per sentence: faster decoding, and the same setup
    /// Firefox uses.
    pub shortlist: bool,
    /// Worker threads for batch translation (feature `threads`): 0 = one per
    /// core, 1 = serial. Ignored when the feature is off.
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            shortlist: true,
            threads: 1,
        }
    }
}

/// A loaded translator: one engine, or two chained through a pivot language.
pub struct Translator {
    inner: Translation,
}

// `Engine` holds only immutable state after load (per-call scratch is
// thread-local), so concurrent `&self` translations are sound; the Java wrapper
// serializes `close()` against in-flight calls with a read/write lock.
const _: fn() = || {
    fn assert_sync<T: Sync>() {}
    assert_sync::<Translator>();
};

impl Translator {
    pub fn direct(engine: Engine) -> Translator {
        Translator {
            inner: Translation::Direct(engine),
        }
    }

    /// Load a model from files on disk. The weights are memory-mapped, which keeps
    /// resident memory low on phones.
    pub fn from_files(files: &ModelFiles, opts: Options) -> Result<Translator, String> {
        Ok(Translator::direct(load_engine(files, opts)?))
    }

    /// Load a model from in-memory bytes (e.g. read from APK assets).
    pub fn from_bytes(
        model: &[u8],
        src_vocab: &[u8],
        trg_vocab: &[u8],
        shortlist: Option<&[u8]>,
        opts: Options,
    ) -> Result<Translator, String> {
        let mut engine = Engine::from_bytes(model, src_vocab, trg_vocab)?;
        if let Some(lex) = shortlist.filter(|_| opts.shortlist) {
            engine = engine.with_shortlist_bytes(lex);
        }
        Ok(Translator::direct(with_threads(engine, opts)))
    }

    /// Load `src`→`trg` from a model cache directory, with no network: a direct
    /// pair if cached, else a pivot through English when both legs are cached.
    pub fn from_cache(
        root: &Path,
        src: &str,
        trg: &str,
        opts: Options,
    ) -> Result<Translator, String> {
        let cache = Cache::with_root(root);
        if let Some(files) = cache.cached_model(src, trg) {
            return Translator::from_files(&files, opts);
        }
        let hub = PREFERRED_HUB;
        if src != hub
            && trg != hub
            && let (Some(leg1), Some(leg2)) =
                (cache.cached_model(src, hub), cache.cached_model(hub, trg))
        {
            return Ok(Translator {
                inner: Translation::Pivot {
                    pivot: hub.to_string(),
                    first: load_engine(&leg1, opts)?,
                    second: load_engine(&leg2, opts)?,
                },
            });
        }
        Err(format!(
            "no cached model for {src}->{trg} in {} (and no {src}->{hub} + {hub}->{trg} pivot)",
            root.display()
        ))
    }

    /// Translate one sentence (or short text) as a single unit. Input longer than
    /// the model's context window gets truncated; use [`translate_long`] for
    /// paragraphs.
    ///
    /// [`translate_long`]: Translator::translate_long
    pub fn translate(&self, text: &str) -> String {
        self.inner.translate(text)
    }

    /// Split into sentences, translate each, and reassemble, keeping the original
    /// whitespace between sentences.
    pub fn translate_long(&self, text: &str) -> String {
        self.inner.translate_long(text)
    }

    /// Translate several independent sentences in one batched pass, which is
    /// faster than calling `translate` in a loop.
    pub fn translate_batch(&self, texts: &[&str]) -> Vec<String> {
        match &self.inner {
            Translation::Direct(engine) => engine.translate_batch(texts),
            Translation::Pivot { first, second, .. } => {
                let mid = first.translate_batch(texts);
                let mid: Vec<&str> = mid.iter().map(String::as_str).collect();
                second.translate_batch(&mid)
            }
        }
    }

    /// The pivot language when this translator chains two models.
    pub fn pivot(&self) -> Option<&str> {
        self.inner.pivot()
    }
}

/// Build one engine from verified model files.
fn load_engine(files: &ModelFiles, opts: Options) -> Result<Engine, String> {
    let mut engine = Engine::load_mmapped(&files.model, &files.src_vocab, &files.trg_vocab)?;
    if opts.shortlist
        && let Some(lex) = &files.lex
    {
        let bytes = std::fs::read(lex)
            .map_err(|e| format!("cannot read shortlist {}: {e}", lex.display()))?;
        engine = engine.with_shortlist_bytes(&bytes);
    }
    Ok(with_threads(engine, opts))
}

#[cfg(feature = "threads")]
fn with_threads(engine: Engine, opts: Options) -> Engine {
    engine.with_threads(opts.threads)
}

#[cfg(not(feature = "threads"))]
fn with_threads(engine: Engine, _opts: Options) -> Engine {
    engine
}

/// Model files given explicitly by path. For shared-vocab pairs pass the same
/// path for both vocabularies.
pub fn model_files(model: &str, src_vocab: &str, trg_vocab: &str, lex: Option<&str>) -> ModelFiles {
    ModelFiles {
        model: PathBuf::from(model),
        src_vocab: PathBuf::from(src_vocab),
        trg_vocab: PathBuf::from(trg_vocab),
        lex: lex.map(PathBuf::from),
    }
}

/// The `<src>-<trg>` pairs present in a cache directory.
pub fn cached_pairs(root: &Path) -> Result<Vec<String>, String> {
    Ok(Cache::with_root(root)
        .list_cached()?
        .into_iter()
        .map(|p| p.name)
        .collect())
}

/// Delete a cached `<src>-<trg>` pair. Returns whether it existed.
pub fn remove_pair(root: &Path, name: &str) -> Result<bool, String> {
    Cache::with_root(root).remove_pair(name)
}

/// The SIMD kernel compiled into this library: "i8mm+neon64", "avx2" or "scalar".
pub fn backend() -> &'static str {
    #[cfg(feature = "simd")]
    {
        fxtranslate::gemm::backend()
    }
    #[cfg(not(feature = "simd"))]
    {
        "scalar"
    }
}

/// Network model management (feature `net`), against Mozilla's Remote Settings.
#[cfg(feature = "net")]
pub mod net {
    use std::path::Path;

    use fxtranslate::cache::Cache;
    use fxtranslate::fetch::NetworkFetch;
    use fxtranslate::loader::ensure_route_files;
    use fxtranslate::remote::{fetch_records, pairs};
    use fxtranslate::route::Route;

    /// Download and hash-verify every model `src`→`trg` needs (both legs of a
    /// pivot) into `root`; a no-op for files already cached. Returns the pivot
    /// language, if any.
    pub fn download(root: &Path, src: &str, trg: &str) -> Result<Option<String>, String> {
        let (route, _files) =
            ensure_route_files(&NetworkFetch::new(), &Cache::with_root(root), src, trg)?;
        Ok(match route {
            Route::Direct { .. } => None,
            Route::Pivot { pivot, .. } => Some(pivot),
        })
    }

    /// The directly available `<src>-<trg>` pairs in the remote catalog.
    pub fn available_pairs() -> Result<Vec<String>, String> {
        let records = fetch_records(&NetworkFetch::new())?;
        Ok(pairs(&records)
            .into_iter()
            .map(|(s, t)| format!("{s}-{t}"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cache_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join("fxtranslate-jni-test-missing");
        let err = Translator::from_cache(&dir, "de", "fr", Options::default())
            .err()
            .unwrap();
        assert!(err.contains("no cached model"), "{err}");
        assert!(cached_pairs(&dir).unwrap().is_empty());
    }

    #[test]
    fn missing_files_is_an_error() {
        let files = model_files(
            "/nonexistent/model.bin",
            "/nonexistent/v.spm",
            "/nonexistent/v.spm",
            None,
        );
        assert!(Translator::from_files(&files, Options::default()).is_err());
    }

    #[test]
    fn backend_is_reported() {
        assert!(!backend().is_empty());
    }
}
