//! markdown から Rust の fence を抜き出し、登録表（`manifest`）と突き合わせる。
//!
//! 純関数だけで構成し、`build.rs` と単体テストで同じコードを使う。照合に失敗した
//! ものはすべて文字列のエラーで返し、呼び出し側（`build.rs`）がビルドを止める
//! （fail-closed）。

use crate::manifest::{Entry, Plan};

/// fence の実行属性。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attr {
    /// 属性なし（`rust`）。コンパイルして実行する。
    Run,
    /// `rust,no_run`。コンパイルだけする。
    NoRun,
    /// `rust,ignore`。検査から外す（登録表に理由が要る）。
    Ignore,
}

/// markdown 中の Rust の fence 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    /// 開き fence の行番号（1 始まり）。
    pub line: usize,
    /// ファイル内で何番目の Rust fence か（0 始まり、`ignore` も数える）。
    pub ordinal: usize,
    pub attr: Attr,
    /// 本文の最初の非空行（前後の空白を除く）。登録表とのずれの検出に使う。
    pub first_line: String,
    /// fence の中身（改行区切り）。
    pub code: String,
}

/// `text` から Rust の fence を集める。規約違反は `errors` に積む。
///
/// 規約違反は、言語名のない fence、`~~~` fence、`rs`・`rust2021` など `rust` 以外の
/// Rust 風の言語名、引用ブロック内の fence、未知の属性、閉じていない fence。
/// 字下げだけのコードブロックは検出しない。
pub fn scan(file: &str, text: &str, errors: &mut Vec<String>) -> Vec<Fence> {
    let mut fences = Vec::new();
    // 開いている fence: (バッククォートの個数, Rust なら構築中の fence, 開き行)
    let mut open: Option<(usize, Option<Fence>, usize)> = None;
    for (i, raw) in text.lines().enumerate() {
        let no = i + 1;
        let line = raw.trim_start();
        match open.take() {
            Some((ticks, cur, start)) => {
                let run = line.chars().take_while(|c| *c == '`').count();
                if run >= ticks && line[run..].trim().is_empty() {
                    if let Some(f) = cur {
                        fences.push(f);
                    }
                } else {
                    let cur = cur.map(|mut f| {
                        if f.first_line.is_empty() && !line.trim().is_empty() {
                            f.first_line = line.trim().to_string();
                        }
                        if !f.code.is_empty() || !raw.is_empty() {
                            f.code.push_str(raw);
                            f.code.push('\n');
                        }
                        f
                    });
                    open = Some((ticks, cur, start));
                }
            }
            None => {
                if line.starts_with('>') {
                    let inner = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
                    if inner.starts_with("```") || inner.starts_with("~~~") {
                        errors.push(format!(
                            "{file}:{no}: 引用ブロック（`>`）の中の fence は使えません（Rust のコードが検査を逃れるため）。引用の外へ出してください"
                        ));
                    }
                    continue;
                }
                if line.starts_with("~~~") {
                    errors.push(format!(
                        "{file}:{no}: `~~~` fence は使えません（Rust のコードが検査を逃れるため）。``` を使ってください"
                    ));
                    continue;
                }
                let ticks = line.chars().take_while(|c| *c == '`').count();
                if ticks < 3 {
                    continue;
                }
                let info = line[ticks..].trim();
                let lang = info
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .next()
                    .unwrap_or("");
                if lang.is_empty() {
                    errors.push(format!(
                        "{file}:{no}: 言語名のない fence は使えません。text・toml などを明記してください"
                    ));
                    open = Some((ticks, None, no));
                    continue;
                }
                let lower = lang.to_ascii_lowercase();
                if lower != "rust" && (lower == "rs" || lower.starts_with("rust")) {
                    errors.push(format!(
                        "{file}:{no}: 言語名 `{lang}` は使えません（Rust の例は `rust` と書かないと検査を逃れるため）"
                    ));
                    open = Some((ticks, None, no));
                    continue;
                }
                if lower != "rust" {
                    open = Some((ticks, None, no));
                    continue;
                }
                let attrs: Vec<&str> = info
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .skip(1)
                    .filter(|s| !s.is_empty())
                    .collect();
                let attr = match attrs.as_slice() {
                    [] => Attr::Run,
                    ["no_run"] => Attr::NoRun,
                    ["ignore"] => Attr::Ignore,
                    other => {
                        errors.push(format!(
                            "{file}:{no}: 未対応の fence 属性です: {other:?}（使えるのは なし・no_run・ignore だけ）"
                        ));
                        Attr::Ignore
                    }
                };
                let cur = Fence {
                    line: no,
                    ordinal: fences.len(),
                    attr,
                    first_line: String::new(),
                    code: String::new(),
                };
                open = Some((ticks, Some(cur), no));
            }
        }
    }
    if let Some((_, _, start)) = open {
        errors.push(format!("{file}:{start}: 閉じていない fence があります"));
    }
    fences
}

