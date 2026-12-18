# 退行検知 4 層と退行予算の案

イシュー #1092。性能改善計画 v4（[`world-fastest-plan.md`](./world-fastest-plan.md)）7 章の
退行検知 4 層と、受入基準 AC17（層に分けた運用・専有機が使えないときは合否を出さず
BLOCKED）の詳細設計。1〜11 章は設計時（#1092）の記録で、コード・CI の変更は伴わなかった。
退行予算（7 章）は ADR-1（#1094、2026-12-15 承認）で標準案に決まった。運用開始（#1130）で
変えた点・具体化した点は 12 章に書き、12 章と食い違う箇所は 12 章を優先する。

## 1. 背景・位置づけ・範囲

- 既存の仕組みは、ホステッドの週次 axum 比判定
  （[`bench-hosted-runner.md`](./bench-hosted-runner.md)）と alloc ラチェット
  （[`deterministic-microbench.md`](./deterministic-microbench.md)）。どちらも M1〜M5 の
  実時間の退行を、専有機の水準で判定するものではない。本書は両者を 4 層に位置づけ直し、
  足りない層（専有機の履歴比較）と運用規則（BLOCKED・警報・予算）を設計する。
- 範囲外（引き渡し先）は 9 章の表を参照する。

## 2. 用語と前提

- 判定は 4 値と終了コードを [`bench-p95-criteria.md`](./bench-p95-criteria.md) の契約のまま使う
  （PASS=0・FAIL=1・BLOCKED=2・INCONCLUSIVE=3（暫定））。新しい値は作らない。
- 退行クラスは 2 つ（`bench-hosted-runner.md` 4・6 節）。
  - 構造的退行クラス: alloc 数・命令数のように、環境ノイズに依らず決まるもの。
  - 実時間退行クラス: ロック・スケジューリング・I/O のように、実測の揺らぎを含むもの。
- 「飽和」「未飽和」は計画 v4 の 4.1 節の定義に従う。
- MDE（検出できる最小の差）・偽陽性率は #1090 の実測値で埋める。本書では数値を置かず
  「MDE の k 倍」の形で書く。k・K（履歴の run 数）・N（連続 BLOCKED の回数）・x（累積の %）
  は暫定で、10 章に挙げる。

## 3. 4 層の定義

| 項目 | 層 1 決定的指標 | 層 2 実時間の粗い検知 | 層 3 M1〜M5 フル | 層 4 全比較対象のスイープ |
|---|---|---|---|---|
| 対象 | per-request の alloc 回数・バイト数（`benches/microbench/`）。命令数は未実装（下記） | 既存の axum 比（p95・RPS 等）。run 内の比のみ | fandhe の M1・M1'（開ループ）・M3・M4・M5。M2 は計測のみ（v4 決定 1）。axum を併走させるかは案 | axum・hyper・actix-web・ntex・may-minihttp・xitca-web × M1〜M5 × 応答サイズ 2 × 接続寿命 2 |
| 頻度・契機 | PR・push ごと（ci.yml の `microbench`、`ci-complete` の needs） | 既存 `bench-schedule.yml` の週次・月次。増やさない（`.claude/rules/ci.md`） | 案: 当面は隔週〜週次。夜間は費用承認（#1076）後。契機は専有機側か `workflow_dispatch`（運用開始後は手元からの手動実行のみ。12 章） | 必要なときの手動実行（定期実行は置かない、#1171） |
| 実行場所 | ホステッド | ホステッド | 専有機 2 台（[`bench-two-host-environment.md`](./bench-two-host-environment.md)） | 専有機 |
| 判定方法 | しきい値ゼロのラチェット（ベースライン比較） | 既存の方式 1（axum 比）を主、FAIL 時の帰属に方式 2（交互ペア）。run をまたぐ絶対値は比べない | 設計時の案: 直近 K run（schema v1 の JSON）の基準との比。ブートストラップ区間が悪化側にあり、点推定が MDE の k 倍を超えたら FAIL、ノイズ帯の内側は INCONCLUSIVE。運用では同じ run 内の比（K=1）へ変えた（12.2） | 比較対象との相対位置をローカルで自己検証する根拠（外部への主張には使わない、#1172）。退行の判定ではない。飽和が必須 |
| 効力 | PR の合否（構造的退行クラスのみ） | 大きな退行（20% 級）の**警報**。M1〜M5 の合否ではない | **M1〜M5 の実時間退行の合否を出すのはこの層だけ** | 未飽和・BLOCKED なら自己検証の結果として扱わない。README・リリースノートで外部へ性能を主張する数値には使わない |
| 出力 | CI の成否 | 既存の起票（5 章） | 判定 + 起票 | 比較表 + 起票 |

