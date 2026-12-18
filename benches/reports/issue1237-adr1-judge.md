# #1237: ADR-1 の判定手順を回す計測の仕組みと、残り 3 セルの T の実測

ADR-1（`docs/design/world-fastest-benchmark-definition.md`）8.1 節の判定手順を、`benches/adr1-judge.sh` で 1 コマンドに回した初回の結果です。
**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。断定には使いません。

## 1. 結論（先に）

- 判定の仕組みは実機で最後まで回った（ビルド → 事前のスイープ → 4 セル × 3 系統 × 24 セッション → 回収 → 判定）。
- **ADR-1 の全体の判定は BLOCKED（理由コード `unsaturated`、終了コード 2）**。原因は 1 セルだけで、small-rc（毎回張り直し × 小）の
  fandhe が事前のスイープの条件 4（エラー 0）を満たさなかったこと。ほかの 3 セルは PASS。
- T（セルごとの許容幅）は 4 セルすべてで「判定可能（determined）」。small-ka 以外の 3 セルの T は初めて測れた。

| セル | T（RPS・CPU/req とも） | セル判定 | RPS 比（fandhe/actix） | CPU/req 比 |
|---|---:|---|---:|---:|
| small-ka | 3.0%（MDE 0.91〜0.94%） | PASS | 1.0131 | 0.9892 |
| large-ka | 4.0%（MDE 1.22〜1.26%） | PASS | 0.9867 | 1.0193 |
| small-rc | 3.0%（MDE 0.87〜0.95%） | BLOCKED（`unsaturated`） | 参考 0.996（下記） | 参考 0.985（下記） |
| large-rc | 3.5%（MDE 1.10〜1.12%） | PASS | 0.9890 | 1.0002 |

- 判定の根拠は、案 A（RPS 比 ≥ 1 − T かつ CPU/req 比 ≤ 1 + T）。small-rc の「参考」は、採用 24 セッションの中央値の比
  （fandhe 68285 / actix 68553 RPS、CPU/req 31.62 / 32.10 µs）で、判定には使っていない。BLOCKED のセルに比は付かない（フェイルクローズ）。
- 区間（95%、JSON の `ci95`）は参考で、判定は比と目標の比較だけ（8.1 節 手順 6）。

## 2. small-rc が BLOCKED になった理由（未達の項目）

- 事前のスイープで、fandhe の small-rc は c=512 の窓に接続エラー（`conn_errors`）が出た。非 2xx は 0。
  - 本計測のスイープ: 1 窓で 2 件（約 68 万リクエスト中）。
  - 追加で小さく撮り直した small-rc のみのスイープ（同じ VM 組・同じバイナリ・同じ日）: 2 窓で 8 件と 4 件。**再現した**。
- 判定用の 24 セッション（c=256）では、3 系統とも非 2xx・接続エラーは 0 件で、条件 1・4 による除外は 0 件だった。
  エラーは c=512 の点だけで観測している。c=256 の判定そのものは成立する値が得られている。
- 8.1 節 手順 1 は、条件 4 を P（c=256）と Q（c=512）の両方で評価する。Q 側のエラーが fandhe の飽和不成立（BLOCKED `unsaturated`）になる
  のは規約どおり。ハーネスは規約を緩めていない。
- 原因は未確認（fandhe 側の接続の扱いか、生成機 oha の張り直しか、近傍の OS 設定か）。ADR-1 を PASS にするには、
  (a) 原因を調べて直す、または (b) Q 側の条件 4 の扱いを ADR で再検討する、のどちらかが要る。いずれも本イシューの範囲外。

## 3. 計測条件（再現性のための記録）

| 項目 | 値 |
|---|---|
| 実施日 | 2026-12-16（UTC）。VM 稼働は約 100 分 |
| 構成 | 2 台（サーバ c3-standard-8、負荷生成 c4-standard-16、同一サブネットの内部通信、外部 IP なし） |
| 計測した commit | `0d05941ff3216cb44051db7d2f3f7edc44ab7519`（PR #1243 の head。VM が clone。dirty なし） |
| サーバ | CPU 1,2 固定・ワーカ 2。fandhe（`core-bench`）・fandhe-aa（fandhe と byte 同一のコピー）・actix |
| 負荷 | oha 1.15.0、c=256 固定、1 窓 10 秒（warmup 2 秒）、1 セッション 1 窓 |
| 事前のスイープ | fandhe・actix × 4 セル × c=64・128・256・512 × 3 窓（中央値） |
| セッション | 系統あたり 24 セッション × 4 セル（8.1 節 手順 2 の N ≥ 20 に除外の余裕）。毎回サーバを再起動し、系統の順序を回転・反転 |
| T の求め方 | 番兵 fandhe-aa と fandhe の A/A（`aa_mde_v2.py` の規則・別ビルド B なし）。N=20、ブートストラップ 10000 回、偽陽性率の再試行 500 回、seed `adr1-1237` |
| 生成機 CPU | 全セッションで 70% 未満（`loadgen_limit` なし） |
| 最小コア busy（条件 1） | 全セッションで 95% 以上（除外 0 件） |

