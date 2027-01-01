# doc-examples

`docs/guide`・`docs/api` の Rust のコード例をコンパイルして検査する非公開クレート
（イシュー #1444）。公開 15 クレートの依存・同梱ファイルは変えない。

```bash
bash scripts/doc-examples-check.sh
```

CI では `cargo doc` ジョブが実行する（schedule では走らせない）。

## 仕組み

- md には何も足さない。例の本文は md が唯一の正。
- `src/manifest.rs` が登録表。文書中の Rust の fence を出現順に 1 つずつ載せ、補う前置き
  （`use`・プレースホルダ）か除外の理由を書く。
- `build.rs` が md を走査して登録表と照合し、前置きで包んだコードを `$OUT_DIR/doc_examples.rs`
  へ生成する。`tests/doc_examples.rs` が取り込む。
- 例ごとに `mod <ファイル名>_l<開き fence の行番号>` ができる。コンパイルエラーの mod 名から
  md の該当箇所が分かる（`guide_tutorial_l34` は `docs/guide/tutorial.md` の 34 行目）。
- 非推奨 API の使用は deny。文書が非推奨の API を案内していれば失敗する。

## fence の規約（`build.rs` が強制する）

| fence | 扱い |
|-------|------|
| `rust` | コンパイルして実行する（`Wrap::ITEMS` の例は `#[test]` が付かず、コンパイルだけ） |
| `rust,no_run` | コンパイルだけする |
| `rust,ignore` | 検査から外す。登録表の `Plan::Skip { reason }` に理由が要る |

次はビルドエラーになる: 登録表にない例・登録表にあって md にない例・先頭行が登録表と違う例・
理由が空の `Skip`・`should_panic` などの未対応の属性・言語名のない fence・`~~~` fence。

限界: 4 スペースの字下げだけのコードブロックは検出できない。Rust の例は fence で書く。

## 例を足す・外す

1. md に ```` ```rust,no_run ```` の例を足す（実行してよい例は `rust`）。
2. `src/manifest.rs` の同じファイルの並びに、出現順で 1 行足す。
   - 関数・trait 実装だけの例は `Wrap::ITEMS`。
   - 文を並べた例は `Wrap::FN`（`?` と末尾の `Ok(())` が使える）。`router` などの未定義の名前は
     `prelude` で補う。作るのが重い値は型注釈付きの `todo!()` にする。
   - 直前の例の続きは `Plan::Join`（同じ関数に連結する）。
3. 外す例は fence を `rust,ignore` にして `Plan::Skip { reason }` を書く。

検査に回した例がコンパイルできなければ、`ignore` に戻さず文書を直す。

## なぜ root workspace に入れないか

root に入れると cargo の feature 統合で core の plugin feature が `cargo build --workspace` へ
漏れ、pay-for-what-you-use の検証を歪める。`tests-e2e` と同じく空の `[workspace]` で独立させる。
依存はすべて `path` 指定と `tokio` だけで、新しい第三者 crate は足さない。

## Cargo.lock の扱い

`tools/doc-examples/Cargo.lock` はコミットしない（`.gitignore` の方針。`tests-e2e`・`templates/`・
`examples/` などの standalone workspace と同じで、コミットする例外は `benches/` の再現用だけ）。
lock は検査のたびに解決し直す。第三者の依存は `tokio` と path 依存の公開クレートが引く依存だけで、
新しい crate は足さない。依存の監査は `scripts/dep-audit.sh` が受け持ち、作業ツリーの外でこの workspace の
lock を生成して検査する（ここで解決した版はルートの lock と食い違うことがある）。