層ごとの補足。

- 層 1: 命令数（iai-callgrind 等）は `deterministic-microbench.md` 9 節の将来の拡張候補で、
  **未実装**。導入の要否（valgrind の可用性・ホステッドでの決定性）は #1130 へ引き渡す。
  `crates/core` の非同期経路が対象外という既知の限界は変わらない。
- 層 2: 既存の REQ-1/NFR-1 の受入判定（p95 比 ≤ 1.10、M=0.10、FAIL 候補 > 1.21）は spec の
  判定としてそのまま残す。4 層の枠組みでは層 2 の警報として読み替えるだけで、値は変えない。
  FAIL 候補の帯（> 1.21、約 +21%）は「20% 級」と実質的に重なる、というのが観察である。
  独立した 20% の基準を置くか・しきい値を統合するかは #1130 へ引き渡す。ホステッドは
  飽和の 4 条件を満たせないため、層 2 の数値は M1 の値にも自己検証の根拠にも使わない。
- 層 3: 履歴が K run に満たない間は BLOCKED（理由 `insufficient_history`）。
  運用開始時に K=1 の「同じ run 内の比」へ変更した（12 章）。

## 4. BLOCKED の規則

専有機が使えない、または計測が有効性を満たさないときは**合否を出さず BLOCKED** とし、
理由コードを付ける。

| 理由コード | 条件 |
|---|---|
| `unavailable` | 起動できない・在庫がない・費用の上限に達した・鍵やアカウントの不備 |
| `build_failed` | 計測対象のビルドに失敗 |
| `env_drift` | 環境マニフェストが固定値から外れた（governor・SMT・turbo・IRQ 等） |
| `loadgen_limit` | 負荷生成機の天井が未較正、または生成機の CPU が 70% 以上 |
| `unsaturated` | 飽和が必要な指標（M1 の飽和 RPS 等）で飽和の 4 条件を満たさない（ノイズ由来の INCONCLUSIVE とは分ける）。M1'（50%/70%/90% 負荷）・M3・M4 は結果 JSON の `saturation.status=not_applicable` を認めており、本コードの対象外とし、各計測契約で有効性を判定する |
| `mde_stale` | MDE が未確定、または環境の変更で古くなった |
| `insufficient_history` | 比較に必要な履歴が K run に満たない |

不変条件（fail-closed）。

- BLOCKED・INCONCLUSIVE を PASS へ丸めない。
- 層 3・層 4 が BLOCKED のとき、ホステッドの結果（層 2）で代わりに判定しない。
- BLOCKED は再試行の対象にしない（既存の `nfr6_run_with_fail_retry` の契約と同じ）。
- 連続 N 回（案）の BLOCKED は「継続検証体制の喪失」として起票する
  （[`bench-scheduled-run.md`](./bench-scheduled-run.md) の方針を引き継ぐ）。
- `benches/schema/bench-result-v1.schema.json` には判定の欄が無い。判定の記録方法
  （別ファイル、または v1.x で欄を足す）は #1130 へ引き渡す。

## 5. 警報のチケット化

- 人を呼ばない: メンション・assignee の自動設定・外部通知（チャット・メール）をしない。
  GitHub 標準の watch 通知だけを受け入れる。
- 起票先は本リポジトリの Issues。ラベルは既存の `bench-regression` を全層で共通に使う。
  層の区別は、ラベルを増やさないタイトル接頭辞（例 `[層3/FAIL]`）を推奨する。層別ラベル
  （例 `bench-layer:dedicated`）は代案。ラベルの作成は本 issue では行わない。
- 重複抑止: 現行は「`bench-regression` の open issue が 1 件あれば起票しない」。4 層にすると
  別の層の警報が隠れるため、抑止キーを「層 × 判定（FAIL / INCONCLUSIVE / BLOCKED）×
  指標・シナリオ」とし、タイトルに埋め込んで照合する。既存の issue があれば新規に起票せず
  コメントで追記する。実装は #1130。
