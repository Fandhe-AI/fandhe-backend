# #1263: large keep-alive の RPS 比の食い違い（0.943 と 0.987）の切り分け

**手動専用**（CI には配線しない）。計測は 2026-12-17 に実施した（結果は第 5 節）。ハーネスは `benches/commit-compare.sh`、集計は `benches/lib/commit_compare.py`。
このファイルは計測手順・読み方・結果です。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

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
| 追加（任意） | `--extra fandhe-c=<SHA>`。commit 分解用。**`/bench/large` を持つ commit に限る**（持たない commit は起動時の応答の同等性検査で失敗する。`8a834063^` は `/bench/large` が無く失敗した）。#1222 だけの差は `f7cf3c24`（#1224。A に #1222 を足した木で、A との差は #1222 とテストのみ）で測る |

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
- **追加の腕（任意）**: `--extra fandhe-c=<f7cf3c24 の 40 桁>` で #1222 だけの差を測れる（上の注意を参照）。腕が 5 本になるため `--sessions` を 2 x 腕数の倍数（30 など）にする。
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

## 5. 結果

観測値で、環境差により揺れる。**この VM 組・この日・これらの commit の観測**であり、他の環境での値を保証しない。生ログは手元の保管場所に置き、リポジトリには入れていない。集計結果（JSON）は `benches/reports/issue1263-commit-compare.json`。

### 5.1 結論

1. **A/B の差は A/A 幅を超えた。** A（`dfbebca2`）/ B（`0d05941f`）の RPS 比は 3 組とも 0.958〜0.960（各組 30 セッションのうち、A が B を上回ったセッションは 0 件）。A/A 番兵 B'/B は 0.997〜1.001（組ごとの |中央値 - 1| の最大 0.0026、区間の半幅の最大 0.0056）。A/B の乖離（最小 0.040）は A/A 幅の約 15 倍。
2. **主因はコードの差で、#1222（`parse_route` の UTF-8 検証の集約）で説明できた。** #1222 だけを A に足した木（`fandhe-c` = `f7cf3c24`）は B と区別できない（`fandhe-c`/B = 0.997〜1.002、A/A 幅内）。`core-bench` の `run_until` 化（C と B の差の全部）は寄与が見えない。CPU/req も同じ向き（A/B = 1.040〜1.045、A が B より 4% 多く CPU を使う）。
3. **計測方法（スライス分離か交互か）は主因ではない。** #1091 方式（スライス分離・3 窓中央値、pair1 のみ）でも A/actix は 0.939 で、#1091 の 0.943 を再現した。交互のセッション方式でも A/actix は 0.939〜0.942。一方 B/actix は 0.979〜0.981（セッション）で #1237 の 0.987 の近傍。
4. **VM 組の差は小さい。** 同じバイナリでの組間のばらつき（組別中央値の最大 - 最小）は A/actix 0.003、B/actix 0.002、A/B 0.002。actix の絶対値も 173〜176 千 RPS で、組間差は約 1.5%。3 組は同じ日（2026-12-17）に直列で測ったため、**確認できたのは同日内の VM 組間差だけで、日の差の寄与は評価していない**。

したがって、食い違いの主因は **commit（#1222）** で、VM 組（同日内）・計測方法ではない。日の差は評価していないが、同じ日・同じ VM 組での A/B の差だけで 4% を説明できるため、日の差が主因である必要はない。ただし #1237 の 0.987 と今回の B/actix 0.979 の差（0.8 ポイント）は、このデータでは説明していない（#1237 は別の VM 組・別の日・24 セッション。今回の B/actix の組間幅 0.002 より大きい。特定できない）。

### 5.2 セッション方式の RPS 比（large-ka、c=256、30 セッション/組、除外 0）

| 比 | pair1 | pair2 | pair3 | 組間の最大 - 最小 |
|---|---:|---:|---:|---:|
| A / actix | 0.9394 | 0.9399 | 0.9420 | 0.0026 |
| B / actix | 0.9787 | 0.9793 | 0.9808 | 0.0021 |
| B' / actix（番兵） | 0.9764 | 0.9823 | 0.9835 | 0.0070 |
| fandhe-c / actix | 0.9848 | 0.9816 | 0.9828 | 0.0033 |
| **A / B** | **0.9603** | **0.9600** | **0.9579** | 0.0024 |
| B' / B（A/A） | 0.9974 | 0.9975 | 1.0008 | 0.0035 |
| fandhe-c / B | 1.0005 | 1.0018 | 0.9966 | 0.0052 |

- 区間（95%、参考）は `issue1263-commit-compare.json`。たとえば A/B は pair1 で 0.954〜0.968、B'/B は 0.994〜1.004。
- 絶対値（RPS の中央値）: actix 173〜176 千、B 170〜172 千、A 163〜165 千。
- CPU/req 比（中央値）: A/B 1.040〜1.045、B/actix 1.021〜1.026。

