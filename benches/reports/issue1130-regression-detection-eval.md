# 退行検知 4 層の検知力の評価（イシュー #1130）

`docs/design/bench-regression-detection.md` 6 章の評価。数値の正本は `issue1130-regression-detection-eval.json`
（`sources` は層 3 の 2 データ分のシミュレーション、`real_runs` は実機の run。生成コマンドは末尾）。層 1・2 は 2026-12-15 に手元で確認した値。

## 1. 要約

| 層 | 偽陽性率 | 既知の退行の検出率 | 状態 |
|---|---|---|---|
| 1 | 構造上 0（決定的な比較。しきい値ゼロのラチェット） | 注入 1 件（`get_health` の alloc を 1 回分）を検出。盲点あり（4 節） | 実測（手元の模擬注入） |
| 2 | 未評価（修正後の週次 0/23 の誤警報のみ） | 既知の退行の注入 2 回（逆向き・注入 350 ns）は PASS＝見逃し（設計上、層 2 は数 % の退行を見ない。`issue1261-regression-detection-eval.md` 4 節） | 注入は実施（#1261）。警報の発火は未確認 |
| 3 | 0/200（B を別ビルドとして扱った null、データ上）。ルール・オブ・スリーの上限は約 1.5%。**実機の A/A での偽陽性率は未評価**（実機の PASS 1 件は改善側の変更で、null の標本ではない）。#1261 で A2/A の標本内の確認は 0/20 | 実機の注入 2 件（CPU/req +6.6%・+19.3%）を 2/2 検出（n=2）。#1261 で T 未満の注入を 10 回ずつ測った: 100 ns（T の 0.34〜0.89 倍）0/10、200 ns（0.54〜1.59 倍）3/10、過去の改善の巻き戻し 1/1（`issue1261-regression-detection-eval.md`） | 部分（#1261 で検出率と境界を追加。逆向きは n=1） |
| 3（履歴の変化点、#1145） | データ上 18/1000 系列（1.8%、目標 5% 以下）。**実機の系列では未評価** | データ上: 段差 T・2.5%・T/2 は 100%、MDE は 96.4%。緩やかなランプ（+0.5%・+1% /run）は 100% | 部分（6 節。実機の系列は点が足りず未評価） |

## 2. 層 2

2026-12-15 に `gh run list --workflow bench-schedule.yml`（直近 40 run）と該当 issue で分類した。

| 区分 | 件数 | 内訳 |
|---|---|---|
| schedule・成功 | 23 | 2026-08-09 以降の週次。起票なし（誤警報 0） |
| workflow_dispatch・成功 | 15 | 2026-08-08〜08-12 の較正ラン |
| schedule・failure | 2 | 2026-07-26（run のログは保持期限切れで取得できず、分類不能）、2026-08-02 |

- 2026-08-02 の failure は #476 として起票された。#476 のトリアージは「性能計測は 1 度も行われておらず（`axum-ref` バイナリが見つからず
  `bench-accept.sh` が即時終了）、退行ではなく環境問題の**誤起票**」と結論した（原因の修正は #478）。
  よって層 2 の実績は「本物の退行の検出 0 件・誤起票 1 件（インフラ起因、修正済み）・修正後の schedule 成功 23 連続」で、
  偽陽性率は「修正後 0/23」（A/A ではなく実コードが変わる週次なので厳密な A/A 率ではない）。
- 既知の退行の標本は #476 が本物でなかったため、層 2 が本物の退行を検出した実例は無い。
  検出率は**算出できない（標本 0 件）**。「未評価」とし、合格扱いにしない。
- 層 2 への注入は #1261 で実施した（`issue1261-regression-detection-eval.md` 4 節）。評価ブランチ 2 つ（過去の改善の巻き戻し・注入 350 ns）に `workflow_dispatch` で流し、どちらも PASS（見逃し。設計上の検知下限が 20% 級のため）。誤起票は 0。

## 3. 層 3

### 3.1 データ上のシミュレーション

