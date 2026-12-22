# 接続レベルの差分 fuzz が守る範囲と陰性対照

ハーネス・比較の規則・許可リストは [`fuzzing.md`](./fuzzing.md) の「接続レベルの差分 fuzz」節を参照。

## 守られる範囲と守られない範囲

分割比較は同じ実装どうしを比べるので、どの分割でも同じように出る誤り（共通の誤り）は見つからない。

| 誤りの種類 | 検出するもの |
|------------|--------------|
| 分割・バッファの継ぎ目・pipelining・部分書き込み・Pending で結果が変わる | `connection_diff_split` と `conn_diff` の分割比較テスト |
| 受理・拒否・フレーミングの共通の誤り（フラグ 0: 記録ハンドラ・EOF・keep-alive 有効・上限は既定） | `connection_diff_independent`。応答は「最後にエラーで閉じたか」だけを見て、応答バイト・hook・閉じる時点は見ない |
| 要求数上限・keep-alive 無効・streaming・gate 拒否・ボディ上限・stall の共通の誤り | `conn_diff` の期待値テスト（`every_flag_combination_matches_the_expected_bytes`。全 128 フラグで、仕様から組み立てた事象列・応答バイト・閉じる時刻と比べる）と `server.rs` の既存テスト |

以前は接続ループの過去の版と直接比べていたが、その比較は撤去した（判断の記録は PR #1350）。これで失われた検証は次のとおり。

- フラグが 0 以外の任意の入力について、共通の誤りを fuzz で見つける手段は無い。固定した要求の並びの期待値テストと
  既存テストだけが守る
- フラグ 0 でも、応答のバイト列・hook の順序・閉じる時点が、意図せず以前の版から変わったことを任意の入力で
  見つける手段は無い（分割によらず一様に変わった場合）
- 接続ループを sans-IO へ載せ替えるとき（L4 の再開時）は、書き換え前の版を比較相手として用意する。
  手順と、今は用意しない理由は [`world-fastest-plan.md`](./world-fastest-plan.md) 6 章 Phase 4 の 1 を参照

## 陰性対照

許可リストの絞り込み: `hyper_observe` の結果の最後の要求の body を書き換える変異を一時的に入れると、`allowed_row_plus_plain_request` 単独の実行が `unexpected difference vs hyper at request 1 (Content)` で panic する（変異は戻し済み）。入力全体で免除する旧方式では、同じ入力に許可行（D4）があるため免除される。

接続ループと受信バッファへ次の変異を 1 つずつ一時的に入れ、どの検証が検出するかを確かめた（変異はすべて戻した）。
「分割」は `conn_diff` の分割比較テスト、「期待値」は `conn_diff` の期待値テスト、「既存」はそれ以外の core・http の
テスト、「独立」は `connection_diff_independent` を 20 秒回した結果。○ が検出、— が検出なし。

| 変異 | 分割 | 期待値 | 既存 | 独立 |
|------|:--:|:--:|:--:|:--:|
| 要求数上限の判定を `<` から `<=` へ | — | ○ | ○ | — |
| keep-alive 無効の設定を無視 | — | ○ | ○ | — |
| streaming の終端チャンクを送らない | — | ○ | ○ | — |
| gate 拒否の後に常に継続 | — | ○ | ○ | — |
| gate 拒否の後に常に切断 | — | ○ | ○ | — |
| ボディ上限の設定を無視 | — | ○ | ○ | — |
| gate 拒否時に応答の hook を呼ばない | — | ○ | ○ | — |
| read timeout で 400 を返す | — | ○ | — | — |
| 要求ごとに受信バッファを捨てる | ○ | ○ | ○ | ○ |
| 受信バッファの前詰めを省く | ○ | — | ○ | ○ |
| 受信バッファの縮小時に未読を捨てる | ○ | — | ○ | — |
| 解析の前に必ず read する | ○ | ○ | ○ | — |
| 要求の処理前に余分に read する | ○ | ○ | ○ | — |
| 未読が残っていれば応答後に切断 | ○ | ○ | ○ | ○ |
| 固定長ボディの read を 1 回で打ち切る | ○ | — | ○ | ○ |
| chunked の完了時に未読を全部消費 | ○ | — | ○ | — |
| Pending のたびに読み取りを作り直す | ○ | — | — | — |
| 部分書き込み（`write_all` を `write` へ）: 通常応答 | ○ | — | — | — |
| 同: gate 拒否応答 | ○ | — | — | — |
| 同: エラー応答 | ○ | — | — | — |
| 同: streaming のヘッド・チャンク（HTTP/1.1） | ○ | — | — | — |
| 同: streaming の本文（HTTP/1.0） | ○ | — | — | — |

通常応答・gate 拒否応答・エラー応答・ストリーミング応答の書き込みと flush は `crates/core/src/bounded_write.rs` の 1 箇所が担う。部分書き込みで
終える変異をそこへ入れても、「分割」が検出する。

エラー応答の後と、未読の入力が残る正常応答の後（#1421。期待値テストが閉じた要求の後の入力の有無を見る）の読み捨て（`crates/core/src/linger.rs`）は、別に次の変異で確かめた（「独立」は未計測）。「専用」は
`linger.rs` の単体テストと `tests/linger_close.rs`。

