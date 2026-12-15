# 推奨ビルド設定と PGO

自分のサーババイナリを速くしたい利用者向けのガイドです。release profile の推奨設定、PGO の手順、
BOLT とアロケータの扱いをまとめます。**効果の小さい項目は小さいと書きます。**

数値はすべて、本リポジトリの測定レポートからの転記です。いずれも単発の計測（VM 1 組・1 日）の
同日相対比較で、最小ハンドラ（`core-bench`）・ワーカ 2・CPU 2 コア固定という条件の値です。
自分のアプリでの効果は、自分の負荷で測って確かめてください。

## まとめ

| 項目 | 推奨 | 効果 | 代償 | 出典 |
|------|------|------|------|------|
| LTO fat・`codegen-units = 1` | 推奨（`templates/app` に入っている） | 未測定 | ビルド時間の増加 | なし（未測定） |
| PGO | 任意 | CPU/req が最大で約 1.5% 減（PGO 単独）。確定とは言えない小ささ | 学習手順、profdata の保管、rustc 更新ごとの採り直し | [issue1139-pgo-bolt.md](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1139-pgo-bolt.md) |
| BOLT | 非推奨 | 単独では効果を確定できない | ファイルサイズ 4.4 倍、再現に実行時パスの固定が要る | 同上 |
| アロケータ（mimalloc・jemalloc） | 任意 | 大きい応答でのみ CPU/req が 7〜9% 減。小さい応答は差を検出できない | RSS 増、unsafe と C 本体の増分、バイナリサイズ増 | [issue1140-allocator.md](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1140-allocator.md) |

## 推奨ビルド設定

`templates/app/Cargo.toml` の release profile は次のとおりです。

```toml
[profile.release]
lto = "fat"
codegen-units = 1
```

- `lto = "fat"` はクレート間をまたぐ最適化（インライン化など）を有効にします。`codegen-units = 1` は
  コード生成を単一の単位にして最適化の機会を増やします。代償はリンク時間とビルド時間の増加です
- **この 2 つ自体の効果は測っていません。** 出典の PGO・アロケータの計測は
  `bench-compare` profile（LTO fat・`codegen-units = 1`）で行っています。リポジトリ直下の
  `[profile.release]`（受け入れ判定 `bench-accept.sh` が使う）は `lto = true`（fat と同じ）で、
  `codegen-units` だけが既定（16）のままです。数値を再現・比較するときは、対象の計測がどちらの設定かを
  そろえてください
- `opt-level` は release 既定（3）のままで構いません
- **`panic = "abort"` にしないでください。** コアは診断シンクなど利用側コードの panic を
  `catch_unwind` で境界内に留めます。`abort` では捕捉できず、1 件の panic でプロセス全体が落ちます。
  `panic` は書かず、既定の unwind のままにします

## PGO

PGO（プロファイル誘導最適化）は、実際の負荷で採ったプロファイルをもとに再ビルドする手法です。

### 効果は小さい

- 測定（keep-alive、CPU/req はマシン全体）では、PGO 単独で `plaintext_small` が -0.4%、
  `json_headers_kb` が -1.5% でした。判定の閾値 2.5% には届かず、「改善の傾向」であって確定ではありません
- プロセスの user CPU/req は PGO 単独で -0.9%・-4.1% です。固定 CPU の時間の 60〜70% は kernel 側のため、
  全体では薄まります。ハンドラのユーザー処理が重いアプリでは効果が大きくなる見込みですが、未測定です
- 学習負荷と評価負荷が同じ経路だったため、これらの値は上限寄りの見積もりです
- 計測は Linux x86_64 で行いました

### 手順

`templates/app` を例にします。手順は macOS（aarch64、rustc 1.100.1）で実際に通して確認しています。

1. 前提として `llvm-tools` コンポーネントを入れます。`llvm-profdata` は rustup の sysroot にあります。

   ```bash
   rustup component add llvm-tools
   HOST=$(rustc -vV | sed -n 's/^host: //p')
   PROFDATA="$(rustc --print sysroot)/lib/rustlib/$HOST/bin/llvm-profdata"
   PGO_DIR=$(mktemp -d)   # 絶対パスのディレクトリ。profdata は後で保管する
   ```

2. 計装ビルドをします。`--target` を明示すると RUSTFLAGS がビルドスクリプトや proc-macro に効かず、
   計装の対象が実行バイナリに限られます。

   ```bash
   cd templates/app
   RUSTFLAGS="-Cprofile-generate=$PGO_DIR" cargo build --release --target "$HOST"
   ```

3. 計装バイナリを起動し、本番に近いリクエストを流します。学習負荷が本番の経路と違うと効果が出ません
   （逆効果になりうる）。学習に本番の実トークンや個人情報を使わないでください。

   ```bash
   PORT=3000 ./target/$HOST/release/fandhe-backend-template-app &
   APP_PID=$!
   until curl -s -o /dev/null http://127.0.0.1:3000/todos; do sleep 0.1; done
   for i in $(seq 1 300); do
     curl -s -X POST http://127.0.0.1:3000/todos -d '{"title":"t"}' >/dev/null
     curl -s http://127.0.0.1:3000/todos >/dev/null
     curl -s http://127.0.0.1:3000/todos/1 >/dev/null
   done
   ```

