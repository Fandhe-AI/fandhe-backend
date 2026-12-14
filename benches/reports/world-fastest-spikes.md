# world-fastest スパイク結果

> 本ファイルは `benches/lib/world_fastest_spikes.py render` が `world-fastest-spikes.json`（正本）から生成する。数値は手で書き写さない。
> 再生成: `python3 -E benches/lib/world_fastest_spikes.py render --input benches/reports/world-fastest-spikes.json > benches/reports/world-fastest-spikes.md`

収録: S3。S1 は未収録（#1108 で追記）。

## S3 フレームワーク税（S3）

### 結論

| 項目 | イシュー | 判定 | 改善幅 | T_used | MDE_run | m（有効 / 予定） | 根拠 |
|---|---|---|---|---|---|---|---|
| 導出フラグ分岐 | #1103 | No-Go | -0.44% | 5.00% | 1.54% | 30 / 30 | 改善幅 -0.44% が T_used 5.00% 未満 |
| 同期ハンドラの直接呼び出し | #1104 | No-Go | 0.12% | 5.00% | 1.54% | 30 / 30 | 改善幅 0.12% が T_used 5.00% 未満 |
| 時刻取得の削減 | #1105 | No-Go | 0.36% | 5.00% | 1.54% | 30 / 30 | 改善幅 0.36% が T_used 5.00% 未満 |
| 応答の事前直列化 | #1106 | 実施せず | - | - | - | - | 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし） |

- 主指標: `m13:w1c256:server_cpu_us_per_req`（改善幅 = 1 - 比。正が改善）
- 判定規則: go = 前提を満たし、主指標の改善幅 >= T_used、かつ非退行（悪化 < MDE_run）。T_used = max(T_run, T_ref)、T_run = 3 x MDE_run（0.5% 刻み・最小 1 刻み）。区間は判定に使わない。

### 閾値

| 項目 | 値 |
|---|---|
| MDE_run（実行内 A/A） | 1.54% |
| T_run（3 x MDE_run、0.5% 刻み） | 5.00% |
| T_ref（#1073、出典: benches/reports/issue1073-aa-mde.json、sha256 c9c68bf50d562160） | 5.00% |
| T_used = max(T_run, T_ref) | 5.00% |
| m（base / A/A / 予定） | 30 / 30 / 30 |

### 紐付け（腕ごと）

| 腕 | 設定ダンプ | golden sha256（先頭 16 桁） | AC18 | lock sha256（先頭 16 桁） | パッチ | 結果ファイル（sha256 先頭 16 桁） |
|---|---|---|---|---|---|---|
| base | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | なし | benches/reports/data/issue1107-s3-production/base.json（cb25cf07d6ec96ac） |
| base-aa | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | なし | benches/reports/data/issue1107-s3-production/base-aa.json（9fb7eb3d32b56995） |
| derived-flags | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | derived-flags.patch | benches/reports/data/issue1107-s3-production/derived-flags.json（203f50da81c6a23d） |
| s3-time | matched | 975b38e5041d7a2d | pass | 56cfa8a985e675f7 | 00-baseline-instrument.patch, 01-share-now.patch | benches/reports/data/issue1107-s3-production/s3-time.json（a9290f38ab6cd854） |
| sync-direct | matched | 975b38e5041d7a2d | pass | ea64141daf8a9748 | 1104-sync-direct.patch | benches/reports/data/issue1107-s3-production/sync-direct.json（503774e883416c88） |

lock の sha256 は腕によって異なる: 56cfa8a985e675f7 = base, base-aa, derived-flags, s3-time; ea64141daf8a9748 = sync-direct。（腕ごとに紐付ける）

### 環境マニフェスト

| 項目 | 値 |
|---|---|
| CPU | Intel(R) Xeon(R) Platinum 8481C CPU @ 2.70GHz（x86_64、8 コア） |
| カーネル | 7.0.0-1021-gcp |
| rustc | rustc 1.100.1 (20ddd0171 2026-11-25) |
| tokio / oha | 1.54.1 / 1.15.0 |
| マシン・zone | c3-standard-8 / asia-northeast1-b |
| トポロジ hash | 1b9b0cea384e7bfb (3 回とも同じ) |
| 計測ハーネスの commit | 09005c60dab2bc71c3b0bbf205099787d4defd92 |
| 計測対象ビルドの commit（結果ファイルの run.commit_sha） | 0285e25a6fcc54fb5fa1fe2472033b50a136bd3b |
| ハーネスの dirty | false |

腕ごとの環境マニフェストは各結果ファイルの `environment` を参照する。

### 実施しなかった項目

- 応答の事前直列化（#1106）: 取り分の上限が CPU/req の 1% 未満で判断基準を満たさないため実施しない（スパイクなし）
  - 根拠（暫定・プロファイル由来）: serialize の取り分の上限 ÷ CPU/req = 0.67%（ワーカ 1）・0.89%（ワーカ 2）
  - 注記: arm64 の Docker VM での暫定プロファイル由来。飽和スループットの計測ではない。x86_64 での再採取は #1178
  - 出典: benches/reports/issue1106-s3-preserialize-decision.md

