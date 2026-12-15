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

## 追記（イシュー #1221）

### 変更

1. **UTF-8 検証の集約（段階 B）**: `parse_request_head` がヘッド部（終端より前）を先頭で 1 回だけ
   `from_utf8` 検証し、通れば target・ヘッダ値の span ごとの検証と末尾の再検証を省く。
   失敗時は従来どおり span 単位の検証経路でエラーの種別と優先順位を決める。
2. **`is_tchar` の 256 要素表引き**（const 評価の表。判定の定義は `tchar_slow` に残す）。
3. `crates/http` に `#![forbid(unsafe_code)]` を追加した。

### 等価性の確認

- 参照実装（`parse_head_impl(buf, false)` = 常に span 単位検証）との差分テスト: 手書き 20 件
  （不正 UTF-8 の各種・版違反との優先順位・終端なし・終端後の不正バイト）、ヘッダ 100 本目・101 本目
  境界、決定的変異 6 万入力。
- fuzz corpus（`parse_request_head`・`head_semantics`）の全件再生。不正 UTF-8 の seed は、差分の生バイトが AI レビューの diff 取得を妨げるため corpus に追加せず、`bulk_utf8_matches_reference_on_handwritten_cases` に `\x` エスケープ（ASCII）で持つ。
- fuzz（libFuzzer + ASan、nightly-2026-07-15、macOS arm64）: `parse_request_head` 約 3135 万回・
  `head_semantics` 約 1369 万回（各 120 秒）、クラッシュ・パニック 0 件。全 target の smoke は CI の
  `fuzz-smoke` に任せる。

### 計測（Apple Silicon、ns/parse の中央値、交互 3 回）

