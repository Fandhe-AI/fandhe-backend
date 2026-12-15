# イシュー #1140: アロケータの選択肢の効果と依存側の unsafe 増分

計画 v4 の L6b。グローバルアロケータ（mimalloc・jemalloc）を、システムアロケータ（glibc の malloc）を対照にして M1（飽和時の RPS・CPU/req）と M3（p99・負荷時 RSS）で前後比較し、依存側の unsafe 増分を数えた。
**単発の計測**（VM は 1 組・1 日）で、同日・同 VM 組の相対比較としてだけ読む。結果は `Closes #1140` の受け入れ条件（効果の数値と unsafe 増分の併記、既定構成の不変）を満たす。

## 結論（断定を避けた読み）

- **効く条件は限られる**。大応答（約 3.5 KB の JSON + 追加ヘッダ 10 本、keep-alive）だけで、CPU/req は mimalloc で約 7%、jemalloc で約 9% 低く、RPS は +8〜10%、p99 は約 8〜10% 低い。有効 6 ラウンドとも同符号で、A/A の差（-0.4%）と T（2.5%）を大きく超える
- 2 バイトの応答（keep-alive）は差を検出できない（-0.4〜+0.2%、符号も割れる）。毎回張り直す接続は mimalloc -2.5%・jemalloc -1.8% と 6/6 ラウンドで同符号だが、T = 2.5% 付近かそれ未満で、効果ありとは言わない（参考）
- **RSS はアロケータで違う**。負荷時の最大 RSS は、mimalloc が glibc より +33〜58%（9.3 → 14.5 MiB など、絶対値は 3〜6 MiB 増）、jemalloc は +4%〜-12% で一定の向きがない。大応答で効く分のメモリを mimalloc は払っている
- **unsafe の増分**: 実行バイナリにリンクされる依存の Rust の unsafe は mimalloc で 35 箇所、jemalloc で 133 箇所（geiger の used は 19 と 47）。さらに C 本体が mimalloc で約 4.4 万行、jemalloc で約 10.6 万行同梱され、これは Rust の unsafe 計数に入らない。バイナリサイズは +16.5%（mimalloc）・+54.8%（jemalloc）
- **推奨の形**: 公開クレートの既定依存には入れない。応答が大きいサービスの利用者が、自分のバイナリで 1 行（下記）を書いて採用を検討する。unsafe・C 本体の増分と RSS の増加を許容できる場合のみ

```rust
// 利用者のバイナリ（fandhe の依存ではなく、利用者自身の Cargo.toml に mimalloc を足す）
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
```

## 条件

- サーバ c3-standard-8（固定 CPU 1,2、tokio の worker は 2）、負荷生成 c4-standard-16、同一サブネットの内部 IP、oha 1.15.0。GCP の asia-northeast1-b
- 計測用バイナリ `benches/refs/alloc-ref`: `crates/core/examples/core-bench.rs` を build.rs が複製して取り込み、`#[global_allocator]` の 1 行だけを feature で切り替える。**全腕が同じ Cargo.lock・`bench-compare` プロファイル**（LTO fat・codegen-units 1）。mimalloc 0.1.52（`libmimalloc-sys` 0.1.49、既定 feature のみで `secure` は無効）、tikv-jemallocator 0.8.0（jemalloc 5.4.0、既定の設定。`background_threads` 等のチューニングは未実施）
- 腕: `glibc`（対照）・`glibcaa`（glibc と同一バイナリのコピー、実行内の A/A）・`mimalloc`・`jemalloc`。4 腕を別ポートで同時起動し、同時に負荷を受けるのは 1 腕だけ
- 6 ラウンド。**ラウンドごとにサーバを起動し直し**、腕の順を入れ替えた（ラテン方陣 4 + 逆順 2）。各点は接続 256・10 秒 x 3 回の中央値（点ごとに 2 秒の暖機）。接続 256 は #1091 で 4 実装とも飽和した点。飽和は最小コア busy で確認（全点 99.3% 以上、下表。RPS の伸びは単一点のため未検証）
- セル: `plaintext_small` keep-alive、`json_headers_kb` keep-alive、`plaintext_small` 毎回張り直し。差は「同じラウンド内の glibc に対する比」の中央値（符号がそろったラウンド数を併記）
- RSS: 負荷窓内の `VmRSS` の最大（1 秒間隔）。プロセスは 1 ラウンド内で 3 セルを順に（small-ka → large-ka → small-rc）受けるため、後のセルの RSS には前のセルで確保した分が残りうる。**セル間の RSS の絶対値は比べない**（同じセルの腕間の比だけを読む）
- バイナリサイズ: glibc 1,002,344 / mimalloc 1,167,320 / jemalloc 1,551,936 バイト（`bench-compare`、`strip = debuginfo`）。ビルドは同一 commit で VM 上