方法。#1090 の 3 系統データ（A・A2・B、B は配置 shuffle の別ビルド）を使い、採用可能なセッションを系統ごとに復元抽出して
200 回繰り返した。T は A:A2 から出し（B を含めない）、B を判定する。
- null: B をそのまま判定する。FAIL 数 ÷ 判定数が偽陽性率。B は別ビルドなので配置差を含み、実際の同一ビルドより厳しい条件になる。
- 注入: B の CPU/req を x(1+δ)、RPS を x(1-δ) に合成して判定する（データ上のシミュレーション。コードへの注入ではない）。
  δ は null 側の MDE の 1・2・3 倍、T、20%。設定は seed `eval1130`、boot 300、fp 100、最小セッション 20。

| データ | セル | null の FAIL | BLOCKED | δ=MDE | 2xMDE | 3xMDE | δ=T | 20% |
|---|---|---|---|---|---|---|---|---|
| pin01（系統あたり 30 予定、採用 20〜23） | w2c256 | 0/200 | 0 | 0/200 | 0/200 | 13/200 | 41/200 | 200/200 |
| run1（60 件） | w1c256 | 0/200 | 0 | 0/200 | 9/200 | 75/200 | 119/200 | 199/200 |
| run1（60 件） | w2c256 | 0/200 | 0 | 0/200 | 0/200 | 75/200 | 80/200 | 9/200 |

読み方。
- T = 3 x MDE なので、MDE の 1〜2 倍の退行は設計上検出しない。T ちょうどの注入は中央値が閾値付近になり、検出率は 20〜60% 程度に留まる。
- 20% の退行は T が 20% 未満のセルで 99% 以上検出する。run1 の w2c256 は T が 36% と大きく（ノイズが大きい VM 組）、20% は検出できない。
  この場合は判定が成立しても粗い検知にとどまり、T の大きさ自体を結果に併記する（`verdict.json` の `t`）。
- 偽陽性率の目標（5% 以下、案）は 0/200 で満たす。ただし標本は #1090 の 2 つの VM 組だけで、VM 組が変わる実機の run では未確認。

### 3.2 実機の運用と注入（2026-12-16 UTC、GCP 専有機 2 台）

**手動専用・環境差で揺れる観測値**。VM 組が run ごとに別なので、T も run ごとに違う（下表の 4.0% と 5.5%）。断定には使わない。

| run | 条件 | 結果 |
|---|---|---|
| 0 | 同 `2x256`、サーバ・生成機とも c3-standard-8（固定なし）、base=`8f899ba0`・cur=`7b815366`（PR #1241 head） | **BLOCKED（`unsaturated`）**。採用 A 15・A2 14・B 7。`data/issue1130-eval/r1c-2x256-unpinned.*` に再判定の値 |
| 1 | `2x256`、サーバ c3-standard-8（CPU 1,2 固定）・生成機 c4-standard-16、base=`9141700c`・cur=`1b70ae50`、系統あたり 24 | **BLOCKED（`unsaturated`）**。採用 A 19・A2 13・B 13。`worker_util` の中央値 0.91（A）・0.90（B）で下限 0.9 の直上 |
| 2 | **`1x256`**、run 1 と同じマシン種・固定、同じ base・cur、`--phase-base` | **PASS**。3 系統とも 24/24 採用。T 4.0%（MDE 1.2%）。RPS 比 1.065（95% 区間 1.058〜1.071）、CPU/req 比 0.937（0.932〜0.943）。履歴に残り Phase 基準になった |
| 3 | `1x256`、base は履歴から自動（`1b70ae50`）、cur=注入 20（下記）、`--prev-sha` に注入 5 | 全体 **FAIL**（終了コード 1）。T 5.5%（MDE 約 1.8%）。下の 2 行 |

- run 0 は、実行中に `benches/infra/run.sh` を書き換えたため、計測の後処理（bash の逐次読み込み）が構文エラーで落ち、
  履歴は `unavailable` の BLOCKED になった。回収物（72 セッション）は無事だったので、手元で組み立て直して再判定した
  （計測のやり直しはしていない）。実行中にスクリプトを書き換えない運用を `benches/infra/README.md` に足した。
