//! JNI bindings for [`fxtranslate`], the Rust port of the Firefox Translations
//! engine, for Android apps.
//!
//! The Java side lives in `android/src/main/java/com/fxtranslate/`; the
//! functions in [`exports`] are the `native` methods of `com.fxtranslate.Translator`
//! and `com.fxtranslate.ModelCache`.
//!
//! Safety design:
//! - Java never holds a pointer. A translator is registered in
//!   [`handles::TRANSLATORS`] and Java gets an opaque ID; unknown or closed IDs
//!   are rejected, so the app cannot cause a use-after-free or double free.
//! - `unsafe` is denied crate-wide. The exceptions are `#[unsafe(no_mangle)]` on
//!   the exported functions and one documented `unsafe impl Send` in [`handles`].
//! - Values that reach file paths are parsed into validated types first
//!   ([`translator::LangCode`], [`translator::PairName`]).
//! - Every entry point catches errors and panics and throws a Java exception:
//!   `IllegalArgumentException` for bad arguments, `IllegalStateException` for
//!   a closed translator, `com.fxtranslate.TranslatorException` for everything
//!   else. Nothing unwinds into the JVM.

#![deny(unsafe_code)]

pub mod exports;
pub mod handles;
pub mod translator;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use jni::JNIEnv;
use jni::objects::{JByteArray, JObject, JObjectArray, JString};
use jni::sys::{JNI_FALSE, jboolean, jobjectArray, jsize, jstring};

use crate::handles::{Handle, Shared, TRANSLATORS};
use crate::translator::{LangCode, PairName};

/// Everything a JNI entry point can fail with, each mapped to one Java
/// exception class.
#[derive(Debug)]
enum Error {
    /// A value that can never work: `IllegalArgumentException`.
    InvalidArgument(String),
    /// A required argument was null: `NullPointerException`.
    Null(&'static str),
    /// The translator was closed (or the handle never existed): `IllegalStateException`.
    Closed,
    /// Loading or translating failed: `TranslatorException`.
    Failed(String),
    /// A JNI call failed; usually a Java exception is already pending.
    Jni(jni::errors::Error),
}

impl From<translator::Error> for Error {
    fn from(e: translator::Error) -> Self {
        match e {
            translator::Error::InvalidArgument(m) => Error::InvalidArgument(m),
            translator::Error::Failed(m) => Error::Failed(m),
        }
    }
}

impl From<jni::errors::Error> for Error {
    fn from(e: jni::errors::Error) -> Self {
        Error::Jni(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

const TRANSLATOR_EXCEPTION: &str = "com/fxtranslate/TranslatorException";

/// Run `f`, turning an error or a panic into a pending Java exception and
/// returning `fallback`, which Java never sees because the exception is thrown.
fn guard<T>(env: &mut JNIEnv, fallback: T, f: impl FnOnce(&mut JNIEnv) -> Result<T>) -> T {
    let (class, message) = match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(value)) => return value,
        Ok(Err(Error::InvalidArgument(m))) => ("java/lang/IllegalArgumentException", m),
        Ok(Err(Error::Null(what))) => ("java/lang/NullPointerException", format!("{what} is null")),
        Ok(Err(Error::Closed)) => (
            "java/lang/IllegalStateException",
            "Translator is closed".to_string(),
        ),
        Ok(Err(Error::Failed(m))) => (TRANSLATOR_EXCEPTION, m),
        Ok(Err(Error::Jni(e))) => (TRANSLATOR_EXCEPTION, format!("JNI error: {e}")),
        Err(panic) => {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            (
                TRANSLATOR_EXCEPTION,
                format!("fxtranslate panicked: {what}"),
            )
        }
    };
    // A Java exception raised by a failed JNI call is the more precise one: keep it.
    if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(class, message);
    }
    fallback
}

/// A required Java string.
fn string(env: &mut JNIEnv, s: &JString, what: &'static str) -> Result<String> {
    if s.is_null() {
        return Err(Error::Null(what));
    }
    Ok(env.get_string(s)?.into())
}

fn opt_string(env: &mut JNIEnv, s: &JString, what: &'static str) -> Result<Option<String>> {
    if s.is_null() {
        Ok(None)
    } else {
        string(env, s, what).map(Some)
    }
}

fn lang(env: &mut JNIEnv, s: &JString, what: &'static str) -> Result<LangCode> {
    Ok(LangCode::parse(&string(env, s, what)?)?)
}

fn pair_name(env: &mut JNIEnv, s: &JString, what: &'static str) -> Result<PairName> {
    Ok(PairName::parse(&string(env, s, what)?)?)
}

/// A required Java `byte[]`, copied into Rust memory.
fn bytes(env: &mut JNIEnv, a: &JByteArray, what: &'static str) -> Result<Vec<u8>> {
    if a.is_null() {
        return Err(Error::Null(what));
    }
    Ok(env.convert_byte_array(a)?)
}

/// A required Java `String[]` with no null elements.
fn string_array(env: &mut JNIEnv, a: &JObjectArray, what: &'static str) -> Result<Vec<String>> {
    if a.is_null() {
        return Err(Error::Null(what));
    }
    let len = env.get_array_length(a)?;
    let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    for i in 0..len {
        let item = JString::from(env.get_object_array_element(a, i)?);
        out.push(string(env, &item, "array element")?);
        env.delete_local_ref(item)?;
    }
    Ok(out)
}

fn new_string(env: &mut JNIEnv, s: &str) -> Result<jstring> {
    Ok(env.new_string(s)?.into_raw())
}

fn opt_new_string(env: &mut JNIEnv, s: Option<&str>) -> Result<jstring> {
    match s {
        Some(s) => new_string(env, s),
        None => Ok(JObject::null().into_raw()),
    }
}

fn new_string_array(env: &mut JNIEnv, items: &[String]) -> Result<jobjectArray> {
    let len = jsize::try_from(items.len())
        .map_err(|_| Error::Failed(format!("{} results do not fit a Java array", items.len())))?;
    let array = env.new_object_array(len, "java/lang/String", JObject::null())?;
    for (i, item) in (0..len).zip(items) {
        let s = env.new_string(item)?;
        env.set_object_array_element(&array, i, &s)?;
        env.delete_local_ref(s)?;
    }
    Ok(array.into_raw())
}

/// JNI says any non-zero `jboolean` is true.
fn bool_from(b: jboolean) -> bool {
    b != JNI_FALSE
}

/// The open translator behind a Java handle.
fn open_translator(handle: i64) -> Result<Arc<Shared>> {
    TRANSLATORS
        .get(Handle::from_raw(handle))
        .ok_or(Error::Closed)
}
