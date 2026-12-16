<!-- source: skills/setup-github-pages/SKILL.md の注意事項（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-15 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# 運用上の注意の詳細

SKILL.md の「注意事項」から移した項目。安全上の契約（入力検証・CSP・生成後の置換をしない・出力はデータ・`@latest` の可変参照・コミット）は SKILL.md に残している。SKILL.md の各項目は、ここの該当項目を要約したもの。

## Step N1 の補足（.gitignore）

既存のリポジトリに残った `_ff/`・`Cargo.lock` の行は消さない（追記専用）。現行の `cargo install` は上流の `Cargo.lock` を `--locked` で使い、`FF_REV` から決定的に導かれる。

## 確認事項・注意事項の詳細

ブランド名・タグライン・著作権・リポジトリ名・owner には上流名 `fandhe-frontend` を含めてよい。nav の title（`--title`）にも含めてよい（生成物の上流名の残存は検査しない）。ただし `Fandhe-AI/fandhe-frontend` 自体を自サイトのリポジトリにはできない。

- **入力検証**: ブランド表示・URL・ブランチ名はすべて `scaffold.py` / `_common.py` が検証・エスケープする（リポジトリ URL は `https://github.com/<owner>/<repo>` のみ、HTML 出力は `html.escape`）。シェルへ渡す変数は常に `"${VAR}"` でクォートする。外部入力を `sed` や `bash -c` の文字列に展開しない
- **生成後の置換はしない**: ブランドは `nav.toml` の `[site]` で上流の生成器へ渡し、生成物の HTML・GitHub URL を後から書き換えない。LICENSE-MIT / LICENSE-APACHE リンクと「Built with fandhe-frontend docs-site」の帰属表記は上流の出力のまま保持し、`verify_attribution` で残存を検証する。本文（`<main>`）も書き換えない
- **書き込み先の限定**: `build-local.sh`・`scaffold.py` が書く・消す先は、対象リポジトリの実体パス配下で、末端が symlink でないものに限る（`tools/docs-site-gen/target/`（`docs-site-install` を含む）・`THIRD-PARTY-LICENSES`・既定の `_site/`。bash は `guard_path`、Python は `resolves_inside` に集約）。`.git` の判定は大文字小文字を区別しない（`.GIT` / `.Git` 経由の読み書きも拒否する）。違反したら何も書かず中止する。`--out` のみ対象リポジトリ外（CI の `${RUNNER_TEMP}` 等）を許すが、末端が symlink なら拒否する。ライセンスの取得先は固定 URL（可変部分は検証済みの `FF_REV` のみ）。dist に symlink があれば `verify_attribution` は辿らず失敗する（読むだけで書かない）
- **読み込みの上限**: `check_site.py` は `nav.toml`・Markdown・workflow を上限付きで読み（symlink・対象リポジトリの外は読まない）、`brand.toml` は読まない。`verify_attribution` は dist の HTML を読むだけで（`nav.toml` は読まない）、失敗時もファイルの内容の断片は出さない（相対パスだけを示す）。`[site]` の値の検証エラーもキー名と規則だけを出し、値は出さない
- **上流 fandhe-frontend 自身は対象外**: 上流はデザインの出どころで、自サイト用の scaffold の配置物・マニフェストを置く対象ではないため、`--detect` が `foreign` と判定し `scaffold.py` は exit 2 で中止する
- **更新はスキル所有ファイルに限る**: 更新フローが書き換えるのはマニフェストに記録されたスキル所有ファイルだけで、`site/`・`nav.toml`・`rust-toolchain.toml` は触らない（旧構成の `brand.toml` も触らず、削除候補として表示するだけ）。マニフェスト（`tools/docs-site-gen/.scaffold-manifest.json`）は手で編集しない（不正と判定されたら無視され、自動更新が止まる）
- **信頼できないリポジトリ**: ローカルビルドは対象リポジトリ内のコードを実行する。第三者の PR や信頼できない内容では実行せず、CI か隔離環境で確認する。`scaffold.py` の差分表示は symlink を辿らない設計で、競合の確認に外部の `diff` を使わない
- **改行コードの変換**: `core.autocrlf` など改行コードを変換する設定の環境では、未編集でもハッシュが合わずスキル所有ファイルが競合になり得る。チェックアウトのたびに再発し得る（`pages.yml` だけは改行を LF とみなして比較・解析するため影響しない）。その場合は `--show-diff` で改行だけの差であることを確かめてから `--update` を使う
- **供給網**: 取得する上流は `FF_REV` の 40 桁 commit SHA で固定し、`cargo install` は `--rev` と `--locked` で固定する（`build-local.sh` が install 前に固定 rev の `Cargo.lock`（raw.githubusercontent.com）を取得し、source 付き（registry 等）の依存が 1 件でもあれば停止する。同一 `FF_REV` で検査済みの記録が `docs-site-install` にあれば再取得しない。`references/maintenance.md`）。サードパーティ action は commit SHA 固定（tag はコメントで併記）。例外として `Fandhe-AI/actions` の reusable workflow は組織の運用方針により `@latest` を使う（ユーザー決定済み。呼び出し先は public リポジトリのため他組織のリポジトリからも呼べる）。キャッシュは `tools/docs-site-gen/target/`（`docs-site-install`）のみで、秘密情報は入れない
- **localStorage キー**: テーマ設定は `fandhe-docs-theme` で保存される。同一 origin（`<owner>.github.io`）の他サイトと共有されるが、保存されるのはテーマのみで無害なため置換しない
- **UI 文言は日本語固定**: 検索ボタン等の UI ラベルは上流が日本語で埋め込んでいる。`lang` を `en` にしても UI ラベルは変わらない
- **トップページの制約**: `--no-page-sections` で生成するため、トップはヒーロー / カードグリッドの無い通常の Docs レイアウトになる
- **redirects.toml**: 任意機能。`site/redirects.toml` に `[[redirect]]` の `from` / `to` を書く（書式は references）。1 件の生成を実測済み
- **既存の Rust workspace**: 対象リポジトリのルート `Cargo.toml` が広い glob の `members` を持つ場合は `exclude = ["_ff", "tools/docs-site-gen"]` を追加する（新構成の `tools/docs-site-gen` には Cargo パッケージが無い。`_ff` は旧構成の wrapper と `_ff/` が残っているリポジトリでのみ必要）
- **キャッシュ**: `actions/cache` は `target/docs-site-install` を `FF_REV` と rustc でキー付けして再利用する。同じ rev ではインストールが省略される。初回の `cargo install` は時間がかかるため、実行時間を見て効果が無ければ cache ステップを削除してよい
- **テスト**: `node --test "skills/setup-github-pages/tests/*.test.mjs"`（rev 固定・workflow 方針）と `python3 -I -B -m unittest discover -s skills/setup-github-pages/tests -p 'test_*.py'`（python スクリプトの回帰）。Node.js 24 ではディレクトリ引数が使えないため node 側は glob で指定する