- 層 1 は起票しない。PR の赤が信号で、main の赤は既存の `main-red-notify.yml` が扱う。
- 閉じ方: FAIL は自動で閉じない（人が確認する）。BLOCKED は回復時に「回復」のコメントを
  追記する。自動で閉じるかは案。
- 起票本文・文書にホスト名・IP・鍵・個人情報を載せない。計測機は呼称だけで書く。

## 6. 検知力の評価方法

- A/A の偽陽性率: #1090 の A/A データ（同一バイナリ・別ビルド）に各層の判定規則をそのまま
  当て、偽陽性率 = FAIL 件数 ÷ 判定した件数 を出す。目標は案（例: 層 3 で 1 run あたり
  5% 以下）。層 2 は #616 の較正ランと週次の履歴を使う。
- 既知の退行の検出率: 実際の退行の標本は少ない（#476 の 1 件、issue593 9 節の境界 FAIL、
  層 1 の盲点の実例として #619 の realloc の計上漏れ）。標本は次の 2 つで補う。
  - (a) 過去の性能改善コミット（例 #583・#584・#586・#591）を逆向きに当てて再現する。
  - (b) 注入型: per-request の alloc 追加・µs 単位の spin・ロック・`TCP_NODELAY` 無効化等を、
    MDE の 1 倍・2 倍・3 倍と 20% の大きさで入れる。注入コードは benches 側だけに置き、
    公開クレートや実験 feature へ漏らさない（AC16）。
  - 検出率 = 検出数 ÷ 注入数を層別・クラス別に出す。標本が規定数に満たないうちは
    「未評価」とし、合格扱いにしない。
- 評価の実行と記録は #1130 と #1145 が担う。

## 7. 退行予算の案（設計時は未合意。#1094 で標準案に決定）

採否は ADR-1（#1093・#1094）が決める。合意までは**記録だけ**で運用し、止める規則を自動で
適用しない。

- 単位: 指標ごとに、Phase（またはリリース）開始時点の層 3 基準に対する累積の悪化の許容幅。
- 指標別の案（値は MDE の倍数と % を併記する暫定。推奨は標準）:

| 指標 | 厳格 | 標準（推奨） | 緩和 |
|---|---|---|---|
| 層 1 alloc | 0 | 0（既存ラチェット） | 0 |
| M1 リクエストあたり CPU・飽和 RPS | 1 変更あたり MDE 未満、累積 MDE | 1 変更あたり MDE 以内、累積 max(2×MDE, x%) | 累積 max(3×MDE, 2x%) |
| M1' 開ループ p99、M3 RSS・p99 | MDE 超の悪化は 0 | MDE 超の悪化は無い（AC4・AC13・AC14 の「悪化しない」の読み） | 累積 2×MDE |
| M5 拒否経路のリクエストあたり CPU | 0 | MDE 超の悪化は 0（AC15） | 同左 |
| M4 doc の最悪総量 | 0 | 超えたら即停止（予算 0、セキュリティ） | 同左 |

- 止める基準の案（段階）: A Phase の完了判定を保留、B ホットパスに触れる PR のマージを止める、
  C リリースを止める。推奨は「層 3 で FAIL が確定し予算を超えたら B、M4 の超過は C」。
- 例外: セキュリティの修正は止めない（#579 の「安全性を優先」）。予算の消費として記録し、
  例外の判断は人だけが行う。
- 回復: 原因を調べ、戻すか補うかを決める。改善提案の規約（`.claude/rules/improvement-proposal.md`）へ接続する。

## 8. 既存文書との接続

