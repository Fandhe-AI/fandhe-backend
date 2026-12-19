# fuzz 実行環境（nightly / 代替 fuzzer 整備）

TASK-15.3-1（#87、docs/spec/05-tasks.md TASK-15.3、Conditional Go 条件(4)）対応。
親イシュー #51（TASK-15.3）は「fuzz 実行環境の整備」（本イシュー #87）と「fuzz スクリーニング
本実行・検出欠陥の修正」（#88、TASK-15.3-2）に分割されている。本ドキュメントは環境整備側の
設計判断を記録する。

## 背景

`crates/http/src/request.rs` の doc コメントが明記するとおり、`parse_request_head` は
sans-IO な純関数（`&[u8] -> Result<ParseOutcome, ParseError>`）として設計されており、
「そのまま fuzz に供せる」ことを最初から意図している。PoC 環境が stable のみだったため、
nightly 限定のサニタイザ計装を要する `cargo-fuzz` を未実施のまま据え置かれていた。

## fuzzer 選定: cargo-fuzz（libFuzzer）を採用、afl.rs は不採用

- fuzz 対象が `&[u8] -> Result` の純関数であり、libFuzzer ハーネス（`fuzz_target!`）に
  最も自然に載る。ソケット I/O・状態を持たないため、永続プロセス型（afl.rs の
  fork server）による恩恵が薄い
- ASan（AddressSanitizer）併用によるメモリ不正検出が `cargo fuzz run` の既定で得られる
- `.claude/agents/testing/fuzz-runner.md` が「cargo-fuzz（または afl.rs）・nightly 前提」
  と定義しており、cargo-fuzz が第一候補
- afl.rs へのフォールバック判断点: self-hosted runner（Linux）で nightly + サニタイザ
  計装のビルドが通らない場合（C++ ツールチェーン欠如等）のみ検討する。
  `scripts/fuzz.sh` は C コンパイラ（`cc` / `clang`）の存在検査で早期に検知し、
  見つからない場合は afl.rs 検討を促すメッセージを表示してフェイルクローズする

## nightly バージョン pin

- `rust-toolchain.toml` はリポジトリ既定（stable）のまま変更しない
  （`.claude/rules/coding-rust.md` 「fuzz / サニタイザは nightly を明示的に使う」）
- `scripts/fuzz.sh` の `PINNED_NIGHTLY` 定数を単一真実源とし、CI（`ci.yml` の
  `fuzz-smoke` ジョブ）はこの定数をスクリプトから読み取って
  `rustup toolchain install` する（ci.yml 側に日付を重複記載しない）
- 検証済み組み合わせ: `nightly-2026-07-15` + `cargo-fuzz 0.13.2`（実装時点で
  `cargo search cargo-fuzz` が返した最新版）

## fuzz target 一覧と対象 API

`crates/http/fuzz/fuzz_targets/` に 3 本配置する。

| target | 対象 API | 検証範囲 |
|--------|---------|---------|
| `parse_request_head` | `fandhe_backend_http::request::parse_request_head(&[u8])` | 構文解析層単体。任意バイト列を直接投入し、パニック・メモリ不正が起きないことを検証する |
| `head_semantics` | `parse_request_head` → `Complete` の場合のみ `fandhe_backend_http::body::body_length` / `fandhe_backend_http::connection::should_keep_alive` | 意味解釈層のパイプライン。構文的に妥当なヘッダ列を前提に動く `Content-Length` 解析・`Connection` トークン走査のパニック要因（オーバーフロー等）を検証する |
| `chunked_decoder` | `fandhe_backend_http::chunked::ChunkedDecoder::decode`（イシュー #181） | chunked transfer-coding の sans-IO デコーダ。入力を一括投入する経路とインクリメンタルに分割投入する経路の両方で、パニック・メモリ不正が起きないこと・復号後バイト列が `fandhe_backend_http::body::MAX_BODY_BYTES` を超えないこと・両経路の結果（Complete/Incomplete/Err の別・復号済みバイト列）が一致することを検証する |

いずれも戻り値の Ok/Err・Complete/Incomplete の意味的正しさは検証しない（それは
`crates/http/src/*.rs` の `#[cfg(test)]`・doc test の責務）。fuzz target は「パニックしない
こと」「メモリ不正を起こさないこと」のみを libFuzzer に判定させる（`chunked_decoder` のみ、
上記の 2 経路一致・DoS 上限遵守という追加の不変条件も検証する）。

