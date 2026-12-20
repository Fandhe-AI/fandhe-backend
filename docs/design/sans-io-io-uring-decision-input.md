# sans-IO 化（L4）と io_uring（L5）に進むかの判断材料

## 0. 状態・位置づけ

- イシュー #1115。**判断材料であり、決定ではない**。決定は #1116 で人が出す（選択肢の番号は #1116 と同じ。1: 両方に進む、2: sans-IO 化のみ、3: 進まない）。
- **決定の結果（2026-12-15、#1116）**: 3（進まない）。再開条件は 4.3 節。以下の本文は決定前の記述のまま残す。
- 本書は L4 の設計（#1132）と ADR-4 の草案（#1134）には踏み込まない。どちらも #1116 の決定の後に動く。
- 計画の正本は [`world-fastest-plan.md`](./world-fastest-plan.md)（L4・L5 は 4.4・4.6 節、Phase 2 は 6 章）。
- 入力（数値は下記の正本から計算し直した。表を手で写していない）:
  - 上限プローブ: [`data/issue1071-probe-perf/result.json`](../../benches/reports/data/issue1071-probe-perf/result.json)（正本）と [`issue1072-probe-ceiling.md`](../../benches/reports/issue1072-probe-ceiling.md)（確定版）
  - S1・S3: [`world-fastest-spikes.json`](../../benches/reports/world-fastest-spikes.json)（正本）・[`world-fastest-spikes.md`](../../benches/reports/world-fastest-spikes.md)、[`issue1100-s1-2host.md`](../../benches/reports/issue1100-s1-2host.md)、[`issue1101-l1-breakdown.md`](../../benches/reports/issue1101-l1-breakdown.md)、[`issue1107-s3-production.md`](../../benches/reports/issue1107-s3-production.md)
  - unsafe: `scripts/unsafe-baseline.json`・`scripts/unsafe-deps-baseline.json`・`deny.toml`・root `Cargo.toml`

### 前提の訂正（計画・イシュー作成時点の記述との食い違い）

1. **io_uring の差の数値**: 速報（計画 15 章）の「CPU/req 約 20% 減・RPS 1.13〜1.23 倍・決め手にならない」は、確定版（#1191）で修正済み。ワーカ 1 では「大きい」。ワーカ 2 では縮むが、飽和していない（2 節）。
2. **`#![forbid(unsafe_code)]` は全クレートにはない**: source-level の forbid があるのは `crates/http`・`crates/plugin-jwt`・`crates/plugin-csrf` の 3 つの `lib.rs` だけ。核の `crates/core` には無い（3.1 節）。計画 4.6 節の「核は forbid を保つ」と、計画 3 章の表の「公開 15 クレートすべて `#![forbid(unsafe_code)]`」はこの実態と食い違う（計画本文は本 issue では直さない）。
3. **依存込みの unsafe 計数は一部が実装済み**: `scripts/unsafe-triage.sh` は公開 member から到達する依存 153 クレート（合計 48,215）を数えている。数えていないものは 3.1 節にまとめた。

## 1. 結論（先に）

- **io_uring の取り分**: 同一機・ワーカ 1・固定応答では CPU/req を 22〜25%（epoll 版比）削り、RPS は 1.29〜1.33 倍。fandhe に当てはめると CPU/req の 18〜20%、RPS 換算で約 1.22〜1.25 倍。ただしワーカ 2 では CPU/req の差が 5〜6% に縮み（fandhe 比で 4〜5%）、その点は飽和していない。**判断に効く条件（飽和した複数ワーカ・2 台構成）の値は未計測**（2 節）。
- **S1 との関係**: 固定応答プローブの epoll 版・io_uring 版は monoio の per-core 構成で、io_uring の上積みは L3 の構造の上に乗る前提。S1 の総合判定は `hold` で ADR-3 は未決。
- **unsafe 方針**: 公開クレートの外に置いても、置き場所で働く守りが変わる（`deny.toml` の bans とラチェットは root workspace の中だけが対象）。ADR-4 は、PoC を計測用スパイクを超えて作る、bans を緩める、ラチェットの 0 を破る、のいずれかに当たると必要になる（3.4 節）。
- **推奨（4.1 節の判定規則を当てはめた結果）**: 決定 1 の条件 1・3 を満たせないため、**3（進まない）。ただし再開条件付き**。決定 2 は、L4 単体の保守性の価値を示せていないため推さない。推奨を変える材料は、2 台構成・飽和・ワーカ 2 以上での probe-null の再計測（4.3 節）。

