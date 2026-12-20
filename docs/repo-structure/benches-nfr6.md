# Repository Structure: benches/ の NFR-6 計測

`benches.md` から原文のまま移した、`benches/` 配下の NFR-6 計測のツリー（1 行目は `benches.md` と同じ階層）。

```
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
│   ├── openapi-nfr6-bench.sh           # `openapi` だけを有効にしたときの NFR-6 計測（イシュー #1385）。
│   │                                    # ベースラインと 1 回ごとに交互に測る。`TARGETS=openapi` で
│   │                                    # nfr6-exclusive.sh から opt-in 実行
```