### 引用しなかった計測

- M1 の単一点計測: 飽和 4 条件のうち RPS の伸びを評価できず常に未飽和（result は null）。数値を引用しない
- w2c256（ワーカ 2）の各指標: worker_util の条件を満たすセッションが不足し、比が出ていない
- m13 系の rps: M1 スループットにあたり、未飽和のため引用しない
- 判定の根拠の飽和: 判定の CPU/req は worker_util >= 0.9 のセッションを飽和の代理として使う（M1 の飽和判定ではない）
- M1・w2c256 を受け入れ条件の充足とみなすか: 人の判断に残す（出典 0 節）。本ファイルは確定しない

### M5 の参考（判定に入らない）

判定に入らない参考値。claimable が n と一致した経路だけを載せる。

| 経路 | 腕 | CPU/req の比 | 95% 区間 | n | claimable / n |
|---|---|---|---|---|---|
| gate_401 | derived-flags | 1.0014 | 0.9979〜1.0049 | 10 | 50 / 50 |
| gate_401 | sync-direct | 1.0049 | 1.0007〜1.0077 | 10 | 50 / 50 |
| gate_401 | s3-time | 0.9923 | 0.9895〜0.9951 | 10 | 50 / 50 |
| gate_403 | derived-flags | 1.0007 | 0.9971〜1.0029 | 10 | 50 / 50 |
| gate_403 | sync-direct | 1.0022 | 0.9986〜1.0036 | 10 | 50 / 50 |
| gate_403 | s3-time | 0.9884 | 0.9863〜0.9906 | 10 | 50 / 50 |
| gate_429 | derived-flags | 1.0000 | 0.9972〜1.0028 | 10 | 50 / 50 |
| gate_429 | sync-direct | 1.0021 | 0.9986〜1.0056 | 10 | 50 / 50 |
| gate_429 | s3-time | 0.9902 | 0.9887〜0.9915 | 10 | 50 / 50 |
| not_found_404 | derived-flags | 0.9957 | 0.9936〜0.9993 | 10 | 50 / 50 |
| not_found_404 | sync-direct | 1.0021 | 0.9993〜1.0057 | 10 | 50 / 50 |
| not_found_404 | s3-time | 0.9886 | 0.9872〜0.9922 | 10 | 50 / 50 |
| payload_too_large_413 | derived-flags | 0.9983 | 0.9937〜1.0036 | 10 | 50 / 50 |
| payload_too_large_413 | sync-direct | 0.9988 | 0.9954〜1.0019 | 10 | 50 / 50 |
| payload_too_large_413 | s3-time | 0.9947 | 0.9913〜0.9976 | 10 | 50 / 50 |
| malformed_400 | derived-flags | 0.9990 | 0.9936〜1.0027 | 10 | 50 / 50 |
| malformed_400 | sync-direct | 0.9980 | 0.9938〜1.0005 | 10 | 50 / 50 |
| malformed_400 | s3-time | 0.9938 | 0.9894〜0.9980 | 10 | 50 / 50 |

### 限界

- 同一機の loopback 計測（負荷生成とサーバが同じ VM）
- T_ref は別の計測（#1073）由来の下限で、本計測の A/A とは独立
- 複数回の VM 実行にまたがる（持ち越して結合。実行ごとのセッション数は出典 issue1107-s3-production.md を参照）。VM 間差は個別に検証していない
- 実行（VM）ごとの meta.json は未収録のため、実行ごとの環境マニフェストは紐付けていない
- 95% 区間は記録のみで判定に使わない

### 出典

| パス | sha256 |
|---|---|
| benches/reports/data/issue1107-s3-production/base-aa.json | 9fb7eb3d32b56995cbedd2f82846c211af37475f79a40c20b985ec4effb49cfe |
| benches/reports/data/issue1107-s3-production/base.json | cb25cf07d6ec96ac8b440e31b696c9136a6de9354e0238d61702b09cb33bd9d7 |
| benches/reports/data/issue1107-s3-production/derived-flags.json | 203f50da81c6a23d437c1c9aa1baa926de636a2e3974fc130607cd74189b0617 |
| benches/reports/data/issue1107-s3-production/s3-time.json | a9290f38ab6cd8540bed2c5a18fe2a7bb3c5c9fd9aa73e5c7cb3dfe1925b5ae0 |
| benches/reports/data/issue1107-s3-production/sync-direct.json | 503774e883416c88e65bd18c17cb3ce7871fc8bce571a055650195aadf8e4fe7 |
| benches/reports/issue1073-aa-mde.json | c9c68bf50d56216067806641663f52e86d989fde3ee921b7fc16759ebbe89e66 |
| benches/reports/issue1106-s3-preserialize-decision.md | 35f1e9b73da57c7327e70c3b788802f088a77c6a9d7241fccbe449e8e098ee99 |
| benches/reports/issue1107-s3-production.json | 5cc17b3d9071f02ae63735b57b11d256d6fe41ff7940face42daff74fc8cf734 |