## 2. io_uring の取り分の見積もり

### 2.1 速報と確定版

確定版の値は `result.json` の各点（server × workers × conns、3 run）の中央値から計算した。CPU/req は server の utime+stime ÷ 完了数。

| 点 | epoll 版 CPU/req (µs) | io_uring 版 CPU/req | 差 | 差/epoll | RPS 比（uring/epoll） | worker_util（uring） |
|---|---|---|---|---|---|---|
| w1 c256 | 3.853 | 2.996 | 0.857 | −22.3% | 1.288 | 0.897 |
| w1 c1024 | 3.740 | 2.814 | 0.926 | −24.7% | 1.328 | 0.890 |
| w2 c256 | 3.751 | 3.568 | 0.183 | −4.9% | 1.041 | 0.814 |
| w2 c1024 | 4.138 | 3.890 | 0.249 | −6.0% | 1.068 | 0.820 |

- 速報（計画 15 章、10 vCPU の別 VM・perf なし）は CPU 約 20% 減・RPS 1.13〜1.23 倍だった。確定版（GCP c4-standard-8・PMU 有効・別 commit）のワーカ 1 はそれより大きい。別の機械・別 commit の再計測であり、同じ点の測り直しではない。
- ワーカ 1 の差は kernel（−0.75・−0.76 µs/req）と、プロセスに帰属できない softirq（−0.79・−0.86。参考値）にある。ワーカ 2 では kernel の差がほぼ消える。

### 2.2 層ごとの分解と天井の整合（w1、RPS 比）

| 層 | c256 | c1024 |
|---|---|---|
| fandhe → tokio 版（L1） | 1.258 | 1.264 |
| tokio 版 → epoll 版（L3） | 0.991 | 0.992 |
| epoll 版 → io_uring 版（L5） | 1.288 | 1.328 |
| 積（fandhe → io_uring 版の天井） | 1.606 | 1.665 |

積は確定版の天井（1.60・1.66 倍）と一致する。L1 が最大で、L3（低ワーカ数）は約 1 倍、L5 が次に大きい。

### 2.3 fandhe に当てはめた上積みの見積もり

前提（**推測**）: io_uring の削減は kernel の I/O 経路にあり、フレームワーク側の user 時間とは独立に足し引きできる。確かめていない。

| 点 | 削減量 Δ (µs/req) | fandhe の CPU/req | r = Δ / fandhe | CPU 律速なら RPS 換算 1/(1−r) |
|---|---|---|---|---|
| w1 c256（上側） | 0.857 | 4.815 | 17.8% | 1.22 倍 |
| w1 c1024（上側） | 0.926 | 4.694 | 19.7% | 1.25 倍 |
| w2 c256（下側） | 0.183 | 4.857 | 3.8% | （未飽和のため RPS では読まない） |
| w2 c1024（下側） | 0.249 | 4.944 | 5.0% | （同上） |

- 見積もりの範囲: 同一機・ワーカ 1 で CPU/req の 18〜20%、RPS 換算で約 1.22〜1.25 倍が上側。ワーカ 2 の CPU/req で 4〜5% が下側。
- これは、同一機・固定応答・ワーカ 1〜2 から外挿した値で、**実運用の機能を載せた fandhe の取り分は、これより小さいと見るのが安全側**（固定応答は機能を持たず、差を大きめに出す。2.7 節）。

### 2.4 S1 との組み合わせ

- プローブの epoll 版・io_uring 版は、どちらも monoio の thread-per-core ドライバである。io_uring の上積みは、L3（per-core）の構造を採ることを前提にした値になる。tokio multi-thread のまま io_uring に載せ替えた値ではない。
- S1（2 台構成、サーバ c3・2 コア固定・ワーカ 2、#1100）で、per-core の腕 (a)・(b) は tokio multi-thread の基準に対し次の差だった。総合判定は `hold`（c=16384 の大量接続と `spawn_blocking` 圧縮で悪化）。ADR-3（#1110）は本書の作成時点では未決で、その後 2026-12-16 に腕 (b) の実験実装へ進むと判定された。
  - keep-alive の `/health`: RPS +8.0%（(a)）・+10.7%（(b)）
  - 毎回張り直す `/health`: (a) +10.9%、(b) −0.2%
