# crates.io 公開手順

イシュー #94「chore(global): OSS 公開準備（crates.io・LICENSE・CONTRIBUTING）」対応。
本ドキュメントは crates.io への公開手順（名前確保・所有権・リリース CI）を**定める**もの。
2026-07-21 に公開判断が下り、公開対象 13 クレートの `publish = false` 解除・メタデータ整備・
`cargo publish --workspace --dry-run` 全件成功・実 publish・リポジトリ public 化が
完了済み（4・5・8 節参照）。リリース CI の実ファイル化は引き続き別イシューで扱う
（`docs/design/README.md` の記載規約に従い、対応するタスク・要件 ID と紐付ける）。

## 1. 前提条件（公開ブロッカー）

以下がすべて完了し、実 publish（`cargo publish --workspace`）は 2026-07-21 に実施完了した。

1. **正式名称の確定**: `fandhe-backend` に確定済み（#200、
   [`docs/design/framework-naming.md`](./framework-naming.md) 参照。crate/import 改名は
   #202・PR #209 で反映済み）。本ブロッカーは解消済み
2. **公開判断**: 2026-07-21 にリポジトリオーナーから公開指示済み。本ブロッカーは解消済み
3. **公開対象クレートの最終選定**: 公開対象 13 クレートで確定済み（4 節の区分表参照）。
   その後 REQ-16 で `fandhe-backend-plugin-jwt` を加え、現行の公開対象は 14 クレート
   （イシュー #822。0.5.0 で初公開済み、2026-10-16）、さらに REQ-17 で `fandhe-backend-plugin-csrf` を
   加え 15 クレートとなる（イシュー #832。同じく 0.5.0 で初公開済み）。本ブロッカーは解消済み
4. **リポジトリの public 化**: 2026-07-21 に public 化完了済み。README・doc comment 内の
   リンクを crates.io 上で解決可能にするため実施。本ブロッカーは解消済み
5. **`cargo login`**: crates.io への認証はユーザーが実施済み。トークンをリポジトリ・
   エージェント環境に残さない。本ブロッカーは解消済み

## 2. 名前確保

- crates.io には「予約だけの空クレート」を事前公開するネームスクワッティング防止ポリシーが
  ある。したがって空クレートによる事前予約は**行わない**
- 名前は実体を伴う初回 `cargo publish`（4 節の依存順に従った最初の公開）で確保する
- 正式名称確定後、公開前に必ず名前の空き状況を確認する:

  ```bash
  cargo search <crate-name> --limit 1
  # または https://crates.io/crates/<crate-name> を直接確認
  ```

- 確認対象は 4 節の公開予定クレート名すべて（`fandhe-backend-http` / `fandhe-backend-routes` /
  `fandhe-backend-core` 等）
- **`fandhe-backend-plugin-jwt` の名前確保（イシュー #822）**: 2026-10-15 に空き状況を
  確認した（`cargo search fandhe-backend-plugin-jwt --limit 3` で該当なし、
  `https://crates.io/api/v1/crates/fandhe-backend-plugin-jwt` が HTTP 404）。
  空クレートでの予約は行わず、実体のある初回 publish（v0.5.0、`fandhe-backend-plugin-hub-wiring`
  と同時）で確保する。publish 直前に再確認すること（8 節 v0.5.0 チェックリスト）
- **`fandhe-backend-plugin-csrf` の名前確保（イシュー #832）**: 2026-10-16 に空き状況を
  確認した（`cargo search fandhe-backend-plugin-csrf --limit 3` で該当なし、
  `https://crates.io/api/v1/crates/fandhe-backend-plugin-csrf` が HTTP 404）。
  空クレートでの予約は行わず、実体のある初回 publish（v0.5.0）で確保する。
  publish 直前に再確認すること（8 節 v0.5.0 チェックリスト）

## 3. 所有権

- crates.io の owner は**個人アカウントではなく GitHub org team**（
  `github:fandhe-ai:<team>`）で管理する。個人の異動・アカウント侵害が単一障害点に
  ならないようにするため（OWASP A01 アクセス制御対策）
- 初回 publish 後、team を owner として追加する:

  ```bash
  cargo owner --add github:fandhe-ai:<team> -p <crate-name>
  ```

- 個人 owner を作業用に一時追加した場合は、team 追加後に必ず削除し、個人 owner を
  残さない運用とする:

  ```bash
  cargo owner --remove <individual-account> -p <crate-name>
  ```

- `fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` も初回 publish（0.5.0）の後に同じ手順で team を owner に追加する
- `<team>` の具体名は org 側のチーム構成確定後に定める（本ドキュメントでは方針のみ固定する）
- owner を追加・削除するときは、`.github/workflows/release.yml` の `crates-io-owners` も更新する。
  実際の owner が 1 人でも `crates-io-owners` に無いと公開が止まるため、追加のときは `cargo owner --add` より先に、
  削除のときは `cargo owner --remove` の後に更新する。`<team>` の名前が決まるまでは、現在の owner である
  個人アカウント 1 件を書く（2026-12-20 に 15 クレートすべてで確認）

## 4. 公開対象クレートと publish フラグ

| クレート | 区分 | 理由 |
|---------|------|------|
| `fandhe-backend-http` | 公開対象 | HTTP プリミティブ（下位層）。単体でも再利用価値がある |
| `fandhe-backend-routes` | 公開対象 | ルーティング。`fandhe-backend-http` にのみ依存する中間層 |
| `fandhe-backend-core`（`crates/core`） | 公開対象 | 最小コア本体 |
| `fandhe-backend-plugin-websocket` / `fandhe-backend-plugin-graphql` / `fandhe-backend-plugin-openapi` / `fandhe-backend-plugin-webrtc` / `fandhe-backend-plugin-webrtc-proxy` / `fandhe-backend-plugin-tracing` / `fandhe-backend-plugin-hub-wiring` / `fandhe-backend-plugin-jwt` / `fandhe-backend-plugin-csrf` / `fandhe-backend-plugin-cors` / `fandhe-backend-plugin-compression` / `fandhe-backend-plugin-static` | 公開対象 | feature 駆動プラグイン本体（12 クレート） |
| `axum-ref` | 恒久非公開 | 性能比較用参照実装。フレームワーク利用者向け成果物ではない |
| `ws-load-client` | 恒久非公開 | WebSocket 負荷試験専用バイナリ |
| `crates/http/fuzz` | 恒久非公開（対象外） | cargo-fuzz 専用クレート。root workspace から `exclude` 済み（TASK-15.3-1、#87）であり、`cargo publish` の対象にも入らない |
| `crates/plugin-jwt/fuzz` | 恒久非公開（対象外） | JWT 解析部の cargo-fuzz 専用クレート（イシュー #818）。`crates/http/fuzz` と同じく `publish = false` かつ root workspace から `exclude` 済み |

- **公開対象 13 クレートは crates.io v0.1.0 として公開済み**（2026-07-21 実施。5 節参照）。
  恒久非公開 2 クレート（`axum-ref` / `ws-load-client`）は `publish = false`
  で維持し、workspace `exclude` の `crates/http/fuzz` と合わせて公開物から除外
- **`fandhe-backend-plugin-jwt`（イシュー #822、0.5.0 で初公開、2026-10-16）**（0.5.0 には opt-in feature `jwks-refresh` と `dpop` を含まない。0.6.0 で加わり公開済み。`jwks-refresh` は optional の `tokio` のみで新規 crate なし、`dpop` は新規依存なし。`fandhe-backend-plugin-hub-wiring` の `dpop` feature〔`fandhe-backend-plugin-jwt/dpop` の転送のみ〕も同じく 0.6.0 で公開済み）: 骨格段階の暫定
  `publish = false` を #822 で解除した。Gate 型のため core の feature 経由ではなく利用側が
  直接依存する。テスト専用鍵 `tests/fixtures/*.pk8` は hub-wiring と同じ判断で公開物に同梱する
  （`tests/` と `examples/` が `include_bytes!` で参照するため。`tests/fixtures/README.md` に
  テスト専用・秘匿性なしと明記）。`fuzz/` はネストした `Cargo.toml` を持つため package に
  自動的に含まれない。依存順では `fandhe-backend-core`・`fandhe-backend-http` の後、
  `fandhe-backend-plugin-hub-wiring`（plugin-jwt に依存）の前に解決される
- **`fandhe-backend-plugin-csrf`（イシュー #832、0.5.0 で初公開、2026-10-16）**: 骨格段階の暫定
  `publish = false` を #832 で解除した。Gate 型のため core の feature 経由ではなく利用側が
  直接依存する。依存順では `fandhe-backend-core`・`fandhe-backend-http` の後に解決され、
  plugin-csrf に依存する公開クレートはない（`fandhe-backend-routes` は dev-dependency のみ）。
  `tests/` は package に同梱されるが秘密情報は含まず、フィクスチャファイルもない。
  `fuzz/` は持たない
- 解除と併せて各公開対象クレートの `Cargo.toml` に次のメタデータを整備済み:
  - path 依存への `version = "0.1.0"` 併記（crates.io 公開には version 指定が必須）
  - `readme = "../../README.md"`（ルート README を各クレートの crates.io 掲載 README
    として同梱）
  - `keywords` / `categories` の付与、陳腐化していた `description` の更新
    （core / routes / http）
  - `fandhe-backend-plugin-hub-wiring` のテスト専用 RSA 鍵 `tests/fixtures/*.pk8` は
    公開物に**同梱する**。src/（`#[cfg(test)]`）・tests/・examples/ が
    `include_bytes!` でコンパイル時に参照しており、除外すると公開版クレートの
    `cargo test`・examples ビルドがコンパイル不能になるため（PR #350 のレビュー指摘で
    当初の除外方針を取り消し）。鍵は `tests/fixtures/README.md` に「テスト専用・
    秘匿性なし・本番使用禁止」と明記された公開前提のフィクスチャであり、
    [[security]] のシークレット混入防止の対象となる実運用鍵ではない
- publish は **`cargo publish --workspace` 1 コマンドで実施済み**（2026-07-21）。cargo 1.96 の
  `--workspace` publish は依存順（`fandhe-backend-http` → `fandhe-backend-plugin-*` →
  `fandhe-backend-routes` → `fandhe-backend-core` → `fandhe-backend-plugin-hub-wiring`）を
  自動解決するため、クレート個別の逐次 publish・インデックス反映待ちの手作業は不要。
  `cargo publish --workspace --dry-run` は 13 クレート全件で成功済み（2026-07-21）
- 本公開準備に伴うドキュメント追随の更新対象は、本ドキュメントのほか `README.md`
  （インストール節・crates.io 掲載用の絶対 URL 化）・`docs/guide/getting-started.md`
  （crates.io からの導入手順）・`site/index.md`（ドキュメントサイトトップへの公開準備
  状況とインストール手順の追記）である。いずれもコードの拡張点閉包とは無関係な
  公開準備ドキュメントの追随であり、実 publish 完了後に「公開済み」表現へ切り替える

## 5. publish フェイルクローズ（解除済み）

- 名称確定・公開判断が下るまでの間、全クレートに `publish = false` を設定し、意図しない
  `cargo publish` 事故を機械的に防ぐフェイルクローズ状態を維持していた（本イシュー #94 で
  `crates/core` に追加、他クレートは設定済みを確認。2026-07 時点）
