# L1 内訳プロファイル: fandhe と tokio 版の差を perf で分け、S3 の候補を順位付けする

> 状態: **暫定（arm64 の Docker VM での計測）**。順位の根拠は項目の相対比で、µs の絶対値は参考。
> x86_64 の計測機での再計測が残っている（9 章）。
> 関連: [世界最速計画 15 章](../../docs/design/world-fastest-plan.md)（Phase P の速報）、
> [上限プローブ README](../spikes/probe-null/README.md)、
> 集計データ [`data/issue1101-l1-breakdown/summary.json`](data/issue1101-l1-breakdown/summary.json)。

## 1. 結論

fandhe（`core-bench` の `GET /health`）が固定応答の tokio 版（`probe-tokio`）より多く使う user 時間
（ワーカ 1: +0.84 µs/req、ワーカ 2: +0.80 µs/req）のうち、S3 の 4 候補が触れるのは小さい。

| 順位 | 候補 | 見込みの取り分（µs/req） | fandhe の CPU/req に対して | 差に対して（ワーカ 1 / 2。分母は user+sys の合計差 +1.40 / +0.95） | 判定 |
|---|---|---|---|---|---|
| 1 | #1105 時刻取得の削減 | 0.114 / 0.126 | 3.2% / 3.7% | 8% / 13% | **試す**（暫定。3% を超える唯一の候補だが余裕は小さい。8 節） |
| 2 | #1106 事前直列化 | 上限 0.024 / 0.030 | 上限 0.7% / 0.9% | 上限 2% / 3% | **試さない**（4 節の基準を下回る） |
| 3 | #1104 同期ハンドラの直接呼び出し | 0.004 / 0.003 | 0.1% / 0.1% | 0.3% / 0.3% | 見送り推奨 |
| 4 | #1103 導出フラグ | 0.1% 未満（ext のサンプルが 0 件） | 0.1% 未満 | 0.1% 未満 | 見送り推奨 |

最大の差は S3 の外にある。パース（`parse_route`）が fandhe の user 時間の 42.5%（0.51 µs/req）で、tokio 版（0.049）
との差 0.46 µs/req が user 差の 55% を占める（10 節に切り出す）。
S3 の 4 候補を合わせても取れるのは、上限で fandhe の CPU/req の 4〜5%。

## 2. 判定基準（数値を読む前に固定したもの）