| 文書 | 接続 |
|---|---|
| `bench-hosted-runner.md` | 方式 3 → 層 1、方式 1・2・4 → 層 2。受容条件 (a)(b)・再検討トリガ (i)〜(iii)・月次の方式 2 は変更しない。ホステッドは飽和を満たさず層 3・4 の代わりにならない |
| `deterministic-microbench.md` | 層 1 の本体。toolchain 差のベースライン更新運用は変えない。命令数は将来の拡張候補のまま #1130 で再評価 |
| `bench-p95-criteria.md` | 4 値・終了コードを再利用。spec の基準値は変えない |
| `bench-scheduled-run.md` | 起票の流れと `bench-regression` を引き継ぐ。抑止キーの細分化は #1130 |
| `nfr6-exclusive-measurement.md` | 専有実行枠の考え方（相互排他・静穏確認・スナップショット）を層 3 の BLOCKED 条件へ写す |
| `bench-two-host-environment.md` | 層 3・4 の実行環境、頻度と費用の関係 |
| `world-fastest-plan.md` 7 章・AC17 | 本書が詳細 |
| `bench-result-v1.schema.json` | 層 3 の履歴の形式。判定の欄が無い点を 4 章に記載 |
| `.claude/rules/ci.md` | schedule を増やさない。workflow 追加時はチェックリストに従う |

いずれの文書の結論とも矛盾しない（本書は既存の結論を書き換えない）。

## 9. 後続への引き渡し

| 引き渡し先 | 事項 |
|---|---|
| #1090 | MDE・偽陽性率の値 |
| #1093・#1094 | 退行予算の採否（承認待ち） |
| #1130 | 運用開始、判定欄、抑止キーの実装、命令数の導入判断、しきい値の統合 |
| #1145 | 履歴からの変化点検知（設計は [`bench-changepoint-detection.md`](./bench-changepoint-detection.md)） |
| #1076 | 費用の上限と層 3 の頻度 |

## 10. 未確定事項・限界

- k・K・N・x は暫定で、#1090 の実測後に確定する。
- 既知の退行の標本が少ない（6 章）。
- 命令数は未実装で、層 1 は alloc のみ。
- 層 3 の個体差は #1090 で確認する。
- #1090 のハーネス（2 台構成 A/A）は用意済み。実測は未実施で、値はここへ書かない。

## 11. セキュリティ考慮（OWASP Top 10）

- A04・A05: 上限を緩めた構成の数値を根拠にしない。M4 は予算 0。BLOCKED・INCONCLUSIVE を
  PASS にしない（fail-closed）。
- A09: 警報の握りつぶしを防ぐ。連続 BLOCKED を起票し、重複抑止で別の層の警報を隠さない。
- 情報露出: 起票本文・文書にホスト名・IP・鍵を載せない。
- A08: 注入型の標本を公開物へ漏らさない。
- 予算の例外でもセキュリティ修正は止めない。

## 12. 運用開始（#1130）

3〜9 章の設計を運用へ移した記録。3〜9 章の本文は設計時の記録として残し、運用で変えた点
（層 3 の K・判定の仕方・INCONCLUSIVE の意味など）と具体化した点だけをここに書く。食い違う箇所はこの章を優先する。
ADR-1（`world-fastest-benchmark-definition.md`）の目標値は案 A、退行予算は標準案、判定は c=256 同士の比を主、
用途は手元での自己検証に限る。ADR-1 8.1 節の actix との非劣性判定は #1237、履歴からの変化点検知は #1145 が担う。

### 12.1 層ごとの運用

| 層 | 入口 | 頻度・場所 | 判定 | 警報 |
|---|---|---|---|---|
| 1 | `ci.yml` の `microbench`（`benches/microbench.sh --check`） | PR・push ごと、ホステッド | alloc のラチェット（PR の赤）。命令数は導入しない（12.5） | 起票しない |
| 2 | `bench-schedule.yml`（既存の週次・月次 cron と `workflow_dispatch`） | ホステッド。既存の cron は変えず、新しい定期実行は足さない | 既存の p95 比判定。FAIL 候補の帯（> 1.21）を「20% 級」の警報と読み替える。値は変えない | タイトル `[層2/<判定>] ...`。同じ層 2 の open issue があれば起票しない |
| 3 | `benches/regress-dedicated.sh run`（手元から `benches/infra/run.sh` 経由） | 専有機 2 台。手動のみ | M1 の合否はこの層だけが出す | `scripts/bench-alarm-issue.sh`（既定は表示のみ、`--alarm` で起票。FAIL・INCONCLUSIVE・連続 BLOCKED と、PASS を含む累積予算の超過 `[層3/BUDGET]`） |
| 4 | `benches/baseline-2host.sh` を `run.sh` 経由で回す（新しいコードは作らない） | リリース前と各 Phase の終わり、専有機 | 退行の判定はしない。未飽和・BLOCKED は結果として扱わない | `[層4/BLOCKED]` を `bench-alarm-issue.sh --layer 4 --reason <理由コード>` で手動起票できる |