`Transfer-Encoding`（chunked 以外の coding・複数指定等）は従来どおり `body_length` が
一律拒否するため、これらの意味検証は `head_semantics`（`body_length` 呼び出し経路）で
引き続きカバーされる。単独 `chunked` 受理後のデコード自体は `chunked_decoder` target が
専任で検証する（イシュー #181 で追加、旧「chunked 対応後の fuzz target 追加」フォロー
アップを解消）。

## pay-for-what-you-use の担保

`crates/http/fuzz/` は root `Cargo.toml` の `[workspace] exclude` に加え、`libfuzzer-sys`
依存を持つ独立クレートとして構成する。これにより:

- `cargo build` / `cargo tree`（workspace ルートでの実行）に `crates/http/fuzz` も
  `libfuzzer-sys` も一切現れない
- `crates/http/fuzz/Cargo.toml` は `fandhe-backend-http` を `path = ".."` 依存として個別参照する
  独立ビルド単位であり、`cargo +<pinned-nightly> fuzz run <target>`（`scripts/fuzz.sh`
  経由）でのみビルド・実行される

## smoke（CI 常設）と本実行（#88）の 2 段構え

- **smoke**: `ci.yml` の `fuzz-smoke` ジョブが PR/push のたびに各 target を
  `-max_total_time=60`（秒）で実行し、パーサへの回帰（パニック・メモリ不正の再混入）を
  短時間で検知する。`ci-complete` の判定対象に含める
- **実行方式**（smoke・本実行で共通）: `scripts/fuzz.sh` は `FUZZ_DIRS` の dir どうしを
  バックグラウンドで並列に、dir の中の target は順に実行する（dir は独立 workspace で
  target dir も別のため、ビルドが衝突しない）。`-max_total_time`・`-rss_limit_mb=2048` は
  1 target あたりの値で、並列化しても変えない（同時に動く libFuzzer は dir の数まで）。
  失敗の集約は fail-closed で、どれか 1 つの dir でも非 0・中断・起動失敗なら非 0 で終了する
  （全 dir の `wait` の終了コードを確かめる）。出力が混ざらないよう、各 dir の出力は dir ごとの
  ログファイルに受け、全 dir の終了後に `FUZZ_DIRS` の順でまとめて表示する。各 dir は別の
  プロセスグループで動かし、中断（INT / TERM）されたときはグループごと止めて（30 秒で
  終わらなければ KILL）回収してから、そこまでのログを表示して非 0 で終了する
- **本実行**: 長時間（分〜時間オーダー）のスクリーニングによる未知の欠陥検出は #88
  （TASK-15.3-2）のスコープ。`bash scripts/fuzz.sh --max-total-time <長い秒数>` で
  ローカル/専用ジョブから実行する想定

## corpus・artifacts の取り扱い

- **corpus**（`crates/http/fuzz/corpus/<target>/`）: 既存テスト（`crates/http/tests/http_flow.rs`・
  `crates/http/src/*.rs` の `#[cfg(test)]`・doc test）由来の正常系・異常系リクエストを
  シードとしてコミットする。機密は含まない
  - 注意: `cargo fuzz run` はカバレッジ増加した新規入力を実行のたびに `corpus/<target>/`
    へ追記する（libFuzzer の標準動作）。ローカルで `scripts/fuzz.sh` を実行した後は、
    コミット前に `git status` で corpus ディレクトリの意図しない肥大化がないか確認し、
    キュレーションされたシードのみを残すこと
- **artifacts**（`crates/http/fuzz/artifacts/<target>/`）: クラッシュ再現入力。実行の
  たびに生成される一時生成物であり `.gitignore` でコミット対象外とする
- **coverage**（`crates/http/fuzz/coverage/`）: カバレッジ計測生成物。同様に
  `.gitignore` でコミット対象外とする

## フェイルクローズ検証

`scripts/fuzz.sh` は crash/hang を検知すると非 0 終了し、artifacts のパスを表示する。
実装時に一時的な `panic!` を仕込んだ target で本挙動を確認済み（確認後に破棄、
コミットには含まれない）。

## #88（TASK-15.3-2）fuzz 本実行結果

TASK-15.3-2（#88）で `bash scripts/fuzz.sh --max-total-time 240` により両 target
（`parse_request_head`・`head_semantics`）を実行した。