- 専有機に届かず落ちた 2 回（IAP 未伝播）は、計測せず BLOCKED（`unavailable`）にする判定として正しく動いた（AC17 の実機での確認）。
  ただし原因が `run.sh` の待機不足（今回の PR で修正）で、履歴にあると連続 BLOCKED の回数を 2 つ押し上げて将来の警報を早めるため、履歴には置かず
  回収物をリポジトリ外に残した。run 0 の再判定は上記のとおり別に残した。
- `2x256` が未飽和になるのは、マシン種や固定の有無を変えても同じだった。C3/C4 の違い・固定の有無ではなく、ワーカ 2 でこの負荷（c=256）
  だと各ワーカの使用率が 0.9 付近に留まるためと見られる（原因は未確認。#1261 で切り分けた範囲は `issue1261-regression-detection-eval.md` 6 節）。既定を `1x256` にした（設計 12.2）。
- 申し送り（2026-12-17 にユーザーが決定）: ADR-1 の累積 2.5% の予算は、`2x256` で判定できるようになるまでの暫定として代用の測定点 `1x256` にも当てる。
  戻す条件は、`2x256` が判定できるようになること（未飽和の原因を調べて成立させる）。成立したら予算の対象をワーカ 2 の構成に戻す。
  `1x256` の T は run ごとに変わり（観測は run 2 の 4.0%、run 3 の 5.5%）、累積 2.5% は記録（`budget.exceeded`）としてだけ効く。
- run 2 の PASS は、本物の変更の組（PR #1211・#1217・#1222 などを含む `9141700c`→`1b70ae50`）で、改善側の差（RPS +6.5%、CPU/req −6.3%）。
  退行ではないので PASS は妥当。「本物の退行を見逃さなかった」ことの証拠ではない。

注入（評価専用ブランチ。main へは入れない。ブランチ名は `eval/1130-inject-20`・`eval/1130-inject-5`）。`crates/core/examples/core-bench.rs` の
`health()` の先頭に、`Instant` が `INJECT_SPIN_NS` を過ぎるまで `spin_loop` する処理を足しただけの 7 行差分。

```rust
const INJECT_SPIN_NS: u128 = 1400; // 注入 20。注入 5 は 350
let t = std::time::Instant::now();
while t.elapsed().as_nanos() < INJECT_SPIN_NS {
    std::hint::spin_loop();
}
```

| 注入 | 実際の悪化（対 基準 A） | 判定 | 備考 |
|---|---|---|---|
| 注入 20（1.4 µs 相当） | CPU/req +19.3%、RPS −16.2% | **FAIL**（公式の run 3 判定。対 C の比は CPU/req 1.119・RPS 0.894） | T の 3.5 倍。累積予算（2.5%）超過も記録 |
| 注入 5（0.35 µs 相当） | CPU/req +6.6%（区間 +5.9〜+7.8%）、RPS −6.3%（区間 −7.3〜−5.6%） | **FAIL**（C を B に読み替えた再判定。`data/issue1130-eval/r3-C-as-B-inject-0.35us.verdict.json`） | T の 1.2 倍、MDE の約 3.7 倍。T に近く、別の VM 組では取りこぼす可能性がある |

- 注入 5 の再判定は、run 3 の回収物から、系統 B を落として C を B に付け替え（`binary_sha256_by_arm` も同様）、
  `regress-dedicated.sh judge --base-sha <1b70ae50> --cur-sha <注入 5>` で判定した。run が公式に出した判定ではなく、手元の再判定である。
- **検出できた注入は 2 件のみ（n=2）で、検出率としては規定数に満たない。** T（3×MDE）未満の退行は設計上検出しない。
  T の 0.5〜1 倍の注入は #1261 で測った（100 ns・200 ns を各 10 回、`issue1261-regression-detection-eval.md` 3 節）。層 3 の検出下限は run ごとの T（3.0〜9.5%）で決まる。