層 4 の `compare-gcp.sh`（1 台構成）は飽和の条件を満たせないため参考値とし、外部への主張には使わない（#1172）。

### 12.2 層 3 の判定方式（K=1 の同 run 比）

- GCP の使い捨て VM は run ごとに VM の組が変わるため、前回の絶対値との比較は VM 差を退行と誤認する。
  `benches/infra/README.md` の「同じ日・同じ VM での相対比較」に合わせ、判定は同じ run 内の比だけで行う。
  3 節の K（履歴の run 数）は K=1 とし、比較に使える基準（Phase 基準の履歴 1 件）が無ければ BLOCKED（`insufficient_history`）にする。
- 系統は A=Phase 基準の commit、A2=A のコピー（番兵）、B=計測対象、C=直前の PASS の commit（任意）。
  FAIL した commit は次回の基準（C）にしない。FAIL を基準へ繰り入れると、その上の変更が PASS になり退行が埋もれるため。
  Phase 基準より後に PASS が無ければ C は Phase 基準と同じ commit になり、C を作らずに B/A で判定する。
  FAIL を意図して受け入れる場合は、人が `run --base-sha <commit> --phase-base` で Phase 基準を作り直す。
  T は A:A2 だけから出す（`aa_mde_v2.py` と同じ 3 x MDE を、偽陽性率 5% 以下になるまで 0.5% ずつ上げる）。
  B を T に含めると、退行 d があるとき T が 3d に達して FAIL できなくなるため、含めない（テストで固定）。
- 判定: 1 変更あたりは B/C（C が無ければ B/A）が T 以上に悪化したら FAIL（CPU/req は上昇、RPS は低下の向き）。悪化が T 未満・改善は PASS。
  累積は B/A が 2.5% を超えたら `budget.exceeded` を記録し、判定が PASS でも `[層3/BUDGET] ...` を起票する
  （記録と起票。ADR-1 の退行予算〔標準案〕を守るため。合否には混ぜず、自動では止めない）。
  区間が 1 を含むかは判定に使わない。INCONCLUSIVE はデータ不整合（A と A2 の不一致・cur が base と同一バイナリ）だけで出す。
  全体は FAIL > BLOCKED > PASS、判定対象 0 件は BLOCKED。
- 既定の判定対象は M1 small keep-alive（closed、c=256）の CPU/req と RPS。`--cells` で他のセルも指定できる。
  計測点の既定は `1x256`（ワーカ 1・接続 256）。実機での 3 回の観測に基づく（条件は `benches/reports/issue1130-regression-detection-eval.md` 3.2 節）。
  - `2x256` は 2 つの構成でどちらも `worker_util` が下限 0.9 に張り付き、BLOCKED（`unsaturated`）になった。下限を下げて成立させることはしない（フェイルクローズ）。
    観測の原文は `benches/reports/issue1261-regression-detection-eval.md` 6 節。
  - `1x256`（サーバ CPU 固定 1,2・クライアント c4-standard-16）は 3 系統とも 24/24 が採用され、T は 4.0%（MDE 約 1.2%）だった。#1090 の A/A でも 60/60 が採用だった。
  - **ADR-1 の目標値と予算（案 A、累積 2.5%）は「CPU 2 個固定・ワーカ 2」の構成にだけ適用すると決めている**（`world-fastest-benchmark-definition.md` 4 章）。
    層 3 の既定 `1x256` はワーカ 1 で、その代用の計測点である。2026-12-17 にユーザーが決めた（#1130）: `2x256` が `unsaturated` で判定できない間は、
    累積 2.5% の予算を暫定で `1x256` にも当てる。ただし `1x256` の T は run ごとに変わり（観測は 4.0%〜5.5%）、2.5% は 1 回の比較では強制できず、累積の超過の記録（`budget.exceeded`）にとどまる。
    **暫定であり、戻す条件は `2x256` が判定できるようになること**（未飽和の原因を調べて成立させる）。成立したら予算の対象を「CPU 2 個固定・ワーカ 2」の構成に戻す。
  - `2x256` は `REGRESS_POINTS` で明示したときだけ測る。サーバ CPU の固定は `BENCH_SERVER_CPUS` で行う（`benches/infra/README.md`）。
  p99・M3・M4・M5・開ループは ADR-1 9 章で予算の適用が保留されているため記録のみとし、`judged:false`（`adr1_deferred`）と
  `not_measured` に列挙する（PASS に数えない）。M2 は対象外。
