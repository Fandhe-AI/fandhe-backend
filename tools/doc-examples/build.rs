//! docs/guide・docs/api の Rust の fence を走査し、登録表（`src/manifest.rs`）と照合して、
//! 例ごとにコンパイルされるコードを `$OUT_DIR/doc_examples.rs` へ生成する（イシュー #1444）。
//!
//! 照合に失敗したらビルドを止める（fail-closed）。読むのはリポジトリ内の md だけで、
//! ネットワークや外部コマンドは使わない。

#[path = "src/manifest.rs"]
mod manifest;
#[path = "src/scan.rs"]
mod scan;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use manifest::{ENTRIES, Entry, Plan, Wrap};
use scan::{Attr, Fence};

/// 検査対象のディレクトリ（リポジトリルートからの相対）。
const DIRS: &[&str] = &["docs/guide", "docs/api"];

/// 生成するモジュールに付ける lint 調整。断片は未使用の値や `todo!()` 後の到達不能コードを含む。
/// 非推奨 API の使用だけは文書の誤りなので deny にする。
const MOD_ATTRS: &str = "#![allow(unused, dead_code, unreachable_code, clippy::all, clippy::pedantic)]\n#![deny(deprecated)]\n";

struct Unit<'a> {
    file: &'a str,
    line: usize,
    attr: Attr,
    wrap: Wrap,
    /// (行番号, 本文)。連結した例が複数入る。
    parts: Vec<(usize, &'a str)>,
}

fn collect_md(root: &Path, rel: &str, out: &mut Vec<String>, errors: &mut Vec<String>) {
    let dir = root.join(rel);
    println!("cargo:rerun-if-changed={}", dir.display());
    let rd = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) => {
            errors.push(format!("{rel}: ディレクトリの読み取りに失敗しました: {e}"));
            return;
        }
    };
    let mut names = Vec::new();
    for ent in rd {
        match ent {
            Ok(ent) => names.push(ent),
            Err(e) => errors.push(format!("{rel}: エントリの読み取りに失敗しました: {e}")),
        }
    }
    names.sort_by_key(|e| e.file_name());
    for ent in names {
        let name = ent.file_name().to_string_lossy().into_owned();
        let child = format!("{rel}/{name}");
        let path: PathBuf = ent.path();
        if path.is_dir() {
            collect_md(root, &child, out, errors);
        } else if name.ends_with(".md") {
            out.push(child);
        }
    }
}

fn mod_name(file: &str, line: usize) -> String {
    let stem = file.trim_start_matches("docs/").trim_end_matches(".md");
    let id: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("{id}_l{line}")
}

fn emit(out: &mut String, u: &Unit<'_>) {
    let name = mod_name(u.file, u.line);
    let _ = writeln!(out, "// {}:{}", u.file, u.line);
    let _ = writeln!(out, "mod {name} {{\n{MOD_ATTRS}");
    let w = u.wrap;
    if w.items {
        out.push_str(w.prelude);
        for (line, code) in &u.parts {
            let _ = writeln!(out, "// {}:{line}", u.file);
            out.push_str(code);
        }
    } else {
        match (u.attr, w.is_async) {
            (Attr::Run, false) => out.push_str("#[test]\n"),
            (Attr::Run, true) => out.push_str("#[tokio::test]\n"),
            _ => {}
        }
        let asyncness = if w.is_async { "async " } else { "" };
        let _ = writeln!(out, "pub {asyncness}fn example() -> {} {{", w.ret);
        out.push_str(w.prelude);
        for (line, code) in &u.parts {
            let _ = writeln!(out, "// {}:{line}", u.file);
            out.push_str(code);
        }
        out.push_str(w.epilogue);
        out.push_str("\n}\n");
    }
    out.push_str("}\n\n");
}

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.join("../..");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/manifest.rs");
    println!("cargo:rerun-if-changed=src/scan.rs");

    let mut errors: Vec<String> = Vec::new();
    let mut files = Vec::new();
    for dir in DIRS {
        collect_md(&root, dir, &mut files, &mut errors);
    }

    let mut texts: Vec<(String, String)> = Vec::new();
    for f in &files {
        let path = root.join(f);
        println!("cargo:rerun-if-changed={}", path.display());
        match std::fs::read_to_string(&path) {
            Ok(t) => texts.push((f.clone(), t)),
            Err(e) => errors.push(format!("{f}: 読み取りに失敗しました: {e}")),
        }
    }

    for e in ENTRIES {
        if !files.iter().any(|f| f == e.file) {
            errors.push(format!(
                "{}: 登録表にあるファイルが {} 配下にありません",
                e.file,
                DIRS.join("・")
            ));
        }
    }

    let mut generated = String::from("// build.rs の生成物。手で編集しない。\n\n");
    for (file, text) in &texts {
        let fences: Vec<Fence> = scan::scan(file, text, &mut errors);
        let entries: Vec<&Entry> = ENTRIES.iter().filter(|e| e.file == file).collect();
        scan::check(file, &fences, &entries, &mut errors);
        if !errors.is_empty() {
            continue;
        }
        let mut units: Vec<Unit<'_>> = Vec::new();
        for (f, e) in fences.iter().zip(&entries) {
            match e.plan {
                Plan::Check(wrap) => units.push(Unit {
                    file,
                    line: f.line,
                    attr: f.attr,
                    wrap,
                    parts: vec![(f.line, f.code.as_str())],
                }),
                Plan::Join => {
                    if let Some(u) = units.last_mut() {
                        u.parts.push((f.line, f.code.as_str()));
                    }
                }
                Plan::Skip { .. } => {}
            }
        }
        for u in &units {
            emit(&mut generated, u);
        }
    }

    if !errors.is_empty() {
        panic!(
            "文書の Rust のコード例の登録に問題があります（tools/doc-examples/README.md 参照）:\n{}",
            errors.join("\n")
        );
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("doc_examples.rs");
    std::fs::write(&out, generated).expect("doc_examples.rs の書き込み");
}
