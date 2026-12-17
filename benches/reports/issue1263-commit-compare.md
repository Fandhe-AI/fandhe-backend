# #1263: large keep-alive の RPS 比の食い違い（0.943 と 0.987）の切り分け

**手動専用**（CI には配線しない）。ハーネスは `benches/commit-compare.sh`、集計は `benches/lib/commit_compare.py`。
このファイルは計測手順と読み方です。**結果欄（第 5 節）は計測前のため空**です。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 問い

large-ka（`/bench/large`・keep-alive・c=256）の fandhe / actix の RPS 比が、2 回の計測で食い違った。

| 計測 | commit | 比 | 方式 |
|---|---|---:|---|
| #1091 | `dfbebca2` | 0.943 | fandhe と actix を別スライスで順に計測、3 窓の中央値 |
| #1237 | `0d05941f` | 0.987 | 3 系統を毎セッション回転・反転、24 セッションの中央値 |

actix の絶対値はほぼ不変で、fandhe 側が +4〜5%。候補は次の 3 つで、計測で切り分ける。

1. **コードの差**: 間に #1222（`8a834063`、`request.rs` の `parse_route`）が入っている。
2. **方式の差**: スライス分離（ドリフト・順序）か、セッション交互か。
3. **VM 組・日の差**: 同じ commit でも組・日で揺れる。

## 2. 読む前に確かめた事実（静的。`git diff dfbebca2 0d05941f`）

- `dfbebca2` は `0d05941f` の祖先ではない（#1091 の PR の head）。A から B への木の差は次のとおりで、**binary に効くのは `crates/http/src/request.rs`（#1222）と `core-bench` の `main`（SIGTERM で正常終了する `run_until` への変更、#1139）**。
  - `crates/http/src/request.rs`: +243 行（`parse_route`）。`crates/http/src/lib.rs` は `#![forbid(unsafe_code)]` の追加のみ（コード生成に影響しない見込みだが、未検証）。
  - `crates/core/examples/core-bench.rs`: `bound.run().await` が `bound.run_until(shutdown_signal()).await` に変わった。#1222 と同じ側に混ざるため、**差が出たときに #1222 のせいと決めつけない**（第 4 節の追加の腕で分ける）。
- `actix-ref`: `benches/refs/actix-ref/src/main.rs` の差は `#[cfg(test)]` 以降（テスト）のみ、`Cargo.toml`・`[profile.*]`・`rust-toolchain.toml` は同一。`benches/refs/Cargo.lock` は新メンバ（`alloc-ref` とその依存）の追加のみで、既存パッケージの版の変更・削除は無い。
  - 確認: `bash benches/commit-compare.sh refs-check --a dfbebca2 --b 0d05941f`（終了コード 0 = binary に効く差なし）。`lock_added` が actix-ref の依存閉包に入らないことだけは、VM 上で `cargo tree -p actix-ref` で確かめる（手元では未実施）。
  - したがって actix は B の木から 1 本ビルドして全腕で共有する。A の木でビルドした actix-ref の sha256 は参考として `build-ref.json` に残す（パスが埋め込まれ byte 一致しないのが普通。一致しなくても異常ではない）。

## 3. 設計

### 腕

| 腕 | 中身 |
|---|---|
| `fandhe-a` | commit A（既定 `dfbebca2`）の `core-bench` |
| `fandhe-b` | commit B（既定 `0d05941f`）の `core-bench` |
| `fandhe-bb` | `fandhe-b` の byte 同一のコピー（A/A 番兵。`cmp` と来歴の sha256 で同一を確かめる） |
| `actix` | `actix-ref`（B の木） |
| 追加（任意） | `--extra fandhe-c=<SHA>`。commit 分解用（例: `8a834063^` と `8a834063`。#1222 だけの差を測る） |

- 各 commit は VM 上の clone に `git worktree` で展開し、**その木の** `rust-toolchain.toml`・`bench-compare` プロファイル（`build-profile.sh` の検査つき）・`Cargo.lock`（`--locked`）でビルドする。`rustc -vV` と各 sha256 は `build-ref.json` に残る。
- ハーネス本体（`baseline_2host.py`）は VM が clone した「このスクリプトを含む commit」（`BENCH_GIT_REF`）のものを使い、A・B の違いは実行ファイルだけにする。
- 腕の名前は `baseline_2host.py` の `BL_IMPLS` で差し替える（アロケータ比較 #1140 と同じ仕組み）。サーバと負荷生成機で並びが一致する必要があり、`CC_ARMS` で渡す（`run` が自動で設定する）。

### 方式

