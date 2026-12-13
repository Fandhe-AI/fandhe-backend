# 2 台構成 A/A による MDE と Go 閾値 T

> 本ファイルは `aa-mde.sh render` が JSON（正本）から生成する。数値は手で書き写さない。

## 1. 結論

- topology: two-host、系統あたり N = 60、比較: A:A2, A:B
- BLOCKED（静穏未達）発生回数: 0。計測の停止: なし
- 判定は「比が T 以上か」。(a) は併記のみ。T を確定できない項目は「判定不能（保留）」で No-Go と区別する。

| 点 | 指標 | 比較 | m | 比 | MDE_m | (a) 区間が 1 を除く率 | (b) 比が T0 以上の率 | T | 判定 |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| closed:w1c256 | machine_cpu_us_per_req | A:A2 | 30 | 1.0012 | 1.21% | 2/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | machine_cpu_us_per_req | A:B | 30 | 0.9975 | 1.23% | 8/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | p99_ms | A:A2 | 30 | 1.0002 | 1.21% | 4/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | p99_ms | A:B | 30 | 1.0007 | 1.26% | 3/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | rps | A:A2 | 30 | 0.9984 | 1.18% | 3/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | rps | A:B | 30 | 0.9998 | 1.26% | 4/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | server_cpu_us_per_req | A:A2 | 30 | 1.0013 | 1.16% | 2/500 | 0/500 | 4.00% | determined |
| closed:w1c256 | server_cpu_us_per_req | A:B | 30 | 1.0002 | 1.28% | 4/500 | 0/500 | 4.00% | determined |
| closed:w2c256 | machine_cpu_us_per_req | A:A2 | 30 | 0.9936 | 11.08% | 2/500 | 0/500 | 33.50% | determined |
| closed:w2c256 | machine_cpu_us_per_req | A:B | 30 | 0.9887 | 11.09% | 1/500 | 0/500 | 33.50% | determined |
| closed:w2c256 | p99_ms | A:A2 | 30 | 0.9960 | 4.44% | 3/500 | 0/500 | 13.50% | determined |
| closed:w2c256 | p99_ms | A:B | 30 | 0.9946 | 4.49% | 5/500 | 0/500 | 13.50% | determined |
| closed:w2c256 | rps | A:A2 | 30 | 1.0037 | 11.81% | 1/500 | 0/500 | 35.50% | determined |
| closed:w2c256 | rps | A:B | 30 | 1.0139 | 11.82% | 1/500 | 0/500 | 35.50% | determined |
| closed:w2c256 | server_cpu_us_per_req | A:A2 | 30 | 0.9965 | 11.73% | 3/500 | 0/500 | 36.00% | determined |
| closed:w2c256 | server_cpu_us_per_req | A:B | 30 | 0.9864 | 11.83% | 5/500 | 0/500 | 36.00% | determined |

## 2. 除外とドリフト

- closed:w1c256 / machine_cpu_us_per_req / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.004 lag1=0.124, A2: rho=0.077 lag1=0.083
- closed:w1c256 / machine_cpu_us_per_req / A:B: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.004 lag1=0.124, B: rho=0.089 lag1=0.213
- closed:w1c256 / p99_ms / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=0.032 lag1=0.106, A2: rho=0.156 lag1=0.181
- closed:w1c256 / p99_ms / A:B: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=0.032 lag1=0.106, B: rho=0.158 lag1=0.066
- closed:w1c256 / rps / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.003 lag1=0.118, A2: rho=-0.057 lag1=0.098
- closed:w1c256 / rps / A:B: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.003 lag1=0.118, B: rho=-0.073 lag1=0.199
- closed:w1c256 / server_cpu_us_per_req / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.010 lag1=0.113, A2: rho=0.074 lag1=0.074
- closed:w1c256 / server_cpu_us_per_req / A:B: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.010 lag1=0.113, B: rho=0.090 lag1=0.212
- closed:w2c256 / machine_cpu_us_per_req / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=0.012 lag1=-0.136, A2: rho=-0.036 lag1=-0.283
- closed:w2c256 / machine_cpu_us_per_req / A:B: 除外(先頭系統) なし、除外(後続系統) unsaturated=1。A: rho=0.012 lag1=-0.136, B: rho=0.229 lag1=0.330
- closed:w2c256 / p99_ms / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=0.028 lag1=-0.133, A2: rho=0.006 lag1=-0.273
- closed:w2c256 / p99_ms / A:B: 除外(先頭系統) なし、除外(後続系統) unsaturated=1。A: rho=0.028 lag1=-0.133, B: rho=0.191 lag1=0.436
- closed:w2c256 / rps / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=-0.048 lag1=-0.141, A2: rho=0.044 lag1=-0.277
- closed:w2c256 / rps / A:B: 除外(先頭系統) なし、除外(後続系統) unsaturated=1。A: rho=-0.048 lag1=-0.141, B: rho=-0.200 lag1=0.358
- closed:w2c256 / server_cpu_us_per_req / A:A2: 除外(先頭系統) なし、除外(後続系統) なし。A: rho=0.040 lag1=-0.139, A2: rho=-0.051 lag1=-0.279
- closed:w2c256 / server_cpu_us_per_req / A:B: 除外(先頭系統) なし、除外(後続系統) unsaturated=1。A: rho=0.040 lag1=-0.139, B: rho=0.217 lag1=0.351

## 3. 限界と引き継ぎ

- 別ビルド B はリンク時の配置 shuffle による代理で、実コード変更の配置差そのものではない。
- MDE はこの回の VM 組でだけ有効（VM 間でぶれる）。
- S1・S3 の計測でも同じ回の中に A2 の番兵系統を 1 つ入れて自己点検することを推奨する。

## 環境

- harness.arms: ['A', 'A2', 'B']
- harness.blocked_events: 0
- harness.client_boot_id_sha256: 1be5d30e0c852bceda78e545c2c0d09c3c341816e3a5d24de10b0dd5b7ca1ec0
- harness.duration_s: 10
- harness.points: ['1x256', '2x256']
- harness.seed: 1090
- harness.server_boot_id_sha256: unknown
- harness.sessions_per_arm: 60
- harness.tool: closed
- harness.topology: two-host
- harness.warmup_s: 2
- binary_sha256_by_arm: {'A': '2b945351ea03666a936620f6cd2626ef1e564644cf2a597ccf9e372147d32143', 'A2': '2b945351ea03666a936620f6cd2626ef1e564644cf2a597ccf9e372147d32143', 'B': 'bc3275c823f2230343c8952eb431190e44a6495f4cef99ab4f96c9e1f6a9edac'}
- quiesce_load1_max: 1.0