- S1 の飽和点では、kernel 側が CPU の大半を占める（perf の kernel 割合は keep-alive 67〜69%、毎回張り直し 74〜75%。`/proc/stat` の sys 43〜48%・softirq 20〜32%）。2 台構成でも kernel 経路を削る余地はある。ただし、**io_uring がそれをどれだけ削るかは 2 台構成で一度も測っていない**。
- プローブ（同一機・固定応答・c4）と S1（2 台構成・fandhe の接続処理・c3）は条件が違う。数値を掛け合わせて 1 つの値にしない。

### 2.5 判定閾値との比較

- 2 台構成の Go 閾値は 3×T = 7.5%（T = 2.5%、S1 と同じ）。同一機の T は CPU/req 5.0%（#1073）。
- 上側（ワーカ 1、同一機）は閾値を超える（17.8〜19.7%）。下側（ワーカ 2、同一機）は 2 台構成の閾値 7.5% に届かない（3.8〜5.0%）。
- 両者の間にある、**飽和した複数ワーカ・2 台構成の値は未計測**で、判断はそこで割れる。

### 2.6 S3 の結果が意味すること

S3 は全項目が No-Go だった（改善幅は #1105 が 0.36% など。事前直列化はスパイクなし）。L1 の取り分は S3 の 4 候補の外（パース `parse_route` が fandhe の user 時間の約 35% など）にある。L4・L5 は L1 の残りの取り分とは別の層の話で、L1 を先に進める判断（S3 の外）と並行できる。

### 2.7 限界

- 固定応答サーバは機能を持たず、取り分は大きめに出る。
- 「epoll 版」は素の epoll ではなく monoio の legacy ドライバ。
- T・MDE は c3 の VM で求めた値で、プローブの c4 では求め直していない。
- ワーカ 4 以上は負荷生成と CPU を奪い合い、判定できない。
- 加法性の前提（2.3 節）は推測。

## 3. unsafe 方針との衝突と ADR-4 の要否

### 3.1 現行の守り（実態）

1. source-level の `#![forbid(unsafe_code)]` は `crates/http`・`crates/plugin-jwt`・`crates/plugin-csrf` の 3 つの `lib.rs` だけ。
2. 残りは workspace lint（`unsafe_code = "warn"`、`unsafe_op_in_unsafe_fn = "deny"`、root `Cargo.toml` の `[workspace.lints.rust]`）と、CI の `cargo clippy -- -D warnings`（警告をエラーにする）で守っている。
3. `scripts/unsafe-triage.sh` のラチェット。`unsafe-baseline.json` の 17 キー（公開 15 + 非公開の `axum-ref`・`ws-load-client`）は、すべて `unsafe_count` 0・`allow_unsafe_code_count` 0。依存は公開 member から normal・build 辺で到達する 153 クレート・合計 48,215（tokio 1,080、libc 794、socket2 235、mio 158）を `unsafe-deps-baseline.json` に記録している。
4. `deny.toml` の `[bans]`（`[graph] all-features = true`）で `io-uring`・`tokio-uring`・`rio`・`monoio`・`glommio` 等を禁止している。対象は root workspace の全 member の依存グラフ。

数えていない・守りの外にあるもの: 公開でない member を起点とした依存、`benches/` 配下の standalone workspace（probe-null は monoio を使う）、別 workspace に置いた io_uring ドライバの依存。`benches/spikes/` は bans とラチェットの両方の対象外である。

### 3.2 置き場所ごとに、どの守りに当たるか

| 案 | bans | 本体のラチェット | 依存の計数 | pay-for-what-you-use の検証 | 3 OS の CI |
|---|---|---|---|---|---|
| (i) root workspace の非公開 member | **当たる**（bans の緩和が要る） | 対象（0 を破る。キーを足す） | 対象外（公開 member 起点のみ）。要拡張 | `cargo tree`・`cargo geiger` に現れる。公開クレートからの到達の分離が要る | Linux 専用のため cfg ゲートが要る |
| (ii) 別 workspace・非公開（benches/spikes と同じ形） | 対象外 | 対象外 | 対象外 | root の検証に影響なし | root の CI に影響なし。別経路で検証が要る |
| (iii) 別 workspace・別クレートとして公開 | 対象外（root 側） | 対象外 | 対象外 | 利用者側の依存になる | 別クレートの CI が要る。公開物の unsafe は利用者に見える |
| (iv) 公開クレートの feature | 当たる | 当たる | 当たる | 計画 4.4 節の最低条件（公開 15 クレートに入れない）で**不可** | — |

