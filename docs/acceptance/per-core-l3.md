# per-core 受入テスト（AC12・AC-L3-1〜5・AC-L3-7、イシュー #1128）

`unstable-per-core`（N ワーカ、腕 (b)）の受入基準を、CI で回すテストと専有機の計測スクリプトに割り当てる。
基準の出典は `docs/design/world-fastest-plan.md` 5.2 節と `docs/design/per-core-runtime-v2.md`（ADR-3）。
専有機が要る項目は CI では **BLOCKED**（未実測）として扱い、PASS にしない。AC-L3-6（容量計画ガイド）と AC-L3-7 の切り戻し手順の文書は
[`docs/guide/per-core-capacity.md`](../guide/per-core-capacity.md)（#1129）にある。本書は「再起動だけで戻せる」ことの検証だけを持つ。

## 対応表

| 基準 | CI で検証するもの | 専有機の計測（`benches/per-core-acceptance.sh`） | CI での扱い |
|------|------------------|-----------------------------------------------|------------|
| AC12 全体上限・grace・rebind・WS 世代 | `per_core_propagation.rs`（N=2）、`per_core_acceptance.rs::ac12_max_connections_is_global_with_four_workers`（N=4） | - | CI で検証 |
| AC12 `SessionDrain`・drain → stop の順序 | `workers.rs` の単体テスト（`drain_completes_before_workers_stop` ほか）。per-core は `Server::webrtc` を拒否する（`per_core_webrtc_rejection.rs`） | - | CI で検証（webrtc 併用は未対応のため拒否を確認） |
| AC-L3-1 ワーカ単位の統計・ループ遅延 | `per_core_failure.rs` | - | CI で検証 |
| AC-L3-2 偏りの上限 | - | `mixed`・`skew` | BLOCKED（専有機）。上限値は**本実装では未実測** |
| AC-L3-3 cpuset で N が決まり根拠が出る | `ac_l3_3_cpuset_decides_worker_count_and_logs_basis`（`taskset` 下の再実行。`taskset` が無ければ失敗） | `cpu-limit`（cgroup quota 下の p99.9） | N は CI、p99.9 は BLOCKED |
| AC-L3-4 影響が 1/N 以内 | `ac_l3_4_blocking_handler_affects_at_most_one_over_n`、panic 隔離は `per_core_failure.rs` | `block`（負荷下の p99） | 隔離は CI、負荷下は BLOCKED |
| AC-L3-5 shutdown が既定経路以下 | `ac_l3_5_shutdown_is_no_worse_than_default_path`（同一シナリオで未完了・RST を比較） | `sigterm`・`rolling` | 比較は CI、実 SIGTERM は BLOCKED |
| AC-L3-7 再起動だけで戻せる | `ac_l3_7_same_config_switches_between_per_core_and_default_by_restart` | `rollback` | CI で検証 |

## 専有機の手順

前提: Linux、`PER_CORE_DEDICATED=1`、`oha`・`jq`・`curl`・`taskset`（`cpu-limit` は `systemd-run`）。
欠ければ計測せず終了コード 2（BLOCKED）。
起動するのは `per_core_accept`（既定は target 配下の release/examples）で、別の場所を使うときは `PER_CORE_BIN` で指す。
共通ライブラリの `TARGET_BIN`（axum-ref 向け）は読まない。

```text
benches/per-core-acceptance.sh build
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh mixed      # 約 1 分
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh skew
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh cpu-limit  # PER_CORE_CPUSET・PER_CORE_QUOTA で条件を指定
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh block
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh sigterm
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh rolling
PER_CORE_DEDICATED=1 benches/per-core-acceptance.sh rollback
```

終了コード: 0 PASS / 1 FAIL / 2 BLOCKED・前提エラー / 3 INCONCLUSIVE。結果は JSON 1 行を標準出力へ出す。
`rolling` は「旧プロセスへ SIGTERM を送った直後に、同じアドレスで新プロセスを起動し、負荷は止めない」ことを指す。

## 判定基準

- 1/N: 塞がれたワーカ上の接続だけが遅れ、塞ぎの窓（3 秒）の遅い応答数が接続数 / N（切り上げ）以下。
  この上限は接続がワーカへ均等に配られる前提に立つ。統計スナップショットのワーカ単位の接続数の最大が
  上限 + 1（注入用 curl の 1 本分）を超えたら前提が崩れたとして、PASS にも FAIL にもせず INCONCLUSIVE（3）にする。
  他の理由で FAIL なら FAIL を優先する。
- per-core ≤ default: 同一シナリオで途中で断たれた要求（接続リセット・切断。閉じたポートへの接続拒否は除く）の件数が既定経路以下（絶対値では判定しない）。
- p99.9（AC-L3-3）: 同条件（CPU limit・負荷の形・ワーカ数）の A/A（既定経路 vs 既定経路）の揺れを許容差にする。
  A/A が取れない条件は INCONCLUSIVE とし、合格にしない（ADR-3 11 章）。

## AC-L3-2 の上限（未実測）

本実装（`per_core::PerCoreServer`）での偏りの上限は**未実測（BLOCKED）**。スパイク実装の計測は
[`benches/reports/issue1238-adr3-extra.md`](../../benches/reports/issue1238-adr3-extra.md) にあるが、本実装の値としては扱わない。

| 指標 | 実測値 | 実測日・環境 |
|------|--------|-------------|
| connection_imbalance の最大 | 未実測 | - |
| busy_imbalance の最大 | 未実測 | - |
| skew / spread の p99 比 | 未実測 | - |