| 変異 | 分割 | 期待値 | 専用 |
|------|:--:|:--:|:--:|
| エラー応答の前に余分に read する | ○ | — | — |
| shutdown の前に余分に read する | ○ | — | ○ |
| 読み捨ての後に書き込む | ○ | ○ | ○ |
| EOF を見ても終わらない | ○ | ○ | ○ |
| shutdown を外す | — | ○ | ○ |
| 読み捨て自体を外す（shutdown はする） | ○ | ○ | ○ |
| read 待ちの期限を外す | — | ○ | ○ |
| 常に Ready の相手への期限の比較を外す・期限を read ごとに延長・shutdown 待ちの期限を外す・バイト上限を外す | — | — | ○ |

## 正常応答の後の読み捨て（#1421）

`crates/core/src/server.rs` の `close_gracefully` の呼び出し（1 か所。通常応答・最後まで書けたストリーミング応答・閉じる gate 拒否応答が共に通る）と、
`crates/core/src/linger.rs` の `close_after_response` へ次の変異を 1 つずつ一時的に入れて確かめた（変異はすべて戻した。「独立」は未計測）。
列の意味は上の表と同じ。「読み捨てを外す」は、その行の応答のときだけ `close_gracefully` を呼ばずに閉じる変異で、shutdown もしない。

| 変異 | 分割 | 期待値 | 専用 |
|------|:--:|:--:|:--:|
| HTTP/1.1 の要求で閉じる通常応答の後の読み捨てを外す（`keep_alive(false)`・要求数上限・`Connection: close`） | — | ○ | ○ |
| HTTP/1.0 の要求で閉じる通常応答の後の読み捨てを外す | — | — | ○ |
| 最後まで書けたストリーミング応答の後の読み捨てを外す | — | ○ | ○ |
| 閉じる gate 拒否応答の後の読み捨てを外す | — | ○ | — |
| 受信バッファの未読を見ない（探り読みだけで決める） | ○ | ○ | ○ |
| 探り読みの再試行を外す | ○ | — | ○ |
| 探り読みをしない（受信バッファの未読だけで決める） | ○ | — | ○ |

- 「読み捨てを外す」変異は基準の実行（1 バイトずつ）にも同じように効くので、「分割」は検出しない。shutdown しない接続に
  `assert_drained` が求めるのは、読み捨てが 0 であることだけ
- 期待値テストの要求はすべて HTTP/1.1 なので、HTTP/1.0 の行は「専用」（`linger.rs` の `http10_close_drains_unread_input_up_to_the_deadline` など）だけが検出する
- gate 拒否で閉じる接続は「専用」のテストに無い

### fuzz target がこの経路を通るか

- `crates/http/fuzz/fuzz_targets/connection_diff_split.rs`: 通る。入力は `crates/core/src/conn_diff.rs` の `ConnCase::from_bytes` で flags に分かれ、`ConnCase::server` が bit3 で `keep_alive(false)`、
  bit4-5 で要求数上限、bit0-1 が 2 で streaming ハンドラ、3 で gate を設定する。HTTP/1.0 と `Connection: close` は入力のバイト列で決まる（`crates/http/src/connection.rs` の
  `should_keep_alive` が false を返し、`handle_connection` の `keep_alive` が false になる）。
  `handle_connection` → `close_gracefully` → `close_after_response` → `shutdown_and_drain` の順に呼ばれ、`ScriptedStream` は
  shutdown より後の read を読み捨ての量として数える。`assert_split_invariant` が shutdown の有無と閉じる時刻を分割の間で比べ、
  `assert_drained` が shutdown の後に書かないことと、残りの入力を最後まで読み捨てることを確かめる
- corpus（`crates/http/fuzz/corpus/connection_diff_split`）の seed でこの経路に入るのは `http10_keep_alive`（HTTP/1.0 で閉じた後に要求が残る）、
  `streaming_limit2_pipelined_with_host`（ストリーミング応答・要求数上限 2）、`keep_alive_off_pipelined_with_host`（flags の bit3 で `keep_alive(false)`、
  HTTP/1.1 の 2 件目の要求が残る）の 3 件。`close_after_response` の読み捨てに入る箇所へ一時的な出力を入れ、
  各 seed を seed 自身の分割のまま `observe` で 1 回ずつ実行して確かめた（出力は戻した）。`keep_alive_off_pipelined_with_host` の応答は
  `conn_diff` の `seed_expectations_keepalive_and_body_framing` が確かめる
- `crates/http/fuzz/fuzz_targets/connection_diff_independent.rs`: この経路の検証には使えない。`case.flags = 0` に固定するので、keep-alive 無効・要求数上限・streaming は選べない。
  HTTP/1.0 と `Connection: close` の入力は経路を通るが結果を見ない。比べるのは受理した要求列と「最後にエラー応答で閉じたか」だけで、shutdown・読み捨ての量・閉じる時刻は見ない
- そのほかの fuzz target（`crates/http/fuzz` と `crates/plugin-jwt/fuzz` の、上に挙げた 2 つ以外）は `handle_connection` を呼ばず、接続ループに入らない
