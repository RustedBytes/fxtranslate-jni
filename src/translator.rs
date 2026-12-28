//! Plain-Rust layer between the JNI entry points and `fxtranslate`: loading
//! engines from files, bytes or the model cache, and translating through a
//! direct pair or a two-model pivot. Kept free of JNI types so it can be tested
//! on the host with `cargo test`.
//!
//! Values that end up in file paths (language codes, pair names) are parsed
//! into [`LangCode`] and [`PairName`] first, so a code like `../../x` can never
//! make the cache read, write or delete outside its directory.

#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};

use fxtranslate::cache::{Cache, ModelFiles};
use fxtranslate::engine::{Engine, Translation};
use fxtranslate::route::PREFERRED_HUB;

/// Why a call failed. Mapped to a matching Java exception by the JNI layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The caller passed a value that can never work (bad language code,
    /// negative thread count, ...): `IllegalArgumentException`.
    InvalidArgument(String),
    /// Loading or translating failed (missing or corrupt model, I/O, network):
    /// `TranslatorException`.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidArgument(m) | Error::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::Failed(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Characters allowed in language codes and pair names: never `.`, `/`, `\`
/// or NUL, so these values are always a single plain path component.
fn is_code_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// A language code such as `en`, `uk` or `zh-Hant`: an ASCII letter followed by
/// letters, digits, `_` or `-`, at most 16 characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LangCode(String);

impl LangCode {
    pub fn parse(code: &str) -> Result<LangCode> {
        let ok = (2..=16).contains(&code.len())
            && code.starts_with(|c: char| c.is_ascii_alphabetic())
            && code.chars().all(is_code_char)
            && !code.ends_with('-');
        if ok {
            Ok(LangCode(code.to_string()))
        } else {
            Err(Error::InvalidArgument(format!(
                "invalid language code {code:?}: expected e.g. \"en\" or \"zh-Hant\""
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LangCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A cached pair's directory name, `<src>-<trg>` such as `en-uk`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PairName(String);

impl PairName {
    pub fn parse(name: &str) -> Result<PairName> {
        let ok = (5..=33).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.chars().all(is_code_char)
            && name.contains('-');
        if ok {
            Ok(PairName(name.to_string()))
        } else {
            Err(Error::InvalidArgument(format!(
                "invalid pair name {name:?}: expected e.g. \"en-uk\""
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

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

/// Upper bound on worker threads: far above any phone's core count, low enough
/// that a garbage value can't make the engine try to spawn millions.
pub const MAX_THREADS: usize = 256;

impl Options {
    /// Options from untrusted (JNI) values.
    pub fn new(shortlist: bool, threads: i64) -> Result<Options> {
        match usize::try_from(threads) {
            Ok(t) if t <= MAX_THREADS => Ok(Options {
                shortlist,
                threads: t,
            }),
            _ => Err(Error::InvalidArgument(format!(
                "threads must be in 0..={MAX_THREADS}, got {threads}"
            ))),
        }
    }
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
// thread-local), so concurrent `&self` translations are sound. Checked here so
// a future fxtranslate release that breaks this fails to compile.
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
    pub fn from_files(files: &ModelFiles, opts: Options) -> Result<Translator> {
        Ok(Translator::direct(load_engine(files, opts)?))
    }

    /// Load a model from in-memory bytes (e.g. read from APK assets).
    pub fn from_bytes(
        model: &[u8],
        src_vocab: &[u8],
        trg_vocab: &[u8],
        shortlist: Option<&[u8]>,
        opts: Options,
    ) -> Result<Translator> {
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
        src: &LangCode,
        trg: &LangCode,
        opts: Options,
    ) -> Result<Translator> {
        let (src, trg) = (src.as_str(), trg.as_str());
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
        Err(Error::Failed(format!(
            "no cached model for {src}->{trg} in {} (and no {src}->{hub} + {hub}->{trg} pivot)",
            root.display()
        )))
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
fn load_engine(files: &ModelFiles, opts: Options) -> Result<Engine> {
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
pub fn cached_pairs(root: &Path) -> Result<Vec<String>> {
    Ok(Cache::with_root(root)
        .list_cached()?
        .into_iter()
        .map(|p| p.name)
        .collect())
}

/// Delete a cached `<src>-<trg>` pair. Returns whether it existed.
pub fn remove_pair(root: &Path, name: &PairName) -> Result<bool> {
    Ok(Cache::with_root(root).remove_pair(name.as_str())?)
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

    use super::{LangCode, Result};

    /// Download and hash-verify every model `src`→`trg` needs (both legs of a
    /// pivot) into `root`; a no-op for files already cached. Returns the pivot
    /// language, if any.
    pub fn download(root: &Path, src: &LangCode, trg: &LangCode) -> Result<Option<String>> {
        let cache = Cache::with_root(root);
        let (route, _files) =
            ensure_route_files(&NetworkFetch::new(), &cache, src.as_str(), trg.as_str())?;
        Ok(match route {
            Route::Direct { .. } => None,
            Route::Pivot { pivot, .. } => Some(pivot),
        })
    }

    /// The directly available `<src>-<trg>` pairs in the remote catalog.
    pub fn available_pairs() -> Result<Vec<String>> {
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
        let (de, fr) = (
            LangCode::parse("de").unwrap(),
            LangCode::parse("fr").unwrap(),
        );
        let err = Translator::from_cache(&dir, &de, &fr, Options::default())
            .err()
            .unwrap();
        assert!(
            matches!(&err, Error::Failed(m) if m.contains("no cached model")),
            "{err}"
        );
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
    fn lang_codes_are_never_paths() {
        for ok in ["en", "uk", "zh-Hant", "zh_hant", "fil"] {
            assert_eq!(LangCode::parse(ok).unwrap().as_str(), ok);
        }
        for bad in [
            "",
            "e",
            "..",
            "../en",
            "en/..",
            "/etc",
            "en\\x",
            "e.n",
            "en\0",
            "-en",
            "en-",
            "1en",
            "ünï",
            "a_very_long_language_code",
        ] {
            assert!(
                matches!(LangCode::parse(bad), Err(Error::InvalidArgument(_))),
                "{bad:?} accepted"
            );
        }
    }

    #[test]
    fn pair_names_are_never_paths() {
        assert!(PairName::parse("en-uk").is_ok());
        for bad in [
            "", "en", "..", "../en-uk", "en-uk/..", "/en-uk", "en.uk", "enuk1",
        ] {
            assert!(PairName::parse(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn options_reject_bad_thread_counts() {
        assert_eq!(Options::new(true, 0).unwrap().threads, 0);
        assert_eq!(Options::new(false, 8).unwrap().threads, 8);
        assert!(Options::new(true, -1).is_err());
        assert!(Options::new(true, MAX_THREADS as i64 + 1).is_err());
    }

    #[test]
    fn backend_is_reported() {
        assert!(!backend().is_empty());
    }
}
