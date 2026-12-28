//! The exported JNI functions: one per `native` method in the Java classes.
//!
//! Each is a thin shell: convert and validate the Java arguments, call the
//! safe Rust layer inside [`guard`], convert the result back.

// The only unsafe here is the `#[unsafe(no_mangle)]` attribute itself, which
// JNI symbol lookup requires. There are no unsafe blocks in this module.
#![allow(unsafe_code)]

use std::path::Path;

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JObject, JObjectArray, JString};
use jni::sys::{jboolean, jint, jlong, jobjectArray, jstring};

use crate::handles::{Handle, Shared, TRANSLATORS};
use crate::translator::{self, Options, Translator};
use crate::{
    Error, bool_from, bytes, guard, lang, new_string, new_string_array, open_translator as open,
    opt_new_string, opt_string, pair_name, string, string_array,
};

fn options(use_shortlist: jboolean, threads: jint) -> Result<Options, Error> {
    Ok(Options::new(bool_from(use_shortlist), threads.into())?)
}

fn register(t: Translator) -> jlong {
    TRANSLATORS.insert(Shared::new(t)).into_raw()
}

// ---- com.fxtranslate.Translator ------------------------------------------------

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeLoadFiles(
    mut env: JNIEnv,
    _class: JClass,
    model: JString,
    src_vocab: JString,
    trg_vocab: JString,
    shortlist_path: JString,
    use_shortlist: jboolean,
    threads: jint,
) -> jlong {
    guard(&mut env, 0, |env| {
        let opts = options(use_shortlist, threads)?;
        let model = string(env, &model, "modelPath")?;
        let src_vocab = string(env, &src_vocab, "srcVocabPath")?;
        let trg_vocab = string(env, &trg_vocab, "trgVocabPath")?;
        let lex = opt_string(env, &shortlist_path, "shortlistPath")?;
        let files = translator::model_files(&model, &src_vocab, &trg_vocab, lex.as_deref());
        Ok(register(Translator::from_files(&files, opts)?))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeLoadBytes(
    mut env: JNIEnv,
    _class: JClass,
    model: JByteArray,
    src_vocab: JByteArray,
    trg_vocab: JByteArray,
    shortlist: JByteArray,
    use_shortlist: jboolean,
    threads: jint,
) -> jlong {
    guard(&mut env, 0, |env| {
        let opts = options(use_shortlist, threads)?;
        let model = bytes(env, &model, "model")?;
        let src_vocab = bytes(env, &src_vocab, "srcVocab")?;
        let trg_vocab = bytes(env, &trg_vocab, "trgVocab")?;
        let lex = if shortlist.is_null() {
            None
        } else {
            Some(bytes(env, &shortlist, "shortlist")?)
        };
        let t = Translator::from_bytes(&model, &src_vocab, &trg_vocab, lex.as_deref(), opts)?;
        Ok(register(t))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeLoadCached(
    mut env: JNIEnv,
    _class: JClass,
    cache_dir: JString,
    src: JString,
    trg: JString,
    use_shortlist: jboolean,
    threads: jint,
) -> jlong {
    guard(&mut env, 0, |env| {
        let opts = options(use_shortlist, threads)?;
        let root = string(env, &cache_dir, "cacheDir")?;
        let src = lang(env, &src, "src")?;
        let trg = lang(env, &trg, "trg")?;
        let t = Translator::from_cache(Path::new(&root), &src, &trg, opts)?;
        Ok(register(t))
    })
}

/// Close a translator. Unknown or already-closed handles are ignored, so
/// closing twice is harmless.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeFree(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    guard(&mut env, (), |_| {
        TRANSLATORS.remove(Handle::from_raw(handle));
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslate(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    text: JString,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = open(handle)?;
        let text = string(env, &text, "text")?;
        new_string(env, &t.translate(&text))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslateLong(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    text: JString,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = open(handle)?;
        let text = string(env, &text, "text")?;
        new_string(env, &t.translate_long(&text))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslateBatch(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    texts: JObjectArray,
) -> jobjectArray {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = open(handle)?;
        let inputs = string_array(env, &texts, "texts")?;
        let refs: Vec<&str> = inputs.iter().map(String::as_str).collect();
        let out = if refs.is_empty() {
            Vec::new()
        } else {
            t.translate_batch(&refs)
        };
        if out.len() != inputs.len() {
            return Err(Error::Failed(format!(
                "engine returned {} translations for {} inputs",
                out.len(),
                inputs.len()
            )));
        }
        new_string_array(env, &out)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativePivot(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = open(handle)?;
        opt_new_string(env, t.pivot())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeBackend(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        new_string(env, translator::backend())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeOpenCount(
    mut env: JNIEnv,
    _class: JClass,
) -> jint {
    guard(&mut env, 0, |_| {
        Ok(jint::try_from(TRANSLATORS.len()).unwrap_or(jint::MAX))
    })
}

// ---- com.fxtranslate.ModelCache -----------------------------------------------

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeListCached(
    mut env: JNIEnv,
    _class: JClass,
    cache_dir: JString,
) -> jobjectArray {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let root = string(env, &cache_dir, "cacheDir")?;
        let pairs = translator::cached_pairs(Path::new(&root))?;
        new_string_array(env, &pairs)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeRemove(
    mut env: JNIEnv,
    _class: JClass,
    cache_dir: JString,
    pair: JString,
) -> jboolean {
    guard(&mut env, 0, |env| {
        let root = string(env, &cache_dir, "cacheDir")?;
        let pair = pair_name(env, &pair, "pair")?;
        Ok(jboolean::from(translator::remove_pair(
            Path::new(&root),
            &pair,
        )?))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeHasNetwork(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    jboolean::from(cfg!(feature = "net"))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeDownload(
    mut env: JNIEnv,
    _class: JClass,
    cache_dir: JString,
    src: JString,
    trg: JString,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let root = string(env, &cache_dir, "cacheDir")?;
        let src = lang(env, &src, "src")?;
        let trg = lang(env, &trg, "trg")?;
        #[cfg(feature = "net")]
        {
            let pivot = translator::net::download(Path::new(&root), &src, &trg)?;
            opt_new_string(env, pivot.as_deref())
        }
        #[cfg(not(feature = "net"))]
        {
            let _ = (root, src, trg);
            Err(no_net())
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeAvailablePairs(
    mut env: JNIEnv,
    _class: JClass,
) -> jobjectArray {
    guard(&mut env, std::ptr::null_mut(), |env| {
        #[cfg(feature = "net")]
        {
            let pairs = translator::net::available_pairs()?;
            new_string_array(env, &pairs)
        }
        #[cfg(not(feature = "net"))]
        {
            let _ = env;
            Err(no_net())
        }
    })
}

#[cfg(not(feature = "net"))]
fn no_net() -> Error {
    Error::Failed(
        "libfxtranslate_jni was built without the `net` feature; provide model files \
         yourself or use the -net build"
            .into(),
    )
}
