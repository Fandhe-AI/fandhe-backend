# Repository Structure: benches/ の spikes・refs

`benches.md` から原文のまま移した、`benches/` 配下の spikes・refs のツリー（1 行目は `benches.md` と同じ階層）。

```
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
```
