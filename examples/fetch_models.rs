//! Download chosen language pairs to bundle in the app's assets.
//!
//!     cargo run --release --features net --example fetch_models -- <out_dir> en-uk uk-en ...
//!
//! Writes `<out_dir>/<src>-<trg>/{model.*, vocab.*, lex.*}` (a pair with no direct
//! model gets both pivot legs through English) and `<out_dir>/fxtranslate-index.txt`
//! listing every file as `<path> <size> <sha256>`, which `ModelAssets.install` uses
//! to copy them onto the device once and spot updates.

use std::fs;
use std::path::{Path, PathBuf};

use fxtranslate::cache::sha256_hex;
use fxtranslate_jni::translator::{LangCode, net};

pub const INDEX: &str = "fxtranslate-index.txt";

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: fetch_models <out_dir> <src>-<trg> [<src>-<trg> ...]";
    let out = PathBuf::from(args.next().ok_or(usage)?);
    let pairs: Vec<String> = args.collect();
    if pairs.is_empty() {
        return Err(usage.into());
    }
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;

    for pair in &pairs {
        let (src, trg) = pair
            .split_once('-')
            .ok_or_else(|| format!("bad pair {pair:?}, expected e.g. en-uk"))?;
        let src = LangCode::parse(src).map_err(|e| e.to_string())?;
        let trg = LangCode::parse(trg).map_err(|e| e.to_string())?;
        match net::download(&out, &src, &trg).map_err(|e| e.to_string())? {
            None => println!("{pair}: direct model"),
            Some(pivot) => println!("{pair}: via {pivot} ({src}-{pivot} + {pivot}-{trg})"),
        }
    }

    let index = build_index(&out)?;
    fs::write(out.join(INDEX), &index).map_err(|e| e.to_string())?;
    let total: u64 = index
        .lines()
        .filter_map(|l| l.split(' ').nth(1)?.parse::<u64>().ok())
        .sum();
    println!(
        "{} files, {:.1} MiB in {}",
        index.lines().count(),
        total as f64 / (1024.0 * 1024.0),
        out.display()
    );
    Ok(())
}

/// One `<pair>/<file> <size> <sha256>` line per model file, sorted.
fn build_index(root: &Path) -> Result<String, String> {
    let mut lines = Vec::new();
    for pair in read_dir(root)? {
        if !pair.is_dir() {
            continue;
        }
        for file in read_dir(&pair)? {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            if !file.is_file() || name.starts_with('.') {
                continue; // skip the cache's temp files
            }
            let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let rel = format!("{}/{name}", pair.file_name().unwrap().to_string_lossy());
            lines.push(format!("{rel} {} {}", bytes.len(), sha256_hex(&bytes)));
        }
    }
    lines.sort();
    Ok(lines.into_iter().map(|l| l + "\n").collect())
}

fn read_dir(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(entries.flatten().map(|e| e.path()).collect())
}