- 実行結果: いずれも crash/hang を検出せず正常終了（`parse_request_head` 約 4,600 万
  実行、`head_semantics` 約 4,700 万実行、各 240 秒）。パーサ自体（`crates/http/src/*.rs`）
  に対する欠陥は検出されなかった
- 検出・修正した欠陥（ビルド基盤側）: `crates/http/fuzz/Cargo.toml` に空 `[workspace]`
  テーブルがなく、cargo がディレクトリツリーを上方に辿って祖先の `Cargo.toml` を
  workspace root とみなそうとする挙動により、本体 workspace root から見て
  `crates/http/fuzz` がさらに深い階層に置かれる環境（例: nested git worktree）で
  `cargo +<nightly> fuzz run` がビルドエラーになっていた。空 `[workspace]` テーブルを
  追加し、本クレートを独立 workspace root として固定することで解消した（本体
  `cargo build` / `cargo tree` からの不可視性・`crates/http/fuzz` の exclude 設定には
  影響しない）
- corpus の肥大化防止: 実行のたびに libFuzzer が追記する `corpus/<target>/` の新規
  入力は、キュレーションされたシードのみを残す既存方針（本書「corpus・artifacts の
  取り扱い」節）に従い、コミット前に非追跡分を削除した

## TASK-15.3 / REQ 対応

- 出典: `docs/spec/05-tasks.md` TASK-15.3【Conditional Go 条件(4)】
- 安全性方針: `.claude/rules/security.md`「パーサは fuzz-runner でファジング検証する」を
  充足する基盤
- pay-for-what-you-use: `.claude/rules/pay-for-what-you-use.md`（fuzz 専用依存の
  workspace 除外）

## イシュー #181（chunked Transfer-Encoding 対応）fuzz target 追加

`fandhe_backend_http::body::body_length` が単独 `chunked` を受理するようになったことに伴い、
`chunked_decoder` target を追加した（本書「fuzz target 一覧と対象 API」参照）。
`bash scripts/fuzz.sh --max-total-time 20` で他 2 target とあわせて実行し、crash/hang
なしを確認済み（実装時点で約 270 万実行、smoke 相当の短時間実行）。corpus シード
（`crates/http/fuzz/corpus/chunked_decoder/`）は正常系（単一/複数チャンク・chunk
拡張・大文字 hex）・異常系（不正 hex・bare LF・非空 trailer・chunk-data 直後 CRLF
欠落・サイズ宣言オーバーフロー）・境界系（chunk-data 途中での EOF 相当）を手動
キュレーションして配置した。

## イシュー #818（JWT 解析部）fuzz target 追加

REQ-16 受入基準 6（NFR-11）への対応として、`fandhe-backend-plugin-jwt` の攻撃者入力の解析部
を独立 fuzz crate `crates/plugin-jwt/fuzz` に配置した（置き場所の判断は
`docs/design/jwt-verify-plugin.md` 2.8 節）。`crates/http/fuzz` と同形（空 `[workspace]`、
`publish = false`、ルート `Cargo.toml` の `exclude`）で、`scripts/fuzz.sh` は
`FUZZ_DIRS` の全 dir を実行する（実行方式は「smoke（CI 常設）と本実行（#88）の 2 段構え」節）。
target 名は dir をまたいで重複させない（重複はエラー終了）。fuzz 専用の公開 API・feature は足さず、公開 API のみを呼ぶ。

| target | 対象 API | 検証範囲 |
|--------|---------|---------|
| `jwks_from_json` | `KeySet::from_json` | 任意の JWKS 文書。文書長 `MAX_JWKS_DOC_LEN`・鍵数 `MAX_KEYS`・同一 kid の鍵数 `MAX_KEYS_PER_KID` の上限、エラー `Display` が panic しないこと |
| `verify_token` | `verify`（署名検証前の経路） | 生文字列（モード A）と、ハーネスが `header.payload.signature` を組み立てヘッダ・署名のみ fuzz 入力にする構造化入力（モード B）。分割・base64url・ヘッダ JSON・`alg`・`kid`・`crit`・鍵特定・署名検証。`MAX_TOKEN_LEN` 超過は必ず `TooLong`、`Ok` なら iss・aud・exp がポリシーを満たすこと |
| `verify_claims` | `verify`（署名検証後のクレーム解析） | 入力を payload とし、ハーネスがテスト鍵で RS256 署名して署名後の経路へ到達させる。`NoExtraClaims` と追加クレーム型の双方、`now`（0・通常・`u64::MAX` 付近）と leeway（0・300 秒）を切り替え、`Ok` なら exp・nbf・iss・aud がポリシーを満たす（誤受理がない）こと |