| シナリオ | 変更前 (#1217 後) | 段階 B | + is_tchar 表 |
|---|---|---|---|
| get_health | 95.8〜99.9 | 86.4〜87.3（約 -12%） | 79.0〜81.1（さらに約 -7%） |
| get_users_id | 116〜118 | 97〜101（約 -15%） | 92〜94（さらに約 -8%） |
| post_echo | 153〜155 | 129〜133（約 -15%） | 110〜115（さらに約 -14%） |
| browser_15h | 681〜688 | 595〜607（約 -12%） | 489〜494（さらに約 -18%） |

どちらも判定基準（3% 以上改善）を満たすため採用。`bash benches/microbench.sh --check` は OK
（alloc 不変、`baseline.json` 更新なし）。A/A は取っていない（差が全シナリオで同方向かつ
ノイズ幅 ±2% を大きく超える）。

### 採らなかった・未実施

- ヘッダ本数算出と行分割の 2 回走査の統合、ルーティング側（`dispatch` の `Vec` 確保削減）は、
  この時点では未着手だった（後続の #1223 追記で扱う）。
- x86_64（GCP）での再計測は、この時点では未実施だった（後続の #1223 追記で実施）。

## 追記（イシュー #1223）: x86_64（GCP）での再計測

PR #1222（`8a834063`）で入れた UTF-8 検証の集約と `is_tchar` の表引きの効果を、x86_64 の VM で測り直した。
比較は #1222 の直前（`8a834063^`）と `8a834063`。道具は上と同じ `parse_head_bench`（`cargo build --release --locked -p fandhe-backend-http --example parse_head_bench`）。

- 環境: GCP の c3-standard-8（Intel Xeon Platinum 8481C 2.70 GHz、Linux、rustc 1.100.1）。`taskset -c 5` で 1 コアに固定し、同じ VM でリビジョンごとに別の `CARGO_TARGET_DIR` へビルドして**交互に 5 回**ずつ実行（各 9 ラウンドの中央値、ns/parse）。VM は他に負荷をかけていない状態で、#1091 の計測と同じ VM 組を使った。A/A は取っていない（手元の arm64 では ±2% 以内）。
- 判定基準は上と同じ（3% 以上の改善）。

| シナリオ | 8a834063^（5 回の範囲 / 中央値） | 8a834063（5 回の範囲 / 中央値） | 差（中央値） |
|---|---|---|---|
| get_health | 171.3〜181.2 / 177.5 | 130.1〜140.9 / 133.2 | -25.0% |
| get_users_id | 211.2〜217.9 / 217.0 | 165.7〜169.1 / 167.3 | -22.9% |
| post_echo | 266.3〜273.0 / 270.7 | 202.8〜209.0 / 205.8 | -24.0% |
| browser_15h | 1218.1〜1251.0 / 1246.1 | 932.5〜973.7 / 949.7 | -23.8% |

読み方: 4 シナリオとも範囲が重ならず、約 23〜25% の改善で、判定基準を大きく超える。arm64 の手元の計測（段階 B で約 -12〜-15%、`is_tchar` の表で追加の約 -7〜-18%）と同じ向きで、x86_64 でも効果は再現した。絶対値は x86_64（2.7 GHz）の方が arm64 の手元機より遅い。
限界: 単発の VM 1 台での計測。A/A を取っていないため、5% 未満の差は読まない（本件の差は大きく影響しない）。`microbench.sh --check` は x86_64 では実行していない。

ほかの #1223 の項目（2 回走査の統合、`Router::dispatch` の `Vec` 確保削減、fuzz の延長）は次の追記で扱う。

## 追記（イシュー #1223）: 2 回走査の統合・dispatch・fuzz の延長

### 2 回走査（ヘッダ本数算出 + 行分割）の統合: 不採用

上限の見積り: 本数算出を外して容量を固定値 16 にした版を `parse_head_bench` で 2 回測った（arm64 の手元機、単発・A/A なし）。`browser_15h` は 503 → 約 414 ns と大きく見えるが、小さいシナリオ（get_health 87 → 74、get_users_id 95 → 87〜97、post_echo 115 → 99〜124）は 2 回の測定の間でもぶれが同程度で、読み取れる差ではない。
A/A は測っていない。このため小さいシナリオの差は読めず、上の見積りは単発の上限の目安にとどまる（#1223 の「A/A 計測でぶれを確かめる」項目は、2 回走査の見積りについては未完了）。
統合して得られる分は、この見積りの範囲を超えない。一方、統合には次の代償がある。

- 本数を先に数えない場合、容量は推定か再確保になる。推定は小さすぎると再確保でヘッダ本数に比例した alloc が戻り、`crates/http/tests/alloc_count.rs` と `microbench` が固定している定数 alloc を崩す。大きすぎると未信頼入力で確保量が増える（`MAX_HEADER_COUNT` でのクランプ前提を弱める）。
- 行範囲を先に集める案は別の `Vec` を確保し、削る alloc を同数足す。

効果が browser_15h のみで、alloc 定数性と確保量上限を損なう見込みのため採らない。再検討するなら、固定長の小配列で行範囲を持てる設計（上限 100 件）を別途測る。

### Router::dispatch の Vec 確保削減: 未着手

静的ルートの命中経路は `Vec` を確保しない（`Vec::new()` は push まで確保しない）。確保が起きるのはパラメータルート命中時のセグメント列と、404/405 の `Allow` 構築の遅い経路で、`parse_route` の対象（静的命中）の改善にはならない。計測用 example も作っていない。別イシューで、パラメータルートの経路を対象に測るのが妥当。

### fuzz の延長

`crates/http/fuzz` の `parse_request_head`（約 1.23 億実行）と `head_semantics`（約 5380 万実行）を各 480 秒（`-max_total_time=480`、arm64 の手元機で 2 target を並列、nightly）走らせ、クラッシュ・パニック・タイムアウトは 0 件（受け入れ条件の 480 秒を満たす）。残りの target（chunked・cookie・form・query・same_origin_location）は今回の変更範囲外のため再走していない。corpus の増分は取り込んでいない。