- **セッション方式**（主）: `drive --sessions N`。セッションごとに腕の順序を回転・反転し、毎回サーバを再起動して「warmup 2 秒 → 1 窓 10 秒」を測る。large-ka・c=256。N=24 が既定（腕 4 本なら 8 セッションで順序が 1 周するため 3 周）。**腕を足したら N を 2 x 腕数の倍数にする**（`run` が警告する）。
- **スライス方式**（#1091 の再現）: `--sessions` なし、腕ごとに `--runs 3` の窓の中央値。fandhe の腕（A・B・B'）と actix を **別の `measure` に分ける**（スライス 1 = fandhe の腕、スライス 2 = actix）。`run --slices` で自動実行。ただし #1091 は実装 4 つ x セル 4 つ x 接続数 4 点の長い計測で、スライス間の時間差が大きかった。今回はセルを 1 つに絞るためスライス間は短く、**ドリフトの再現としては弱い**（再現できなくても「スライス方式でない」とは言えない）。

### 集計（`analyze`）

- 比は **同じセッション内の腕の比** を出してから中央値を取る（A/actix・B/actix・B'/actix・A/B・B'/B）。RPS と CPU/req の両方。
- 1 腕でも条件 1（固定 CPU の最小コア busy >= 95%）・条件 4（エラー 0）で除外された窓があれば、そのセッション全体を外す（腕間の対を保つ）。除外は件数と理由を出す。有効セッションが 20 未満なら「参考のみ」と表示する。
- 区間（95%、中央値のブートストラップ。seed 固定）は参考。判定には使わない。
- 組間: 比のセッション中央値を組ごとに出し、組間の最大 - 最小を出す。
- **A/A 幅**: B'/B の「組ごとの |中央値 - 1| の最大」と区間の半幅の最大。
- 機械的な目安（`ab`）: A/B の組別中央値が **全組で同じ側** かつ **最小の |中央値 - 1| が A/A 幅を超える** とき `exceeds_aa_band: true`。これは「コードの差として扱ってよい候補」の目安で、判定ではない。

### 読み方の目安（結果が出たあと）

| 観測 | 解釈の候補 |
|---|---|
| A/B が A/A 幅を超え、全組で同じ側、B > A | コード差（#1222 か `run_until` か）。`--extra` の腕で分解する |
| A/B が A/A 幅内、スライス方式でのみ A/actix が低い | 方式（ドリフト・順序）の差 |
| A/B が A/A 幅内で、セッション方式の B/actix が組ごとに大きく動く | VM 組・日の差 |
| A/A 幅（B'/B）自体が大きい | その組は切り分けに使えない（環境ノイズ）。組を増やすか再計測 |

## 4. 計測手順（GCP。計測者が実行する）

前提: `benches/infra/README.md` の VPC・サブネット・IAP のファイアウォール・NAT が既にあること。**このスクリプトを含む commit は push 済み**であること（VM がそれを clone する）。VM の作成と削除は呼び出し側。

```bash
# 0. 手元: actix-ref に binary へ効く差が無いか（終了コード 0 = 差なし）
bash benches/commit-compare.sh refs-check --a dfbebca2 --b 0d05941f

# 1. 共通の環境変数（値は計測者が決める。リポジトリに書かない）
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_EXTERNAL_IP=none \
  BENCH_GCP_NETWORK=<network> BENCH_GCP_SUBNET=<subnet> \
  BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 \
  BENCH_GCP_MAX_RUN_DURATION=4h BENCH_RUN_TIMEOUT=200m \
  BENCH_GIT_REF=<このスクリプトを含む push 済み commit の 40 桁 SHA> BENCH_INFRA_OUT_BASE=<絶対パス>
A=<dfbebca2 の 40 桁>   # git rev-parse dfbebca2
B=<0d05941f の 40 桁>   # git rev-parse 0d05941f
OUT=<空か未作成の絶対パス>   # 組ごとに pair1 / pair2 / pair3 を作る

# 2. 組 1（ビルドする。--bins-tar へ成果物を回収する。--slices で #1091 方式も 1 組だけ回す）
export BENCH_RUN_ID=cc1
bash benches/infra/run.sh create && sleep 90
bash benches/commit-compare.sh run "$BENCH_RUN_ID" --out-dir "$OUT/pair1" --a "$A" --b "$B" \
  --bins-tar "$OUT/bins.tar.gz" --slices
bash benches/infra/run.sh destroy "$BENCH_RUN_ID"

# 3. 組 2・3（別の VM 組。run-id を変え、組 1 の成果物を put して使い回す）
export BENCH_RUN_ID=cc2
bash benches/infra/run.sh create && sleep 90
bash benches/commit-compare.sh run "$BENCH_RUN_ID" --out-dir "$OUT/pair2" --a "$A" --b "$B" --bins-tar "$OUT/bins.tar.gz"
bash benches/infra/run.sh destroy "$BENCH_RUN_ID"
# （組 3 も同様に BENCH_RUN_ID=cc3）

# 4. 手元の再集計（pair1 はスライスも含む）
bash benches/commit-compare.sh analyze \
  --pair "$OUT/pair1/sessions,$OUT/pair1/slices" --pair "$OUT/pair2/sessions" --pair "$OUT/pair3/sessions" \
  --cell large-ka --out "$OUT/commit-compare.json"
```

