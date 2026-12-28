//! JNI bindings for [`fxtranslate`], the Rust port of the Firefox Translations
//! engine, for Android apps.
//!
//! The Java side lives in `android/src/main/java/com/fxtranslate/`: the
//! functions below are the `native` methods of `com.fxtranslate.Translator`
//! and `com.fxtranslate.ModelCache`. A translator is handed to Java as an opaque
//! `long` (a boxed [`translator::Translator`]) and freed by `Translator.close()`.
//!
//! Every entry point catches Rust panics and errors and rethrows them as
//! `com.fxtranslate.TranslatorException`, so a bad model file never takes the
//! app down.

pub mod translator;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JObject, JObjectArray, JString};
use jni::sys::{JNI_TRUE, jboolean, jint, jlong, jobjectArray, jstring};

use crate::translator::{Options, Translator};

const EXCEPTION_CLASS: &str = "com/fxtranslate/TranslatorException";

enum Error {
    /// A failure to report to Java as a `TranslatorException`.
    Msg(String),
    /// A JNI call failed; a Java exception may already be pending.
    Jni(jni::errors::Error),
}

impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::Msg(e)
    }
}

impl From<jni::errors::Error> for Error {
    fn from(e: jni::errors::Error) -> Self {
        Error::Jni(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

/// Run `f`, converting an error or a panic into a pending Java exception and
/// returning `fallback` (which Java never sees, as the exception is thrown).
fn guard<T>(env: &mut JNIEnv, fallback: T, f: impl FnOnce(&mut JNIEnv) -> Result<T>) -> T {
    let outcome = catch_unwind(AssertUnwindSafe(|| f(env)));
    let message = match outcome {
        Ok(Ok(value)) => return value,
        Ok(Err(Error::Msg(msg))) => msg,
        Ok(Err(Error::Jni(e))) => {
            if env.exception_check().unwrap_or(false) {
                return fallback; // keep the Java exception that caused it
            }
            format!("JNI error: {e}")
        }
        Err(panic) => {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            format!("fxtranslate panicked: {what}")
        }
    };
    if !env.exception_check().unwrap_or(false) {
        let _ = env.throw_new(EXCEPTION_CLASS, message);
    }
    fallback
}

fn string(env: &mut JNIEnv, s: &JString) -> Result<String> {
    if s.is_null() {
        return Err(Error::Msg("unexpected null string".into()));
    }
    Ok(env.get_string(s)?.into())
}

fn opt_string(env: &mut JNIEnv, s: &JString) -> Result<Option<String>> {
    if s.is_null() {
        Ok(None)
    } else {
        string(env, s).map(Some)
    }
}

fn bytes(env: &mut JNIEnv, a: &JByteArray) -> Result<Vec<u8>> {
    if a.is_null() {
        return Err(Error::Msg("unexpected null byte array".into()));
    }
    Ok(env.convert_byte_array(a)?)
}

fn new_string(env: &mut JNIEnv, s: &str) -> Result<jstring> {
    Ok(env.new_string(s)?.into_raw())
}

fn new_string_array(env: &mut JNIEnv, items: &[String]) -> Result<jobjectArray> {
    let len = i32::try_from(items.len()).map_err(|_| Error::Msg("too many items".into()))?;
    let array = env.new_object_array(len, "java/lang/String", JObject::null())?;
    for (i, item) in items.iter().enumerate() {
        let s = env.new_string(item)?;
        env.set_object_array_element(&array, i as i32, &s)?;
        env.delete_local_ref(s)?;
    }
    Ok(array.into_raw())
}

fn options(shortlist: jboolean, threads: jint) -> Options {
    Options {
        shortlist: shortlist == JNI_TRUE,
        threads: threads.max(0) as usize,
    }
}

fn into_handle(t: Translator) -> jlong {
    Box::into_raw(Box::new(t)) as jlong
}

/// Borrow the translator behind a handle.
///
/// # Safety
/// `handle` must come from [`into_handle`] and not have been freed; the Java
/// wrapper guarantees this by holding a read lock while calling in and a write
/// lock while closing.
unsafe fn translator<'a>(handle: jlong) -> Result<&'a Translator> {
    if handle == 0 {
        return Err(Error::Msg("translator is closed".into()));
    }
    Ok(unsafe { &*(handle as *const Translator) })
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
        let model = string(env, &model)?;
        let src_vocab = string(env, &src_vocab)?;
        let trg_vocab = string(env, &trg_vocab)?;
        let lex = opt_string(env, &shortlist_path)?;
        let files = translator::model_files(&model, &src_vocab, &trg_vocab, lex.as_deref());
        Ok(into_handle(Translator::from_files(
            &files,
            options(use_shortlist, threads),
        )?))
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
        let model = bytes(env, &model)?;
        let src_vocab = bytes(env, &src_vocab)?;
        let trg_vocab = bytes(env, &trg_vocab)?;
        let lex = if shortlist.is_null() {
            None
        } else {
            Some(bytes(env, &shortlist)?)
        };
        let t = Translator::from_bytes(
            &model,
            &src_vocab,
            &trg_vocab,
            lex.as_deref(),
            options(use_shortlist, threads),
        )?;
        Ok(into_handle(t))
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
        let root = string(env, &cache_dir)?;
        let src = string(env, &src)?;
        let trg = string(env, &trg)?;
        let t = Translator::from_cache(
            Path::new(&root),
            &src,
            &trg,
            options(use_shortlist, threads),
        )?;
        Ok(into_handle(t))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeFree(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        // SAFETY: the handle came from `into_handle`; Java zeroes it after this
        // call under its write lock, so it is freed exactly once.
        let _ = catch_unwind(|| drop(unsafe { Box::from_raw(handle as *mut Translator) }));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslate(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = unsafe { translator(handle)? };
        let text = string(env, &text)?;
        let out = t.translate(&text);
        new_string(env, &out)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslateLong(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = unsafe { translator(handle)? };
        let text = string(env, &text)?;
        let out = t.translate_long(&text);
        new_string(env, &out)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativeTranslateBatch(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    texts: JObjectArray,
) -> jobjectArray {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = unsafe { translator(handle)? };
        if texts.is_null() {
            return Err(Error::Msg("unexpected null array".into()));
        }
        let len = env.get_array_length(&texts)?;
        let mut inputs = Vec::with_capacity(len as usize);
        for i in 0..len {
            let item = JString::from(env.get_object_array_element(&texts, i)?);
            inputs.push(string(env, &item)?);
            env.delete_local_ref(item)?;
        }
        let refs: Vec<&str> = inputs.iter().map(String::as_str).collect();
        let out = if refs.is_empty() {
            Vec::new()
        } else {
            t.translate_batch(&refs)
        };
        new_string_array(env, &out)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_Translator_nativePivot(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let t = unsafe { translator(handle)? };
        match t.pivot() {
            Some(p) => new_string(env, p),
            None => Ok(std::ptr::null_mut()),
        }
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

// ---- com.fxtranslate.ModelCache -----------------------------------------------

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeListCached(
    mut env: JNIEnv,
    _class: JClass,
    cache_dir: JString,
) -> jobjectArray {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let root = string(env, &cache_dir)?;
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
        let root = string(env, &cache_dir)?;
        let pair = string(env, &pair)?;
        Ok(translator::remove_pair(Path::new(&root), &pair)? as jboolean)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_fxtranslate_ModelCache_nativeHasNetwork(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    cfg!(feature = "net") as jboolean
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
        let root = string(env, &cache_dir)?;
        let src = string(env, &src)?;
        let trg = string(env, &trg)?;
        download(env, &root, &src, &trg)
    })
}

#[cfg(feature = "net")]
fn download(env: &mut JNIEnv, root: &str, src: &str, trg: &str) -> Result<jstring> {
    match translator::net::download(Path::new(root), src, trg)? {
        Some(pivot) => new_string(env, &pivot),
        None => Ok(std::ptr::null_mut()),
    }
}

#[cfg(not(feature = "net"))]
fn download(_env: &mut JNIEnv, _root: &str, _src: &str, _trg: &str) -> Result<jstring> {
    Err(Error::Msg(NO_NET.into()))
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
            Err(Error::Msg(NO_NET.into()))
        }
    })
}

#[cfg(not(feature = "net"))]
const NO_NET: &str = "libfxtranslate_jni was built without the `net` feature; \
                      provide model files yourself or rebuild with --features net";