- **飽和の除外（#1261 で判定条件を変更）**: 層 3 は、worker 使用率（`worker_util ≥ 0.9`）ではなく、サーバ CPU を固定したコアのうち
  busy の高い上位 N コア（N = ワーカ数。コア数が少なければコア数）の最小値が 92% 以上のセッションだけを採用する（`regression_judge.py` の `PINNED_MIN`）。ADR-1 4.1 節の条件 1（95%）より低い。
  **しきい値の根拠**: 95% は分布の中央に掛かって 39% を除外し、BLOCKED になった。全 21 run・1,512 セッションで再確認し、未飽和 77 件（48.7〜89.8%）と飽和 1,435 件（93.18〜96.2%）の
  間に切れ目があって 92% はその中にある（変更しない）。ただし 92% でも採用が 20 件を割る系統が 63 系統中 1 件あり、余裕は小さい。
  較正時の原文・分布・採用数: `benches/reports/issue1261-regression-detection-eval.md` 3.4 節。
  `2x256` では `worker_util` が 0.888〜0.919 に分布して下限 0.9 が中央に掛かり、固定 2 コアはほぼ 100% busy でも除外されていたため差し替えた。
  ワーカ数が固定コア数より少ない `1x256`（`BENCH_SERVER_CPUS=1,2`）は、ワーカが載る 1 コアだけが飽和すればよい。
  サーバ VM（`aa_remote.py serve`）が、計測窓の前後の `/proc/stat` の `cpuN` 行から、子プロセスの `sched_getaffinity` が示す CPU ごとの busy を
  `pinned_busy_pct`（配列）と `pinned_topn_min_busy_pct` として点ごとに記録する。判定の差し替えは層 3（`regression_judge.py`）だけで、
  `aa-mde.sh analyze`・S3 は従来どおり `worker_util` を使う。
  **旧データの扱い**: 点に `pinned_topn_min_busy_pct` が無い（この変更より前の履歴・`os.sched_getaffinity` が無い OS）ときは、黙って採用せず
  `worker_util ≥ 0.9` へ明示的に戻す。戻した点の件数は verdict の各指標の `excluded.<系統>.legacy_util_fallback` に残る。
  この変更より前に置いた履歴（Phase 基準 `1x256` を含む）は記録を持たないため、この旧条件で読まれる。
- 1 系統あたりの採用セッションが 20 件を下回れば BLOCKED（`unsaturated`）。除外を見込み、既定は 24 件を予定する（下限 22）。
- 初回の基準は `run --base-sha <SHA> --phase-base` で作る。基準に対して PASS したエントリだけが Phase 基準になる
  （`mark-phase-base` で既存の PASS エントリへ後から付けることもできる）。基準が無ければ計測せず BLOCKED を残す。

### 12.3 判定欄（verdict.json）と履歴

- `bench-result-v1.schema.json` は変えず、判定は別ファイル `verdict.json`（型名 `fandhe-bench-verdict`、版 1）に書く。
  `regression_judge.py validate-verdict` が許可リスト方式で検証する（未知のキー・exit_code の不整合・PASS に BLOCKED のセルが
  混ざる・判定対象 0 件の PASS・ホスト名や IP らしき文字列を拒否）。
- 履歴は `benches/reports/data/regress-dedicated/<UTC 日付>-<UTC 時刻 HHMMSS>-<SHA12>/`（`verdict.json`・`job-config.json`・`sessions.jsonl`・
  `meta.json`・`env-manifest.json`。env-manifest は採取側で hostname・IP 等を入れない形式で、加工はせず、置く前の識別子の検査だけを通す）。#1145 はこの `sessions.jsonl` と `verdict.json` を読む。
  未加工の回収物はリポジトリの外（既定 `~/.local/share/fandhe-regress-dedicated/`、リポジトリ内は拒否）。コミットは手動。
  BLOCKED も履歴に残す（連続 BLOCKED を数えるため）。置く前に識別子の検査を通し、通らなければ置かずに失敗する。