### 5.3 スライス方式（#1091 の再現、pair1 のみ。窓 3 つの中央値、腕ごと）

A/actix 0.9390、B/actix 0.9816、B'/actix 0.9960、fandhe-c/actix 0.9975、A/B 0.9567、B'/B 1.0147。腕あたり窓 3 つで、同じバイナリの B'/B が 1.5% ずれる（番兵が示すこの方式のノイズ）。スライス間の時間差は #1091 より短い（セルを 1 つに絞ったため）ので、ドリフトの再現としては弱い。

### 5.4 事前調査の確認

- `actix-ref`: 依存閉包（`cargo tree -p actix-ref`、VM 上）に `alloc-ref`・`mimalloc`・`jemalloc`・`fandhe-backend-*`・`rustc-hash` は無い。A の木と B の木でビルドした actix-ref の sha256 は一致した（`19215bc30cda…`）。actix は同一バイナリとして扱える。
- Linux 上の `build`・`pack`/`unpack`・`serve`・`drive-sessions`・`drive-slice` は動いた。組 2・3 は組 1 の `bins.tar.gz` を `put` → `unpack` し、sha256 を照合して使い回した。

### 5.5 計測条件

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-17（UTC）。VM 組 3 つ（直列。組ごとに作成・削除） |
| 構成 | 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネット、外部 IP なし）。サーバは CPU 1,2 固定 |
| 負荷 | oha 1.15.0、large-ka、c=256、1 窓 10 秒（warmup 2 秒）、毎回サーバ再起動、腕の順序は回転・反転 |
| 腕と commit | `fandhe-a` = `dfbebca2`、`fandhe-b` = `0d05941f`、`fandhe-bb` = `fandhe-b` の byte 同一コピー、`fandhe-c` = `f7cf3c24`、`actix` = `actix-ref`（B の木） |
| 実行ファイルの sha256（先頭 12 桁） | a `0ff01dfa772a`、b と bb `faa2a903607e`、c `23d45d134df3`、actix `19215bc30cda`（3 組とも同一） |
| ツールチェーン | rustc 1.100.1（`rust-toolchain.toml` の stable。A・B で同一） |
| ハーネスの commit | `b82bdcd6`（#1274 のマージ） |
| 除外 | 3 組とも 30 セッション中 0 件 |
| 費用（概算） | VM 約 2.6 時間 x 24 vCPU x 0.08 USD = 約 5 USD（ディスク・NAT は別で小額）。初回は `fandhe-c` に `8a834063^` を指定して応答の同等性検査で失敗し、約 27 分の VM を無駄にした（第 3 節の注意に反映） |

### 5.6 ADR-1 8.2 節への含意

- ADR-1 8.2 節（`docs/design/world-fastest-benchmark-definition-rationale.md`）の「large keep-alive が未達（0.943）」は **#1222 より前の commit の値**だった。#1222 を含む現行の main（B）では c=256 同士の RPS 比が 0.979〜0.981 で、T = 2.5% の閾値 0.975 を超える。
- CPU/req 比は B/actix = 1.021〜1.026 で、T = 2.5% の閾値 1.025 の前後。T = 4.0%（large-ka の実測 T、#1237）の下では充足する。ADR 側には大きい T を採る判断が入るため、この結果は ADR-1 の記述の更新（該当箇所へ追記した）にとどめ、閾値の選び方の判断は #1094 側に残す。

## 6. 既知の限界

- A と B は **別ビルド**（パスが埋め込まれ byte が違う）。A/B の差にはビルドのばらつきも含まれる。番兵 B'/B は **同一バイナリ**の対なので、ビルドのばらつきは A/A 幅に入らない。ビルド起因の差を疑うときは `--extra` で A の木を別ディレクトリから再ビルドした腕を足す。
- `actix` は B の木から 1 本。A の木の actix-ref は参考の sha256 のみで、計測には使わない。
- 手元（macOS）では `serve`・`drive`・`build` は動かない（Linux の `/proc`・`taskset` が要る）。手元で検査できるのは構文・引数・集計・`refs-check` まで。
- スライス方式の再現は第 3 節のとおり弱い。
- `fandhe-c` は A に #1222 だけを足した木（テストの差を含む）。#1222 の中のどの変更が効いたか（`parse_route` の UTF-8 検証の集約のどこか）は、この計測では分けていない。
- #1237 の 0.987 と今回の B/actix（0.979〜0.981）の約 0.8 ポイントの差は説明していない（VM 組・日・セッション数の違いのいずれか、または特定できない）。
