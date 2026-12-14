# 2 台構成 A/A による MDE と Go 閾値 T

> 本ファイルは `aa-mde.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

## 1. 結論

- topology: two-host、系統あたり N = 20、比較: A:A2
- BLOCKED（静穏未達）発生回数: 0。計測の停止: なし
- 判定は「比が T 以上か」。(a) は併記のみ。T を確定できない項目は「判定不能（保留）」で No-Go と区別する。

| 点 | 指標 | 比較 | m | 比 | MDE_m | (a) 区間が 1 を除く率 | (b) 比が T0 以上の率 | T | 判定 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| open:w2c256 | p99_ms | A:A2 | 10 | 1.2532 | 96.54% | 27/500 | 0/500 | 290.00% | determined |
| open:w2c256 | rps | A:A2 | 10 | 1.0000 | 0.01% | 0/500 | 0/500 | 0.50% | determined |
| open:w2c256 | server_cpu_us_per_req | A:A2 | 10 | 1.0004 | 0.67% | 5/500 | 0/500 | 2.50% | determined |

## 2. 除外とドリフト

- open:w2c256 / p99_ms / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.078 lag1=0.058, A2: rho=-0.047 lag1=-0.268
- open:w2c256 / rps / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.002 lag1=-0.043, A2: rho=-0.304 lag1=-0.019
- open:w2c256 / server_cpu_us_per_req / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.224 lag1=-0.115, A2: rho=-0.060 lag1=0.120

## 3. 限界と引き継ぎ

- 別ビルド B はリンク時の配置 shuffle による代理で、実コード変更の配置差そのものではない。
- MDE はこの回の VM 組でだけ有効（VM 間でぶれる）。
- S1・S3 の計測でも同じ回の中に A2 の番兵系統を 1 つ入れて自己点検することを推奨する。

## 環境

- harness.arms: ['A', 'A2']
- harness.blocked_events: 0
- harness.client_boot_id_sha256: 90099be7dad52a441bc408882a1bcfffd0c61613c706d55805878927a2a34bb4
- harness.duration_s: 10
- harness.open_rate: 200000
- harness.points: ['2x256']
- harness.seed: 1090o01
- harness.server_boot_id_sha256: unknown
- harness.sessions_per_arm: 20
- harness.tool: open
- harness.topology: two-host
- harness.warmup_s: 2
- binary_sha256_by_arm: {'A': '8f2ed8ac263434ce99445d84bd9365fbb238d9810ccae52c5f57d45dd21a8789', 'A2': '8f2ed8ac263434ce99445d84bd9365fbb238d9810ccae52c5f57d45dd21a8789'}
- quiesce_load1_max: 1.0