## 前提条件（SKILL.md から移した表）

SKILL.md の「前提条件」から移した表。

| 項目 | 内容 |
|------|------|
| ツール | `git`、`cargo` / `rustup`（stable）、`gh`（認証済み）、`curl`（`build-local.sh --write-third-party` の `LICENSE-MIT` 取得と依存検査で使用）、`python3`（標準ライブラリのみ使用。3.12 で実測）。テスト実行には Node.js |
| 権限 | 対象リポジトリの管理者権限（Pages の有効化に必要。`viewerPermission` が `ADMIN`） |
| ネットワーク | **必須**。`cargo install --git`（github.com の fandhe-frontend の匿名取得）・`curl`（raw.githubusercontent.com の `LICENSE-MIT`）・`gh api`・Actions 実行・Pages 配信のすべてでネットワークを使う |
| 対象リポジトリ | GitHub 上に存在すること。Pages のサイトは private リポジトリでも原則として**公開 URL で誰でも閲覧できる**（Enterprise Cloud のアクセス制御を除く） |

## 注意事項の元の項目（SKILL.md から移した項目）

SKILL.md の「注意事項」のうち、次の項目を移した（SKILL.md は短くした版を載せている）。

- **CSP を壊さない**: 生成物の CSP は `script-src 'self'` 等で厳格。生成物にインライン script / style を一切追加しない。サイトへ手でインラインスクリプトを足さない
- **生成後の置換はしない**: ブランドは `nav.toml` の `[site]` で上流の生成器へ渡し、生成物の HTML・GitHub URL・本文（`<main>`）を書き換えない。LICENSE リンクと「Built with fandhe-frontend docs-site」の帰属表記は上流の出力のまま保持し、`verify_attribution` で検証する
- **書き込み先の限定**: `build-local.sh`・`scaffold.py` が書く・消す先は、対象リポジトリの実体パス配下で、末端が symlink でないものに限る（`tools/docs-site-gen/target/`・`THIRD-PARTY-LICENSES`・既定の `_site/`）。`.git` の判定は大文字小文字を区別しない。違反したら何も書かず中止する。`--out` のみ対象リポジトリ外を許すが、末端が symlink なら拒否する。ライセンスの取得先は固定 URL（可変部分は検証済みの `FF_REV` のみ）
- **信頼できないリポジトリ**: ローカルビルドは対象リポジトリ内のコードを実行する。「ローカルビルド（新規・更新共通）」節のとおり、信頼できない内容では実行せず CI か隔離環境で確認する。競合の確認に外部の `diff` を使わない
- **供給網**: 上流は `FF_REV` の 40 桁 commit SHA で固定し、`cargo install` は `--rev` と `--locked` で固定する（`build-local.sh` が source 付き依存を検査して停止する）。サードパーティ action は commit SHA 固定。`FF_REV` の更新手順は [`maintenance.md`](maintenance.md)
- **その他**: 更新はスキル所有ファイルに限り、マニフェストは手で編集しない。上流 fandhe-frontend 自身は適用対象外。改行コードの変換（`core.autocrlf` 等）で未編集でも競合になり得るときは、`--show-diff` で改行だけの差と確かめてから `--update` を使う。次の項目はこのファイルの上の各節（「Step N1 の補足（.gitignore）」「確認事項・注意事項の詳細」ほか）を見る: 読み込みの上限、既存の Rust workspace の `exclude`、`redirects.toml`、`lang` と UI 文言、localStorage のキー、トップページの制約、`actions/cache`、テストの実行方法、`.gitignore` の追記（Step N1 の補足）、ブランド名に上流名を含める場合