/// 1 ファイル分の fence を登録表 `entries`（`file` が一致するもの）と照合する。
pub fn check(file: &str, fences: &[Fence], entries: &[&Entry], errors: &mut Vec<String>) {
    if fences.len() != entries.len() {
        errors.push(format!(
            "{file}: Rust の fence が {} 個ありますが、登録表には {} 個あります。\
             tools/doc-examples/src/manifest.rs を直してください",
            fences.len(),
            entries.len()
        ));
    }
    for (i, f) in fences.iter().enumerate() {
        let Some(e) = entries.get(i) else {
            errors.push(format!(
                "{file}:{}: 登録表にない Rust の例です（{}番目）。manifest.rs に登録してください",
                f.line,
                i + 1
            ));
            continue;
        };
        if e.first_line != f.first_line {
            errors.push(format!(
                "{file}:{}: {}番目の例の先頭行が登録表と違います。登録表: {:?} / 文書: {:?}",
                f.line,
                i + 1,
                e.first_line,
                f.first_line
            ));
        }
        match (&e.plan, f.attr) {
            (Plan::Skip { reason }, Attr::Ignore) => {
                if reason.trim().is_empty() {
                    errors.push(format!(
                        "{file}:{}: 検査から外す理由が空です。manifest.rs に理由を書いてください",
                        f.line
                    ));
                }
            }
            (Plan::Skip { .. }, _) => errors.push(format!(
                "{file}:{}: 登録表では除外ですが fence が `rust,ignore` ではありません",
                f.line
            )),
            (_, Attr::Ignore) => errors.push(format!(
                "{file}:{}: `rust,ignore` の例が検査対象として登録されています。\
                 `rust,no_run` に直すか、除外として登録してください",
                f.line
            )),
            (Plan::Join, _) if i == 0 || matches!(entries[i - 1].plan, Plan::Skip { .. }) => errors
                .push(format!(
                    "{file}:{}: 連結の例の前に、検査対象の例がありません",
                    f.line
                )),
            (Plan::Join, _) if fences[i - 1].attr != f.attr => errors.push(format!(
                "{file}:{}: 連結の例の fence 属性が直前の例と違います（連結した単位は先頭の属性で実行の有無が決まるため、`rust` と `rust,no_run` は混ぜられません）",
                f.line
            )),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Wrap;

    fn entry(first: &'static str, plan: Plan) -> Entry {
        Entry {
            file: "a.md",
            first_line: first,
            plan,
        }
    }

    fn run(text: &str, entries: &[Entry]) -> Vec<String> {
        let mut errors = Vec::new();
        let fences = scan("a.md", text, &mut errors);
        let refs: Vec<&Entry> = entries.iter().collect();
        check("a.md", &fences, &refs, &mut errors);
        errors
    }

    const CHECK: Plan = Plan::Check(Wrap::FN);

    #[test]
    fn valid_registration_passes() {
        let text = "# t\n```rust,no_run\nlet a = 1;\n```\n\n```rust,ignore\nfoo();\n```\n";
        let entries = [
            entry("let a = 1;", CHECK),
            entry("foo();", Plan::Skip { reason: "理由" }),
        ];
        assert_eq!(run(text, &entries), Vec::<String>::new());
    }

    #[test]
    fn detects_unregistered_example() {
        let text = "```rust\nlet a = 1;\n```\n```rust\nlet b = 2;\n```\n";
        let errors = run(text, &[entry("let a = 1;", CHECK)]);
        assert!(
            errors.iter().any(|e| e.contains("登録表にない")),
            "{errors:?}"
        );
    }

    #[test]
    fn detects_entry_missing_in_doc() {
        let text = "```rust\nlet a = 1;\n```\n";
        let entries = [entry("let a = 1;", CHECK), entry("let b = 2;", CHECK)];
        let errors = run(text, &entries);
        assert!(
            errors.iter().any(|e| e.contains("2 個あります")),
            "{errors:?}"
        );
    }

    #[test]
    fn detects_line_offset() {
        let text = "```rust\nlet z = 0;\n```\n```rust\nlet a = 1;\n```\n";
        let errors = run(text, &[entry("let a = 1;", CHECK)]);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("先頭行が登録表と違います"))
        );
    }

    #[test]
    fn detects_ignore_on_checked_example() {
        let text = "```rust,ignore\nlet a = 1;\n```\n";
        let errors = run(text, &[entry("let a = 1;", CHECK)]);
        assert!(errors.iter().any(|e| e.contains("rust,ignore")));
    }

    #[test]
    fn detects_skip_without_ignore() {
        let text = "```rust\nlet a = 1;\n```\n";
        let errors = run(text, &[entry("let a = 1;", Plan::Skip { reason: "理由" })]);
        assert!(errors.iter().any(|e| e.contains("ではありません")));
    }

    #[test]
    fn detects_empty_skip_reason() {
        let text = "```rust,ignore\nlet a = 1;\n```\n";
        let errors = run(text, &[entry("let a = 1;", Plan::Skip { reason: " " })]);
        assert!(errors.iter().any(|e| e.contains("理由が空")));
    }

    #[test]
    fn detects_fence_without_lang() {
        let mut errors = Vec::new();
        scan("a.md", "```\nfoo\n```\n", &mut errors);
        assert!(errors.iter().any(|e| e.contains("言語名のない")));
    }

    #[test]
    fn detects_tilde_fence() {
        let mut errors = Vec::new();
        scan("a.md", "~~~rust\nfoo\n~~~\n", &mut errors);
        assert!(errors.iter().any(|e| e.contains("~~~")));
    }

    #[test]
    fn detects_rust_like_lang_names() {
        for lang in ["rs", "rust2021", "Rust2018"] {
            let mut errors = Vec::new();
            scan("a.md", &format!("```{lang}\nfoo\n```\n"), &mut errors);
            assert!(errors.iter().any(|e| e.contains("使えません")), "{lang}");
        }
    }

    #[test]
    fn detects_fence_in_blockquote() {
        let mut errors = Vec::new();
        scan("a.md", "> ```rust\n> foo\n> ```\n", &mut errors);
        assert!(errors.iter().any(|e| e.contains("引用ブロック")));
    }

    #[test]
    fn detects_unknown_attr() {
        let mut errors = Vec::new();
        scan("a.md", "```rust,should_panic\nfoo\n```\n", &mut errors);
        assert!(errors.iter().any(|e| e.contains("未対応")));
    }

    #[test]
    fn ignores_non_rust_fences_and_their_content() {
        let text = "```toml\n```rust\n```\n```text\nx\n```\n";
        let mut errors = Vec::new();
        let fences = scan("a.md", text, &mut errors);
        assert!(fences.is_empty() && errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn detects_unclosed_fence() {
        let mut errors = Vec::new();
        scan("a.md", "```rust\nfoo\n", &mut errors);
        assert!(errors.iter().any(|e| e.contains("閉じていない")));
    }

    #[test]
    fn join_head_must_be_checked() {
        let text = "```rust\nlet a = 1;\n```\n";
        let errors = run(text, &[entry("let a = 1;", Plan::Join)]);
        assert!(errors.iter().any(|e| e.contains("連結")));
    }

    #[test]
    fn join_requires_same_attr() {
        let text = "```rust\nlet a = 1;\n```\n```rust,no_run\nlet b = 2;\n```\n";
        let entries = [entry("let a = 1;", CHECK), entry("let b = 2;", Plan::Join)];
        let errors = run(text, &entries);
        assert!(
            errors.iter().any(|e| e.contains("属性が直前")),
            "{errors:?}"
        );
        let text = "```rust,no_run\nlet a = 1;\n```\n```rust,no_run\nlet b = 2;\n```\n";
        assert_eq!(run(text, &entries), Vec::<String>::new());
    }

    #[test]
    fn counts_indented_nested_fence() {
        let text = "- 項目\n\n  ```rust\n  let a = 1;\n  ```\n";
        let mut errors = Vec::new();
        let fences = scan("a.md", text, &mut errors);
        assert_eq!(fences.len(), 1);
        assert_eq!(fences[0].first_line, "let a = 1;");
    }
}