### 実行コマンド（手順）

```bash
# 前提: GCP 上に VPC・サブネットと、IAP からの SSH・サブネット内通信のファイアウォールがあること。計測する commit は push 済み。
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_EXTERNAL_IP=none \
  BENCH_GCP_NETWORK=<network> BENCH_GCP_SUBNET=<subnet> \
  BENCH_GCP_SERVER_MACHINE=c3-standard-8 BENCH_GCP_CLIENT_MACHINE=c4-standard-16 \
  BENCH_GCP_MAX_RUN_DURATION=4h BENCH_RUN_TIMEOUT=200m \
  BENCH_GIT_REF=<40 桁の SHA> BENCH_INFRA_OUT_BASE=<絶対パス> BENCH_RUN_ID=<run-id>
gcloud compute routers create bench-router --network <network> --region <region>
gcloud compute routers nats create bench-nat --router bench-router --region <region> \
  --auto-allocate-nat-external-ips --nat-all-subnet-ip-ranges
bash benches/infra/run.sh create && sleep 90
bash benches/adr1-judge.sh run "$BENCH_RUN_ID" --out-dir <空か未作成の絶対パス>   # 終了コード 2 は BLOCKED（故障ではない）
bash benches/infra/run.sh destroy "$BENCH_RUN_ID"
gcloud compute routers nats delete bench-nat --router bench-router --region <region> --quiet
gcloud compute routers delete bench-router --region <region> --quiet
```

- 途中で止まったら同じ `--out-dir` に `--resume`（回収済みの部分はやり直さない）。
- 手元の再判定: `bash benches/adr1-judge.sh judge --sweep-dir <out-dir>/sweep --run-dir <out-dir>/sessions --build-info <out-dir>/build-ref.json --out <JSON>`。
- 後始末: instances・disks・addresses・resource-policies・routers の 5 種が 0 件であることを確かめる（`list` の失敗は「残っている」として扱う）。
- 所要の目安: ビルド約 15〜20 分、スイープ約 6 分、セル 1 つあたり 12〜17 分。

## 4. 成果物と生データ

- 結果 JSON（正本、`adr1-judge/v1`）: `benches/reports/data/issue1237/adr1-judge.json`。セルごとの判定・理由コード・除外・T・比と、
  全 288 セッションの値（`sessions`）、事前のスイープの 4 条件（`preflight`）、生ログの sha256（`raw`）を持つ。
  VM は 16 桁のハッシュでだけ識別する（名前・IP・プロジェクトは含まない）。
- 生ログ（`client-<セル>.out`・`server-<セル>.log`・スイープ・環境マニフェスト）は、ホームのパス等を含むため git に入れない
  （#1091 と同じ運用）。JSON の `raw` に名前と sha256 を記録した。**生ログはリポジトリの外に保管**している。
- 追加の small-rc スイープ（2 節）の生ログの sha256（保管先はリポジトリの外）:
  - client: `3396c275d40b20f2f2591900ec748c5165633229642e238484034251b2ad60b2`
  - server: `3cbc7a5479eba30dd6ab0574684f6f9237f742dd74b73387a313bd6bf1435ff9`
- 結果 JSON から表を作り直す: `bash benches/adr1-judge.sh render --input benches/reports/data/issue1237/adr1-judge.json`。

## 5. ADR-1 判定への材料と読み方の注意

- T は small-ka で 2.5%（#1090・pin12）から 3.0% に動いた。この回は N=20 の A/A を 3 系統の交互計測の中で採り、VM 組も日も違うため、
  同じ値になるとは限らない。T は規則であり定数ではない（ADR-1 6 章）。
- 3 セル（large-ka・small-ka・large-rc）では、fandhe は actix に対して RPS 比 0.987〜1.013、CPU/req 比 0.989〜1.019 で、T 以内。
  事前のスイープの飽和点の最大値同士の比は 0.970〜0.989（単発値・区間なし）。
- large keep-alive の RPS 比は #1091 の単発値（0.943）と違い、この回は 0.987。commit・ビルド・VM 組・日が違い、どれが効いたかは切り分けていない。
  ADR-1 の「large keep-alive が未達」の記述（8.2 節。`docs/design/world-fastest-benchmark-definition-rationale.md`）は、この回の値では当てはまらないが、再現するかは未確認。
- 1 組・1 日の観測。VM を作り直したら、事前のスイープからやり直す（8.1 節 手順 1）。
- 結果を調整せず、BLOCKED のまま記録した。