### 実測の全表（6 ラウンド、腕の並びはラウンドごとに入れ替え）

- サーバ c3-standard-8・固定 CPU 1,2、負荷生成 c4-standard-16、oha oha 1.15.0。各点は 10s x 3 回の中央値、点ごとに先頭 2s の暖機
- 差は同じラウンド内の glibc に対する比の中央値（CPU/req・p99・RSS は負なら良い、RPS は正なら良い）。「同符号」は符号がそろったラウンド数 / 全ラウンド数

| 応答 | 接続寿命 | 接続数 | 腕 | RPS | CPU/req（µs） | CPU/req 差 | RPS 差 | p99（µs） | p99 差 | 最大 RSS（MiB） | RSS 差 | 同符号（CPU） | 飽和（最小コア%） | 生成機 CPU% | エラー | 有効 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| json_headers_kb | keep_alive | 256 | glibc | 156083 | 13.12 | - | - | 2521 | - | 9.3 | - | - | 100.0 | 17.6 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| json_headers_kb | keep_alive | 256 | glibcaa | 157316 | 13.02 | -0.4% | +0.4% | 2505 | -0.6% | 9.7 | +1.7% | 5/6（全6） | 100.0 | 17.8 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| json_headers_kb | keep_alive | 256 | mimalloc | 169327 | 12.11 | -7.2% | +8.0% | 2312 | -7.9% | 14.5 | +57.2% | 6/6（全6） | 100.0 | 18.8 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| json_headers_kb | keep_alive | 256 | jemalloc | 171819 | 11.94 | -8.9% | +10.0% | 2282 | -9.7% | 9.8 | +3.9% | 6/6（全6） | 100.0 | 19.1 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | keep_alive | 256 | glibc | 237235 | 8.57 | - | - | 1622 | - | 7.2 | - | - | 100.0 | 19.9 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | keep_alive | 256 | glibcaa | 236446 | 8.61 | +0.3% | -0.2% | 1636 | +0.5% | 7.5 | +2.3% | 5/6（全6） | 100.0 | 19.9 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | keep_alive | 256 | mimalloc | 236295 | 8.59 | +0.2% | -0.4% | 1638 | +1.0% | 13.1 | +58.3% | 3/6（全6） | 100.0 | 19.9 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | keep_alive | 256 | jemalloc | 238087 | 8.55 | -0.4% | +0.4% | 1622 | -0.0% | 6.9 | -5.6% | 4/6（全6） | 100.0 | 19.9 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | reconnect_each | 256 | glibc | 66527 | 32.97 | - | - | 2999 | - | 9.1 | - | - | 99.3 | 25.7 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | reconnect_each | 256 | glibcaa | 66163 | 33.11 | +0.6% | -0.4% | 3015 | +0.4% | 9.0 | -0.6% | 5/6（全6） | 99.3 | 25.6 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | reconnect_each | 256 | mimalloc | 68916 | 32.12 | -2.5% | +3.6% | 2923 | -2.5% | 11.7 | +32.5% | 6/6（全6） | 99.7 | 26.8 | 0 | 有効（RPS 伸びは単一点のため未検証） |
| plaintext_small | reconnect_each | 256 | jemalloc | 68066 | 32.44 | -1.8% | +2.4% | 2950 | -1.7% | 7.7 | -11.8% | 6/6（全6） | 99.6 | 26.4 | 0 | 有効（RPS 伸びは単一点のため未検証） |

**接続数が 1 点のため、飽和条件のうち「次の接続数への RPS の伸び < 3%」を検証できない。判定はすべて参考（M1 の飽和の確認は最小コア busy で代用）**
「有効」は M1 の飽和条件（サーバ固定 CPU の最小コア busy >= 95%、生成機 CPU < 70%、エラー 0）を満たす点。満たさない点は理由付きで参考値に留め、下の判定から外す

#### 判定の目安（接続数 256 の点）

T = 2.5%（#1090 の 2 ワーカ・サーバ CPU 固定の A/A）。A/A は同一バイナリ（glibcaa）の差で、この実行のノイズ幅を示す。

| 応答 | 接続寿命 | A/A の CPU/req 差 | mimalloc の CPU/req 差 | jemalloc の CPU/req 差 | 読み |
|---|---|---|---|---|---|
| plaintext_small | keep_alive | +0.3% | +0.2% | -0.4% | mimalloc: 参考: 差を検出できない / jemalloc: 参考: 差を検出できない |
| plaintext_small | reconnect_each | +0.6% | -2.5% | -1.8% | mimalloc: 参考: 差を検出できない / jemalloc: 参考: 差を検出できない |
| json_headers_kb | keep_alive | -0.4% | -7.2% | -8.9% | mimalloc: 参考: 改善（有効 6 ラウンドとも同符号） / jemalloc: 参考: 改善（有効 6 ラウンドとも同符号） |

