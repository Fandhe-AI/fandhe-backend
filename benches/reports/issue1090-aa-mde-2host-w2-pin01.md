# 2 台構成 A/A による MDE と Go 閾値 T

> 本ファイルは `aa-mde.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

## 1. 結論

- topology: two-host、系統あたり N = 30、比較: A:A2, A:B
- BLOCKED（静穏未達）発生回数: 0。計測の停止: なし
- 判定は「比が T 以上か」。(a) は併記のみ。T を確定できない項目は「判定不能（保留）」で No-Go と区別する。

| 点 | 指標 | 比較 | m | 比 | MDE_m | (a) 区間が 1 を除く率 | (b) 比が T0 以上の率 | T | 判定 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| closed:w2c256 | machine_cpu_us_per_req | A:A2 | 15 | 1.0010 | 1.01% | 0/500 | 0/500 | 3.50% | determined |
| closed:w2c256 | machine_cpu_us_per_req | A:B | 15 | 0.9961 | 0.94% | 47/500 | 0/500 | 3.50% | determined |
| closed:w2c256 | p99_ms | A:A2 | 15 | 0.9983 | 0.95% | 0/500 | 0/500 | 3.50% | determined |
| closed:w2c256 | p99_ms | A:B | 15 | 0.9937 | 1.12% | 57/500 | 0/500 | 3.50% | determined |
| closed:w2c256 | rps | A:A2 | 15 | 1.0008 | 0.96% | 0/500 | 0/500 | 3.00% | determined |
| closed:w2c256 | rps | A:B | 15 | 1.0060 | 0.99% | 52/500 | 0/500 | 3.00% | determined |
| closed:w2c256 | server_cpu_us_per_req | A:A2 | 15 | 0.9997 | 1.01% | 0/500 | 0/500 | 3.50% | determined |
| closed:w2c256 | server_cpu_us_per_req | A:B | 15 | 0.9944 | 1.07% | 54/500 | 0/500 | 3.50% | determined |

## 2. 除外とドリフト

- closed:w2c256 / machine_cpu_us_per_req / A:A2: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=-0.053 lag1=-0.241, A2: rho=-0.320 lag1=-0.134
- closed:w2c256 / machine_cpu_us_per_req / A:B: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=-0.053 lag1=-0.241, B: rho=-0.374 lag1=-0.079
- closed:w2c256 / p99_ms / A:A2: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=0.062 lag1=-0.209, A2: rho=-0.113 lag1=-0.233
- closed:w2c256 / p99_ms / A:B: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=0.062 lag1=-0.209, B: rho=-0.173 lag1=-0.379
- closed:w2c256 / rps / A:A2: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=0.031 lag1=-0.388, A2: rho=0.062 lag1=-0.217
- closed:w2c256 / rps / A:B: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=0.031 lag1=-0.388, B: rho=0.200 lag1=-0.253
- closed:w2c256 / server_cpu_us_per_req / A:A2: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=-0.058 lag1=-0.397, A2: rho=-0.117 lag1=-0.211
- closed:w2c256 / server_cpu_us_per_req / A:B: 除外(先頭系統) unsaturated=7、除外(後続系統) unsaturated=10。A: rho=-0.058 lag1=-0.397, B: rho=-0.262 lag1=-0.303

## 3. 限界と引き継ぎ

- 別ビルド B はリンク時の配置 shuffle による代理で、実コード変更の配置差そのものではない。
- MDE はこの回の VM 組でだけ有効（VM 間でぶれる）。
- S1・S3 の計測でも同じ回の中に A2 の番兵系統を 1 つ入れて自己点検することを推奨する。

## 環境

- harness.arms: ['A', 'A2', 'B']
- harness.blocked_events: 0
- harness.client_boot_id_sha256: 90099be7dad52a441bc408882a1bcfffd0c61613c706d55805878927a2a34bb4
- harness.duration_s: 10
- harness.merged_blocks: 2
- harness.points: ['2x256']
- harness.seed: 1090p01+1090p01b
- harness.server_boot_id_sha256: unknown
- harness.sessions_per_arm: 30
- harness.tool: closed
- harness.topology: two-host
- harness.warmup_s: 2
- binary_sha256_by_arm: {'A': '8f2ed8ac263434ce99445d84bd9365fbb238d9810ccae52c5f57d45dd21a8789', 'A2': '8f2ed8ac263434ce99445d84bd9365fbb238d9810ccae52c5f57d45dd21a8789', 'B': '0978e3dc0fd81f7d93598217641be847351c5387e5570a828550cde735ec463c'}
- quiesce_load1_max: 1.0