## 4. 層 1

- 注入: `benches/microbench/baseline.json` の `get_health` の `allocations` を 5 から 4 に一時的に下げ（現在値が 1 回多い状態を模擬）、
  `bash benches/microbench.sh --check` が `ratchet violation` で非 0 になることを確認し、ベースラインは元に戻した（コミットしていない）。
  公開クレートへの注入はしていない。
- 盲点（再掲）: alloc を伴わない CPU 退行、`crates/core` の非同期経路、realloc の計上漏れ（#619）。
  この盲点を層 3 の M1 判定が補う。命令数は導入しない（設計 12.5）。

## 4b. 測れなかったもの（理由）

- **過去の改善コミットを逆向きに当てる評価（設計 6 章 (a)）**: 候補の `5436becb`（#598 find_subslice の memchr 化）・
  `9803bf8e`（#595 応答直列化バッファの再利用）・`1044d3a0`（#596 静的ルート lookup）を現在の main へ `git revert` したところ、
  3 件とも競合（3〜5 ファイル）した。#584・#586 に相当する commit は PR として引けなかった。手で作り直すと注入と同じ性質になるため、
  実機での注入（3.2 節）で代えた。#1261 で、改善後の commit を親にした評価ブランチで 3 件のコード差分を手で巻き戻す方法に決めて 1 回測り、層 3 で FAIL だった（n=1。`issue1261-regression-detection-eval.md` 7 節）。
- **層 2 への注入**: #1261 で実施した（2 節・`issue1261-regression-detection-eval.md` 4 節）。
- **T 未満の注入**: #1261 で実機を測った（`issue1261-regression-detection-eval.md` 3 節）。

## 4c. 費用（見積り）

安全側の単価（0.08 USD/vCPU・時間）で、VM の稼働時間から見積もった。実費ではなく上振れ側で、請求コンソールの確認は人の作業。
前回の稼働（run 0 と IAP 未伝播で落ちた 2 回、約 55 分・16 vCPU）約 1.2 USD、今回の 3 run（約 43・35・37 分・24 vCPU）約 3.7 USD、
Cloud NAT・Router・ディスクは僅少で、合計は約 5 USD（上限 8 USD の内）。

## 5. 再現

```bash
python3 -I benches/lib/regression_judge.py eval-inject --input benches/reports/issue1090-aa-mde-2host-w2-pin01.json --reps 200 --seed eval1130
python3 -I benches/lib/regression_judge.py eval-inject --input benches/reports/issue1090-aa-mde-2host-run1.json --reps 200 --seed eval1130
```

各コマンドの出力（`{reps, null, inject}`）は、`issue1130-regression-detection-eval.json` の `sources.<入力ファイル名>` と一致する
（2026-12-15 に再実行して一致を確認）。同 JSON の `schema`・`params` は、この 2 つを束ねるときに付けた説明用の外枠で、コマンドは出さない。

### 実機の run の再現（3.2 節）

履歴 `benches/reports/data/regress-dedicated/` の 3 件（BLOCKED・PASS・FAIL）は、`verdict.json`・`sessions.jsonl`・`meta.json` から再判定できる。

```bash
bash benches/regress-dedicated.sh judge --run-dir benches/reports/data/regress-dedicated/<エントリ> \
  --base-sha <base> --cur-sha <cur> [--prev-sha <prev>]
```

実機の run は、専有機 2 台（サーバ c3-standard-8 の CPU 1,2 固定・生成機 c4-standard-16）で、手順は `benches/infra/README.md` と同じ。

```bash
REGRESS_POINTS=1x256 BENCH_SERVER_CPUS=1,2 BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 \
  BENCH_GCP_EXTERNAL_IP=none BENCH_GIT_REF=<cur の 40 桁 SHA> \
  bash benches/regress-dedicated.sh run --base-sha <base> [--prev-sha <prev>] [--phase-base]
```

外部 IP なしにするため、実行前に Cloud NAT と Router を作り、終了後に VM → NAT → Router の順に消す（`benches/infra/README.md`）。