読み方: p99 は有効な反復（3 回）の p99 自体の中央値をラウンド値とし、それをラウンド間で中央値にした。CPU/req はサーバ VM のマシン全体（user+nice+sys+irq+softirq）を完了数で割った値。今回は 6 ラウンド x 12 点（各 3 反復）がすべて飽和条件を満たし、除外した反復・ペアは 0 件。判定は反復ごとの窓で飽和条件を確かめ、無効な反復を外してから集約し、さらにラウンドごとの有効性でペアを外す。A/A の差の絶対値が最大でも 0.6%（6 ラウンドの中央値）で、実行内のノイズは T = 2.5%（#1090）より十分小さかった。

## 依存側の unsafe 増分

対象: benches/refs の alloc-ref（feature なしが対照）。Rust の unsafe は scripts/unsafe-triage.sh と同じ正規表現で数えたソース上の箇所数（テスト・例も含む）。
geiger 列は cargo geiger 0.13 の used unsafe（関数・式・impl・trait・メソッドの合計。geiger が報告しない build 専用の依存は「対象外」、未導入なら「未導入」）。geiger は新しい構文のファイルを解析できず過小になりうる。
**C/C++ 本体は Rust の unsafe 計数に入らない**ため、同梱の C/C++ の行数（空行・コメント込み）を別に示す。
区分「リンク」はバイナリに入る依存、「ビルド時」は build.rs の道具で実行バイナリには入らない。

### feature `mimalloc`

| 追加パッケージ | 版 | 区分 | Rust の unsafe 箇所 | geiger used | 同梱 C/C++ 行数 |
|---|---|---|---|---|---|
| cc | 1.4.4 | ビルド時 | 18 | 対象外 | 15 |
| find-msvc-tools | 0.1.11 | ビルド時 | 55 | 対象外 | 0 |
| libmimalloc-sys | 0.1.49 | リンク | 18 | 0 | 43867 |
| mimalloc | 0.1.52 | リンク | 17 | 19 | 0 |
| shlex | 2.0.1 | ビルド時 | 6 | 対象外 | 0 |
| **リンク合計** | | | **35** | **19** | **43867** |
| ビルド時合計 | | | 79 | 対象外 | - |

### feature `jemalloc`

| 追加パッケージ | 版 | 区分 | Rust の unsafe 箇所 | geiger used | 同梱 C/C++ 行数 |
|---|---|---|---|---|---|
| cc | 1.4.4 | ビルド時 | 18 | 対象外 | 15 |
| find-msvc-tools | 0.1.11 | ビルド時 | 55 | 対象外 | 0 |
| shlex | 2.0.1 | ビルド時 | 6 | 対象外 | 0 |
| tikv-jemalloc-sys | 0.8.0+5.4.0-1-g27ab18cd0c6e61b78bd38b900d106509f257fd72 | リンク | 34 | 0 | 106068 |
| tikv-jemallocator | 0.8.0 | リンク | 99 | 47 | 0 |
| **リンク合計** | | | **133** | **47** | **106068** |
| ビルド時合計 | | | 79 | 対象外 | - |


読み方:

- **C/C++ 本体は Rust の unsafe 計数に入らない**。mimalloc・jemalloc とも `-sys` クレートが C を同梱してビルドし、実行バイナリにリンクされる。実質の増分は上の Rust の箇所数より大きく、監査対象は C の行数（約 4.4 万・約 10.6 万）に及ぶ
- 「リンク」はバイナリに入る依存、「ビルド時」は `build.rs` 用の道具（`cc`・`find-msvc-tools`・`shlex`）で実行バイナリには入らない
- geiger の「対象外」は geiger が報告しない build 専用の依存。used は呼び出しグラフで使われる分だけを数え、`-sys` は `extern` 宣言中心のため 0。geiger 0.13 は新しい構文のファイルを解析できず過小になりうる（計測時に警告あり）。unsafe-triage 方式の箇所数はテスト・例・コメント中の語も数えるため過大になりうる。どちらも傾向として読む
- 既存の公開クレート側の依存込み unsafe 計数（`scripts/unsafe-deps-baseline.json`）は **変わらない**（下の AC5）。本表は `benches/refs` の standalone workspace のみの増分

## 受け入れ条件（AC5: 既定構成の不変）

アロケータは `benches/refs`（root から exclude された別 workspace、専用の `deny.toml`）の optional feature にだけ入り、root・公開クレートのグラフには現れない。