- `env_drift`: 履歴の Phase 基準の `env-manifest.json` と、今回の `cpu_power`・`sysctl`・`limits` が異なれば BLOCKED。
  Phase 基準にマニフェストがあるのに今回のものを回収できなかった場合も BLOCKED（比べられないものを一致扱いにしない）。
  `limits.nf_conntrack_count` のような実行時の使用量は設定ではないため比べない。
  実機では、別の VM 組の 2 run（Phase 基準と注入の run）で一致して通った。GCP の実マニフェストでは `cpu_power` の一部が取れないが、両方が同じ「取れない」なら一致として扱う。

### 12.4 BLOCKED の理由コードと発生条件（実装したもの）

| 理由 | 発生条件 |
|---|---|
| `unavailable` | gcloud なし・認証なし・環境変数なし、`run.sh` の失敗（作成・在庫・上限・期限）、assemble 失敗、計測の途中停止 |
| `build_failed` | VM 上のビルド失敗 |
| `env_drift` | 12.3 |
| `loadgen_limit` | 生成機の CPU が 70% 以上のセッションがある |
| `unsaturated` | 採用セッションが 20 件未満、固定コアの飽和（上位 N コアの最小 busy 92%）を満たさず除外（記録の無い旧データは worker 使用率 0.9）、判定対象 0 件、`--cells` で指定したセルがデータに無い |
| `mde_stale` | この run の A:A2 から T を確定できない（T0 の 3 倍まで上げても偽陽性率 5% 以下にならない） |
| `insufficient_history` | 基準が履歴に無い、系統 A・A2・B が揃わない、または直前（base と異なる）を指定したのに系統 C が無い |

連続 N=3 回（`REGRESS_BLOCKED_ALARM_N`）の BLOCKED で `[層3/BLOCKED] ...` を起票する。直前の判定が BLOCKED だった PASS にだけ回復コメントを付ける（自動では閉じない）。cur が base と同一バイナリの INCONCLUSIVE は履歴に残すが警報は出さない。
BLOCKED は再試行しない。層 3 が BLOCKED のとき、層 2 の結果で代わりに判定しない。

### 12.5 他の引き渡し事項の処理

- 抑止キー: 層 3・4 は `scripts/bench-alarm-issue.sh`（タイトル `[層N/判定] 指標` の完全一致、ラベルは `bench-regression` を共通）。
  判定は FAIL・INCONCLUSIVE・BLOCKED・BUDGET（累積予算の超過）で、指標名は既知の一覧に限る。既存警報は次の順で探す（#1291）。
  1. 状態ファイル（題名 → issue 番号。既定 `${XDG_STATE_HOME:-~/.local/state}/fandhe-bench-alarm/issues.json`、`BENCH_ALARM_STATE` で変更。`regress-dedicated.sh` 経由でも効く）に番号があれば、
     番号指定の GET（作成直後でも返る）で open・PR でない・タイトル完全一致・対象リポジトリの issue であることを確かめ、そこへ追記する。
  2. 記録が無い・閉じている・タイトルや種類や repo が違う・404/410 のときは、REST の issue 一覧（`gh api --paginate --slurp`、検索索引を通らない。PR は除く）で照合する。
     GET で対象外と分かった記録の番号は、一覧が閉じる前の状態を返しても使わない。
     REST の一覧も起票の数秒後まで新しい issue を返さないため、1 だけが直後の再実行の重複を防ぐ。
  3. 起票したら URL から番号を取り、一覧で見つけて追記したときもその番号を、状態ファイルへ記録する（同じディレクトリの一時ファイル + `mv`、0600、ディレクトリは 0700）。
  - fail-closed: 一覧の取得失敗・空出力・形の不正は起票も追記もせず異常終了する。GET が 404/410 以外で失敗したら、一覧で見つかれば追記し、無ければ起票しない（取得の失敗を「無い」と読まない）。
    状態ファイルが壊れている・読めない・symlink のときも止める（一覧照合へ進むと直後の再実行で重複しうるうえ、記録で上書きして原因を消すため。人が確かめて消す）。
    `--apply` は照合から記録までを `mkdir` のロック（`<状態ファイル>.lock`、待ち `BENCH_ALARM_LOCK_WAIT` 秒、既定 30）で直列にし、取れなければ止める。残ったロックは自動で消さない。INT・TERM・HUP で中断されたときはロックを解いてから同じ信号で終わり直す（呼び出し元の bash も Ctrl-C で止まる）。SIGKILL・電源断ではロックが残る。
  - 起票後に番号を読めない・状態ファイルを書けないときは、警告して rc 0 で終える（issue はもう在る）。その直後の再実行は一覧の照合だけになる。
  - 残る限界: 別の端末からの実行（状態ファイルを共有しない）と、状態ファイルを消した直後の再実行は、一覧の反映遅れの間に重複しうる。GET の一時的な失敗と一覧の反映遅れが重なったときは、重複せず rc 1 で止まる（警報は出ない）。
  - 層 2 は別経路（`idempotent-issue` の検索）で、検索索引の遅れが残る。