- `--dry-run` は計画だけを表示し gcloud を呼ばない。
- **ビルドの使い回し**: `run.sh` に VM 間の配布はなく、`get`（VM → 手元）と `put`（手元 → VM のホーム）だけがある。そこで `pack` で `bin/` と `build-ref.json` を tar.gz にし、手元へ回収して次の組で `put` → `unpack` する。`unpack` は tar の種別・名前を検査し、**sha256 を来歴と照合**し、`fandhe-bb` を `fandhe-b` から作り直す。使い回せるのは同じ OS イメージ・CPU アーキテクチャの組（動的リンクの glibc 差で動かない場合は組ごとにビルドする。`--bins-tar` を付けなければ組ごとにビルドし、`build-ref.json` の sha256 を人手で突き合わせる）。
- **並列**: 3 組は別の run-id・別の VM 組なので並列に回せる（組 2・3 は組 1 の `bins.tar.gz` ができてから）。費用・上限は `benches/infra/README.md` と月の予算に従う。
- 1 回の `run` が出す生データは `<out-dir>/sessions/{client-1.out,server-1.log}`、`slices/{client-1,2.out,server-1,2.log}`（`--slices` のとき）、`build-ref.json`、`env-manifest-*.json`、`commit-compare.json`。
- **追加の腕（任意）**: `--extra fandhe-c=<8a834063 の親>` と `--extra fandhe-d=<8a834063>` で #1222 だけの差を測れる。腕が 5〜6 本になるため `--sessions` を 2 x 腕数の倍数（30・36 など）にする。
- 後始末: instances・disks・addresses・resource-policies・routers が 0 件であることを確かめる（`benches/infra/README.md`）。

### 所要時間の再見積もり（実測前の見積もり。環境で揺れる）

| 区間 | 目安 |
|---|---|
| 組あたりのビルド（A・B の core-bench と actix-ref x 2。クリーンな target） | 15〜25 分（組 1 のみ。使い回せば `put`・`unpack` で 1〜2 分） |
| セッション（4 腕 x 24 セッション x 約 15〜18 秒） | 約 25〜30 分 |
| スライス（#1091 方式、`--slices`。2 回の `measure`） | `measure` ごとの準備を含め 約 10〜15 分 |
| `measure` ごとの bootstrap・環境マニフェスト（2 VM） | 3〜5 分 |
| 組あたりの合計 | 組 1: 約 60〜80 分、組 2・3: 約 35〜45 分（VM 稼働時間はこの数値に create・destroy の数分を足す） |

3 組を直列に回すと約 2.5〜3.5 時間、組 2・3 を並列にすれば約 1.5〜2 時間。`BENCH_GCP_MAX_RUN_DURATION=4h` に収まる。

## 5. 結果（計測後に記入）

| 項目 | 値 |
|---|---|
| 実施日・VM 組 | （未計測） |
| A・B の commit と sha256（`build-ref.json`） | （未計測） |
| A/actix・B/actix・B'/actix（セッション中央値、組別） | （未計測） |
| A/B（組別）・A/A 幅（B'/B） | （未計測） |
| スライス方式の A/actix（pair1） | （未計測） |
| 解釈（第 3 節の表に照らす） | （未計測） |

## 6. 既知の限界

- A と B は **別ビルド**（パスが埋め込まれ byte が違う）。A/B の差にはビルドのばらつきも含まれる。番兵 B'/B は **同一バイナリ**の対なので、ビルドのばらつきは A/A 幅に入らない。ビルド起因の差を疑うときは `--extra` で A の木を別ディレクトリから再ビルドした腕を足す。
- `actix` は B の木から 1 本。A の木の actix-ref は参考の sha256 のみで、計測には使わない。
- 手元（macOS）では `serve`・`drive`・`build` は動かない（Linux の `/proc`・`taskset` が要る）。手元で検査できるのは構文・引数・集計・`refs-check` まで。
- スライス方式の再現は第 3 節のとおり弱い。
