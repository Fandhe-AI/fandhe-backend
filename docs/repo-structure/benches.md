# Repository Structure: benches/

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── benches/               # 負荷生成・計測ハーネス（TASK-1.2 で追加、bench-builder 管轄）
│   ├── README.md                      # 再現手順・複数回計測/中央値評価の規約
│   ├── lib/common.sh                  # 共通関数（サーバ起動/停止・中央値算出・依存ツール検査）
│   ├── lib/exclusive.sh               # NFR-6 専有計測用の相互排他（flock）・静穏確認・環境
│   │                                    # スナップショット（#178。並列 issue 実装ワークフロー下の
│   │                                    # host contention による NFR-6 判定不確定への対処）
│   ├── nfr6-exclusive.sh               # 専有実行枠で webrtc/graphql/hub の NFR-6 を順次計測・
│   │                                    # 判定確定する wrapper（#178、docs/design/
│   │                                    # nfr6-exclusive-measurement.md 参照）
│   ├── jwt-nfr6-bench.sh               # plugin-jwt の `JwtGate` 有効時の NFR-6 計測（イシュー #821）。
│   │                                    # 全系統へ同一の有効トークンを付けて比較し、`TARGETS=jwt` で
│   │                                    # nfr6-exclusive.sh から opt-in 実行。プロセス内の検証コスト計測は
│   │                                    # `crates/plugin-jwt/examples/jwt_verify_bench.rs`。
│   │                                    # イシュー #906 で opt-in `JWT_DPOP=1`（DPoP の
│   │                                    # `AllowUnboundBearer` 系列）と、`Required` の proof 経路を
│   │                                    # プロセス内で測る `jwt_dpop_bench.rs`（`--features dpop`）を追加
│   ├── bench-accept-exclusive.sh       # 専有実行枠で bench-accept.sh（REQ-1/NFR-1/NFR-2 判定）を
│   │                                    # 実行する wrapper。REQ-2 基準 5（両 feature 無効時のコア
│   │                                    # 性能維持）の再計測に使用（#260、benches/reports/
│   │                                    # task-2.4-plugin-accept.md）。`FAIL_RETRIES`（既定 0）で
│   │                                    # 単発 FAIL の限定再試行に対応（#285、`.github/workflows/
│   │                                    # bench-schedule.yml` から週次 + workflow_dispatch で定期
│   │                                    # 実行し、REQ-1/NFR-1 の性能退行を継続検知する）。ビルド
│   │                                    # 成功直後・静穏確認前に baseline/core バイナリの実在を
│   │                                    # 検査する fail-fast を追加（イシュー #480。self-hosted
│   │                                    # runner のホスト共有 `CARGO_TARGET_DIR` 注入により決め打ち
│   │                                    # パスに成果物が見つからない事象への対処、
│   │                                    # `benches/lib/common.sh` の `BENCH_TARGET_DIR` 導出と対）。
│   │                                    # `MAJORITY_TRIALS=3`（イシュー #614）で
│   │                                    # `lib/exclusive.sh` の `nfr6_run_with_majority`
│   │                                    # （最大 3 試行の多数決、PASS/FAIL/BLOCKED/
│   │                                    # INCONCLUSIVE の 4 値対応）経由に切り替え、
│   │                                    # `bench-accept.sh` を `P95_BAND=1` 付きで実行する
│   │                                    # （既定 0 では従来の `FAIL_RETRIES` 経路のまま
│   │                                    # 後方互換。`bench-schedule.yml` の週次一次判定
│   │                                    # ジョブから使用）
│   ├── lib/env-manifest.sh / noise-controls.sh  # 計測環境マニフェスト JSON 採取と
│   │                                    # ノイズ源固定の dry-run/apply/restore（イシュー #1078）
│   ├── lib/cpu-probe.sh                # 外部 CPU 占有率プローブ（イシュー #613）。
│   │                                    # `/proc/stat`（`steal` 込み）+ サーバ/oha 帰属
│   │                                    # jiffies から計測窓の外部占有率を算出し、
│   │                                    # `EXT_CPU_MAX_PCT` 超過窓を `WINDOW_REMEASURE_MAX`
│   │                                    # 回上限に有界再計測する（`bench-http.sh` の
│   │                                    # `CPU_PROBE=1` opt-in から使用。実証は
│   │                                    # `benches/reports/issue593-p1-zero-copy-bench.md`
│   │                                    # 9.7 節、`docs/design/bench-hosted-runner.md`）
│   ├── lib/interleave.sh               # 交互（interleave）ペア測定エンジン（イシュー #613）。
│   │                                    # baseline/core（または A/B）を `PAIRS` 回交互
│   │                                    # セッション計測し、`bench-http.sh` をサブプロセス
│   │                                    # 委譲することで測定ロジック・RESULT_JSON スキーマの
│   │                                    # 二重実装を避ける。`bench-accept.sh` の
│   │                                    # `INTERLEAVE=1` opt-in・`bench-pair.sh`（新設二次
│   │                                    # 判定エントリポイント）の双方から使用
│   ├── bench-pair.sh                   # 交互ペア測定による二次判定（イシュー #613、新設）。
│   │                                    # `BIN_A`（pre）/`BIN_B`（cur）の p95 cur/pre 比の
│   │                                    # 採用ペア中央値を `PAIR_M2` で判定（`docs/design/
│   │                                    # bench-p95-criteria.md` 5.2 節）。汚染窓を含む
│   │                                    # ペアは理由・生値付きで除外（silent drop 禁止）。
│   │                                    # `bench-accept.sh`（一次判定、exit 0/1/2/3）とは
│   │                                    # 独立した経路として exit 3（INCONCLUSIVE）を導入。
│   │                                    # `bench-schedule.yml` へイシュー #614 で接続した
│   │                                    # （週次 `bench-accept` ジョブの FAIL/INCONCLUSIVE
│   │                                    # 確定時の追撃・月次 `bench-pair-monthly` ジョブの
│   │                                    # 無条件二次判定の 2 経路。二次判定の結果は
│   │                                    # 一次判定・ジョブの成否を変更しない証跡専用）
│   ├── bench-reject.sh                 # M5（拒否経路: gate 401/403/429・404・413・不正 400）の
│   │                                    # RPS・CPU/req を正常経路との比つきで計測し、結果 JSON
│   │                                    # スキーマ v1 で出すハーネス（イシュー #1086）。計測対象
│   │                                    # `reject/`（standalone crate・`publish = false`、テスト用
│   │                                    # `RequestGate` と生ソケット閉ループ負荷クライアントを含む）
│   │                                    # は公開クレートへ影響しない。負荷は loopback のみ。
│   │                                    # セルフテストは `scripts/tests/run-bench-reject-tests.sh`
│   ├── publish-audit.sh                # 計測成果物の公開前監査（イシュー #1142）。秘密・内部 IP・
│   │                                    # 内部ホスト名・ホームのパス・メール・MAC/PCI・run-id・請求アカウント ID・
│   │                                    # `projects/<id>` を検出し（自分のプロジェクト ID 等は
│   │                                    # `--extra-pattern-file` でリポジトリ外から渡す）、値は出さず
│   │                                    # `path:line:区分` のみ出す（許可リストは理由必須）。再現手順は
│   │                                    # `benches/README.md`「再現手順と公開物」節
│   ├── bench-http.sh / bench-rss.sh / bench-footprint.sh  # RPS・負荷時 RSS・起動時間/バイナリサイズ計測。
│                                        # `bench-http.sh` は `CPU_PROBE=1`（イシュー #613、
│                                        # opt-in・既定 OFF）で `lib/cpu-probe.sh` 経由の
│                                        # 窓単位プローブ・有界再計測を行い、RESULT_JSON へ
│                                        # `endpoints[].cpu_probe.{ext_cpu_pct,contaminated,
│                                        # remeasure_count}` を追加する（既存フィールドは
│                                        # 無変更、後方互換な追加のみ）。`bench-accept.sh` は
│                                        # `INTERLEAVE=1`（HTTP 計測を baseline/core 交互
│                                        # セッションへ切替、判定ロジック無変更）・
│                                        # `SECTION_QUIESCENCE=1`（baseline/core 各区間開始前に
│                                        # `lib/exclusive.sh` の静穏確認を実行、未達は
│                                        # BLOCKED でフェイルクローズ。`INTERLEAVE=1` 併用時は
│                                        # 区間開始前 1 回だけでは PAIRS 回にわたるドリフト・
│                                        # 汚染を検出できないため、`interleave_run_pairs` へ
│                                        # 静穏ゲートフックを渡し各ペア開始直前にも実行する）
│                                        # の 2 opt-in を追加した
│                                        # （issue593 レポート 7 節申し送り対応）。3 機構とも
│                                        # 既定 OFF で現行挙動を変えない。しきい値は #616 の
│                                        # 較正ランで実測発火のあった範囲のみ確定（値の変更
│                                        # なし・緩和なし。未発火の防御パラメータは暫定値の
│                                        # まま維持で確定扱いしない —
│                                        # 区分は `benches/reports/
│                                        # issue616-hosted-runner-calibration.md` 11 節参照）。
│                                        # `interleave_run_pairs`
│                                        # の A/B いずれかのセッション実行失敗は、性能退行
│                                        # FAIL（exit 1）と誤分類させず BLOCKED（exit 2）へ
│                                        # 変換する（`bench-pair.sh` と同一パターン。途中
│                                        # セッションの失敗をループ最終コマンドの終了コードに
│                                        # 引きずられて握りつぶさないよう、各セッション個別に
│                                        # 終了コードを検査する、PR #620 レビュー指摘対応）
│   ├── infra/                          # gcloud で計測用 2 台構成（サーバ 8 vCPU・負荷生成機 8〜16 vCPU、
│   │                                    # c3/c4）を作って測って消す手動実行専用スクリプト（イシュー #1077、
│   │                                    # `run.sh`・`lib/gcp.sh`・`remote/bootstrap.sh`・README）。trap・
│   │                                    # `--max-run-duration` 自己削除・watchdog・`verify-clean` の多段停止、
│   │                                    # 1 回 10 USD 上限の作成前拒否、`--dry-run` を持つ。セルフテストは
│   │                                    # `scripts/tests/run-bench-infra-tests.sh`（gcloud スタブ、CI 非配線）。
│   │                                    # #1214 で PMU 指定（C4）・`collect-profile`・measure の CPU 固定（taskset）を追加
│   ├── loadgen-ceiling.sh              # 2 台構成で負荷生成機の天井を較正するハーネス（イシュー #1089、
│   │                                    # `lib/loadgen_ceiling.py`）。server / client / assemble / render。
│   │                                    # probe-epoll を固定応答サーバとして oha の接続数掃引と到着率の段階を
│   │                                    # 測り、結果 JSON スキーマ v1 と Markdown を作る。手動専用・CI 非配線。
│   │                                    # セルフテストは `scripts/tests/run-bench-loadgen-ceiling-tests.sh`
│   ├── per-core-acceptance.sh          # `unstable-per-core` の受入計測（専有機。前提が欠ければ BLOCKED。手動専用、#1128）
│   ├── regress-dedicated.sh            # 層 3（専有機 2 台の退行判定）を手元から手動で実行し、判定を履歴
│   │                                    # （`reports/data/regress-dedicated/`）に残す。検知力の評価の再判定データは `reports/data/issue1130-eval/`（イシュー #1130）。BLOCKED は計測せず記録。`changepoint` サブコマンドと run の後段で履歴から変化点を検知（#1145）
│   ├── lib/changepoint.py              # 層 3 の履歴から変化点を検知（規則 S/C・BLOCKED・出力の検証・検知力の評価、#1145）
│   ├── lib/regression_judge.py         # 層 3 の判定器（同 run 内の比、T は A:A2 のみ、verdict.json の検証、検知力評価）
│   ├── infra/compare-gcp.sh            # bench-compare.sh を手元から GCP の使い捨て VM で 1 回回し、
│   │                                    # 結果の履歴を保存する手動専用ラッパー（イシュー #1171。
│   │                                    # `infra/run.sh` の create/prepare/detach/status/get/destroy を
│   │                                    # 束ね、VM 上の本体は `infra/remote/compare-job.sh`。trap で
│   │                                    # 回収 -> VM -> NAT・Router 削除 -> 残存 0 件確認。履歴は未加工を
│   │                                    # リポジトリ外、匿名化済み JSON を `reports/data/compare-gcp/` へ）
│   ├── microbench.sh                   # 決定的マイクロベンチ（`microbench/`、per-request
│   │                                    # alloc カウンタ）のビルド・実行・ベースライン比較
│   │                                    # ラッパー（イシュー #615）。実時間ベンチ（VM ノイズ
│   │                                    # 依存）とは異なり 1 回実行・しきい値ゼロのラチェット
│   │                                    # 比較で退行を検知する。`--check`（ベースライン比較、
│   │                                    # ci.yml `microbench` ジョブが使用）・
│   │                                    # `--update-baseline`（レビュー承認前提）に対応
│   ├── build-compare.sh                # 全比較実装を `bench-compare` プロファイル（LTO fat・
│   │                                    # codegen-units=1・panic=unwind、イシュー #1080）でビルドし
│   │                                    # 設定ダンプを出力。一致検査は `lib/build-profile.sh`
│   │                                    # （`bench-compare.sh` が `BUILD_PROFILE_JSON` で照合）
│   ├── bench-adversarial.sh            # M4 敵対的負荷（slowloris・読まない pipelining・巨大ヘッダ・
│   │                                    # 接続保持）の計測ハーネス（イシュー #1085）。loopback のリテラル
│   │                                    # IP 限定のガード付き。結果 JSON（スキーマ v1）を出力し判定は持たない。
│   │                                    # 攻撃クライアントは `lib/adversarial_client.py`、セルフテストは
│   │                                    # `scripts/tests/run-bench-adversarial-tests.sh`
│   ├── validate-result.sh              # 結果 JSON（`schema/bench-result-v1.schema.json`、イシュー #1079）の
│   │                                    # スキーマ + 意味検査の入口（前提: python3 と pin 済み
│   │                                    # `jsonschema`、自動導入なし）。サンプルは `schema/examples/v1/`
│   │                                    # （飽和・未飽和・取得不可）、生データは git 管理外の
│   │                                    # `benches/out/<run-id>/`。セルフテストは
│   │                                    # `scripts/tests/run-bench-result-schema-tests.sh`
│   ├── bench-compare.sh                # 他フレームワーク横並び比較（axum-ref / core-bench /
│   │                                    # `refs/` の actix-ref・rocket-ref・hyper-ref・ntex-ref・xitca-ref を `NAME=BIN` で受け、
│   │                                    # bench-http / bench-rss / bench-footprint を順に実行して
│   │                                    # Markdown 比較表を出力）。PASS/FAIL 判定を持たない
│   │                                    # 情報提供用で CI には組み込まない（記事・対外説明用）
│   ├── aa-mde.sh                       # 同一機 A/A（同一バイナリ 2 系統の独立セッション交互測定）で
│   │                                    # MDE・S3 の Go 閾値 T を求める駆動（`lib/aa_mde.py` が解析、
│   │                                    # セルフテストは `scripts/tests/run-bench-aa-mde-tests.sh`、イシュー #1073）
│   │                                    # 2 台構成（serve/drive/assemble/build-arms、`lib/aa_remote.py`・
│   │                                    # `lib/aa_mde_v2.py`、3 系統 A/A2/B・aa-mde/v2）はハーネスのみ、実測は未実施（イシュー #1090）
│   ├── bench-open-loop.sh              # M1'（開ループ・到着率一定）計測雛形（イシュー #1084）。
│   │                                    # oha `-q --latency-correction`、`MODE=aa`（A/A）・`MODE=co`
│   │                                    # （SIGSTOP 注入の CO 検証）。TARGET_HOST はループバック限定。
│   │                                    # 選定は `docs/design/bench-load-tools.md`、結果は
│   │                                    # `benches/reports/issue1084-load-tool-aa.md`
│   ├── bench-pipeline.sh               # M2（pipelining 深さ 16）計測雛形（#1084）。wrk + `lib/pipeline.lua`、
│   │                                    # wrk 未導入なら案内して終了（自動ダウンロードなし）
│   ├── adr3-extra.sh                    # ADR-3（`docs/design/per-core-runtime-v2.md`）を判断し直すための追加計測
│   │                                    # （イシュー #1238）の build / serve / drive。スライス（aa・ctrl・ws・blk・mc・
│   │                                    # scale1/3/6・thr・skew）ごとに実装名・ワーカ数・CPU 固定・cgroup の CPU 上限を
│   │                                    # 切り替える。手動専用（CI 非対象）。集計は `lib/adr3_summary.py`、結果は
│   │                                    # `benches/reports/issue1238-adr3-extra.md`
│   ├── baseline-2host.sh               # 2 台構成（GCP）で比較実装 4 種（fandhe・axum・hyper・actix）の
│   │                                    # M1・M1'・M5 と perf の内訳を取る手動専用ハーネス（イシュー #1091。
│   │                                    # `lib/baseline_2host.py` が serve・drive・assemble・render を持ち、
│   │                                    # 結果は結果 JSON スキーマ v1。結果・手順は `benches/reports/
│   │                                    # issue1091-baseline.md`。CI には組み込まない）
│   ├── adr1-judge.sh                   # ADR-1 の 8.1 節の判定手順を回す手動専用ハーネス（イシュー #1237）。
│   │                                    # `lib/adr1_judge.py`（事前のスイープの 4 条件・条件 1・4 の除外・番兵 `fandhe-aa`
│   │                                    # による T・セル別/全体の判定。fail-closed、終了コード 0/1/2/4）と、
│   │                                    # `baseline_2host.py` のセッションモード（`serve` の `RESTART`・`drive --sessions`）を
│   │                                    # 使う。`run <run-id> --out-dir D` で VM 組に対し一括実行。結果は
│   │                                    # `benches/reports/issue1237-adr1-judge.md`。CI には組み込まない
│   │                                    # 接続エラーの切り分け（#1260）: `BL-NET`・`err_kinds`・`lib/net_diag_summary.py`、
│   │                                    # `BENCH_LISTEN_BACKLOG`。結果は `benches/reports/issue1260-c512-conn-errors.md`
│   │                                    # backlog 1024 での rc 2 セルの測り直し（#1278）: `benches/reports/issue1278-adr1-rc-remeasure.md`
│   │                                    # 4 セル同一条件の判定（#1278 の続き）: `benches/reports/issue1278-adr1-ka-remeasure.md`
│   │                                    # T の上限 5%（`t_too_wide`）と N = 40 での 4 セルの測り直し（#1294）: `benches/reports/issue1294-adr1-n40-remeasure.md`
│   ├── commit-compare.sh               # 2 つの commit の fandhe を同一 VM 組・同一セッション内で actix と交互に測り、
│   │                                    # RPS 比の食い違い（イシュー #1263）を切り分ける手動専用ハーネス。腕は fandhe-a・fandhe-b・
│   │                                    # fandhe-bb（byte 同一の A/A 番兵）・actix。`build`（commit ごとの worktree・sha256 の来歴）・
│   │                                    # `pack`/`unpack`（VM 組をまたぐ使い回し）・`drive-sessions`・`drive-slice`（#1091 方式）・
│   │                                    # `run`・`refs-check`・`analyze`（`lib/commit_compare.py`）。結果・手順は
│   │                                    # `benches/reports/issue1263-commit-compare.md`。CI には組み込まない
│   ├── alloc-compare.sh / alloc-unsafe.sh  # グローバルアロケータ（システム・mimalloc・jemalloc）の M1・M3 を
│   │                                    # 2 台構成で前後比較し、依存側の unsafe 増分を数える手動専用ハーネス
│   │                                    # （イシュー #1140。計測用バイナリは `benches/refs/alloc-ref`、公開クレートの
│   │                                    # 依存には入れない。結果は `benches/reports/issue1140-allocator.md`）
│   ├── pgo-bolt.sh                     # fandhe の PGO・BOLT の効果を 2 台構成（GCP）で測り、ビルドの
│   │                                    # 再現性・来歴への影響を記録する手動専用ハーネス（イシュー #1139）。
│   │                                    # `build`（計装ビルド・学習・プロファイル・再ビルド・再現性の対照）・
│   │                                    # `serve`・`analyze`・`render`（`lib/pgo_bolt.py`）。負荷側は
│   │                                    # `baseline-2host.sh drive --rounds N`（ラウンド内で測定順を回す）。
│   │                                    # `core-bench` は SIGTERM/SIGINT で正常終了する（計装バイナリの
│   │                                    # プロファイル書き出しに必要）。結果は `benches/reports/issue1139-pgo-bolt.md`
│   ├── webrtc-dc-churn.sh              # 拒否データチャネルの大量開閉時の server RSS 長時間採取
│   │                                    # （イシュー #887。`crates/plugin-webrtc/examples/
│   │                                    # datachannel_churn.rs` の server/client 役を使い、
│   │                                    # `--detach` / `--wait` で長時間実行。PASS/FAIL 判定を
│   │                                    # 持たない情報提供用で CI には組み込まない。結果は
│   │                                    # `benches/reports/issue887-webrtc-dc-churn.md`）
│   ├── spikes/handoff-check/            # S1 前調査（イシュー #1097）の使い捨てスパイク（standalone workspace・
│   │                                    # CI 非対象・公開クレート非依存）。accept したソケットを `into_std` /
│   │                                    # `from_std` で別ランタイム（`LocalRuntime`）へ渡せるかを検証する。結果は
│   │                                    # `benches/reports/issue1097-s1-handoff-preflight.md`
│   ├── refs/                           # 他フレームワーク参照実装（actix-web / Rocket / hyper 素実装 / ntex / xitca-web、standalone
│   │                                    # workspace。`microbench/` と同パターンで root workspace
│   │                                    # から exclude 済み。受け入れ判定の baseline は axum-ref
│   │                                    # のまま変えない）
│   ├── spikes/probe-null/              # 上限プローブ（イシュー #1065。固定応答サーバ 3 本
│   │                                    # 〔tokio・monoio の epoll / io_uring〕と fandhe を、
│   │                                    # リクエストあたり CPU と頭打ち時の RPS で比べ、
│   │                                    # フレームワークの処理・実行モデル・io_uring の
│   │                                    # 取り分の上限を見積もる。standalone workspace で
│   │                                    # root workspace から exclude 済み、CI には組み込まない。
│   │                                    # 実行は `run-probe.sh`〔Linux 前提〕）
│   │                                    # イシュー #1101: `profile-l1.sh`（perf record の dwarf で fandhe と
│   │                                    # tokio 版の user 時間を項目別に分け、`l1-buckets.tsv` の規則で
│   │                                    # `classify-l1.sh` が集計する。保存済みの folded は `PROFILE_RECLASSIFY=1` で再採取なしに
│   │                                    # 再分類できる（#1178）。結果は `benches/reports/issue1101-l1-breakdown.md`）
│   ├── spikes/per-core/                # S1 腕 (a)（`current_thread` × N + `SO_REUSEPORT`）・腕 (b)（1 か所で accept しワーカへ配る）のスパイク
│   │                                    # （standalone crate・`publish = false`・CI 非対象、イシュー
│   │                                    # #1098・#1099）。core-bench と同一ハンドラ・既定上限で動かし、設定
│   │                                    # ダンプとワーカ別統計を出す。`--arm baseline` で現行経路も同一
│   │                                    # バイナリから動かせる。腕 (b) は `--arm b`
│   │                                    # イシュー #1238 で `--max-connections`・`--blocking-threads` と計測補助
│   │                                    # エンドポイント（`/wid`・`/baff`・`/spawn`・`/spawn4`）を追加した
│   ├── spikes/skew-client/             # 特定ワーカへ寄せた負荷（`AC-L3-2`、イシュー #1238）の計測用クライアント
│   │                                    # （standalone crate・`publish = false`・CI 非対象。`/wid` で接続の行き先を
│   │                                    # 調べ、狙ったワーカへ着いた接続だけで負荷をかける。依存は tokio のみ）
│   ├── spikes/zero-tax/                # S3 の使い捨てスパイク群（patch と実行スクリプトで再現、CI 非対象。
│   │                                    # 公開クレートは変更しない）。#1104: 同期ハンドラを Box せず直接呼ぶ
│   │                                    # `dispatch_direct`（`run-1104.sh`）。#1103: 登録済み拡張点から導出した
│   │                                    # フラグで未登録処理を飛ばす（`derived-flags/` を `variant.sh` が BASE へ当てる）
│   ├── spikes/zero-tax/time/           # S3 時刻取得スパイク（イシュー #1105。接続ループの時刻取得を減らす。
│   │                                    # `00-baseline-instrument.patch`〔計数・純関数化、挙動不変〕と
│   │                                    # `01-share-now.patch`〔時刻の共有〕を `BASE_REV` へ一時展開して
│   │                                    # 適用する。作業ツリーの `crates/` は変更しない、CI 非対象。
│   │                                    # 実行は `run.sh`〔`--test` / `--count` / `--build-bench`〕）
│   ├── spikes/zero-tax/s3/             # S3 項目ごとの計測ハーネス（イシュー #1107）。`build-arms.sh` が各腕
│   │                                    # （base・base-aa・derived-flags・sync-direct・s3-time）を同じ書き出し先で
│   │                                    # ビルド・AC18/設定ダンプ検査し、`s3-measure.sh` が交互・実行内 A/A で
│   │                                    # 測って Go / No-Go を判定する（解析は `benches/lib/s3_measure.py`）。
│   │                                    # 実測値は未取得。セルフテストは `scripts/tests/run-bench-s3-measure-tests.sh`
│   │                                    # イシュー #1196 で本番を 3 回の VM 実行に分ける道具を追加（`s3-carry.sh`
│   │                                    # = run-dir の梱包・照合・展開、`s3-vm.sh` = VM 側の 1 回ぶん、`s3-handoff.sh`
│   │                                    # = 手元の持ち越し・回収・照合、`s3-measure.sh --next-run` / `--run-sessions`
│   │                                    # = 匿名の実行番号、`benches/infra/run.sh` の detach / status / exec / put / get
│   │                                    # = 切り離し計測）。セルフテストは `scripts/tests/run-bench-s3-handoff-tests.sh`
│   └── microbench/                     # 決定的マイクロベンチ本体（standalone crate、
│                                        # `crates/http/fuzz` と同パターンで root workspace
│                                        # から exclude 済み、イシュー #615）。
│                                        # `parse_request_head` → `Router::dispatch` →
│                                        # `Response::serialize` の同期・決定的パス限定で
│                                        # per-request の alloc 回数・バイト数を計測する
│                                        # （`crates/core` の非同期経路は対象外、
│                                        # `docs/design/deterministic-microbench.md` 参照）。
│                                        # カウンティング `#[global_allocator]` は
│                                        # `crates/http/tests/alloc_count.rs`（PR #602
│                                        # レビュー指摘 P0 対応）と同一の計測専用 dev 相当
│                                        # 依存 `stats_alloc` に委ね、本クレート自体は
│                                        # `#![forbid(unsafe_code)]`。`baseline.json`
│                                        # （コミット対象、rustc バージョン付き）としきい値
│                                        # ゼロで比較するラチェット方式
│                                        # （`scripts/unsafe-triage.sh` と同型）。カデンツは
│                                        # ci.yml の `microbench` ジョブとして PR/push ごと
│                                        # 毎回実行で確定（`docs/design/bench-hosted-runner.md`
│                                        # 5 節 2 項の受容条件 (a) を充足）
```