## 使い方の例（SKILL.md から移した項目）

SKILL.md の「使い方」から移した項目。

- **新規構築**: 「このリポジトリを GitHub Pages で公開したい」「docs サイト作って」「fandhe-frontend と同じデザインのドキュメントサイトにして」
- **更新（構築済みのリポジトリ）**: 「Pages サイトを更新して」「デザインを最新にして」「setup-github-pages を最新化して」。スキルの雛型（layout・デザイン・workflow）に変更があったとき、同じ手順で対象リポジトリへ反映する
スキルは `.agents/skills/setup-github-pages/` に導入されて使われる。`npx skills update` 等でスキルが新しくなったあとに、対象リポジトリでこのスキルを再実行すれば、更新フローで変更が反映される（スキル側の変更は、利用者が再実行するまで対象リポジトリには届かない）。

## 注意事項の `@latest` の項目

- **`@latest` の可変参照**: `id-token: write` を持つ deploy ジョブへ可変参照 `Fandhe-AI/actions/.github/workflows/pages-deploy.yml@latest` を渡している。`latest` タグが書き換えられると任意のコードがその権限で動くため、Fandhe-AI/actions 側の `latest` タグ保護（更新権限の限定・ruleset）が前提になる。保護を確認できない環境では commit SHA 固定へ切り替える