- 順位は「見込みの取り分（µs/req）」の大きい順。取り分は fandhe のリクエストあたり CPU（user + sys）に対する割合でも示す。
- 事前直列化（#1106）を試す条件: `serialize` が fandhe の user 時間の 5% 以上、**かつ**見込みの取り分が MDE の 3 倍以上。
  MDE は未確定（[#1073 の手順書](issue1073-aa-mde-procedure.md)は実測未了で値がない）ため、代わりに
  「fandhe の CPU/req の 3% 以上」を使う。どちらか一方でも下回れば「試さない」。
  3% の根拠は issue593 / issue594 の同一機ノイズ ±2% 前後。
- 見込みの取り分の式:
  - #1103: `ext` 項目の全量（core-bench は拡張点の登録がゼロなので、その判定コストの上限）。
  - #1104: `handler_box` 項目の全量。
  - #1105: `time` 項目 ×（タイマ部分は全量 + 時刻読み取り部分の (k−1)/k）。k は 5 節で数えた値。
  - #1106: `serialize` 項目の全量を上限とする（固定バイト列の memcpy と Date 行の更新は残るので実際はこれより小さい）。

## 3. 出典と環境

- 計測コミット: `04f9722f`（origin/main、追跡ファイルの変更なし）。
  速報（15 章）は Date 付与（#1162）より前の値で、**本書の fandhe は Date を付ける**（`date` 項目として分離）。
- 取得: [`profile-l1.sh`](../spikes/probe-null/profile-l1.sh)（perf record の dwarf、5 秒、4999 Hz、`cycles:u`）。
  分類は [`l1-buckets.tsv`](../spikes/probe-null/l1-buckets.tsv) を [`classify-l1.sh`](../spikes/probe-null/classify-l1.sh) が適用する。
  再現手順は [README の「関数単位のプロファイル」](../spikes/probe-null/README.md)。
- 環境（`summary.json` の `environment`）: OrbStack の privileged コンテナ（`rust:1-bookworm`、perf 6.1、
  kernel 7.0.14、aarch64、論理 CPU 16、`perf_event_paranoid=2`、clocksource `arch_sys_counter`）、oha 1.15.0。
  サーバは `taskset` で CPU 0（ワーカ 2 は 0-1）、oha は CPU 2-5 に固定、接続 256、各 3 run（有効 3/3、非 2xx なし。-z 終了時の deadline による打ち切りは許容）。
- ビルド: 両者とも release（`lto = true`）+ `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`（生成コードは変わらない）。
  dwarf では vDSO の `clock_gettime` の呼び出し元を復元できないため、frame pointer 有効の `core-bench` で別に採った
  サンプルから date の割合（0.16〜0.18）を求めて按分した（`vdso_date_frac`）。
- 出力（`summary.json`）には絶対パス・ホスト名を残さない。perf.data と perf script の生出力は commit しない。

## 4. 比較条件

- 応答バイト列: `run-probe.sh --check-bytes` は**不一致で FAIL**。fandhe の応答は `Date` ヘッダ付きの 77 バイト、
  `probe-tokio` は 40 バイト（Date の差 +37 バイト。#1162 より後の状態）。`probe-null` の `RESPONSE` は直していない
  （10 節）。Date の費用は `date` 項目で分けて示すので、差の読み方は変わらない。
- ランタイム構成: `probe-tokio` は time driver を持たない（`enable_io()` のみ）。fandhe は持つ（read タイムアウトの
  `Sleep::reset`、タイマホイール）。この費用は fandhe にしか無いので `time` 項目に含まれる。
- tokio 版のパースは `\r\n\r\n` の位置探索（`request_len`）だけ。fandhe は RFC 準拠のヘッド全体の検証
  （メソッド・target・ヘッダ名の `is_tchar`・値の UTF-8 検証・上限）を行う。`parse_route` の差はこの機能差を含む。

## 5. user / sys の分割と項目別の内訳

CPU 時間は `/proc/<pid>/stat` の utime・stime の差分 ÷ 完了数（perf 採取なしの 10 秒区間、3 run の中央値）。

| | ワーカ | user µs/req | sys µs/req | 合計 |
|---|---|---|---|---|
| fandhe | 1 | 1.20 | 2.39 | 3.59 |
| tokio | 1 | 0.36 | 1.83 | 2.19 |
| 差 | 1 | +0.84 | +0.56 | +1.40 |
| fandhe | 2 | 1.26 | 2.15 | 3.41 |
| tokio | 2 | 0.46 | 2.00 | 2.46 |
| 差 | 2 | +0.80 | +0.15 | +0.95 |

速報の「約 30% 増（4.1〜4.5 対 3.1〜3.4 µs）」はプロセス全体の CPU で user と kernel を分けていない値。
本計測は VM のため sys が大きく、合計の割合は速報と比べられない（fandhe のワーカ 1 は 3 run 中 1 run が約 2 倍の外れ値
で、中央値で外れ値を吸収している。`summary.json` の `runs`）。**差のうち user は +0.80〜0.84 µs で、2 つのワーカ数で一致している。** sys の差はワーカ 1 で +0.56、
ワーカ 2 で +0.15 とばらつき、VM のカーネル側の揺れが大きいので解釈しない。

項目別（user サンプルの比率 × user µs/req。ワーカ 1。`unclassified` は 0 件で、全サンプルが分類された）:

| 項目 | fandhe 比率 | fandhe µs/req | tokio µs/req | 差 µs/req | 内容 |
|---|---|---|---|---|---|
| parse_route | 42.5% | 0.510 | 0.049 | +0.461 | パース・ルーティング。削れない側を含む |
| runtime_io | 41.2% | 0.494 | 0.307 | +0.187 | recv/send の syscall スタブとスケジューラ（両者に共通） |
| time | 11.6% | 0.139 | 0.003 | +0.136 | 時刻取得とタイマ。ほぼ vDSO の `clock_gettime` |
| date | 2.3% | 0.028 | 0 | +0.028 | Date ヘッダ（秒キャッシュの `SystemTime::now`） |
| serialize | 2.0% | 0.024 | 0 | +0.024 | 応答の直列化 |
| handler_box | 0.3% | 0.004 | 0 | +0.004 | `HandlerFuture` の Box 化 |
| conn_loop | 0.1% | 0.001 | 0 | +0.001 | 接続ループ自身のコードの残り |
| ext | 0（サンプルなし） | 0 | 0 | 0 | 拡張点の判定・`finalize_response` |

ワーカ 2 では parse と runtime_io の順が入れ替わるが（runtime_io 45.1%・parse 37.6%）、time 12.2%・serialize 2.4%・
date 2.2%・handler_box 0.2% で、候補の順位は変わらない。
項目の µs/req の合計は user µs/req にほぼ一致する（share を項目ごとに run 間の中央値で取るため、合計は 1 から 0.3% 以内でずれる。比率は同じ perf サンプルから出し、µs は別区間の utime から出すため、
独立な突き合わせにはならない）。独立な確認として、呼び出し回数と date の割合を突き合わせた:

- `perf stat -e probe_libc:clock_gettime`（libc の入口に uprobe）で数えると、fandhe は 1 リクエストあたり
  **6.1 回**（4,267,382 回 ÷ 697,230 リクエスト）、tokio 版は 0.10 回（この採取値は手元の 1 回分で、`summary.json` には含めていない）。fandhe の内訳は
  `server.rs` の `connection_started_at.elapsed()`・`tokio::time::Instant::now()`（2241 行）・
  `Instant::now()`（2297 行）等の Instant 系が約 5 回 + Date の `SystemTime::now` が 1 回（行番号は `04f9722f`）。
- fp 採取から求めた date の割合 0.16〜0.18 ≒ 1/6 で、上の回数と整合する。

## 6. 候補ごとの見込みの取り分

| 候補 | 式 | ワーカ 1 | ワーカ 2 |
|---|---|---|---|
| #1103 | `ext` の全量 | 0（サンプル 0 件。0.1% 未満） | 同 |
| #1104 | `handler_box` の全量 | 0.004 µs（0.1%） | 0.003 µs（0.1%） |
| #1105 | time ×（タイマ部 + 読み取り部 × (k−1)/k）。k = 5、タイマ部は time の約 1 割（`sleep.rs`・`entry.rs` を通るサンプルが全体の 1.3%） | 0.139 × (0.11 + 0.89 × 0.8) = 0.114 µs（3.2%） | 0.154 × (0.10 + 0.90 × 0.8) = 0.126 µs（3.7%） |
| #1106 | `serialize` の全量（上限） | 0.024 µs（0.7%） | 0.030 µs（0.9%） |

- 割合は fandhe の CPU/req（user + sys）に対する値。差に対する割合は 1 節の表。
- #1105 の `date` 側（1 回）は含めていない。`SystemTime::now` を Instant 系と共有する案は「追加の選択肢」で、
  Date の付与自体は RFC 9110 で必須なので削らない。取り分は date 項目の 0.028 µs（0.8%）が上限。
- #1103・#1104 は LTO で拡張点の判定・Box 化が既に十分小さい。計画の見込み（拡張点ゼロ構成の分岐除去）は、
  この構成（core-bench）では測れる大きさに届かない。拡張点を登録した構成での効果は本書では測っていない。

## 7. 事前直列化（#1106）を試すかの判定

**試さない（見送りを推奨）。** `serialize` は fandhe の user 時間の 2.0%（ワーカ 2 で 2.4%）で、2 節の基準（5% 以上）を
下回る。取り分の上限も CPU/req の 0.7〜0.9% で、3% を大きく下回る。固定バイト列に置き換えても Date 行の更新と
Content-Length の書き込みは残るため、実際の取り分はさらに小さい。

仮に試す場合の前提: `Interceptor` や `finalize_response` が登録された構成には適用できず、無効化の不具合が誤応答に
直結するため、AC18（全組み合わせの一致、#1102）が通ってからにする。

## 8. 順位に付ける但し書き

- MDE 未確定のため「MDE の 3 倍」との比較はしていない。#1105 は 3% の暫定基準を 3.2〜3.7% で超えるが、余裕は小さく、
  arm64 VM の値なので、x86_64 の実機で 3% 基準を再評価するまで「試す価値あり」止まり。
- #1105 の取り分は、Instant 系の読み取りを 5 回から 1 回に減らせる前提の上限。`connection_started_at.elapsed()`
  などは max_connection_lifetime の判定に使われており、1 回に減らす設計（リクエストごとに 1 度読んで使い回す）の可否は
  S3 で確かめる。
- 順位 3・4 は、この構成では測定限界以下という意味。拡張点を多数登録した実運用構成では別の結果になりうる。

## 9. 読むときの限界と再検討の条件

- **arm64 の Docker VM**: µs の絶対値に意味はない。VM の `cycles:u` は PMU による値とは限らず（VM で PMU が使えたかは未確認）、recv/send の syscall スタブに
  サンプルが集まる（fandhe の user サンプルの 27〜28%、`summary.json` の `runtime_io.top` の recv+send の period から算出）。runtime_io の比率はそのぶん大きく出る。他項目は相対比として読む。
  `time` 項目は VM のクロックソース（`arch_sys_counter`）の vDSO の速さに依存し、x86_64（TSC）では小さくなる可能性がある。
- 同一機計測（サーバと oha が同居、CPU は固定）。ワーカ 1 は 3 run 中 1 run が約 2 倍の外れ値だった（中央値で吸収）。
- dwarf は vDSO の呼び出し元を復元できない（arm64 で確認、x86_64 は未確認）。按分は fp の割合に依存し、
  按分しない場合は date 2.3% が time に入る（time + date の合計 13.9% は変わらない）。
- 規則を直す前の最初の run（date の按分が効いていない版）でも、parse 43.7%・runtime_io 38.4%・time+date 15.1% で、
  本書の値と 3 pt 以内（runtime_io が最大で 2.8 pt）に収まった。この最初の run の集計は証跡に残していない。
- **集計は分類規則の修正前の値**: `summary.json` は、レビューで見つかった次の 3 点を直す前の `classify-l1.sh` / `l1-buckets.tsv` で
  集計した。生の folded スタックは commit しておらず手元で再集計できないため、**数値は直していない**。
  影響の向きと大きさ:
  (a) turbofish（`f::<T>`）の型引数が残り、接続ループ自身のフレームが `tokio::` に一致して `runtime_io` に入っていた。
  `summary.json` の fandhe ワーカ 1 の `runtime_io.top` に、このフレームの葉サンプルが 48.2M period ある（同じ top の最大項目 recv の 317.7M の約 15%）。
  修正後はこの分が `conn_loop` へ移りうるので、`runtime_io`（41.2%）は小さく、`conn_loop`（0.1%）は大きくなる方向。移る量は生データがなく確定できない。
  `runtime_io` の差（+0.187 µs/req）と `conn_loop` の読みはこの不確かさを含む。
  (b) `ready.rs` の basename 一致で、tokio の I/O readiness（`is_read_closed` 等）が `handler_box` に入っていた。
  `handler_box` の 0.3% は上限で、実際はさらに小さい（#1104 の「見送り推奨」は強まる方向）。
  (c) `top` の表示が `<T as Trait>::m` 形式で空文字列に潰れ、`date` に period 0 の項目が出ていた。表示のみで項目の合計には影響しない。
  S3 の順位に使う `time` / `serialize` / `ext` の値は (a)(b) の規則に触れないため変わらない。
  x86_64 での再実行時に修正後の規則で再集計する。再採取・再集計は #1178 で追跡する（x86_64 実機での再採取は未実施。`profile-l1.sh` に `PROFILE_RECLASSIFY=1` を追加したので、次回の採取から folded を保存すれば再採取なしで再集計できる）。
- **再検討の条件**: x86_64 の計測機（PMU あり）で `profile-l1.sh` を再実行し、#1105 が 3% を超えるか、順位が入れ替わるかを
  確かめる。#1071 の perf 込み本計測（`benches/reports/data/issue1071-probe-perf/`）は origin/main に未取り込みで、
  softirq の内訳は未取得。MDE が確定したら 2 節の基準を MDE の 3 倍へ差し替える。

## 10. 切り出し候補（本イシューでは実装しない）

- パース（`parse_route`、user の 42.5%・差の 55%）: `from_utf8` が全体の約 8〜9%、`find_subslice` の `memmem` が約 10%
  （うち探索器の構築 `FinderBuilder::build_forward_with_ranker` が約 4%）、`is_tchar` が約 4%。呼び出しごとの
  探索器の構築と UTF-8 検証の重複は、S3 の 4 候補より大きい取り分の候補。
- `probe-null` の `RESPONSE` と `run-probe.sh --check-bytes` を、Date 付き応答に合わせる（#1072 に関係）。
- `docs/design/world-fastest-plan.md` 3.2 節の `server.rs:2123-2520` は古い（`handle_connection_with_permit` は
  `04f9722f` で 2177 行付近から）。
- x86_64 の計測機での `profile-l1.sh` の再実行。