| 確認 | 結果 |
|---|---|
| `crates/`・root の `Cargo.toml`・`Cargo.lock`・`deny.toml`・unsafe baseline の差分（#1091 の branch との比較） | 0 件 |
| 公開クレート `fandhe-backend-core` の normal 依存（`cargo tree -e normal`、重複除く） | 13 件（変更前後で同じ。差分ファイルが 0 のため） |
| root の依存グラフ（normal・build）に mimalloc・jemalloc を含む件数 | 0 件 |
| `scripts/unsafe-triage.sh`（ベースライン更新なし） | 「baseline から変化なし」（依存 292 パッケージ・153 crate・48215 箇所） |
| `scripts/dep-audit-refs.sh`（benches/refs の cargo deny・cargo audit） | 正常終了 |
| `core-bench`・`axum-ref` 等の既定構成バイナリ | 入力（`crates/`・root の lock・プロファイル）が無変更のため同一ビルド。バイナリサイズは同じビルド条件で変わらない |

## 限界

- **単発**（VM は 1 組・1 日）。絶対値は VM 組で動く。6 ラウンドの同符号と A/A の小ささを根拠に大応答の改善は読めるが、他の VM 組・他の日での再現は未確認
- 接続数は 256 の 1 点。M1 の飽和 4 条件のうち「次の接続数への RPS の伸び < 3%」は本計測では検証していない（最小コア busy 99.3% 以上・生成機 CPU 20% 前後・エラー 0 は確認）。間接の根拠は #1091 の掃引（`core-bench`、接続 128 → 256 の RPS 伸びは小応答 keep-alive で +0.2%、大応答で +0.1%、毎回張り直しで 0.0%）だが、アロケータ入りのバイナリでの掃引は未実施で、そのため判定は参考として読む。応答は 3 種のみで、実アプリのアロケーションパターン（JSON 処理・DB 結果・TLS 等）は含まない。`core-bench` のハンドラは単純で、アロケータの差が出やすい構成は大応答の組み立て（`Vec` と追加ヘッダ）に限られる
- ワーカ 2・固定 CPU 1,2 の条件のみ。コア数が多い環境でのアロケータの競合・キャッシュ（mimalloc・jemalloc は共にスレッドローカル）の効き方は未確認
- mimalloc の `secure`・jemalloc の `background_threads`・`dirty_decay_ms` 等のチューニング、snmalloc 等の他候補は未実施（計画の範囲は mimalloc・jemalloc）
- RSS は 1 秒間隔のサンプルの最大で、プロセス内のセルの順序の影響を受ける（上記）。アイドル時 RSS・長時間稼働後の RSS の増加（断片化）は測っていない
- 計測した commit は #1091 のハーネス（PR #1224）のマージ前の branch の上のもの。その後の #1091 側の変更（`core-bench` の 405 応答の検査など）は計測した `/health`・`/bench/large` の経路に触れない。本 PR は #1224 のマージ後の main に載せ直した
- 費用: VM 2 台（c3-standard-8 + c4-standard-16）約 65 分と NAT。見積もりは 3 USD 前後（1 回の上限 10 USD 以内）
- 生データ（`client-*.out`・`server-*.log`・環境マニフェスト 2 件）は git に入れない。6 ラウンド分の tar.gz の sha256 先頭 16 桁: `74fae3b07d04cb37`

## 再現手順

前提: `gcloud` の認証済みプロジェクト、`bench-net` / `bench-subnet`、Cloud NAT と Cloud Router（外部 IP なしの VM が apt・crates.io に出るため）、`BENCH_GCP_EXTERNAL_IP=none`、`BENCH_GCP_MAX_RUN_DURATION` は必ず短く（2h）。`BENCH_RUN_TIMEOUT` はそれより短く（100m）。

1. VM 作成: `BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 BENCH_GIT_REF=<push 済みの commit> benches/infra/run.sh create`、60〜90 秒待つ
2. `run.sh prepare <run-id>`、続けて `run.sh detach <run-id> build -- bash benches/alloc-compare.sh build`（約 5 分。`status <run-id> build` が 0 になるまで待つ）
3. 計測（ラウンドごとに 1 回の `measure`。各 `measure` は前の `client.out` / `server.log` を消すため、終わるたびに `client-<n>.out`・`server-<n>.log` として回収する）:
   `BENCH_SERVER_CMD='bash benches/alloc-compare.sh serve --max-seconds 900' run.sh measure <run-id> -- bash benches/alloc-compare.sh drive [--install-oha] --impls "<腕の並び>" --cells "small-ka large-ka small-rc" --conns "256" --duration 10 --warmup 2 --runs 3`。腕の並びは `glibc glibcaa mimalloc jemalloc` を毎回入れ替える（本計測は 6 通り。1 ラウンド約 8 分）
4. 後片付け: VM、Cloud NAT、Cloud Router の順に削除し、`gcloud compute instances / disks / addresses / resource-policies / routers list` の 5 種が空（終了コード 0・標準エラー空）であることを確認する
5. 手元で `bash benches/alloc-compare.sh summarize --run-dir <回収したディレクトリ> [--json-out <json>]`、unsafe の増分は `bash benches/alloc-unsafe.sh`