- 「公開クレートの外」は「守りの外」とは限らない。(i) は守りが最も多く働くが bans の緩和を要し、(ii)(iii) は守りが働かず、別の検証を作る必要がある。
- `forbid` が狭めるのは監査範囲で、壊れたときの被害範囲ではない（計画 4.6 節）。

### 3.3 依存込みの unsafe の量（参考値）

`benches/spikes/probe-null` の lock を `cargo fetch --locked` で取得し、`cargo tree -p <pkg> -e normal`（x86_64-unknown-linux-gnu）の部分木ごとに、各パッケージの `.rs`（`tests/`・`benches/`・`examples/` を除く）で `unsafe-triage.sh` と同じパターン（`unsafe` + `fn|impl|trait|extern` または `{`）を数えた。数え方は `unsafe-triage.sh` と細部が違う（tokio は本書 1,061、ベースライン 1,080）ため、参考値とする。

| 部分木 | パッケージ数 | unsafe の合計 | 主な内訳 |
|---|---|---|---|
| tokio 版（`tokio`） | 6 | 2,414 | tokio 1,061、libc 795、socket2 235、mio 158、bytes 153 |
| io_uring 版（`monoio`、`iouring` feature） | 21 | 3,224 | libc 795、nix 707、monoio 506、memchr 333、io-uring 240、socket2 215、bytes 153、mio 146 |

- io_uring 版の経路で増えるのは、`monoio` 506・`io-uring` 240・`nix` 707 などで、合計が tokio 版より約 800 多い。nix・memchr・syn 等は root の依存グラフに既にあるものと同名だが、バージョンは別になりうる。
- 候補の比較（monoio・tokio-uring・io-uring 直叩き等）はここでは書かない。ADR-4（#1134）の「依存の選定根拠」の範囲。
- 数えられていないものは 0 件と読まない。

### 3.4 ADR-4 が必要になる条件

次のいずれかに当たるとき、ADR-4 が要る。

- io_uring（または unsafe を持つ別ランタイム）のドライバを、**計測用スパイクではなく採否評価の PoC（#1136）や公開物として作る**（#1116 の決定が 1 のとき）。
- `deny.toml` の bans を緩める。
- `unsafe-baseline.json` の 17 キーのどれかに 0 でない値を入れる、または `allow(unsafe_code)` を足す。
- 公開クレートの依存に、ラチェットの増加を伴う unsafe 依存を足す。

要らない場合:

- 決定 2（sans-IO 化のみ）: プロトコル核を `crates/core` 内に切り出すだけで、依存も unsafe も増えない。
- 決定 3。
- 現行の probe-null のような、CI の外・公開しない・判断の根拠に使う計測だけのスパイク。ただし、その結果を製品の採否に使うなら、そこから先の PoC は上の 1 つ目に当たる。

ADR-4 が答える問いは計画 6 章 Phase 2 のとおり（unsafe 方針の例外、撤退基準、依存の選定根拠）と、4.4 節の L5 の最低条件。中身は #1134 で決める。

## 4. 選択肢ごとの費用・リスクと推奨

### 4.1 判定規則（推奨を書く前に固定する）

- **決定 1 を推奨する条件（すべて）**:
  1. 飽和した複数ワーカ・2 台構成で、epoll 版から io_uring 版への CPU/req の削減が 2 台構成の Go 閾値（7.5%）以上。
  2. 3.2 のどれかの置き場所で、公開クレートの守りを弱めずに置ける。
  3. L3 の per-core 化が ADR-3 で採られる見込みがある（io_uring 版の利得は per-core の構造が前提）。
- **決定 2 を推奨する条件**: L4 単体の価値（接続レベルの fuzz・ドライバの差し替えやすさ等の保守性）が、`crates/core/src/server.rs`（約 5,200 行）のホットパスを載せ替える費用とリスクを上回ると示せる。性能は単体で ±0 の想定（計画 4.2 節）。
- どちらにも当たらなければ**決定 3**とし、再開条件を付ける。