4. **正常終了させます。** プロファイル（`.profraw`）は正常終了時にしか書かれません。`templates/app` は
   SIGINT（Ctrl+C）で `run_until` を抜けて終了します。SIGKILL や、テンプレートが処理しない SIGTERM では
   書かれません。自分のアプリで SIGTERM を使うなら、`run_until` に SIGTERM の待機を渡してください。

   終了を待ってから次へ進みます（書き出しの完了前に統合すると、プロファイルが欠けます）。

   ```bash
   kill -INT "$APP_PID"
   wait "$APP_PID"
   ```

5. プロファイルを統合します。

   ```bash
   "$PROFDATA" merge -o "$PGO_DIR/merged.profdata" "$PGO_DIR"
   ```

6. プロファイルを使って再ビルドします。`-pgo-warn-missing-function` は、プロファイルに記録のない関数を
   警告で知らせます。`templates/app` を上の学習負荷で試すと約 200 件出ました（rustc 1.100.1・macOS
   aarch64。大半は学習で通らない OpenAPI 配信やエラー経路の関数）。件数は学習の範囲と依存の構成で
   変わるため、件数ではなく、本番で重い経路の関数（自分のハンドラなど）が警告に含まれていないかを見てください。

   ```bash
   RUSTFLAGS="-Cprofile-use=$PGO_DIR/merged.profdata -Cllvm-args=-pgo-warn-missing-function" \
     cargo build --release --target "$HOST"
   ```

   成果物は `target/$HOST/release/` に出ます。

### 運用上の注意

- profdata はソースから導けないビルドの入力です。**同じ profdata なら同じバイナリになります**
  （測定で sha256 一致を確認）が、プロファイルを採り直すと別のバイナリになります。再現ビルドや来歴を
  気にするなら、profdata を成果物として保管し、sha256 を記録してください
- rustc を更新したら採り直してください。古い profdata は黙って効かなくなることがあります
- コードを変えた関数のプロファイルは使われません。コードが大きく変わったら採り直します

出典: [`benches/reports/issue1139-pgo-bolt.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1139-pgo-bolt.md)

## BOLT は非推奨

BOLT（リンク後のバイナリのレイアウト最適化）は手順を載せません。

- 単独では CPU/req の区間が 1 を含み、効果を確定できませんでした（-0.2%・-1.0%）。PGO と組み合わせても
  最大 -2.4% で、閾値 2.5% に届きません
- ファイルサイズが 4.4 倍になります
- 出力に実行時のコマンドライン（入出力のパス）を埋め込むため、パスを揃えないと同じ入力から同じ出力になりません
- 署名・来歴の対象は BOLT 後のバイナリにする必要があります。Linux の ELF 専用で、`--emit-relocs` 付きの
  リンクが前提です。BOLT のツールの入手経路も来歴の入力になります

試す場合は [`benches/reports/issue1139-pgo-bolt.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1139-pgo-bolt.md) と計測スクリプト
[`benches/pgo-bolt.sh`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/pgo-bolt.sh) を参照してください。

## アロケータの選択肢

フレームワークは、アロケータを既定の依存に入れません（依存と unsafe を増やさないため）。使いたい場合は
自分の `Cargo.toml` に依存を足し、`main.rs` で `#[global_allocator]` を書きます。どちらか一方だけです
（`#[global_allocator]` はバイナリ全体で 1 つ）。

mimalloc（`Cargo.toml` に `mimalloc = "0.1"`）:

```rust,ignore
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
```

jemalloc（`Cargo.toml` に `tikv-jemallocator = "0.8"`）:

```rust,ignore
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;
```

測定結果（システムアロケータ glibc を対照に、同じラウンド内の比の中央値、6 ラウンド）:

| 応答（keep-alive 以外は明記） | mimalloc の CPU/req | jemalloc の CPU/req |
|------|------|------|
| 大応答（約 3.5 KB の JSON + 追加ヘッダ 10 本） | -7.2%（RPS +8.0%、p99 -7.9%） | -8.9%（RPS +10.0%、p99 -9.7%） |
| 2 バイトの応答 | +0.2%（差を検出できない） | -0.4%（差を検出できない） |
| 2 バイトの応答（毎回接続を張り直す） | -2.5%（閾値付近以下で参考） | -1.8%（同左） |

代償:

| | mimalloc | jemalloc |
|---|---|---|
| 負荷時の最大 RSS | +33〜58%（絶対値で 3〜6 MiB 増） | +4%〜-12%（向きが一定でない） |
| 追加でリンクされる Rust の unsafe 箇所 | 35（geiger used 19） | 133（geiger used 47） |
| 同梱される C 本体（unsafe 計数に入らない） | 約 4.4 万行 | 約 10.6 万行 |
| バイナリサイズ | +16.5% | +54.8% |

効くのは応答が大きいときだけです。小さい応答では差を検出できませんでした。RSS の増加と、unsafe・C 本体の
増分（`cargo audit`・`cargo deny` の監査対象も増えます）を許容できる、応答の大きいサービスでだけ検討してください。
計測した版は mimalloc 0.1.52、tikv-jemallocator 0.8.0（既定設定、チューニングなし）で、条件はワーカ 2・
固定 CPU 2・接続 256 の 1 点です。コア数が多い環境や実アプリのアロケーション傾向では未確認です。

出典: [`benches/reports/issue1140-allocator.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1140-allocator.md)

## 関連

- テンプレート: [`templates/app/`](https://github.com/Fandhe-AI/fandhe-backend/tree/main/templates/app)
- 数値の出典（測定条件・限界を含む）: [`benches/reports/issue1139-pgo-bolt.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1139-pgo-bolt.md)・
  [`benches/reports/issue1140-allocator.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/benches/reports/issue1140-allocator.md)