- **2026-07-21 の公開判断（1 節）に基づき、公開対象 13 クレートの `publish = false` を
  解除した**。恒久非公開 3 クレート（`axum-ref` / `ws-load-client` / `docs-site`。`docs-site` は
  2026-10-06 に削除し、現在は 2 クレート）のみ
  `publish = false` を維持し、フェイルクローズの対象を「利用者向け成果物でないクレート」に
  限定する運用へ移行した（4 節の区分表が正）

- **#822**: `fandhe-backend-plugin-jwt` の暫定 `publish = false` を解除した（公開対象は 14 クレート。
  初公開は 0.5.0）
- **#832**: `fandhe-backend-plugin-csrf` の暫定 `publish = false` を解除した（公開対象は 15 クレート。
  初公開は 0.5.0）

## 6. リリース CI（Fandhe-AI/actions の共通ワークフローを呼ぶ）

`.github/workflows/release.yml` は、Fandhe-AI/actions の再利用ワークフロー
`crates-release.yml` を呼ぶ形で公開する（Fandhe-AI/actions#412。それまではイシュー #373 で
実ファイル化した `v*` タグ push 起動の verify → dry-run → `cargo publish --workspace` の
3 段構成だった。0.6.1 までの公開はこの旧構成で行った）。共通ワークフローの設計は
[Fandhe-AI/actions の `docs/crates-release.md`](https://github.com/Fandhe-AI/actions/blob/main/docs/crates-release.md)、
使い方は同リポジトリの `crates-release/README.md` を正とする。

- **構成**: 呼び出し側の `verify`（fmt / clippy / test / dep-audit。ci.yml と重なるが、
  dispatch したコミットの CI が緑である保証が無く、`cargo audit` の結果は公開時点で変わるため
  公開の前提として残す）が成功してから、共通ワークフローの `release / package`（入力の検証・
  `expected_sha` の照合・対象と依存順の解決・`.crate` の sha256 の確定）→
  `release / build (ubuntu-latest)`（検証ビルド）・`release / verify`（版の一致・既公開の確認・
  `cargo package --list`・`cargo publish --dry-run --locked`）→ `release / publish` の順に動く。
  `publish` は `mode: publish` のときだけ動く
- **起動**: `workflow_dispatch` だけ。`v*` タグを push しても公開は起動しない（2026-12-06 に
  タグ push 起動を廃止）。入力は `crate`（`all` のみ。lockstep のため個別指定は持たない）・
  `version`・`mode`（既定 `dry-run-only`）・`expected_sha`（承認したコミットの 40 桁 SHA）
- **対象と順序**: workspace の公開可能なメンバー 15 クレート（`publish = false` の
  `axum-ref`・`ws-load-client` を除く全部）。依存順（`fandhe-backend-http` → plugin 9 種 →
  `fandhe-backend-routes` → `fandhe-backend-core` → `fandhe-backend-plugin-csrf` →
  `fandhe-backend-plugin-jwt` → `fandhe-backend-plugin-hub-wiring`）に 1 件ずつ公開し、
  公開のたびに crates.io の index の `cksum` を照合する。公開済みで `cksum` が一致する
  クレートは飛ばし、一致しなければ公開せずに失敗する
- **認証**: [Trusted Publishing（OIDC）](https://crates.io/docs/trusted-publishing)
  （`auth: oidc`）。公開対象 15 クレートすべてに、所有者が crates.io で Owner `Fandhe-AI`・
  Repository `fandhe-backend`・Workflow `release.yml`・Environment `crates-io-release` を登録済み
  （2026-12-07、Fandhe-AI/actions#420。登録の手順と確かめ方は同リポジトリの
  `docs/crates-release.md` §12）。呼ばれる側の publish ジョブが `rust-lang/crates-io-auth-action` で
  30 分有効のトークンを得て、公開ステップにだけ渡す。API トークン（secret）は渡さない。
  Trusted Publishing では crates.io にまだ無いクレートを公開できないため、新規クレートの初回公開は
  下の「新規クレートの初回公開」の手順で行う。0.6.1 までの公開は API トークン（`auth: token`、
  org シークレット `CARGO_REGISTRY_TOKEN`）で行った
- **owner の照合**: 共通ワークフローは認証より前に、対象クレートの crates.io の owner 全員が
  `crates-io-owners` に含まれることを確かめる（`auth: oidc` では必須の入力。空なら dry-run でも
  `release / precheck` で失敗する）。第三者が先に取った名前のクレートへ公開してしまうことを防ぐ
- **承認**: `publish` ジョブは GitHub Environments `crates-io-release`（required
  reviewers: team `release-approvers`、deployment branch policy: `main` ブランチのみ）
  による人間承認を必須とし、AI や CI による自動 publish は行わない（[[feature-modification]] の
  自動マージ禁止と同一原則）。`mode: publish` は `expected_sha` が実行コミットと一致しなければ
  全ジョブの入力検証で止まる
- **CI 規約準拠**（[[ci]]）: `runs-on` は GitHub ホステッド・`permissions` はトップレベル `{}`、
  `verify` は `contents: read` だけ、呼び出しジョブ（`release`）は `contents: read` と
  `id-token: write` だけ（呼び出しジョブの権限が呼ばれる側の publish ジョブの権限になり、
  `id-token: write` は OIDC のトークン交換に要る）・fork PR からのトリガ不可・publish の途中キャンセルによる部分公開を防ぐため
  `concurrency` は `cancel-in-progress: false`。共通ワークフローは `@latest` で参照する
  （`AGENTS.md`「Fandhe-AI/actions の参照方式（@latest）」。2026-12-11 に SHA 固定の例外を撤回）
- **時間の予算**: publish ジョブの上限は 360 分（入力の上限）。共通ワークフローの式
  （設計 §6.5）では 15 件の最悪値は約 444 分で収まらないため、各件の公開の直前に残り時間を
  確かめ、足りなければ公開を始めずに止まる。その場合は下の手順 5 で再開する。加えて OIDC の
  トークンは 30 分で切れるため、呼ばれる側は認証から 1110 秒（約 18 分半）を過ぎると次の
  `cargo publish` を始めずに止まる（同設計 §6.5）。15 件が 1 回の認証で収まらなければ、同じく
  手順 5 で再開する（再開のたびに認証し直す）

### 公開の手順

1. 7 節の手順で版をバンプした PR を main にマージする。ルートの `Cargo.lock` もコミット対象なので、
   バンプでは `cargo update --workspace` で内部クレートの版を lock に反映してコミットする
   （古いままだと `--locked` で動く共通ワークフローの各ジョブが失敗する）
2. 承認するコミット（main の先端）の SHA を控える:

   ```bash
   gh api repos/Fandhe-AI/fandhe-backend/commits/main --jq .sha
   ```

3. dry-run で検査を通す（公開はしない。environment の承認も要らない）:

   ```bash
   gh workflow run release.yml -R Fandhe-AI/fandhe-backend --ref main \
     -f crate=all -f version=<版> -f mode=dry-run-only -f expected_sha=<2 の SHA>
   ```

   `verify`・`release / package`・`release / build (ubuntu-latest)`・`release / verify`・
   `release / precheck` が success で、`release / publish` が skipped になることを確かめる
4. 同じ SHA で公開する。`release / publish` が environment `crates-io-release` の承認待ちに
   なるので、`release-approvers` が承認する:

   ```bash
   gh workflow run release.yml -R Fandhe-AI/fandhe-backend --ref main \
     -f crate=all -f version=<版> -f mode=publish -f expected_sha=<2 の SHA>
   ```

   2 の後に main が進んでいれば `expected_sha` の照合で止まる。その場合は 2 からやり直す。
   公開対象に crates.io にまだ無いクレートがあれば、下の「新規クレートの初回公開」に従う。
   共通ワークフロー経由の Trusted Publishing の照合は、0.7.0 の公開（7.10 節）で実機で通ることを確かめた。
   照合が通らなければ `release / publish` の認証ステップ（`crates-io-auth-action`）で止まり、
   アップロードは起きない。その場合は crates.io の登録値（上の「認証」）と environment 名を確かめる
5. 失敗・時間切れで止まったら、同じ run の「Re-run failed jobs」で再開する（公開済みで
   `cksum` が一致するクレートは飛ばす）。公開済みの版の `cksum` が一致しないと報告されたら
   再実行せず、所有者が yank の要否を判断する。Re-run failed jobs は呼び出し側の `verify`
   （dep-audit を含む）を再実行しないので、再開までに時間が空いたときは、先に同じ
   `expected_sha` で `mode=dry-run-only` を起動して `verify` を通し直してから再開する
6. 公開後は 8 節のチェックリストに従い、`standalone-crates-io.yml` を `workflow_dispatch` で
   再実行する

### 新規クレートの初回公開

crates.io は Trusted Publishing のトークンでの新しいクレートの作成を拒否し（「Trusted Publishing
tokens do not support creating new crates. Publish the crate manually, first」。アップロードは
起きない）、Trusted Publishing は crates.io に既にあるクレートにしか登録できない。`release.yml` は
`auth: oidc` だけで API トークンを受け取らないので、公開対象に新規クレート（新設したクレート・
`publish = false` を外したクレート）を含む版では、そのクレートだけを所有者が API トークンで
ローカルから公開し、その後に Trusted Publishing を登録する。`release.yml` にトークンの経路は
残さない（fandhe-frontend と同じ判断。org シークレット `CARGO_REGISTRY_TOKEN` は
Fandhe-AI/actions#422 で削除する）。

lockstep のため新規クレートは同じ版の内部クレートに依存し、それらが crates.io にあるまで
公開できない。共通ワークフローは依存順に 1 件ずつ公開し、最初の失敗で止まり、再開時は公開済みで
`cksum` が一致するクレートを飛ばす。これを使って次の順で行う（この手順は 2026-12-07 時点で未実施）。

1. 2 節の名前の確認・4 節の区分表の更新を済ませ、上の「公開の手順」の 1〜3 を行う。dry-run-only は
   認証を通らないので、新規クレートを含んでも通る。`release / package` のログの
   `crates-release-sha256 <クレート> <版> <sha256>` の行から、新規クレートの sha256 を控える
2. 同じ SHA で上の手順 4 を行う。依存順で新規クレートより前のクレートは公開され、新規クレートの
   `cargo publish` は crates.io に拒否されて、事後照合が「could not confirm that the crate was
   published」で止まる（新規クレートより後は公開されない）。`https://crates.io/api/v1/crates/<新規クレート>`
   が 404 のままであることを確かめる。
   - 起動の直前と environment の承認の直前にも、同じ URL が 404 であることを確かめる。404 でなければ
     起動・承認しない。第三者が名前を取り、そのクレートに本リポジトリの値で Trusted Publishing を
     登録していると（crates.io は登録にリポジトリ側の同意を求めない）、OIDC のトークンがそのクレートにも
     効き、run は止まらずに本リポジトリの `.crate` をそのクレートへ公開して後続まで進む。確認は
     この間隔を分単位に縮めるだけで、なくしはしない
   - run が新規クレートで止まらずに「published and verified」と出したら、直ちに run を cancel し、
     `https://crates.io/api/v1/crates/<新規クレート>/owners` で owner を確かめて、所有者が
     yank の要否を判断する
3. 所有者がローカルで新規クレートだけを公開する。手順 1 の SHA を新しい作業ツリー
   （`git worktree add --detach`）へ checkout し、`git status --porcelain --ignored` が空で、
   ツールチェーンが手順 1 の run の `release / package` と同じ版の stable であることを確かめる
   （版が違うと sha256 が変わり得る）。`CARGO_TARGET_DIR` を作業ツリーの外にして
   `cargo package -p <新規クレート> --locked --no-verify` を実行し、できた `.crate` の sha256 が
   手順 1 で控えた値と一致するときだけ、同じ `CARGO_TARGET_DIR` で
   `cargo publish -p <新規クレート> --locked --no-verify --registry crates-io` を実行する
   （一致しないまま公開すると、手順 5 の再開が `cksum` の不一致で止まる）。トークンは次のとおり扱う
   - 所有者本人の crates.io API トークンで、endpoint scope は `publish-new`、crate scope は
     新規クレートの名前だけにする。有効期限は選べる最短（画面の日付指定で翌日）にし、公開の直後に
     crates.io の API Tokens の画面で revoke する
   - サブシェルの中で `set +x` の後に `read -s` で受け、空でないことを確かめ、`export` せず、
     その 1 回の `cargo publish` の環境にだけ渡す。ファイル・シェル履歴・ログに残さない
   - 同じサブシェルで `CARGO_REGISTRY_CREDENTIAL_PROVIDER`・
     `CARGO_REGISTRY_GLOBAL_CREDENTIAL_PROVIDERS`・`CARGO_REGISTRIES_CRATES_IO_CREDENTIAL_PROVIDER` を
     `cargo:token` に、`CARGO_HTTP_SSL_VERIFY` を `true` にしてから cargo を動かす。
     所有者の設定の credential provider が `cargo:token` を含まないと、渡したトークンではなく
     `cargo login` などで保存済みの別のトークンで公開され得るため
   - `--no-verify` を付ける（検証ビルドは CI の `release / build` が同じ SHA で済ませている。
     付けないと依存の `build.rs`・proc-macro がトークンのある環境で動く）
   - 所有者の `~/.cargo/config.toml` と環境変数（`RUSTC_WRAPPER`・credential provider・
     プロキシ・`CARGO_REGISTRY_*` など）が公開に作用しないことを確かめる。確かめる項目と
     コマンドの例は fandhe-frontend の
     [`docs/ci/version-bump-publish-order-gap.md`](https://github.com/Fandhe-AI/fandhe-frontend/blob/main/docs/ci/version-bump-publish-order-gap.md)
     11 節 C の手順 4 を参照する（同節は 1 クレートずつ公開するリポジトリ向けで、run のジョブ名の
     照合などはそのままでは使えない）
4. crates.io で新規クレートに Trusted Publishing を登録する（上の「認証」の値。手順と確かめ方は
   Fandhe-AI/actions の `docs/crates-release.md` §12.3・§12.4）。3 節の team owner の追加も行う
5. 手順 2 の run を「Re-run failed jobs」で再開し、`release-approvers` が承認する。新規クレートは
   公開済みで `cksum` が一致するので飛ばされ、残りが OIDC で公開される。新規クレートが 2 件以上
   あれば、次の新規クレートで同じく止まるので、手順 3〜5 を繰り返す

## 7. バージョニング

- [SemVer](https://semver.org/) に従う
- `0.x` 系では Cargo の慣例に従い minor バージョンアップで breaking change を許容する
- workspace 内クレートは lockstep（一括バージョン更新）方針とする。個別クレートごとに
  バージョンを分離すると、`fandhe-backend-http` → `fandhe-backend-routes` → `fandhe-backend-core` の依存順
  publish 時にバージョン整合の管理コストが増えるため

### 7.1 v0.2.0 リリース（イシュー #437、2026-08-01 publish 完了）

v0.1.0 公開（2026-07-21）後に breaking change が 2 件 main に入ったため、7 節の
lockstep 方針に従い公開対象 13 クレートを 0.2.0 へ一括バンプした。

- **BREAKING CHANGES**（詳細・移行手順は `CHANGELOG.md` 参照）:
  1. `fandhe-backend-core`: `GateOutcome::Reject` が `{ status, body }` から
     検証済み `Response` を運ぶ `{ response: Response }` へ変更（イシュー #424、PR #431）
  2. `fandhe-backend-plugin-static`: `StaticConfigError`（非 `#[non_exhaustive]`）へ
     `InvalidMimeMapping` バリアントを追加（イシュー #423、PR #430）
- **本イシューで実施した機械作業**: 公開対象 13 クレート + workspace 内 path 依存の
  `version` 併記（`crates/core` 等）+ `templates/app`・`examples/with-*` の依存
  `version` 併記を 0.2.0 へバンプ、`crates/plugin-openapi/openapi.json` の
  `info.version` 再生成、`CHANGELOG.md` 新設、6 節の検証を PASS させたうえでの PR 作成
- **実 publish（Phase B）は 2026-08-01 に完了**。`v0.2.0` タグ push により
  `release.yml` の verify → dry-run → GitHub Environments `crates-io-release` の
  承認を経て `cargo publish --workspace` が実行され、公開対象 13 クレートすべての
  0.2.0 が crates.io インデックスへ反映されたことを確認済み。あわせて本ドキュメント・
  README・`docs/guide/getting-started.md`・`site/index.md`・`CHANGELOG.md` の
  「v0.2.0 準備中」表現を「公開済み（2026-08-01）」へ切り替えた
- タグ push 初回のリリース CI は verify ジョブの checkout（`submodules: recursive`）が
  private の `fandhe-backend-spec` submodule を取得できず失敗した。verify は
  spec 本文を参照しないため submodule 非取得へ修正（PR #453）し、タグを付け直して
  成功した
- `standalone-crates-io.yml`（`scripts/standalone-crates-io-check.sh`）は
  crates.io 公開版のみで templates/examples を検証する性質上、v0.2.0 publish
  完了までは構造的に FAIL する（required check 対象外のためマージは阻害しない）。
  publish 完了後に `workflow_dispatch` で再実行し PASS を確認する（実施済み、
  結果は 8 節チェックリスト参照）

### 7.2 version 一元管理への移行（イシュー #452）

v0.2.0 バンプ（7.1 節）は公開対象 13 クレート + workspace 内 path 依存の
`version` 併記を各クレートの Cargo.toml に分散したまま個別に書き換えており、
書き換え箇所が多く漏れリスクが高かった。lockstep 方針（本節冒頭）を続ける前提で、
root `Cargo.toml` の `[workspace.package] version` + `[workspace.dependencies]`
（内部 13 クレートを `path` + `version` で定義）へ集約し、各クレートは
`version.workspace = true` + `{ workspace = true }`（optional なものは
`{ workspace = true, optional = true }`）でこれを継承する形へ統一した。

- 対象は workspace メンバー 16 クレート全部（公開対象 13 + 恒久非公開 3
  `axum-ref`・`docs-site`・`ws-load-client`）。恒久非公開 3 クレートも
  `publish = false` のまま 0.2.0 へ追随させ、二重管理を残さない
- `crates/ws-load-client/Cargo.toml` は上記恒久非公開 3 クレートの 1 つで、
  本移行に伴い `version` 併記行を `version.workspace = true` へ変更した
  （拡張点閉包判定の E 分類対象。閉じない理由: WebSocket 負荷試験専用の
  非公開バイナリクレートの Cargo.toml メタデータ変更であり、`crates/plugin-*`
  の拡張点契約にもコアの拡張点実装にも影響しない。`extension-closure-check.sh`
  の分類規則 A〜D が `crates/ws-load-client/**` を走査対象に含めていないことに
  起因する機械的な E 判定で、`crates/axum-ref/Cargo.toml`・
  `crates/docs-site/Cargo.toml` と同一の運用上のギャップ）
- `crates/http/fuzz` は root workspace から `exclude` された独立 workspace
  のため workspace inheritance を使えず、`version = "0.0.0"` のまま対象外
- `crates/plugin-hub-wiring` の dev-dependency `fandhe-backend-routes = { path
  = "../routes" }`（version なし）は意図的に `[workspace.dependencies]` へ
  含めず現状維持した。`workspace = true` 化すると version が付き、publish
  時に strip されていた dev 専用依存が公開版 Cargo.toml の内容を変えて
  しまうため（公開成果物の完全性維持を優先した安全側の判断）
- **次回バンプの手順**（ルートの `Cargo.lock` の追随は 6 節の公開の手順 1）: root `Cargo.toml` の `[workspace.package] version` 1 行
  + `[workspace.dependencies]` の内部 13 クレートの `version` 値（計 14 箇所。
  版付きで参照されない `plugin-csrf`・`plugin-hub-wiring` は表に無い）を
  書き換える。加えて standalone workspace の `templates/app`・`examples/with-*`
  （workspace inheritance の対象外）の依存 `version` 併記、
  `examples/README.md`「構成の流儀」の `version` の記載
  （`bash scripts/standalone-crates-io-check.sh --versions-only` で `templates/*`・
  `examples/*` の `Cargo.toml` の版が揃い、記載と一致することを確かめる。CI の `unsafe-triage` ジョブも同じ検査を行う）、
  `crates/plugin-openapi/openapi.json` の再生成、`CHANGELOG.md` は従来どおり
  個別に更新する（7.1 節の手順から変わらない）。加えて
  `benches/microbench/Cargo.lock`（コミット対象、イシュー #615）は内部クレート
  （`fandhe-backend-http` / `fandhe-backend-routes`）の版を固定しているため、
  `cargo update --manifest-path benches/microbench/Cargo.toml
  -p fandhe-backend-http -p fandhe-backend-routes` で追随させる（怠ると
  ci.yml の `microbench` と `dep-audit` の `--locked` 実行が stale lock で FAIL する。
  v0.4.0 バンプ時に実測）。同じ理由で、内部クレートの版を持つ
  `benches/linger-probe`・`benches/refs`・`benches/reject`・`benches/spikes/per-core` の `Cargo.lock` も追随させる。
  差分 fuzz の `crates/http/fuzz/Cargo.lock` も、`cargo +<scripts/fuzz.sh の PINNED_NIGHTLY> update --workspace
  --manifest-path crates/http/fuzz/Cargo.toml` で追随させる（怠ると `fuzz-smoke` と `dep-audit` が失敗する。`fuzzing.md`「Cargo.lock の扱い」）。
  漏れは `git ls-files | grep 'Cargo.lock$' | xargs grep -A1 -E 'name = "(fandhe-backend|axum-ref|ws-load-client)'` で確かめる
  （恒久非公開の `axum-ref`・`ws-load-client` も同じ版を持つ。fuzz クレート自身の `fandhe-backend-http-fuzz` は `0.0.0` のままで正しい）
- `[workspace.dependencies]` の `version` は `workspace.package.version` を
  参照できない Cargo の仕様上、`[workspace.package] version` と別に保守する
  必要があるが、変更が root `Cargo.toml` 1 ファイルに閉じる点は達成している

### 7.3 v0.3.0 リリース（イシュー #506、2026-08-05 publish 完了）

v0.2.0 公開（2026-08-01）後に breaking change が 2 件 main に入ったため、7 節の
lockstep 方針に従い公開対象 13 クレートを 0.3.0 へ一括バンプした。

- **実 publish（Phase B）は 2026-08-05 に完了**。`v0.3.0` タグ push により
  `release.yml` の verify → dry-run → GitHub Environments `crates-io-release` の
  承認を経て `cargo publish --workspace` が実行され、公開対象 13 クレートすべての
  0.3.0 が crates.io インデックスへ反映されたことを確認済み（release run 31012481870。
  あわせて本ドキュメント・`CHANGELOG.md` の「publish は準備中」表現を「公開済み
  （2026-08-05）」へ切り替えた）。

- **BREAKING CHANGES**（詳細・移行手順は `CHANGELOG.md` 参照）:
  1. `fandhe-backend-core`: `RequestGate::check` へ `ctx: &GateContext` 引数を追加
     （イシュー #486、PR #487）
  2. `fandhe-backend-plugin-websocket`: `handle_upgrade` へキャンセル `Future`
     引数（第 5 引数）を追加（イシュー #492、設計 #490）
- **実施した機械作業**: 7.2 節の一元管理手順に従い、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 13 クレート
  `version` 値（計 14 箇所）を 0.3.0 へ書き換え。加えて standalone workspace
  （`templates/app`・`examples/with-*` 4 件）の依存 `version` 併記、
  `crates/plugin-openapi/openapi.json` / `openapi.yaml` の `info.version` 再生成
  （`scripts/openapi-two-stage.sh --update`）、`CHANGELOG.md` の `[Unreleased]` →
  `[0.3.0] - 2026-08-05` 改題を実施した（`crates/plugin-webrtc/tests-e2e` は
  `crates/http/fuzz` と同じ root workspace exclude の独立 workspace で
  `version = "0.0.0"`・path 依存に version 併記なしのため対象外）
- `standalone-crates-io.yml`（`scripts/standalone-crates-io-check.sh`）は
  crates.io 公開版のみで templates/examples を検証する性質上、v0.3.0 publish
  完了までは構造的に FAIL する（required check 対象外のためマージは阻害しない。
  v0.2.0 時（7.1 節）と同一のニワトリ卵問題であり、`.standalone-crates-io-skip`
  マーカーは全件 SKIP を fail-closed で拒否する設計のため追加しない）。
  publish 完了後に `workflow_dispatch` で再実行し PASS を確認（実施済み、success）

### 7.4 v0.4.0 リリース（2026-08-13 publish 完了）

v0.3.0 公開（2026-08-05）後に breaking change が 1 件 main に入ったため、7 節の
lockstep 方針に従い公開対象 13 クレートを 0.4.0 へ一括バンプした
（ユーザー指示 2026-08-13。将来の v1.0.0 昇格に先立ち、未リリースの
breaking change を 0.x 系で一度安定させる位置づけ）。

- **実 publish（Phase B）は 2026-08-13 に完了**。`v0.4.0` タグ push により
  `release.yml` の verify → dry-run → GitHub Environments `crates-io-release` の
  承認を経て `cargo publish --workspace` が実行され、公開対象 13 クレートすべての
  0.4.0 が crates.io インデックスへ反映されたことを確認済み（release run
  31681376502。あわせて本ドキュメント・`CHANGELOG.md`・README・
  `docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の「準備中」・
  v0.3.0 表現を「公開済み（2026-08-13）」・v0.4.0 へ切り替えた）。

- **BREAKING CHANGES**（詳細・移行手順は `CHANGELOG.md` 参照）:
  1. `fandhe-backend-http`: `RequestHead` の `method` / `target` フィールドを
     非公開化し、`method()` / `target()` アクセサ（`&str` 返却）経由の取得へ
     変更（イシュー #591、性能改善ツリー #579 Phase 3。設計は
     `docs/design/zero-copy-request-head.md`）
- **実施した機械作業**: 7.2 節の一元管理手順に従い、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 13 クレート
  `version` 値（計 14 箇所）を 0.4.0 へ書き換え。加えて standalone workspace
  （`templates/app`・`examples/with-*` 4 件）の依存 `version` 併記、
  `crates/plugin-openapi/openapi.json` / `openapi.yaml` の `info.version` 再生成
  （`scripts/openapi-two-stage.sh --update`）、`CHANGELOG.md` の `[Unreleased]` →
  `[0.4.0] - 2026-08-13` 改題を実施した。`benches/microbench/Cargo.lock` の
  内部クレート版追随（7.2 節に追記）は初回 CI の `microbench` ジョブ FAIL
  （stale lock × `--locked`）で発覚し追加対応した
- `standalone-crates-io.yml` は v0.4.0 publish 完了までは構造的に FAIL する
  （v0.2.0（7.1 節）・v0.3.0（7.3 節）と同一のニワトリ卵問題、required check
  対象外のためマージは阻害しない）。publish 完了後に `workflow_dispatch` で
  再実行し PASS を確認する

### 7.5 v0.4.1 リリース（2026-09-26 publish 完了）

v0.4.0 公開（2026-08-13）後に main へ入った変更は breaking change を含まず、
`fandhe-backend-plugin-websocket` への後方互換な API 追加（#670・#671・#675・
#676）と `fandhe-backend-plugin-static` のセキュリティ修正（#680）のみだった
ため、7 節の lockstep 方針に従い公開対象 13 クレートを 0.4.1（パッチ）へ
一括バンプする（ユーザー判断 2026-09-26。互換性を壊さない API 追加・修正の
みであるため、Cargo の 0.x 系規則ではマイナー相当の変更も含めてパッチ扱いに
できる。ただし本リポジトリの lockstep 運用は 7 節の方針どおり 13 クレート
一斉更新を維持し、クレート単位でのバージョン差異は設けない）。

- **実 publish（Phase B）は 2026-09-26 に完了**。`v0.4.1` タグ push により
  `release.yml`（run 36232494978）の verify → dry-run → GitHub Environments
  `crates-io-release` の承認を経て `cargo publish --workspace` が実行され、公開
  対象 13 クレートすべての 0.4.1 が crates.io インデックスへ反映されたことを
  crates.io API で確認済み（あわせて本ドキュメント・`CHANGELOG.md`・README・
  `docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の v0.4.0 表現を
  「公開済み（2026-09-26）」・v0.4.1 へ切り替えた）。
- **Added**（`fandhe-backend-plugin-websocket`）: サーバー起点で任意タイミングに
  push できる送信ハンドル `WsSender`（イシュー #670、PR #682）、
  `WsMessageHandler::on_open`（既定 no-op）+ `WsOpenContext` による `WsSender`
  の受け渡し（イシュー #671、PR #684）、`WebSocketConfig::with_path_pattern` +
  `pattern::PathPattern` による `{name}` パスパラメータ付きパターン登録
  （イシュー #675、PR #683）、`WsOpenContext::param` / `params` による抽出
  パラメータの受け渡し（イシュー #676、PR #687）。`tokio` feature へ `sync`
  （bounded mpsc 用）を追加したが新規クレート増分はない
- **Security / Fixed**（`fandhe-backend-plugin-static`）: URL セグメントの字句
  検証で `:` を含むセグメントを拒否（Windows ドライブプレフィックス・NTFS ADS
  対策）し、`canonicalize` 後の実パスを再検証する `resolved_path_is_safe`
  （8.3 短縮ファイル名エイリアスによるドットファイル保護バイパス対策）を追加
  （イシュー #680、PR #689）
- **BREAKING CHANGE はない**（公開 API の追加のみ）。詳細・移行手順は不要である
  旨も含め `CHANGELOG.md` 参照
- **実施した機械作業**: 7.2 節の一元管理手順に従い、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 13 クレート
  `version` 値（計 14 箇所）を 0.4.1 へ書き換え。加えて standalone workspace
  （`templates/app`・`examples/with-*` 4 件）の依存 `version` 併記、
  `crates/plugin-openapi/openapi.json` / `openapi.yaml` の `info.version` 再生成
  （`scripts/openapi-two-stage.sh --update`）、`benches/microbench/Cargo.lock`
  の内部クレート版追随（`cargo update --manifest-path
  benches/microbench/Cargo.toml -p fandhe-backend-http -p
  fandhe-backend-routes`）、`CHANGELOG.md` の `[0.4.1] - 2026-09-26` 節追加を
  実施した
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行
  公開版表記は、v0.4.0（7.4 節）・v0.3.0（7.3 節）と同じ慣例に従い、Phase B
  publish 完了（2026-09-26）を受けて「公開済み（2026-09-26）」・v0.4.1 へ
  追随済み
- `standalone-crates-io.yml` は v0.4.1 publish 完了までは構造的に FAIL する
  （v0.2.0〜v0.4.0（7.1・7.3・7.4 節）と同一のニワトリ卵問題、required check
  対象外のためマージは阻害しない）。publish 完了後に `workflow_dispatch` で
  再実行し、PASS を確認した（2026-09-26、success。run 36233416660）

### 7.6 v0.4.2 リリース（2026-09-28 publish 完了）

v0.4.1 公開（2026-09-26）後に main へ入った変更は breaking change を含まず、
`fandhe-backend-core`・`fandhe-backend-routes`・`fandhe-backend-plugin-websocket`
への後方互換な API 追加と `fandhe-backend-plugin-websocket` の不具合修正のみ
だったため、7 節の lockstep 方針に従い公開対象 13 クレートを 0.4.2（パッチ）へ
一括バンプする（ユーザー判断 2026-09-28。バージョン方針の検討は
`docs/design/ws-connection-context-and-close.md` 7 節。7.5 節と同じく Cargo の
0.x 系規則で非破壊の追加・修正をパッチ扱いとし、13 クレート一斉更新を維持する）。

- **実 publish（Phase B）は 2026-09-28 に完了**。`v0.4.2` タグ push により
  `release.yml`（run 36455715959）の verify → dry-run → GitHub Environments
  `crates-io-release` の承認を経て `cargo publish --workspace` が実行され、公開
  対象 13 クレートすべての 0.4.2 が crates.io インデックスへ反映されたことを
  crates.io API で確認済み（あわせて本ドキュメント・`CHANGELOG.md`・README・
  `docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の v0.4.1 表現を
  「公開済み（2026-09-28）」・v0.4.2 へ切り替えた）。
- **Added**（`fandhe-backend-core`）: 実行時診断を差し替え可能にする
  `Diagnostics` / `DiagnosticEvent` / `StderrDiagnostics` と
  `Server::diagnostics`（イシュー #720、PR #748。既定は従来の `eprintln!` と
  完全互換）、`Middleware::on_response_with_status`（イシュー #721、PR #747）、
  WebSocket の Upgrade 委譲経路への実 peer address 受け渡し（イシュー #728、
  PR #741）
- **Added**（`fandhe-backend-routes`）: 複数の `Router` を合成する
  `Router::merge`（重複登録は `RouterMergeError` でフェイルクローズに検出、
  イシュー #722、PR #746）
- **Added**（`fandhe-backend-plugin-websocket`）: 接続 ID・接続コンテキスト
  （`WsConnId` / `WsConnContext` / `on_message_with_ctx`、イシュー #704、
  PR #725）、終了理由 `CloseReason` / `FailureKind`（イシュー #726、PR #731）、
  切断通知 `on_close`（イシュー #729、PR #732）、`WsSender::closed` /
  `is_closed`（イシュー #727、PR #730）、`WsSender::close` / `WsCloseError`
  （イシュー #710、PR #736）、`with_outbound_capacity` / `WsSender::try_send`
  （イシュー #709、PR #737）、Ping keepalive `with_ping_interval`（イシュー
  #713、PR #738）、`handle_upgrade_with_peer_addr` / `WsOpenContext::peer_addr`
  （イシュー #728、PR #741）、接続コンテキストの `Host` / `Origin` /
  `User-Agent` / query（イシュー #717、PR #742）、ハンドシェイク受理判定フック
  `with_handshake_check`（イシュー #716、PR #743）、型エイリアス `BoxFuture`
  の公開（イシュー #723、PR #745）。新規外部依存の追加はない（dev-dependency
  の `tokio` へ `test-util` feature を追加したのみ）
- **Fixed**（`fandhe-backend-plugin-websocket`）: ハンドラ実行中の `WsSender::send`
  によるデッドロック（イシュー #706、PR #733）、`WsOutcome::Close` 前の送信
  キュー flush（イシュー #711、PR #735）、ハンドラ `Err` 時の送信キュー排出と
  受信側解放後の `send` / `close` の扱い（イシュー #710、PR #736）、受信上限
  超過時の Close 1009 送出（イシュー #719、PR #744）
- **BREAKING CHANGE はない**。`cargo semver-checks --all-features`（baseline
  v0.4.1）で破壊的変更なしを確認した（ユーザー確認済み 2026-09-28）。唯一の
  検出 `trait_newly_sealed`（`fandhe-backend-plugin-websocket`）は、`BoxFuture`
  を `futures_util::future::BoxFuture` から同一型の独自エイリアスへ置き換えた
  ことによるツールの偽陽性で、外部クレートから旧・新どちらの書き方でも
  `WsMessageHandler` を実装できることをコンパイルで実証済みである
- **型は非破壊だが挙動が変わる点**: `WsSender::send` / `WsSender::close` は、
  セッションが送信キューの受信側を解放した後（ハンドラ `Err`・
  `WsOutcome::Close`・cancel・idle timeout・クライアント Close・EOF・送受信
  エラーの各終了経路）に `Ok` を返して値を黙って捨てることがなくなり、`Err` を
  返す（`CHANGELOG.md` `[0.4.2]` の Fixed（イシュー #710・#711）に記載済み）。
  あわせて grace 超過強制クローズ時の診断通知が強制クローズ完了後に行われる
  順序変更（イシュー #720）も `CHANGELOG.md` に記載している
- **実施した機械作業**: 7.2 節の一元管理手順に従い、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 13 クレート
  `version` 値（計 14 箇所）を 0.4.2 へ書き換え。加えて standalone workspace
  （`templates/app`・`examples/with-*` 4 件）の依存 `version` 併記、
  `crates/plugin-openapi/openapi.json` / `openapi.yaml` の `info.version` 再生成
  （`scripts/openapi-two-stage.sh --update`）、`benches/microbench/Cargo.lock`
  の内部クレート版追随（`cargo update --manifest-path
  benches/microbench/Cargo.toml -p fandhe-backend-http -p
  fandhe-backend-routes`）、`CHANGELOG.md` の `[Unreleased]` 節の内容を
  `[0.4.2] - 2026-09-28` 節へ移し、空の `[Unreleased]` を残す作業を実施した
  （未記載だったイシュー #711・#723 の 2 件を同時に追記）
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行
  公開版表記は、v0.4.1（7.5 節）・v0.4.0（7.4 節）と同じ慣例に従い、Phase B
  publish 完了（2026-09-28）を受けて「公開済み（2026-09-28）」・v0.4.2 へ
  追随済み
- `standalone-crates-io.yml` は v0.4.2 publish 完了までは構造的に FAIL する
  （v0.2.0〜v0.4.1（7.1・7.3〜7.5 節）と同一のニワトリ卵問題、required check
  対象外のためマージは阻害しない）。publish 完了後に `workflow_dispatch` で
  再実行し、PASS を確認した（2026-09-28、success。run 36457798408）

### 7.7 v0.5.0 リリース（2026-10-16 publish 完了）

v0.4.2 公開（2026-09-28）後に main へ入った変更は breaking change を含むため、
7 節の Cargo の 0.x 系規則（minor で breaking change を許容）に従い、公開対象
15 クレートを 0.5.0 へ一括バンプする。`fandhe-backend-plugin-jwt`（REQ-16、
イシュー #811〜#822）と `fandhe-backend-plugin-csrf`（REQ-17、イシュー #825〜#832）は
この版で初公開する（lockstep 対象が 13 クレートから 15 クレートへ増える）。

- **実 publish（Phase B）は 2026-10-16 に完了**。`v0.5.0` タグ push により
  `release.yml`（run 38904246045）の verify → dry-run → GitHub Environments
  `crates-io-release` の承認を経て `cargo publish --workspace` が実行され、公開
  対象 15 クレートすべての 0.5.0 が crates.io インデックスへ反映されたことを
  crates.io API で確認済み（あわせて本ドキュメント・`CHANGELOG.md`・README・
  `docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の v0.4.2 表現を
  「公開済み（2026-10-16）」・v0.5.0 へ切り替えた）。

- **BREAKING CHANGE**（`fandhe-backend-http`）: `SetCookie` の cookie 接頭辞
  （`__Host-` / `__Secure-`）の構築時検証と `CookieError` の `#[non_exhaustive]` 化
  （イシュー #810、PR #835）
- **BREAKING CHANGE**（`fandhe-backend-plugin-hub-wiring`）: JWT 検証部を
  `fandhe-backend-plugin-jwt` へ移し、検証ポリシーを必須化（イシュー #820、PR #844。
  旧公開パスの互換層なし）
- **Added**: `fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` の新設、
  `fandhe-backend-http` の `SetCookie::session` 系（#827）・`Response::with_vary` /
  `with_no_store`（#829）・`FormError` の 413 / 400 対応と `parse_form_with_limit`
  （#831）・`SameOriginLocation` / `Response::see_other`（#828）
- **Changed**: `fandhe-backend-plugin-compression` / `fandhe-backend-plugin-cors` の
  `Vary` 付与を `Response::with_vary` へ移行（#830、公開 API 不変）
- 変更の全量と移行手順は `CHANGELOG.md` の `[0.5.0]` 節を正とする
- **実施した機械作業**: 7.6 節と同じ手順で、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 15 クレート
  `version` 値（計 16 箇所）、standalone workspace（`templates/app`・
  `examples/with-*` 4 件）の依存 `version` 併記、`crates/plugin-openapi/openapi.json` /
  `openapi.yaml` の `info.version` 再生成、`benches/microbench/Cargo.lock` の内部
  クレート版追随を行い、`CHANGELOG.md` の `[Unreleased]` 節の内容を
  `[0.5.0] - 2026-10-16` 節へ移して空の `[Unreleased]` を残した
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行公開版
  表記は、前例どおり Phase B の publish 完了（2026-10-16）を受けて v0.5.0 へ追随済み
- `standalone-crates-io.yml` は v0.5.0 publish 完了までは構造的に FAIL する
  （7.6 節と同一のニワトリ卵問題、required check 対象外のためマージは阻害しない）。
  publish 完了後に `workflow_dispatch` で再実行し、PASS を確認した（2026-10-16、
  success。run 38912599157、PASS 5 / SKIP 0 / FAIL 0）
- **team owner の追加は未実施**: 3 節の方針どおり新規 2 クレートへ team owner を
  追加する予定だったが、`<team>` の具体名が未確定のため実施していない。既存 13
  クレートも 2026-10-16 時点で owner は個人アカウント 1 件のみであり、team 名の
  確定後に 15 クレートまとめて `cargo owner --add` する

### 7.8 v0.6.0 リリース（2026-10-27 publish 完了）

v0.5.0 公開（2026-10-16）後に main へ入った変更は breaking change を含むため、
7 節の Cargo の 0.x 系規則（minor で breaking change を許容）に従い、公開対象
15 クレートを 0.6.0 へ一括バンプする（所有者判断、イシュー #929）。新設クレートは
なく、lockstep 対象は 7.7 節と同じ 15 クレートのまま変わらない。

- **実 publish（Phase B）は 2026-10-27 に完了**。`v0.6.0` タグ push により
  `release.yml`（run 40473625824）の verify → dry-run → GitHub Environments
  `crates-io-release` の承認を経て `cargo publish --workspace` が実行され、公開
  対象 15 クレートすべての 0.6.0 が crates.io インデックスへ反映されたことを
  crates.io API で確認済み（あわせて本ドキュメント・`CHANGELOG.md`・README・
  `docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の v0.5.0 表現を
  「公開済み（2026-10-27）」・v0.6.0 へ切り替えた）。

- **BREAKING CHANGE**（`fandhe-backend-core`）: `RequestGate::check` に第 3 引数
  `extensions: &mut RequestExtensions` を追加（イシュー #924、PR #925。必須メソッドの
  引数追加のため非推奨期間なし）。workspace 内の `CsrfGate`（plugin-csrf）・
  `TenantGate`（plugin-hub-wiring）・`JwtGate`（plugin-jwt）はシグネチャの追随のみで
  挙動は変わらない
- **Added**: `fandhe-backend-http` の `RequestExtensions` と
  `RequestHead::extensions()` / `extensions_mut()`（#924）、
  `fandhe-backend-plugin-jwt` の opt-in feature `jwks-refresh`（JWKS の定期取得と
  未知 `kid` 契機の取り直し、イシュー #898、PR #910・#912〜#914・#917）・opt-in feature `dpop`
  （RFC 9449、イシュー #901〜#907、PR #920〜#923）・`GateVerified` / `JwtGate::verified`（#904）、
  `fandhe-backend-plugin-hub-wiring` の opt-in feature `dpop` と
  `TenantGateConfig::from_authenticator` / `TenantVerified`（#905、PR #926）、
  `fandhe-backend-plugin-webrtc` の `with_udp_bind_addrs`（#870）・
  `with_data_channel_send_buffer_limit`（#874）・
  `with_max_data_channels_per_connection`（#877）。Added の各項目は新規外部依存を伴わない
- **Changed**: `fandhe-backend-plugin-webrtc` の内部 `webrtc` を 0.17 系から 0.21 系へ
  移行（#870。公開 API とワイヤ契約は不変だが、既定の UDP バインドが IPv4 のみに
  狭まる）、データチャネルの送信バッファ上限の既定を無制限から 1 MiB へ（#874）、
  1 接続あたりのデータチャネル数の既定を無制限から 16 本へ（#877）。いずれも型は
  非破壊だが既定の挙動が変わる
- **Security**: `webrtc` 0.21 系への移行で RUSTSEC-2026-0387（`crypto-bigint`
  0.5.5）を解消（#870）
- 変更の全量と移行手順は `CHANGELOG.md` の `[0.6.0]` 節を正とする（BREAKING 項目は
  同節 Changed の先頭に置いている）
- **実施した機械作業**: 7.7 節と同じ手順で、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 15 クレート
  `version` 値（計 16 箇所）、standalone workspace（`templates/app`・
  `examples/with-*` 4 件）の依存 `version` 併記、`crates/plugin-openapi/openapi.json` /
  `openapi.yaml` の `info.version` 再生成（`scripts/openapi-two-stage.sh --update`）、
  `benches/microbench/Cargo.lock` の内部クレート版追随（`cargo update --manifest-path
  benches/microbench/Cargo.toml -p fandhe-backend-http -p fandhe-backend-routes`）を
  行い、`CHANGELOG.md` の `[Unreleased]` 節の内容を `[0.6.0] - 2026-10-27` 節へ移して
  空の `[Unreleased]` を残した
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行公開版
  表記は、前例どおり Phase B の publish 完了（2026-10-27）を受けて v0.6.0 へ追随済み
- `standalone-crates-io.yml` は v0.6.0 publish 完了までは構造的に FAIL する
  （7.6 節・7.7 節と同一のニワトリ卵問題、required check 対象外のためマージは
  阻害しない）。publish 完了後に `workflow_dispatch` で再実行し、PASS を確認した（2026-10-27、
  success。run 40480216015、PASS 5 / SKIP 0 / FAIL 0）
- **team owner の追加は未実施**: 3 節の方針どおり新規 2 クレートへ team owner を
  追加する予定だが、`<team>` の具体名が未確定のため 7.7 節と同じ理由で保留している

### 7.9 v0.6.1 リリース（2026-10-28 publish 完了）

v0.6.0 公開（2026-10-27）後に main へ入った変更は breaking change を含まず、
`fandhe-backend-plugin-websocket` への後方互換な API 追加のみだったため、7 節の
lockstep 方針に従い公開対象 15 クレートを 0.6.1（パッチ）へ一括バンプする
（イシュー #939。7.6 節の v0.4.2 と同じく Cargo の 0.x 系規則で非破壊の追加を
パッチ扱いとし、15 クレート一斉更新を維持する）。新設クレートはなく、lockstep
対象は 7.8 節と同じ 15 クレートのまま変わらない。

- **実 publish（Phase B）は 2026-10-28 に完了**。`v0.6.1` タグ push により
  `release.yml`（run 40615727812、commit 9a75278 = PR #940 のマージ）の verify →
  dry-run → GitHub Environments `crates-io-release` の承認を経て
  `cargo publish --workspace` が実行され、公開対象 15 クレートすべての最新版が
  0.6.1 として crates.io インデックスへ反映されたことを確認済み（あわせて本
  ドキュメント・`CHANGELOG.md`・README・`docs/guide/getting-started.md`・
  `site/index.md`・CLAUDE.md の v0.6.0 表現を「公開済み（2026-10-28）」・v0.6.1 へ
  切り替えた）。

- **Added**（`fandhe-backend-plugin-websocket`）: `WsOpenContext::extensions()` /
  `WsConnContext::extensions()`（イシュー #932 のツリー、#933〜#935、PR #936〜#938）。
  `RequestGate` が入れた検証結果を `on_open`・`on_message_with_ctx`・`on_close` から
  読み取り専用で参照できる。新規外部依存・`unsafe` の追加はない
- **BREAKING CHANGE はない**。既存の型・シグネチャは変わらない
- 変更の全量は `CHANGELOG.md` の `[0.6.1]` 節を正とする（値がセッションの間
  保持される等の限界も同節に記載）
- **実施した機械作業**: 7.8 節と同じ手順で、root `Cargo.toml` の
  `[workspace.package] version` + `[workspace.dependencies]` の内部 15 クレート
  `version` 値（計 16 箇所）、standalone workspace（`templates/app`・
  `examples/with-*` 4 件）の依存 `version` 併記、`crates/plugin-openapi/openapi.json` /
  `openapi.yaml` の `info.version` 再生成（`scripts/openapi-two-stage.sh --update`）、
  `benches/microbench/Cargo.lock` の内部クレート版追随（`cargo update --manifest-path
  benches/microbench/Cargo.toml -p fandhe-backend-http -p fandhe-backend-routes`）を
  行い、`CHANGELOG.md` の `[Unreleased]` 節の内容を `[0.6.1] - 2026-10-28` 節へ移して
  空の `[Unreleased]` を残した
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行公開版
  表記は、前例どおり Phase B の publish 完了（2026-10-28）を受けて v0.6.1 へ追随済み
- `standalone-crates-io.yml` は v0.6.1 publish 完了までは構造的に FAIL する
  （7.6〜7.8 節と同一のニワトリ卵問題、required check 対象外のためマージは
  阻害しない）。`templates/app`・`examples/with-*` は今回追加の `extensions()` を
  使っていないため `.standalone-crates-io-skip` は置かない。publish 完了後に
  `workflow_dispatch` で再実行し、PASS を確認した（2026-10-28、success。
  run 40620096511、PASS 5 / SKIP 0 / FAIL 0）

### 7.10 v0.7.0 リリース（2026-12-20 publish 完了）

v0.6.1 公開（2026-10-28）後に main へ入った変更は breaking change を含むため、
7 節の Cargo の 0.x 系規則（minor で breaking change を許容）に従い、公開対象
15 クレートを 0.7.0 へ一括バンプする（所有者判断）。新設クレートはなく、lockstep
対象は 7.9 節と同じ 15 クレートのまま変わらない。

- **実 publish は 2026-12-20 に完了**。`release.yml` の `mode=publish`（run 50615671953、commit feaf6b3 =
  PR #1390 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての 0.7.0 が
  crates.io の index に反映されたことを確認した。共通ワークフローと Trusted Publishing による最初の公開で、
  1 回の認証の中で 15 件とも終わった（publish ジョブは約 1 分）
- 最初の予行は `crates-io-owners` が未設定のため `release / precheck` で失敗した（run 50610851998）。
  PR #1390 で設定してから公開した
- **BREAKING CHANGE**: `GET` のルートが `HEAD` にも応答する（#1362）、1xx の最終応答を 500 に
  変える（#1363）、`#` を含む request-target を 400 で拒否する（#1306）、
  `TracingLayer::record_response` の引数追加、`handle_upgrade`・`apply_compression` の削除。
  ほかに tokio の下限が 1.51 になる（#1125）
- 変更の全量と移行手順は `CHANGELOG.md` の `[0.7.0]` 節を正とする（節の先頭に、直すところの一覧を置いた）
- **実施した機械作業**: root `Cargo.toml` の `[workspace.package] version` +
  `[workspace.dependencies]` の内部 13 クレート（計 14 箇所）、ルートの `Cargo.lock`
  （`cargo update --workspace`。内部 17 クレートの版だけが変わる）、`templates/app`・
  `examples/with-*` 4 件の依存 `version` 併記、`examples/README.md` の版の記載、
  `crates/plugin-openapi/openapi.json` / `openapi.yaml` の `info.version`、
  `benches/` 配下の `Cargo.lock` 4 件（microbench・refs・reject・spikes/per-core）の内部クレート版追随
- README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md の現行公開版表記と、
  文書の「公開版 0.6.1 には含まれない」の注記は、公開の完了を受けて追随済み（注記は「0.7.0 以降」に変えた）
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.9 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置かない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-20、run 50617305042、PASS 5 / SKIP 0 / FAIL 0）
- 公開は 6 節「公開の手順」に従う。Trusted Publishing（OIDC）に切り替えてから最初の公開になった

### 7.11 v0.7.1 リリース（2026-12-20 publish 完了）

v0.7.0 公開（2026-12-20）の後に見つかった不具合の修正（#1392）を届けるため、公開対象 15 クレートを
0.7.1（パッチ）へ一括バンプする（所有者判断）。新設クレートはなく、lockstep 対象は 7.10 節と同じ。

- **実 publish は 2026-12-20 に完了**。`release.yml` の `mode=publish`（run 50635778562、commit d417dc3 =
  PR #1394 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての 0.7.1 が
  crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）
- **BREAKING CHANGE なし**。本文を読み切らずにエラー応答を返すとき、残りの入力を上限つきで読み捨ててから
  閉じる（前段の中継が 413 の代わりに 502・503 を返すのを防ぐ）。`Server::linger_timeout` /
  `Server::linger_max_bytes` と、`ServerLimits`（`non_exhaustive`）の同名の 2 項目を足した。詳細は
  `CHANGELOG.md` の `[0.7.1]` 節を正とする
- **実施した機械作業**: 7.10 節と同じファイルの版を 0.7.1 にした
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.10 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置かない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-20、run 50638453206、PASS 5 / SKIP 0 / FAIL 0）

### 7.12 v0.7.2 リリース（2026-12-20 publish 完了）

v0.7.1 公開（2026-12-20）の後に見つかった不具合の修正（#1396）を届けるため、公開対象 15 クレートを
0.7.2（パッチ）へ一括バンプする（所有者判断）。新設クレートはなく、lockstep 対象は 7.11 節と同じ。

- **公開 API の BREAKING CHANGE なし**。まとめて送る応答と WebSocket のハンドシェイクの応答の送信に、時間の上限を
  付ける。遅い回線への大きな応答が途中で切れることがある点は、動作の変化として `CHANGELOG.md` の `[0.7.2]` 節に書いた
- **実施した機械作業**: 7.11 節と同じファイルの版を 0.7.2 にした
- **実 publish は 2026-12-20（UTC。日本時間では 12-21）に完了**。`release.yml` の `mode=publish`（run 50657859684、
  commit 2ceae4a = PR #1398 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての
  0.7.2 が crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.11 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置かない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-20、run 50659115383、PASS 5 / SKIP 0 / FAIL 0）

### 7.13 v0.7.3 リリース（2026-12-21 publish 完了）

v0.7.2 公開（2026-12-20）の後に入った修正と追加（#1445・#1446・#1447・#1450）を届けるため、公開対象 15 クレートを
0.7.3（パッチ）へ一括バンプする（所有者判断）。新設クレートはなく、lockstep 対象は 7.12 節と同じ。

- **公開 API の BREAKING CHANGE なし**。`cargo semver-checks --release-type patch`（0.7.2 と比較、既定と `--all-features`）で
  15 クレートとも検出なし。`ServerLimits` は 0.7.1 から `non_exhaustive` で、今回は項目を足しただけ。`fandhe-backend-http` に
  公開 API を足した（`Response::serialize_into_for_version` など）ため、`fandhe-backend-core` は `fandhe-backend-http` 0.7.3 を要する
  （内部依存の `version` はすべて 0.7.3 にそろえる）
- semver-checks が見ない動作の変化（`Host` の検査による 400、圧縮した応答の弱い `ETag`、`ChunkedError::TooManyChunks` の
  `Display`、WebSocket の送信の時間の上限など）は、`CHANGELOG.md` の `[0.7.3]` 節に書いた
- **実施した機械作業**: 7.12 節と同じファイルの版を 0.7.3 にした
- **実 publish は 2026-12-21（UTC）に完了**。`release.yml` の `mode=publish`（run 50723794352、
  commit 68ac767 = PR #1457 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての
  0.7.3 が crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）。公開したコミットに注釈付きタグ `v0.7.3` を付けた
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.12 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置かない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-21、run 50725760257、PASS 5 / SKIP 0 / FAIL 0）

### 7.14 v0.8.0 リリース（2026-12-22 publish 完了）

v0.7.3 公開（2026-12-21）の後に main へ入った変更は breaking change を含むため、7 節の Cargo の 0.x 系規則
（minor で breaking change を許容）に従い、公開対象 15 クレートを 0.8.0 へ一括バンプする（所有者判断）。
新設クレートはなく、lockstep 対象は 7.13 節と同じ 15 クレートのまま変わらない。

- **BREAKING CHANGE**: HTTP/1.1 で `Host` がない要求を 400 にする（#1413）、`POST /graphql` の `Content-Type` と
  `variables` の検査（415・400、#1430）、`WebSocketConfig::with_send_timeout` が `Result` を返す（#1454）、
  `ConsentError` / `OutboxError` の `#[non_exhaustive]` 化と `Storage` の追加（#1435）
- `cargo semver-checks --release-type patch`（0.7.3 と比較、既定と `--all-features`）が検出したのは、
  `ConsentError` / `OutboxError` の `#[non_exhaustive]` 化と、`--all-features` での `DiagnosticEvent` の判別値の変化だけ。
  後者は `StreamingPayloadMismatch` を `unstable-per-core` の variant の前に足したためで、`DiagnosticEvent` は
  `#[non_exhaustive]` かつ値を持つ variant があり `as` で数値に変換できないため、利用者への影響はない。
  `with_send_timeout` の戻り値の型の変化は道具が検出しないが、`CHANGELOG.md` に書いた
- 変更の全量と移行手順は `CHANGELOG.md` の `[0.8.0]` 節を正とする（節の先頭に、直すところの一覧を置いた）
- **実施した機械作業**: 7.13 節と同じファイルの版を 0.8.0 にした。加えて、#1457 の後に足された
  `benches/linger-probe/Cargo.lock` の内部クレート版も追随した（`benches/` 配下の `Cargo.lock` は 5 件）
- **実 publish は 2026-12-22（UTC）に完了**。`release.yml` の `mode=publish`（run 50906906666、
  commit 5cd672b = PR #1502 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての
  0.8.0 が crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）。公開したコミットに注釈付きタグ `v0.8.0` を付けた
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.13 節と同じ。required check の
  対象外）。`examples/with-graphql` には、0.7.3 に無い `Content-Type` の検査（#1430）を試すため
  `.standalone-crates-io-skip` を置いていたので、公開後に削除した。そのうえで `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-22、run 50933412784、PASS 5 / SKIP 0 / FAIL 0）

### 7.15 v0.8.1 リリース（2026-12-22 publish 完了）

v0.8.0 公開（2026-12-22）の後に main へ入った変更（コードの整理と、実験 feature の起動の不具合の修正）を届けるため、
公開対象 15 クレートを 0.8.1（パッチ）へ一括バンプする（所有者判断）。新設クレートはなく、lockstep 対象は 7.14 節と同じ。

- **公開 API の BREAKING CHANGE なし**。`cargo semver-checks --release-type patch`（0.8.0 と比較、macOS で実行）は、
  既定の feature では 15 クレートとも検出なし。`--all-features` では `PerCoreServer` が `UnwindSafe` / `RefUnwindSafe` を
  実装しなくなったこと（`auto_trait_impl_removed`）だけを検出した。Linux 以外で空の型をやめたためで（#1514）、
  Linux では 0.8.0 でも実装していない。この型は `unstable-per-core` の API で、semver の対象外と
  `crates/core/src/per_core.rs` に明記してあるため、パッチで出す
- semver-checks が見ない変化（ストリーミング中の接続が持ち続けるバッファなど）は、`CHANGELOG.md` の `[0.8.1]` 節に書いた
- **実施した機械作業**: 7.14 節と同じファイルの版を 0.8.1 にした
- **実 publish は 2026-12-22（UTC）に完了**。`release.yml` の `mode=publish`（run 51037563349、
  commit 285983d = PR #1542 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての
  0.8.1 が crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）。公開したコミットに注釈付きタグ `v0.8.1` を付けた
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.14 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置いていない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2026-12-22、run 51040597831、PASS 5 / SKIP 0 / FAIL 0）

### 7.16 v0.8.2 リリース（2027-01-01 publish 完了）

v0.8.1 公開（2026-12-22）の後に main へ入った変更（検査点 `AsyncRequestCheck` の追加など）を届けるため、
公開対象 15 クレートを 0.8.2（パッチ）へ一括バンプする。新設クレートはなく、lockstep 対象は 7.15 節と同じ。

- **公開 API の BREAKING CHANGE なし**。API の追加だけなので、7 節の規則に従いパッチで出す
  （追加をパッチで出した前例は 0.7.1・0.7.3）
- `cargo semver-checks --release-type patch`（0.8.1 と比較、macOS で実行）は、既定の feature では 15 クレートとも検出なし。
  `--all-features` では `DiagnosticEvent` の `unstable-per-core` の variant 3 種の判別値の変化だけを検出した。
  `RequestCheckTimedOut` と `RequestCheckPanicked` をその前に足したためで、7.14 節と同じ理由で利用者への影響はない
- **実施した機械作業**: 7.15 節と同じファイルの版を 0.8.2 にした。加えて、#1560 でコミットした
  `crates/http/fuzz/Cargo.lock` の内部クレート版も追随した（pinned nightly で更新。[`fuzzing.md`](./fuzzing.md)）
- **実 publish は 2027-01-01（UTC）に完了**。`release.yml` の `mode=publish`（run 53156373324、
  commit ee0c134 = PR #1571 のマージ）が environment `crates-io-release` の承認を経て 15 クレートを公開し、すべての
  0.8.2 が crates.io の index に反映されたことを確認した（publish ジョブは約 1 分）。公開したコミットに注釈付きタグ `v0.8.2` を付けた
- 現行公開版の表記（README・`docs/guide/getting-started.md`・`site/index.md`・CLAUDE.md）は、公開の完了を受けて追随済み
- `standalone-crates-io.yml` は公開が終わるまで構造的に FAIL する（7.6〜7.15 節と同じ。required check の
  対象外）。`.standalone-crates-io-skip` は置いていない。公開後に `workflow_dispatch` で再実行し、PASS を確認した
  （2027-01-01、run 53158482644、PASS 5 / SKIP 0 / FAIL 0）

## 8. 公開前チェックリスト

実際に publish を実行する際に確認すべき項目。

### 恒常項目（毎リリース）

- [ ] 層 4 のスイープ（`docs/design/bench-regression-detection.md` 12.1）を実施済み、または実施しない理由を記録した
      （性能を外部へ主張する場合のみ必須。退行の判定ではなく自己検証。層 3 が BLOCKED のままなら主張しない）

### v0.1.0（2026-07-21 実施済み）

- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
      （2026-07-21 実施済み）
- [x] `cargo package --list -p <crate>` で同梱内容を確認し、シークレット・計測データ
      （`benches/reports/**` 等）・ローカル設定が誤って含まれていないことを確認する
      （`fandhe-backend-plugin-hub-wiring` のテスト専用 RSA 鍵 `tests/fixtures/*.pk8` は
      `exclude` 済み。4 節参照。2026-07-21 実施済み）
- [x] 各クレートの `categories` スラッグを crates.io 公式カテゴリ一覧
      （<https://crates.io/categories>）と 1 件ずつ照合する。2026-07-21 実施済み
- [x] `cargo audit` / `cargo deny check` が 0 件で通過する（`scripts/dep-audit.sh`）。
      2026-07-21 実施済み
- [ ] README・doc comment 内のドキュメントリンクが public URL で解決すること。
      注: `fandhe-backend-spec` リポジトリが private リポジトリのままで、README から
      `docs/spec/` への 4 箇所のリンクが crates.io 掲載時に private リポジトリへの
      リンクとなるため、完全解決は spec リポジトリの public 化待ち
- [x] 1 節の前提条件がすべて完了している。2026-07-21 実施済み
- [ ] `examples/*/.standalone-crates-io-skip`（crates.io 未再公開の新 API 依存を理由に
      `scripts/standalone-crates-io-check.sh` を一時 SKIP しているマーカー、イシュー #433）
      を全件確認する。今回の公開で当該 API が crates.io 公開版に含まれるようになった
      マーカーは削除し、`bash scripts/standalone-crates-io-check.sh` を再実行して
      SKIP なしで通ることを確認する（削除し忘れは検証の穴を恒久化させるため必須）

### v0.2.0（イシュー #437、2026-08-01 publish 完了）

- [x] 公開対象 13 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.2.0 に揃っている（恒久非公開 3 クレートは対象外）
- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
- [x] Phase B: `v0.2.0` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-08-01 実施済み。13 クレートすべての 0.2.0 が crates.io
      インデックスへ反映されたことを確認済み）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で
      再実行し、`templates/app`・`examples/with-cors`・`examples/with-graphql`・
      `examples/with-websocket` の 4 クレートが `fandhe-backend-core = "^0.2.0"` 等を
      crates.io 公開版のみで解決できて PASS することを確認する（2026-08-01 実施済み、
      success）。あわせて `examples/with-interceptor/.standalone-crates-io-skip`
      （イシュー #433）は Interceptor を収録した 0.2.0 の公開により解消したため削除し、
      SKIP なしで通ることを PR CI（paths トリガー）で再検証した
      （v0.1.0 チェックリストの同種項目と同一原則。削除し忘れは検証の穴を恒久化させる）

### v0.3.0（イシュー #506、2026-08-05 publish 完了）

- [x] 公開対象 13 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.3.0 に揃っている（恒久非公開 3 クレートは対象外）
- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
- [x] Phase B: `v0.3.0` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-08-05 実施済み。13 クレートすべての 0.3.0 が crates.io
      インデックスへ反映されたことを確認済み。release run 31012481870）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で
      再実行し、`templates/app`・`examples/with-cors`・`examples/with-graphql`・
      `examples/with-websocket`・`examples/with-interceptor` の 5 クレートが
      `fandhe-backend-core = "^0.3.0"` 等を crates.io 公開版のみで解決できて PASS することを
      確認する（2026-08-05 実施済み、success）

### v0.4.0（2026-08-13 publish 完了）

- [x] 公開対象 13 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.4.0 に揃っている（恒久非公開 3 クレートは対象外。2026-08-13 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
      （2026-08-13 実施済み）
- [x] Phase B: `v0.4.0` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-08-13 実施済み。13 クレートすべての 0.4.0 が crates.io
      インデックスへ反映されたことを確認済み。release run 31681376502）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で
      再実行し、`templates/app`・`examples/with-*` 4 件の 5 クレートが
      `fandhe-backend-core = "^0.4.0"` 等を crates.io 公開版のみで解決できて PASS することを
      確認する（2026-08-13 実施済み、success。run 31683835828）

### v0.4.1（2026-09-26 publish 完了）

- [x] 公開対象 13 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.4.1 に揃っている（恒久非公開 3 クレートは対象外。2026-09-26 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
      （2026-09-26 実施済み）
- [x] Phase B: `v0.4.1` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-09-26 実施済み。13 クレートすべての 0.4.1 が crates.io
      インデックスへ反映されたことを確認済み。release run 36232494978）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で
      再実行し、`templates/app`・`examples/with-*` 4 件の 5 クレートが
      `fandhe-backend-core = "^0.4.1"` 等を crates.io 公開版のみで解決できて PASS することを
      確認する（2026-09-26 実施済み、success。run 36233416660）

### v0.4.2（2026-09-28 publish 完了）

- [x] 公開対象 13 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.4.2 に揃っている（恒久非公開 3 クレートは対象外。2026-09-28 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 13 クレート全件で成功する
      （2026-09-28 実施済み）
- [x] Phase B: `v0.4.2` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-09-28 実施済み。13 クレートすべての 0.4.2 が crates.io
      インデックスへ反映されたことを確認済み。release run 36455715959）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で
      再実行し、`templates/app`・`examples/with-*` 4 件の 5 クレートが
      `fandhe-backend-core = "^0.4.2"` 等を crates.io 公開版のみで解決できて PASS することを
      確認する（2026-09-28 実施済み、success。run 36457798408）

### v0.5.0（2026-10-16 publish 完了）

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.5.0 に揃っている（2026-10-16 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 15 クレート全件で成功する
      （#822 で 14 クレートを 0.4.2 のまま dry-run 確認済み、2026-10-15。#832 で 15 クレートを確認、全件成功、2026-10-16。
      0.5.0 へのバンプ後に 15 クレート全件で再実行し成功、2026-10-16）
- [x] `cargo package --list -p fandhe-backend-plugin-jwt` の同梱内容を確認する
      （`fuzz/`・秘密情報・`benches/reports/**` を含まず、`tests/fixtures/*.pk8` と
      `tests/fixtures/README.md` を含む。#822 で確認済み、0.5.0 バンプ後に再確認 2026-10-16）
- [x] `cargo package --list -p fandhe-backend-plugin-csrf` の同梱内容を確認する
      （`src/`・`tests/`・`Cargo.toml` のみで秘密情報を含まない。#832 で確認済み、0.5.0 バンプ後に再確認 2026-10-16）
- [x] `fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` の名前の空きを publish 直前に再確認する（2 節。
      2026-10-16 に crates.io API がいずれも HTTP 404 であることを確認済み）
- [x] Phase B: `v0.5.0` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-10-16 実施済み。15 クレートすべての 0.5.0 が crates.io
      インデックスへ反映されたことを確認済み。release run 38904246045）
- [ ] 初回 publish の後、`fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` に team owner を追加する（3 節。
      `<team>` 名が未確定のため保留。既存 13 クレートも個人 owner のみで、確定後に 15 クレートまとめて追加する。7.7 節）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、
      `templates/app`・`examples/with-*` 4 件の 5 クレートが `fandhe-backend-core = "^0.5.0"` 等を
      crates.io 公開版のみで解決できて PASS することを確認する（2026-10-16 実施済み、success。
      run 38912599157）

### v0.6.0（2026-10-27 publish 完了）

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.6.0 に揃っている（2026-10-27 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 15 クレート全件で成功する
      （0.6.0 へのバンプ後に 15 クレート全件で実行し成功、2026-10-27）
- [x] Phase B: `v0.6.0` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-10-27 実施済み。15 クレートすべての 0.6.0 が crates.io
      インデックスへ反映されたことを確認済み。release run 40473625824）
- [ ] 初回 publish の後、`fandhe-backend-plugin-jwt`・`fandhe-backend-plugin-csrf` に team owner を追加する（3 節。
      `<team>` 名が未確定のため保留。7.8 節）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、`templates/app`・`examples/with-*` 4 件の 5 クレートが `fandhe-backend-core = "^0.6.0"` 等を
      crates.io 公開版のみで解決できて PASS することを確認する（2026-10-27 実施済み、success。
      run 40480216015、PASS 5 / SKIP 0 / FAIL 0）

### v0.6.1（2026-10-28 publish 完了）

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.6.1 に揃っている（2026-10-28 実施済み）
- [x] `cargo publish --workspace --dry-run` が公開対象 15 クレート全件で成功する
      （0.6.1 へのバンプ後に 15 クレート全件で実行し成功、2026-10-28）
- [x] Phase B: `v0.6.1` タグ push → verify → dry-run → 人間承認 → `cargo publish --workspace`
      の実行（2026-10-28 実施済み。15 クレートすべての 0.6.1 が crates.io
      インデックスへ反映されたことを確認済み。release run 40615727812）
- [x] Phase B publish 完了後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、
      `templates/app`・`examples/with-*` 4 件の 5 クレートが `fandhe-backend-core = "^0.6.1"` 等を
      crates.io 公開版のみで解決できて PASS することを確認する（2026-10-28 実施済み、success。
      run 40620096511、PASS 5 / SKIP 0 / FAIL 0）

### v0.7.0（2026-12-20 publish 完了）

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.7.0 に揃っている（2026-12-20 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-20）
- [x] `cargo semver-checks --workspace --baseline-version 0.6.1 --release-type patch`（既定と `--all-features`）が
      検出した破壊的変更が、すべて `CHANGELOG.md` にある（2026-12-20。実際のバンプは minor だが、0.x の minor は
      破壊的変更を許すため `minor` を渡すと検出されない。漏れなく洗い出すために `patch` を渡した。`plugin-cors` の `is_preflight` の「削除」は、
      `fandhe-backend-http` からの再公開を道具が追えないための誤検出で、パスとシグネチャは同じ）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-20、run 50614550193）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.7.0 が crates.io の index に反映される（2026-12-20、run 50615671953）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-20、run 50617305042）
- [x] 公開後、`CHANGELOG.md` の `[0.7.0]` の見出しに公開日を書き、「未公開・準備中」の記載を消す
- [x] 公開後、現行公開版の表記と「公開版 0.6.1 には含まれない」の注記を更新する

### v0.7.1（2026-12-20 publish 完了）

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.7.1 に揃っている（2026-12-20 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-20）
- [x] `cargo semver-checks --workspace --baseline-version 0.7.0 --release-type patch`（既定と `--all-features`）で
      破壊的変更が検出されない（2026-12-20）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-20、run 50634328823）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.7.1 が crates.io の index に反映される（2026-12-20、run 50635778562）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-20、run 50638453206）
- [x] 公開後、`CHANGELOG.md` の `[0.7.1]` の見出しに公開日を書き、「未公開・準備中」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

### v0.7.2（2026-12-20 publish 完了）

日付は UTC。

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.7.2 に揃っている（2026-12-20 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-20）
- [x] `cargo semver-checks --workspace --baseline-version 0.7.1 --release-type patch`（既定と `--all-features`）で
      破壊的変更が検出されない（2026-12-20）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-20、run 50656469386）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.7.2 が crates.io の index に反映される（2026-12-20、run 50657859684）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-20、run 50659115383）
- [x] 公開後、`CHANGELOG.md` の `[0.7.2]` の見出しに公開日を書き、「未公開・準備中」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

### v0.7.3（2026-12-21 publish 完了）

日付は UTC。

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.7.3 に揃っている（2026-12-21 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-21）
- [x] `cargo semver-checks --workspace --baseline-version 0.7.2 --release-type patch`（既定と `--all-features`）で
      破壊的変更が検出されない（2026-12-21）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-21、run 50722505691）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.7.3 が crates.io の index に反映される（2026-12-21、run 50723794352）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-21、run 50725760257）
- [x] 公開後、`CHANGELOG.md` の `[0.7.3]` の見出しの日付を公開日に合わせ、「まだ公開していません」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

### v0.8.0（2026-12-22 publish 完了）

日付は UTC。

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.8.0 に揃っている（2026-12-22 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-22）
- [x] `cargo semver-checks --workspace --baseline-version 0.7.3 --release-type patch`（既定と `--all-features`）が
      検出した破壊的変更が、すべて `CHANGELOG.md` にある（2026-12-22。実際のバンプは minor だが、漏れなく洗い出すために
      `patch` を渡した。`DiagnosticEvent` の判別値の変化は 7.14 節のとおり利用者に影響しない）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-21、run 50904535386）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.8.0 が crates.io の index に反映される（2026-12-22、run 50906906666）
- [x] 公開後、`examples/with-graphql/.standalone-crates-io-skip` を削除する
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-22、run 50933412784）
- [x] 公開後、`CHANGELOG.md` の `[0.8.0]` の見出しの日付を公開日に合わせ、「まだ公開していません」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

### v0.8.1（2026-12-22 publish 完了）

日付は UTC。

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.8.1 に揃っている（2026-12-22 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2026-12-22）
- [x] `cargo semver-checks --workspace --baseline-version 0.8.0 --release-type patch`（既定と `--all-features`）で、
      semver の対象の API に破壊的変更が検出されない（2026-12-22。`--all-features` の検出 1 件は 7.15 節のとおり対象外）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2026-12-22、run 51034687974）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.8.1 が crates.io の index に反映される（2026-12-22、run 51037563349）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2026-12-22、run 51040597831）
- [x] 公開後、`CHANGELOG.md` の `[0.8.1]` の見出しの日付を公開日に合わせ、「まだ公開していません」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

### v0.8.2（2027-01-01 publish 完了）

日付は UTC。

- [x] 公開対象 15 クレートの `version` および workspace 内 path 依存の `version` 併記が
      すべて 0.8.2 に揃っている（2027-01-01 実施済み）
- [x] `cargo publish --workspace --dry-run --locked` が公開対象 15 クレート全件で成功する（2027-01-01）
- [x] `cargo semver-checks --workspace --baseline-version 0.8.1 --release-type patch`（既定と `--all-features`）で、
      利用者に影響する破壊的変更が検出されない（2027-01-01。`--all-features` の検出は 7.16 節のとおり影響なし）
- [x] 層 4 のスイープを実施しない理由の記録: この公開で性能を外部へ主張しない
- [x] `release.yml` の `mode=dry-run-only` が承認するコミットで成功する（2027-01-01、run 53155033941）
- [x] `mode=publish` を人間が承認し、15 クレートすべての 0.8.2 が crates.io の index に反映される（2027-01-01、run 53156373324）
- [x] 公開後、`standalone-crates-io.yml` を `workflow_dispatch` で再実行し、5 クレートが公開版だけで PASS する（2027-01-01、run 53158482644）
- [x] 公開後、`CHANGELOG.md` の `[0.8.2]` の見出しの日付を公開日に合わせ、「まだ公開していません」の記載を消す
- [x] 公開後、現行公開版の表記を更新する

## 参照

- 委譲・レビューゲート: [[feature-modification]]・[[delegation-impl]]
- pay-for-what-you-use: [[pay-for-what-you-use]]
- CI 実行環境規約: [[ci]]
- セキュリティ規約: [[security]]
- スコープ外課題の追跡: [[out-of-scope-tracking]]
