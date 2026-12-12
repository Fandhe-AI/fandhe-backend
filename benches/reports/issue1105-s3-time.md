# S3: 時刻取得を減らす（イシュー #1105）

性能計画 v4 の L1 スパイク S3 の 3 項目め。`benches/spikes/zero-tax/time/` のパッチで、
接続ループの単調時計の読み取りを減らし、期限判定が緩まないことをテストで固定した。
dev-box02 での速度比較は #1107 の範囲で、本レポートは回数だけを示す。

## 変更の要点（01 層）

単調時計で 1 回読んだ値を共有してよいのは、上限の無い await をまたがない区間の中だけとした。
1 リクエストには上限の無い await が 3 つある（read・handler 連鎖・`write_all`）ので、下限は 3 回。

| 区間 | 読み取り | 使う箇所 |
|------|---------|---------|
| read の前 | t0 | 生存期間の超過判定・残り時間・read deadline（`Instant::from_std(t0)` から作る） |
| read の後 | t1 | Middleware の `started_at`・1 回目の keep-alive 判定 |
| handler の後 | t2 | 送信直前の再判定（必ず読み直す） |

- 接続開始時の `sleep_until` の初期値も `from_std(connection_started_at)` にして 1 回減らした。
- Middleware 登録時は `on_request` が時間を使いうるため、keep-alive 判定の時刻を読み直す（t1 のままだと緩む）。
- read deadline は t0 から作るため常に `start + max_connection_lifetime` 以下になる。
  base は経過時間の読み取りと deadline 用の読み取りが別で、両者の差の分だけ上限を超えうる。統合後は厳しい方向にしか変わらない。

## 計数結果

`run.sh --layer instrument|time --count`。値は `(接続あたり, リクエストあたり)` の単調時計と、
リクエストあたりの壁時計（`Date`）。接続あたりは開始時と EOF を読む最後の反復を含む。

| 経路 | 00（base 相当） | 01（共有） | Date 壁時計 |
|------|----------------|-----------|------------|
| 通常応答 | 4 / 5 | 2 / 3 | 1 → 1 |
| Middleware あり | 4 / 6 | 2 / 5 | 1 → 1 |
| gate 拒否 | 4 / 4 | 2 / 2 | 1 → 1 |
| ストリーミング | 4 / 11 | 2 / 9 | 1 → 1（変更なし） |

- 通常応答は 5 → 3 回。#1101 の uprobe 実測（Instant 系約 5 回）と、00 層の 5 回が一致する。
- Middleware ありは `started_at.elapsed()` と keep-alive の読み直しがあるため 5 回。

## 期限判定が緩まないことの確認

- 純関数の境界テスト（`clock.rs`）: `lifetime_exceeded`（ちょうど max で true）、`within_lifetime`
  （ちょうど max で false）、`remaining_lifetime`、`read_deadline`（短い方の採用・ZERO・桁あふれ時のフォールバック・
  deadline が `start + max` を超えない）。
- `shutdown_flag` の順序テスト: 1 回目の判定前 / handler 中 / 送信後に立てた場合。
- 既存の lifetime・read timeout（ZERO のフェイルクローズを含む）の結合テストは無変更で通る。
- AC18（`extension_matrix`、golden 無変更）を、既定・`cors`・`compression`・両方の 4 構成で 00・01 とも通過。

## Date（#1064）との整合

`date.rs` は応答ごとに壁時計を 1 回読む方式（秒キャッシュ）のまま、読み取りを `clock::system_now`
経由にしただけ。壁時計の回数は全経路で 1 のまま変わらない。期限は単調時計だけで判定し、`Date` は
単調時計から導かない（壁時計の調整が反映されなくなるため）。両者は独立で衝突しない。

## 不採用

- 粗い時計（tick 用スレッド・atomic）: tokio は driver の時刻キャッシュを公開せず、スレッドと誤差の契約が要る。
  採る場合は最大誤差 ≤ tick とし、`tick / read_timeout` の比で表す。
- Date を単調時計から導く案: 上記の理由。
- t2 を次反復の先頭へ流用: 間に `write_all` があり、pipelining のリクエストが生存期間を超えて処理されうる。
- 正常経路を 2 回にする案（1 回目の keep-alive の生存期間判定を t2 に任せる）: gate 拒否・Upgrade・
  `try_intercept` 等 `keep_alive` の消費箇所すべての監査が要るため入れず、3 回で止めた。

## 限界・未検証

- 計数は `cfg(test)` の入口を通した回数で、libc の `clock_gettime` 回数ではない。perf の uprobe は
  macOS では使えず未計測。#1107 または Linux で `--build-bench` の 2 本に対し計測する。
- read deadline の基準を tokio の時計から std の時計（`Instant::from_std(loop_now)`）へ変えている。tokio の `test-util`（`pause`・`start_paused`）で時間を止めると両時計がずれ、read タイムアウトが遅れる・即時に出るなど base と挙動が変わる。core のテストは使っていないが、下流が dev-dependencies で `test-util` を有効にすると feature 統合で core にも効く。「統合後は厳しい方向にしか変わらない」はこの条件では成り立たない。本実装 #1120 への申し送り（tokio の時計で基準を取るか、`test-util` 下の挙動を契約として固定する）。
- 見込みの取り分（#1101 の `time` 項目 約 12% のうち回数比 3/5 を減らす）は未検証。
- ストリーミング経路は対象外。
- `rebind_serves_connection_racing_with_swap` は base でも macOS で不定期に落ちる（本変更と無関係）。
