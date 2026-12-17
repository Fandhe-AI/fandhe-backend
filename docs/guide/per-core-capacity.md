# per-core の容量計画と切り戻し

`fandhe-backend-core` の実験 feature `unstable-per-core`（N ワーカ起動）を運用する人向けの文書です。
容量計画（AC-L3-6）と、既定構成への切り戻しの条件・手順（AC-L3-7）を扱います。
API は `crates/core/src/per_core.rs` の doc と doc test、動く例は
`crates/core/examples/per_core_accept.rs` を「正」とし、本書はコードを複製しません。

## はじめに

- **実験**: API と挙動は semver の対象外で、予告なく変わります
- **既定は無効**: `features = ["unstable-per-core"]` で有効にします。default にも他の feature にも含まれません
- **Linux 先行**: 非 Linux では `Server::bind_per_core` が `ErrorKind::Unsupported` で失敗し、起動しません
  （既定の入口へ黙ってフォールバックしません）
- 既定の入口（`Server::bind` → `run`）との違い:
  - 入口は同期 API で、tokio ランタイムの外から呼びます（内側から呼ぶと `Err`）
  - `Server::webrtc` とは併用できません
  - blocking プールの既定はワーカあたり 2 本です（`PerCoreConfig::max_blocking_threads_per_worker` で変更）
  - `max_connections` は全ワーカ共通の 1 つの上限です
  - ワーカが止まると fail-fast で、`run_until` が `Err` を返します

## 容量計画（AC-L3-6）

### ワーカあたりの飽和値

**本実装でのワーカあたりの飽和値は未実測です**（専有機が要るため。
[`docs/acceptance/per-core-l3.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/acceptance/per-core-l3.md)
の BLOCKED 項目）。次はスパイク（腕 (b)）の実測で、参考値としてだけ使います。

| 条件 | 値 | 出典 |
|------|----|------|
| keep-alive・小応答・サーバ 2 コア固定・ワーカ 2 | 飽和で約 257k RPS（2 ワーカの合計） | `benches/reports/issue1100-s1-2host.md` |
| 接続を毎回張り直す負荷（同条件） | 約 67k RPS（既定の入口と同等） | 同上 |
| 張り直し負荷・ワーカ 3 以上 | 約 8 万/秒で頭打ち（基準と同じ。原因の解釈は未確認） | `benches/reports/issue1238-adr3-extra.md` |
| 負荷を特定のワーカへ寄せて飽和 | 基準（tokio）比 -33%（gzip で -45% 程度）。per-core 自身の均等負荷比では -41%（gzip で -48%） | 同上 |

いずれも単発・VM 1 組の値です。ワーカ数で割った値は目安にすぎず、比例するとは限りません。
他の環境へ一般化しないでください。

### 自分の環境で測る

- 専有機での手順: `benches/per-core-acceptance.sh`（手順と対応表は `docs/acceptance/per-core-l3.md`）
- 飽和の判定は 4 条件（サーバ固定 CPU の最小コア busy 95% 以上、RPS の伸び 3% 未満、
  生成機 CPU 70% 未満、エラー 0）で、満たした点だけを飽和値として扱います
  （`benches/reports/issue1100-s1-2host.md`）
- 自分の負荷（応答サイズ・接続の寿命・ハンドラの処理時間）で同じ測り方をします

### スケールの指標

`PerCoreServer::stats_handle()` の `snapshot()` で、ワーカごとの統計を取れます。

- **最大ワーカの使用率（`busy_ratio` の最大値）を主指標にする**。平均では見ません。
  負荷が偏ると 1 本だけ 100% になり、仕事はワーカ間で移らないため、平均が低くても飽和します
- 補助: `connection_imbalance()`・`busy_imbalance()`（偏りの大きさ）、`poll_lag`・`max_poll_lag`、
  診断イベント `PerCoreWorkerLoopLag`（ループ遅延が閾値を超えた）と `PerCoreWorkerStopped`
- 統計を HTTP で公開しないでください（ワーカ数と負荷の偵察材料になります）。
  `per_core_accept` と同じく stderr かメトリクス基盤へ出します

### 推奨の余裕

数値は**暫定**です。余裕は RPS（スループット）で数えます。偏った負荷での飽和 RPS は
基準（tokio）比で -33% ですが、per-core 自身の均等負荷（spread）比では -41%（gzip で -48%）
です。余裕は自方式の均等負荷に対する低下で数えるので、均等負荷で測った飽和 RPS に対して
**少なくとも約 4 割の余裕**を残します（出典: `benches/reports/issue1238-adr3-extra.md`）。使用率（`busy_ratio`）の閾値ではありません。最大ワーカの使用率には偏りがすでに
反映されるため、その値が 100% に近づく前にワーカ数かホストを増やす、という導き方をします。
自分の計測値へ当てはめるための目安であり、確定値ではありません。

## 切り戻し（AC-L3-7）

### 条件

[ADR-3](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/per-core-runtime-v2.md) 12 章の
切り戻し条件は**案**の段階です。次のいずれかで切り戻しを検討します。

- AC13 の悪化の再現（S1 の圧縮 p99 x3.57 / x3.83 より悪化）
- `AC-L3-3` の許容差の超過
- ループ遅延の検知（`PerCoreWorkerLoopLag`）の多発
- 接続断や RST の増加（`AC-L3-5`）

### 前提

「再起動だけで戻せる」のは、アプリが同じ `Server` 構成のまま、入口（`bind_per_core` と既定の
`bind`）を**起動時の設定で切り替えられる作り**になっている場合に限ります
（`PerCoreConfig` の doc test と `per_core_accept.rs` の `FANDHE_MODE`、受入テスト
`ac_l3_7_same_config_switches_between_per_core_and_default_by_restart`）。
入口を直書きしているなら、切り戻しには再ビルドが要ります。

### 手順

1. 設定を既定へ切り替える（例: `FANDHE_MODE=default`）
2. SIGTERM で graceful shutdown する（`SessionDrain` と grace は全ワーカへ届く）。
   フレームワークは SIGTERM を扱いません。アプリが SIGTERM を `run_until` の shutdown Future へ
   配線している場合だけドレインされます（例: `per_core_accept.rs` の `spawn_signal_thread`）。
   `run()` は `run_until(pending)` なので、配線していないと処理中の接続が切れます
3. 同じバイナリを再起動する。feature を外す再ビルドは不要（既定の入口は feature の有無と無関係）
4. `/health` などで起動を確認する（`benches/per-core-acceptance.sh rollback` と同じ流れ）

戻した後は、blocking プールとワーカ単位の統計・診断（`PerCore*`）は出ません。

## 運用の前提

- 専用 UID: 本実装は listener が 1 本で `SO_REUSEPORT` を使わないため、相乗りの経路はなく、
  現時点の要件ではありません。`SO_REUSEPORT` を使う方式へ変える場合は、同一 UID の別プロセスによる
  相乗りを防ぐため専用 UID で動かすことが前提になります
- bind はループバックなどの限定したアドレスにし、外部公開は呼び出し側の責任で明示します
- rebind のアドレスへリクエスト由来の値を渡さないでください

## 出典

- `docs/design/per-core-runtime-v2.md`（ADR-3）12 章、`docs/design/world-fastest-plan.md` 5 節
- `docs/acceptance/per-core-l3.md`、`benches/reports/issue1100-s1-2host.md`、`benches/reports/issue1238-adr3-extra.md`