- 鍵はリポジトリ内のテスト専用フィクスチャ（`crates/plugin-jwt/tests/fixtures`）を
  `include_bytes!` で参照するだけで、本番鍵・実トークンは置かない。シード corpus
  （`crates/plugin-jwt/fuzz/corpus/`）は JSON と base64url のテキストで CRLF の意味論を
  持たないため、`.gitattributes` の `-text` 指定は不要
- `ring`（C/asm を含む）も ASan 計装下でビルドされる。`verify_claims` は 1 実行ごとに
  RSA 2048 の署名を行うため実行速度は約 2k exec/s に落ちる（smoke 用途としては許容）
- pay-for-what-you-use: ルート workspace の `cargo metadata` に fuzz crate が現れず、
  ルートの `Cargo.lock`・公開クレートの依存グラフは変わらない

### 実行結果（`bash scripts/fuzz.sh --max-total-time 60`、全 10 target、ローカル）

| target | 実行回数（61 秒） | exec/s | 結果 |
|--------|------------------|--------|------|
| `jwks_from_json` | 約 1,288 万 | 約 21 万 | crash/hang なし |
| `verify_token` | 約 759 万 | 約 12 万 | crash/hang なし |
| `verify_claims` | 約 12.8 万 | 約 2.1k | crash/hang なし |

既存 7 target（http）も同条件で crash/hang なし。実行で libFuzzer が追記した corpus は
コミット前に削除し、手で用意したシードのみを残した（既存方針）。

## イシュー #828（同一オリジンリダイレクト先）fuzz target 追加