- 警報の本文: 固定の文面と、`verdict.json` から型・形を検証して取り出した値（判定・理由コード・commit SHA 先頭 12 桁・セル・
  指標名・数値・履歴名）だけで組み立てる。本文ファイルや `detail` 欄のような自由文は受け付けない（ホスト名などを
  拒否リストで漏れなく見分けることはできないため、入口で自由文を断つ）。多層防御として、組み立てた本文にも識別子の検査をかける。
  メンション・assignee・外部通知は付けない。
  層 2 は既存の `idempotent-issue` をそのまま使い、タイトルに `[層2/<判定>]` を付け、検索条件を「タイトルに `REQ-1/NFR-1` を含む open issue」へ絞った
  （層 3 の open issue が層 2 の警報を隠さないため）。層 2 内の判定別の抑止は従来どおりできない（既知の限界）。
- 命令数（iai-callgrind）: 導入しない。`deterministic-microbench.md` 2.3 節の理由（新しい外部依存、valgrind と runner の版の一致、前例なし）が
  今も有効で、ホステッドでの valgrind の決定性も未確認。再検討の条件は「alloc を伴わない CPU 退行を層 3 で見落とした事例が出たとき」。
- しきい値の統合: 層 2 の独立した 20% の基準は置かない。既存の FAIL 候補の帯（> 1.21）を読み替えるだけで、spec の値（<= 1.10、M=0.10）も変えない。
- 退行予算: 標準案の数値を記録し、超過したら PASS でも起票する（`budget.exceeded`、`[層3/BUDGET]`）。止める基準 B（ホットパスの PR の
  マージを止める）の自動化は承認に含まれていないため実装せず、止める判断は起票を見た人が行う。
- 検知力の評価: `benches/reports/issue1130-regression-detection-eval.md`（#1130）・`issue1261-regression-detection-eval.md`（#1261）。偽陽性率はデータ上 0/200、実機の本物の変更 1 件は PASS。
  実機の注入は #1130 の 2 件（CPU/req +6.6%・+19.3%）を検出し、#1261 で 100 ns（T の 0.34〜0.89 倍）0/10・200 ns（0.54〜1.59 倍）3/10 だった。検出は run ごとの T（3.0〜9.5%）との大小で決まる。
  過去の改善の逆向き適用（6 章 (a)）は、改善後の commit を親にした評価ブランチで手で巻き戻す方法で 1 回測り FAIL（n=1）。層 2 への注入は 2 回とも PASS（見逃し。設計上の検知下限が 20% 級）。
- 層 3 の初回の実機運用（2026-12-16）の記録は `benches/reports/issue1130-regression-detection-eval.md` の「設計書から移した記録」へ移した。
  警報の実起票は #1261 で `bench-alarm-issue.sh --apply` により確認（`run --alarm` 経由の run は未実施。直後の再実行は検索索引の遅れで重複した。#1291 で一覧取得と、状態ファイルに記録した番号の GET へ変更し、連続 2 回の `--apply` が起票 → 状態ファイル経由の追記になることを実リポジトリで確認。確認用の #1299 は close 済み）。