## 6. 履歴からの変化点検知（#1145）

設計は `docs/design/bench-changepoint-detection.md`。GCP は使わず、手元でオフラインに評価した（費用 0）。数値の正本は
`issue1130-regression-detection-eval.json` の最上位キー `changepoint`。

- データ源: A/A を含む 3 つ（`issue1090-aa-mde-2host-run1.json` の w1c256、履歴 `20261216-175902-…` と `20261216-183702-…` の A・A2）。VM の組が 3 つ分。
- 方法: 系統ごとの復元抽出から A2/A の比（悪化を正にそろえた対数比）と σ を 1 run 分として 200 個ずつ作り、長さ 10 の擬似履歴を 1000 本組む。
  1 本でも FAIL になれば偽陽性。注入は系列の同じ位置に決定的に足す。seed は固定（`eval1145`）。
- 較正: 規則 S のしきい値係数 c_s を 3.5、規則 C のしきい値 h_c を 4 にした（c_s=3 では偽陽性が 5.7% で目標を超えた。k=0.5、w=3、N_min=4）。

| 項目 | 結果 |
|---|---|
| 偽陽性率（A/A、1000 系列） | 18/1000（1.8%）。評価 100 本ごとの率は 1〜4%。規則 S による。規則 C は 0 |
| 段差 MDE（約 1.2%）を 5 点目から | 検出 96.4%、検出までの中央値 3 run。1 run 判定（累積 2.5%）は 6.2% |
| 段差 T/2 | 100%、2 run。1 run 判定は 61.4% |
| 段差 2.5%・T | 100%（2 run・1 run）。1 run 判定は 94.6%・100% |
| ランプ +0.5%/run（3 点目から） | 100%、中央値 4 run。1 run 判定（累積 2.5%）は 100% だが 6 run |
| ランプ +1%/run | 100%、3 run（1 run 判定も 3 run） |
| 実測の比（注入 5・注入 20）を段差として | 100%・100%、1 run（1 run 判定も同じ） |

- 上積みがあるのは、累積 2.5% 未満の持続的な悪化（段差 MDE・T/2）と、ランプでの早さ（4 run 対 6 run）。T 以上は 1 run 判定で足りる。
- **限界**: VM の組が 3 つだけで、run 内の復元抽出は run 間の分散を小さく見積もる。実機の系列は、現在の Phase 基準で使える点が足りず（BLOCKED）、
  **実機の系列での偽陽性率・検出率は未評価**（合格扱いにしない）。過去の改善コミットの逆向き適用は 4b 節と同じ理由で測れない。
  CUSUM は Phase 基準比の系列なので、先に大きな改善があると、その後の退行が隠れうる（規則 S は相対なので影響が小さい）。

再現（出力は JSON の `changepoint` と一致する。2026-12-17 に 2 回実行して一致を確認）:

```bash
python3 -I benches/lib/changepoint.py eval --input benches/reports/issue1090-aa-mde-2host-run1.json \
  --input benches/reports/data/regress-dedicated/20261216-175902-1b70ae50cb19/sessions.jsonl \
  --input benches/reports/data/regress-dedicated/20261216-183702-d4df76612b07/sessions.jsonl --reps 1000 --seed eval1145
```

## 7. 設計書から移した記録

`docs/design/bench-regression-detection.md` 12.5 節から、原文のまま移した（context 予算のため）。

- 層 3 の初回の実機運用（2026-12-16）: 4 系統の `serve`/`drive`・VM 上のビルド・Phase 基準の `env-manifest.json` との照合（別の VM 組で一致）・
  履歴からの基準の選択は実機で動いた（直前 C は評価のため `--prev-sha` で手渡しており、「最新の PASS から自動で選ぶ」経路は実機では未確認）。VM 上のビルドを含む 1 run は 35〜45 分で、4h 上限に収まる。
  警報の実起票は #1261 で `bench-alarm-issue.sh --apply` により確認済み。未確認なのは GCP の `run --alarm` 経由の実行（`--alarm` は使っていない）。