### 4.2 選択肢の表

| 項目 | 1: 両方に進む | 2: sans-IO 化のみ | 3: 進まない |
|---|---|---|---|
| 内容 | L4 + L5（PoC は公開クレートの外） | L4 のみ。io_uring は打ち切り | L4・L5 とも着手しない |
| 後続 issue | #1132〜#1137 が進む | #1132・#1133 が進み、#1134〜#1137 は not planned | ツリーの Phase 6（計画の Phase 4、#1131）が止まる |
| 費用 | 最大。server.rs の載せ替え、ドライバ、2 台構成の追加計測 | 中。載せ替えと差分 fuzz。VM 時間は少ない | なし（再開条件の計測のみ） |
| 性能の見込み | 2 節の範囲（上側 約 1.22〜1.25 倍。飽和した複数ワーカは未測定） | 単体で ±0（保守性の価値） | 変化なし |
| 主なリスク | ホットパスの退行（AC9 の差分 fuzz で抑える）、unsafe・依存の増加、Linux 専用による 3 OS の非対称、完了型 I/O の取り消し、WebSocket の扱いが未定、ADR-3 が未決 | server.rs を L3 の協調層（#1122・#1123）と別に 2 回組み替える。価値が見えにくい | 取り分を取り逃がす可能性。再開には新しい issue が要る |
| ADR-4 | 要 | 不要 | 不要 |
| 取り消しやすさ | PoC は公開クレートの外で、撤退基準で止められる。L4 は載せ替え後の戻しが重い | L4 の戻しは重い | 容易 |

### 4.3 推奨（暫定。数値に当てはめた結果）

- 決定 1 の条件 1 は未計測で満たせない。条件 3 は ADR-3 が未決（S1 は `hold`）で満たせない。決定 2 の価値も本書の材料では示せていない。したがって推奨は **3（進まない）**。
- **再開条件**:
  - 2 台構成・飽和・ワーカ 2 以上の probe-null（epoll 版と io_uring 版）の計測で、CPU/req の削減が 7.5% 以上。
  - ADR-3 が per-core のどちらかの腕を採る。
- 再開して L4 に着手するときは、書き換えの前に満たす条件がある（[`world-fastest-plan.md`](./world-fastest-plan.md) 6 章 Phase 4 の 1）。
- 再開には新しい issue が要る（#1116 を 3 で閉じるとツリーの Phase 6（計画の Phase 4、#1131）は止まるため）。
- **判断の不確実さを安く減らす手**: 2 台構成での probe-null のワーカ 2・4 の計測。**起票候補**として残す（起票はユーザー承認後。本 issue では起票しない）。この結果が 7.5% 以上で、ADR-3 も per-core を採れば、条件 1・3 が満たされ決定 1 の検討に戻れる。
- 決定 2 は、L4 を L3 の協調層の載せ替え（#1122・#1123）と別に行うと server.rs を 2 回組み替える。両方進める場合は順序の設計が要る（#1132 の範囲）。

## 5. 推測・未確認の一覧

- io_uring の削減とフレームワークの user 時間が足し引きできること（加法性、2.3 節）。
- ワーカ 2 で io_uring の差が縮む原因（未飽和か、1 回の提出でまとめて処理できる量か。確かめていない）。
- c3 と c4 の差（T・MDE の適用）。
- 2 台構成・fandhe の接続処理での io_uring の取り分（未測定）。
- 外部の事実（io_uring 関連の kernel の脆弱性の傾向、コンテナの既定の seccomp が io_uring を止めるか等）は、本書では一次資料で確かめていない。判断に使う前に、確かめるか、推測として扱う（計画冒頭の方針）。

## 6. セキュリティ考慮事項

- 本書は文書のみで、実行コード・依存・CI・設定を変えない。
- 公開クレートに io_uring・別ランタイムを入れない方針（計画 4.4 節、`deny.toml` の bans）を前提にする。bans の緩和・ラチェットの例外は ADR-4 なしで行わない。
- forbid の実態（3 クレートのみ）を 3.1 に正しく書き、過大な安心を与えない。
- 使えない環境では起動失敗を既定にする（fail-closed）。DoS 上限を緩めた構成の数値を速さの根拠にしない。固定応答の数値は大きめに出る。
- 計測機のホスト名・内部アドレス・個人情報は載せない。
