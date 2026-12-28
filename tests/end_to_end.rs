//! Real translation through the same `Translator` the JNI layer wraps.
//! Downloads ~20 MB of models on first run, so it is opt-in:
//!
//!     FXT_TEST_CACHE=/some/dir cargo test --features net -- --ignored
#![cfg(feature = "net")]

use std::path::PathBuf;

use fxtranslate_jni::translator::{self, LangCode, Options, Translator, net};

fn lang(code: &str) -> LangCode {
    LangCode::parse(code).unwrap()
}

fn cache_dir() -> PathBuf {
    std::env::var_os("FXT_TEST_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("fxtranslate-jni-models"))
}

#[test]
#[ignore = "downloads models"]
fn download_load_and_translate() {
    let root = cache_dir();
    let (en, es) = (lang("en"), lang("es"));
    assert_eq!(net::download(&root, &en, &es).unwrap(), None);
    assert!(
        translator::cached_pairs(&root)
            .unwrap()
            .contains(&"en-es".to_string())
    );

    let t = Translator::from_cache(&root, &en, &es, Options::default()).unwrap();
    let out = t.translate("The weather is nice today.");
    println!("translate: {out}");
    assert!(!out.is_empty() && out != "The weather is nice today.");

    let long = t.translate_long("Good morning.\n\nHow are you today? I am fine.");
    println!("translate_long: {long:?}");
    assert!(long.contains("\n\n"), "paragraph break kept");

    let batch = t.translate_batch(&["Hello.", "Thank you very much."]);
    println!("batch: {batch:?}");
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0], t.translate("Hello."));
}

/// Loads pairs prepared by `scripts/fetch-models.sh` (run with `en-es de-es`),
/// from the same layout `ModelAssets.install` reproduces on the device.
#[test]
#[ignore = "needs FXT_BUNDLE_DIR from scripts/fetch-models.sh en-es de-es"]
fn bundled_models_including_pivot() {
    let Some(root) = std::env::var_os("FXT_BUNDLE_DIR").map(PathBuf::from) else {
        panic!("set FXT_BUNDLE_DIR");
    };
    let pairs = translator::cached_pairs(&root).unwrap();
    assert_eq!(pairs, ["de-en", "en-es"]);

    let t = Translator::from_cache(&root, &lang("de"), &lang("es"), Options::default()).unwrap();
    assert_eq!(t.pivot(), Some("en"));
    let out = t.translate("Das Wetter ist heute schön.");
    println!("de->es via en: {out}");
    assert!(!out.is_empty());
}