`fandhe_backend_http::location::validate_same_origin_location` / `SameOriginLocation::new` /
`Response::see_other` を対象に `crates/http/fuzz/fuzz_targets/same_origin_location.rs` を追加した
（NFR-11）。不変条件は panic しないこと・検証関数と型構築の合否一致・`Ok` 値の形（先頭 `/`、
2 文字目が `/` `\` でない、`\` と制御文字を含まない）・`see_other` 直列化のヘッダ部に
行区切り以外の CR/LF が現れないこと。`scripts/fuzz.sh` が `fuzz_targets/*.rs` を自動列挙する
ため CI `fuzz-smoke` でも実行される。実行結果は CI `fuzz-smoke` で確認する。

## イシュー #902（DPoP proof 解析部）fuzz target 追加

NFR-11 の DPoP 分として、#901 で追加した `dpop` モジュールの解析部を #818 と同じ
`crates/plugin-jwt/fuzz` に 3 target 追加した（設計 `docs/design/jwt-verify-plugin.md` 9.4・
9.11 節）。公開 API のみを呼び、本体には fuzz 専用の API・feature・`cfg` を足していない。

| target | 対象 API | 検証範囲 |
|--------|---------|---------|
| `dpop_verify_proof` | `dpop::verify_proof`（署名検証まで） | 生文字列（モード A）と、ハーネスが `header.payload.signature` を組み立てヘッダ・署名のみ fuzz 入力にする構造化入力（モード B）。許可 alg（RS256+ES256 / ES256 のみ）を切り替える。空は必ず `MissingProof`、`MAX_PROOF_LEN` 超過は必ず `TooLong`、`Ok` なら `jti` 長・`iat` が窓内・サムプリント 43 文字 |
| `dpop_proof_claims` | `dpop::verify_proof`（署名検証の後） | 入力を payload とし、ハーネスが固定ヘッダ・テスト鍵で RS256 署名して `jti`・`htm`・`htu` 正規化・`iat`・`ath` へ到達させる。`now`（0・通常・`u64::MAX` 付近）と窓（既定・最大）を切り替え、`Ok` なら鍵の結合（サムプリントが `jwk` のもの）と、独立に解いた payload の `htm`・`ath` が期待値と一致すること |
| `dpop_jwk_htu` | `jwk_thumbprint`・`PublicOrigin::new`・`PublicOrigin::expected_htu` | 先頭バイトでモード選択。`Ok` 値の長さ上限（`MAX_PROOF_LEN`・`MAX_ORIGIN_LEN`・`MAX_HTU_LEN`）、禁止文字（`?`・`#`・`@`・空白・制御文字・非 ASCII・`\`）の不在、オリジン末尾 `/` なし |

- `dpop` は Cargo feature（`dpop = []`、新規依存なし）のため、fuzz crate の依存に
  `features = ["dpop"]` を付けた。fuzz crate はルート workspace から exclude 済みで、ルートの
  `cargo metadata`・`Cargo.lock`・公開クレートの依存グラフは変わらない
- `dpop_proof_claims` が RS256 を使うのは PKCS#1 v1.5 が決定的でクラッシュを再現できるため
  （ES256 は署名が非決定的）。`verify_claims` と同様に約 2k exec/s となるが smoke 用途では許容
- `scripts/fuzz.sh` は `fuzz_targets/*.rs` を自動列挙するため CI `fuzz-smoke` の対象に入る
  （全 14 target × 約 61 秒。`timeout-minutes: 30` に収まる）
- 鍵・アクセストークンはテスト専用の使い捨て値のみ。シード corpus は手で生成した JSON/base64url
  で、CRLF の意味論を持たないため `-text` 指定は不要

### 実行結果（ローカル、`-max_total_time=300 -rss_limit_mb=2048`、3 target 並列）

| target | 実行回数（301 秒） | exec/s | 結果 |
|--------|------------------|--------|------|
| `dpop_verify_proof` | 約 1,404 万 | 約 4.7 万 | crash/hang なし |
| `dpop_proof_claims` | 約 71 万 | 約 2.4k | crash/hang なし |
| `dpop_jwk_htu` | 約 1,797 万 | 約 6.0 万 | crash/hang なし |

libFuzzer が追記する corpus は作業用ディレクトリへ出力させ、リポジトリには手で用意したシードのみを置いた。

## イシュー #1124（接続レベルの差分 fuzz）

計画 v4 の AC9 のうち「同じバイト列を任意に分割し任意の pipelining 深度で与えても、要求列・応答列・
接続を閉じる時点が一致する」を機械的に守る。比べる相手は 2 つで、同じ実装の別の分割
（`connection_diff_split`）と、独立した実装（`connection_diff_independent`）。

### ハーネスと入力形式

`crates/core/src/conn_diff.rs`（core の unit test と fuzz target が共用）。`ConnCase::from_bytes` は
`flags`, 分割数 n（最大 32）, n 個の長さ（値 + 1）, 書き込み上限, 残りが送信バイト列。
flags: bit0-1 ハンドラ（0 記録 / 1 ボディ非参照 / 2 streaming / 3 `/deny` を gate 拒否）、bit2 送信後に stall、
bit3 keep-alive 無効、bit4-5 要求数上限（既定 / 1 / 2 / 3）、bit6 ボディ上限 16。
観測は要求列（ハンドラ・middleware の事象）・応答バイト（`Date` 値は固定化）・閉じた時点（読み取り済み入力
バイト数・shutdown 呼び出し・経過時間）・read を呼んだ位置（読み取り済み入力と書き込み済み応答のバイト数の組）。
時間は仮想時間（`tokio::time::pause`）で、stall も決定的に終わる。

### 分割比較の規則

`assert_split_invariant` は、1 バイトずつ渡して書き込みに上限を付けない実行を基準にし、(1) 一括、
(2) 入力が指定する分割と書き込み上限、(3) (2) の read / write のたびに Pending を 1 回挟んだもの、の 3 通りと比べる。

- 要求列・応答バイト・shutdown・終了の有無・経過時間は完全一致を求める。stall と read timeout も同じで、
  仮想時間では read に時間がかからないため、分割を変えても閉じる時刻は変わらない
- 分割で正当に変わる観測は「閉じるまでに読み取った入力バイト数」だけ。1 回の read は届いている分をまとめて
  受け取るので、切断を決めたバイトより後ろも読み込みうる。比較から外さず、次の 2 つを求める
  - read を呼んだ位置では基準の実行も read を呼び、そこまでに書いた応答の長さが等しい
    （閉じるべき位置より先を読みに行かない。返せる応答を残したまま待たない）
  - 読み取った量は基準の実行以上（判定に要るバイトより手前では閉じない）
  - 合わせると、閉じた位置は「基準が閉じた位置以上で最小の read の境界」に一意に決まる
- 例外の一覧（許可リスト）は持たない

### target と種

| target | 内容 |
|--------|------|
| `connection_diff_split` | 分割・書き込み上限・Pending を変えても観測が変わらないこと（上記の規則。許可リストなし） |
| `connection_diff_independent` | hyper（接続レベル。`half_close(true)`・keep-alive 有効）と httparse（先頭ヘッド）との受理・拒否の比較 |

必須の種 6 件（`cl_te_conflict`・`obs_fold`・`bare_lf`・`expect_100_continue`・`handler_ignores_body`・
`http10_keep_alive`）は両 target の `corpus/` に同じ内容で置く。ほかに補助の種がある（回帰用の
`allowed_row_plus_plain_request` は、許可行に当たる要求と無関係な通常の要求を並べた無害な入力で、無関係な要求の差が
免除されないことの unit test が使う）。本実装はハンドラ呼び出し前にボディを読み切るため、「ボディを読まない
ハンドラ」は、ハンドラがボディを使わない場合・上限超過・gate 拒否でも、ボディ内のバイトが次の要求として
解釈されないことと読み替える。

### 守られる範囲と守られない範囲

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
- 接続ループを大きく書き換えるとき（sans-IO への載せ替えなど）は、書き換え前の版を比較相手として
  その作業の中で用意するかを判断する

### 独立した実装との意図した差（許可リスト）

許可行に当たる要求の、許可された種類の差だけを許す。どの行にも当たらない差は panic（fail-closed）。
判定は `crates/core/src/conn_diff_allow.rs`（`cfg(any(test, fuzzing))`。unit test で fail-closed を確かめる）。

- 特徴（D1〜D10・D13）は要求ごとに、要求行・ヘッダ行の位置（行頭のヘッダ名・要求行末尾の版・行頭の空白など）から取る。本文は見ない。要求の前の空行の区画は次の要求に付ける（D13 は先頭の要求だけ）。
- hyper との比較は、要求列を先頭から比べて最初に食い違う位置 k と種類で判定する。種類は `Content`（同じ位置で内容が違う）・`Reject`（片方が接頭辞で止まった）・`ErrOnly`（要求列は同じでエラー有無だけが違う）。
- 帰属先は要求 k。Transfer-Encoding・終端なしで境界が読めない要求のあとの差は、その要求に帰属させる。D5 だけは直前の要求にも帰属する（HTTP/1.0 で閉じるため次の要求が処理されない）。
- 種類の許可: D1・D2・D4・D5・D6・D9・D13 は `Reject`・`ErrOnly`。D3・D7・D8・D10 は `Content` も許す。
- `Content` を免除した後は以降を比較しない。ただし D7 だけは次の要求から比較を続ける。`Reject`・`ErrOnly` の免除後は、片方が止まっているので比較しない。
- httparse との比較は先頭の要求の特徴だけで免除する。
- D11・D14〜D16 は結果で判定し、要求列の差は同じ許可リストで要求ごとに判定する。D16 は、連続する空行の畳み込みと CRLF 群の除去の候補では要求列とエラー有無が hyper と完全一致するときだけ許す（要求の境界が消えうるため許可リストは使わない）。空行の区画を全て除いた候補だけは許可リストで判定し、その結果が D11・D14 で説明できる場合も許す。D16 の入口の「fandhe の要求列が hyper の接頭辞」は、内容の差が許可リストで説明できる場合も満たすとする（例: `#` を含む target の D7 の差と要求の間の空行の合成）。この緩めは空行の区画を全て除く候補にだけ効き、完全一致の候補には接頭辞の完全一致を求める。

制限事項:

- D14 の補助条件 `lower_has_cl` は、ヘッド位置ではなく入力全体（本文を含む）から Content-Length の文字列を探す。
- D6 のヘッダ行数・ヘッド部のバイト数は要求ごとに取り、実装の上限（`MAX_HEADER_COUNT` = 100 超、`MAX_HEADER_BYTES` = 16 KiB 以上）と同じ閾値にする。libFuzzer の既定 `-max_len`（4096）ではバイト数の上限に届かない。`-max_len` を上げると届く。

| ID | 差 | 根拠 |
|----|----|------|
| D1 | bare LF（fandhe は拒否、httparse / hyper は受理しうる） | RFC 9112 2.2 |
| D2 | obs-fold | RFC 9112 5.2 |
| D3 | Content-Length と Transfer-Encoding の併存 | RFC 9112 6.1 |
| D4 | `Expect: 100-continue`（fandhe は 100 を返さない） | RFC 9110 10.1.1 |
| D5 | HTTP/1.0 の keep-alive | RFC 9112 9.3 |
| D6 | ヘッダ数・ヘッダ部・ボディの上限（要求ごとのヘッダ行数が 100 超、ヘッド部が 16 KiB 以上、ヘッダ部の Content-Length が 1 MiB 超） | 実装既定値 |
| D7 | 文字集合（非 ASCII・制御文字・RFC 3986 外の記号）と origin-form 以外の target、および target の `#`（fandhe は 400、hyper は `#` 以降を落として受理。#1306）。fandhe の target 検証は SP・制御文字・`#` の拒否 | RFC 9112 3.2 |
| D8 | chunked（拡張・trailer・サイズ） | RFC 9112 7.1 |
| D9 | ヘッダ名と `:` の間の空白 | RFC 9112 5.1 |
| D10 | Content-Length の重複 | RFC 9112 6.3 |
| D11 | 途中 EOF（fandhe は応答せず閉じ、hyper は 400） | 実装方針 |
| D12 | 終端 CRLFCRLF 前の不正（fandhe は Incomplete、httparse は即 Err） | 実装方針 |
| D13 | 最初の要求行の前の空行（fandhe は 400。ヘッドの走査で最初の要求行の位置が空行だったときだけ。要求の間の空行は D16 が結果で判定する） | RFC 9112 2.2 |
| D14 | Content-Length に満たないボディでの EOF（hyper は要求を先に渡す。入力でなく結果で判定: fandhe が応答せず閉じ、fandhe の要求列が hyper の要求列の接頭辞で、hyper の方がちょうど 1 件長いとき） | 実装方針 |
| D15 | 要求の後ろの空行のみの末尾（fandhe は 400 で閉じ、hyper は無視する。結果で判定: 末尾の CR/LF を除いた入力では要求列が同じでエラーなしになるとき） | RFC 9112 2.2 |
| D16 | 要求の間（本文の直後など）の空行（fandhe は 400 で閉じ、hyper は読み飛ばして続きを受理する。結果で判定: fandhe の要求列が hyper の接頭辞（内容の差は許可リストで説明できるもの）で、fandhe がエラーで閉じ、空行の群を除いた入力で要求列とエラー有無が hyper と一致するとき） | RFC 9112 2.2 |

D7 のうち target の `#` は #1306 で 400 に決めた（RFC 9112 3.2 の origin-form にフラグメントは含まれず、3 は不正な要求行への 400 を SHOULD とする。`%23` は非デコードで対象外）。残る非 ASCII・RFC 3986 外の記号の緩さは不具合の可能性があり、別イシューでの判断候補。

### CI

- PR: `fuzz-smoke`（60 秒/target）が全 target を拾う。`scripts/fuzz-corpus-guard.sh --base HEAD^1` が
  コーパスの削除・変更・改名と必須の種の欠落を拒否する（セルフテスト `scripts/tests/run-fuzz-corpus-guard-tests.sh`）。
  例外は target の移行だけで、旧 target の定義が消え、base に無かった 1 つの新 target が旧 target の種を 1 件残らず
  同じ名前・同じ内容で引き継ぐことを git の tree から確かめる。指定で検査を外す手段は無い。条件は base と HEAD の
  tree だけで決まるため、PR（base.sha）・main への push（直前の head）・移行前の main を base に持つ別の PR で結果は同じ。
  `cargo fuzz cmin` によるコーパス縮小は行わない
- 週次: `bench-schedule.yml` の `fuzz-long`（日曜 02:00 UTC 共用。`workflow_dispatch` の `mode=fuzz` でも起動）が
  2 target を各 1800 秒回し、失敗時は artifacts を残して `fuzz-crash` ラベルで Issue を起票する。required ではない
- ローカル: `bash scripts/fuzz.sh --max-total-time 600 --target connection_diff_split --target connection_diff_independent`

### 陰性対照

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

## スコープ外（out-of-scope-tracking）

- corpus の自動最小化（`cargo fuzz cmin`）・カバレッジ計測の CI 化、
  OSS-Fuzz 等の外部基盤連携（必要になれば #88 レビュー時に Issue 化を検討）
