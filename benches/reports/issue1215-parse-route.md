# イシュー #1215: parse_request_head の探索器の毎回構築と UTF-8 検証の重複

## 判定基準（計測前に固定）

- 採用: ヘッダの多い入力で 3% 以上の改善があり、他シナリオで A/A のノイズ幅を超える悪化がない。
- 計測: base と変更後のバイナリを交互に 5 回ずつ実行し、各 9 ラウンドの中央値（ns/parse）を比べる。
- 道具: `crates/http/examples/parse_head_bench.rs`（`cargo build --release -p fandhe-backend-http --example parse_head_bench`）。

## 計測環境

Apple M4 Max / arm64、rustc 1.100.1。x86_64 での再計測は未実施（arm64 の手元機での値）。

## 変更

1. `memmem` の探索器を `static LazyLock` で 1 回だけ構築（ヘッド終端 `\r\n\r\n`・行区切り `\r\n`）。従来はリクエストごとに「行数 + 2」回構築していた。
2. `parse_request_line` の method、`parse_header_line` の name の `from_utf8` を削除。直前に全バイトが tchar（ASCII）と確認済みで、検査は失敗しえないため。

## 結果（ns/parse 中央値。base は 5 回の範囲、変更後も同様）

| シナリオ | base | 変更後 | 差 |
|---|---|---|---|
| get_health | 126〜135 | 99〜102 | 約 -23% |
| get_users_id | 164〜167 | 115〜119 | 約 -29% |
| post_echo | 194〜197 | 152〜157 | 約 -21% |
| browser_15h（15 ヘッダ） | 855〜864 | 692〜697 | 約 -19% |

A/A（base 同士）の差は 1% 前後（browser_15h は 853〜855）で、ノイズ幅は ±2% 以内。
`bash benches/microbench.sh --check` は OK（alloc は不変、`baseline.json` は更新なし）。

## 採否

採用（判定基準を満たす）。探索器の構築が支配的だった（#1101 の約 4% を超える効果）。

## 採らなかった案

- target・value の span ごとの `from_utf8` を先頭の 1 回の検証へ寄せる案（段階 B）。エラーのバリアントと優先順位を変えないことを差分テストで示す必要があり、本 PR では見送った。効果は別途計測してから判断する。
- `is_tchar` の表引き、`count_subslice` 相当と行分割の 2 回走査の統合、ルーティング側、x86_64 での再計測は範囲外。
