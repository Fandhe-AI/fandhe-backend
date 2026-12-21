# 本文の読み取り期限

`Server::body_read_timeout` の意味と、期限切れで 408 を返す判断をまとめる。実装は
`crates/core/src/server.rs` の接続ループ（ヘッドと本文の 2 段階）と `crates/core/src/body_read.rs`。

## 1. 上限の一覧

| 段階 | 期限 | 切れたとき |
|------|------|-----------|
| 待機・ヘッド | `read_timeout`（`read_timeout_resets_at_first_byte(true)` なら待機後の最初のバイトで 1 回取り直す） | 応答を送らず閉じる |
| 本文全体 | ヘッド完了から `body_read_timeout`（既定 30 秒）。バイトが届いても延びない | 408 + `Connection: close`、読み捨てて閉じる |
| 本文の無進捗 | `read_timeout` の間に 1 バイトも届かない（届けば数え直す） | 同上 |

- どの期限も `max_connection_lifetime` の残りで丸める。大きな値の桁あふれは `deadline_after` が吸収する
- `body_read_timeout(ZERO)` は未着の本文を即座に打ち切る。到着済みの本文は先に poll するため処理する
- 本文なし・到着済みの本文は最初の poll で終わり、タイマーに触れない

## 2. 408 を返す理由

- ヘッドを受理済みで本文を送っている相手は、正規の遅いクライアントであることが多い。無応答で切ると、
  前段の中継が 502 などに読み替え、原因が分からない（RFC 9110 15.5.9 は 408 を送り接続を閉じてよいとする）
- 待機・ヘッドは無応答のまま。アイドル中の 408 は相手が同時に送った次の要求と競合し、
  slowloris に応答を返す利点もない
- 408 は本文なしの固定応答で、期限値などの内部情報を含めない。`Middleware::on_request` は呼ばない
- 未読の本文を残して閉じると RST で 408 が失われるため、`linger_timeout` / `linger_max_bytes` の範囲で読み捨てる

## 3. 最低転送レートを入れない理由

少しずつ送る相手は本文全体の期限で必ず切れ、占有は期限と生存期間で有界になる。設定を増やさない。
必要になれば別途起票する。

## 4. 占有時間の最悪値

1 要求が `max_connections` の枠を使う時間（いずれも `max_connection_lifetime` で丸める）。

- 既定: 待機・ヘッド 30 秒 + 本文 30 秒 + 408 の書き込みと読み捨て 2 秒 = 約 62 秒（従来は約 30 秒）
- `read_timeout_resets_at_first_byte(true)`: 待機・ヘッド約 2 × `read_timeout` + `body_read_timeout` + 読み捨て

## 5. 大きな本文を受けるとき

遅い回線から大きな本文を受けるなら、`read_timeout` ではなく `body_read_timeout` だけを伸ばす。
あわせて `max_connections`（枠の占有が延びる）・`max_connection_lifetime`（本文の期限の上限）・
`max_body_bytes` を合わせて決める。

## 6. 確かめ方

- `cargo test -p fandhe-backend-core body_`（`server.rs` の `body_*`・`drip_feeding_body_*`・`chunked_body_*` ほか）
- `cargo test -p fandhe-backend-core --lib conn_diff`
- `cargo test -p fandhe-backend-core --test limits_golden`
