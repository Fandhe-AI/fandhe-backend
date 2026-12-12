# 負荷生成機の天井較正（イシュー #1089）

**状態: 未計測。** ハーネス（`benches/loadgen-ceiling.sh`）とオフラインのセルフテストまで。実 GCP での計測は
人が手動で行う（`benches/infra/README.md` の方針）。この文書に数値は載せない。

## 目的と判定規則

生成機が先に飽和するとサーバの能力を測れない。固定応答の probe-epoll（ワーカ 1・2・4・nproc）を
サーバ側に置き、生成機から接続数と到着率を上げて次を確かめる。

- 生成機 CPU が 70% 未満に収まる範囲
- サーバ全コアが 95% 以上に達する条件（ワーカ = nproc のケースだけが判定対象）
- 生成機の天井（RPS・接続数・CPU）

閾値（既定、`assemble --thr-*` で変更でき、結果 JSON の `harness.args` に記録される）:
サーバ CPU >= 95、RPS の伸び < 3（暫定）、生成機 CPU < 70、誤り = 0。評価点は、次の接続数への RPS の
伸びが閾値未満になる最初の点（無ければ最後の 2 点）。開ループの段は RPS の伸びを測れないため常に未飽和で、
到着率を出せたかの証拠としてだけ残す。

## 実ランの手順

1. 計測する commit を push する。
2. クライアント 8 vCPU で 1 回（費用は `run.sh` の見積もりで 1 回 10 USD 以下）:
   `BENCH_SERVER_CMD='bash benches/loadgen-ceiling.sh server' bash benches/infra/run.sh run -- bash benches/loadgen-ceiling.sh client --install-oha`
3. 結果が生成機律速なら、`BENCH_GCP_CLIENT_MACHINE=c3-standard-16` で 1 回再ランする。
4. `assemble` → `render` で `benches/reports/loadgen-ceiling-<YYYYMMDD>.{json,md}` を作ってコミットする。
5. `bash benches/infra/run.sh verify-clean --all` で残存 0 件を確認する。

## 受け入れ条件の状態

- [ ] 生成機の天井（RPS・接続数・CPU）が記録されている
- [ ] サーバが飽和するまで生成機に余裕があることが示されている（足りなければ構成変更の提案が記録されている）
- [ ] 環境マニフェストが付いている

## 構成変更の提案の判断規則

生成機律速なら、まず承認範囲内のクライアント 16 vCPU で再ラン。それでも律速なら生成機 2 台を検討する。
これは #1076 の承認範囲外で、再承認と `run.sh` の改修（別イシュー）が要る。

## 既知の限界

- VM では PMU・governor を制御できず、`perf stat` は取らない。評価は同日・同 VM の相対比較に限る。
- サーバと生成機の時計のずれは chronyc で取れたときだけ記録する。窓の両端 1 秒を除き、窓内のサーバ
  サンプルが 2 点未満なら server_cpu を取得不可（未飽和側）にする。
- M1p（0.5/0.7/0.9 の分率）は #1091 のベースラインの範囲で、本較正では出さない。
- 実 GCP・Linux 上の server/client の実行は未検証。
