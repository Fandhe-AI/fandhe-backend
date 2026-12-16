<!-- source: skills/setup-github-pages/SKILL.md のローカルビルドと検証（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-15 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# ローカルビルドの詳細とブラウザ確認

SKILL.md の「ローカルビルド（新規・更新共通）」と「検証」から移した詳細。

## 仕組みの詳細（生成器・ブランド設定・デプロイ）

仕組みは次のとおり。

- **生成器**: fandhe-frontend の Rust 製 SSG（`crates/docs-site`）をそのまま使う。`tools/docs-site-gen/FF_REV` の commit を匿名の `cargo install --git`（`--locked`）で `docs-site` バイナリとしてインストールし、`--no-page-sections` で生成する（旧構成の wrapper crate はビルドに使わない）
- **ブランド設定**: ヘッダーのブランド名・GitHub リンク・フッター等は `site/nav.toml` の `[site]`（`brand`・`repository_url`・`tagline` 等）で指定する。上流の生成器がそのまま出力するため、生成後の置換は行わない。`[site]` の各キーの許容値は[上流ガイド](https://github.com/Fandhe-AI/fandhe-frontend/blob/b3e31ef663a98b6080feb98c84ade238d1074a08/docs/guides/docs-site-external-repos.md)が正（ここへは書き写さない）。上流名は帰属表記（Built with … docs-site と MIT / Apache-2.0 のリンク）の中にだけ残る（[`maintenance.md`](maintenance.md)）
- **デプロイ**: `Fandhe-AI/actions` の共通 reusable workflow（`pages-deploy.yml@latest`）を呼ぶ

## build-local.sh の工程

`build-local.sh` は CI と同じ入口で、次を順に行う（失敗した工程は stderr の `==> ` 行で分かる）。`--clean` は既定の出力先 `_site/` が存在すれば空にしてから生成する（無ければ何もしない）。出力先が非空のまま `--clean` なしで実行するとエラーで止まる。

1. `FF_REV` を `^[0-9a-f]{40}$` で検証
2. `--write-third-party` 指定時: 固定 rev（`FF_REV`）の `LICENSE-MIT` を `raw.githubusercontent.com` から取得して `THIRD-PARTY-LICENSES` を生成（`FF_REV` が変わると commit の記載も変わるため、更新でも付ける）。取得は https 限定・リダイレクト非追従・30 秒・64KiB 上限で、HTTP 200 以外・上流の著作権行や許諾文が無い本文は**既存ファイルを変えずに停止**する
3. `check_site.py`（`[site]` のブランド値と base_path 整合・予約アセット・プレースホルダー残存）
4. `docs-site` を匿名 `cargo install --git`（`--rev "${FF_REV}" --locked`、インストール先は `tools/docs-site-gen/target/docs-site-install`）。検査済み記録・実行ファイル・台帳（`.crates.toml`）の URL と `FF_REV` がすべて一致する場合は `build-local.sh` が再インストールを省略し、欠落・不一致は再インストールへ倒す
5. `docs-site --no-page-sections` でサイトを `_site/` へ生成（リンク検査は fail-closed）
6. 最小 verify と帰属表記の確認（`verify_attribution`。生成後の置換は無い。Built with … docs-site の文言と MIT / Apache-2.0 のリンク 2 本が連なって残っていることだけを見る。上流名の残存は検査しない）

## ブラウザ確認

ブラウザ確認（`base_path` 配下で配信されるため、同名ディレクトリ経由で配信する）:

```bash
PREVIEW="$(mktemp -d)"
ln -s "${PWD}/_site" "${PREVIEW}/<repo>"
python3 -m http.server --directory "${PREVIEW}" --bind 127.0.0.1 8000
# → http://127.0.0.1:8000/<repo>/ を開く
```

確認ポイント: ヘッダー左上のブランド名・マーク、右上の GitHub リンク先、バージョン badge（削除した場合は無いこと）、左サイドバーと前後ページ移動、検索（`/` キー）、テーマ切替、フッターのタグライン・著作権・「Built with fandhe-frontend docs-site」と LICENSE リンク、favicon、404 ページ（存在しない URL）。

## THIRD-PARTY-LICENSES の扱い

`THIRD-PARTY-LICENSES` はリポジトリへコミットする。生成サイトには上流 SSG の出力（HTML / CSS / JS）が含まれるため、MIT の著作権表示とライセンス文の同梱が必要になる。フッターの「Built with fandhe-frontend docs-site (MIT OR Apache-2.0)」の表記とライセンスリンクは上流の出力のまま保持される。これは帰属の実務手順であり、法的助言ではない。判断が必要な場合は法務に確認する。

## 帰属表記の目視補助

| 確認 | コマンド・期待値 |
|------|-----------------|
| 目視の補助 | `grep -o fandhe-frontend _site/index.html \| wc -l` が帰属表記の 4 件（帰属リンクの href とリンク文言、LICENSE リンク 2 件。1 ページの実測）のみ（リポジトリ名に `fandhe-frontend` を含む場合は base_path・自サイトの URL も数えられるため、`verify ok` を正とする）。`grep -c` は HTML が 1 行のため行数しか数えず使えない |

## SKILL.md の要約として使っていた版（ローカルビルド・THIRD-PARTY-LICENSES）

SKILL.md の「ローカルビルド（新規・更新共通）」から移した段落。上の「build-local.sh の工程」「THIRD-PARTY-LICENSES の扱い」の要約版にあたる。

`build-local.sh` は CI と同じ入口で、`FF_REV` の検証 → `THIRD-PARTY-LICENSES` の生成（`--write-third-party`）→ `check_site.py` → 匿名 `cargo install --git`（`--rev "${FF_REV}" --locked`）→ `_site/` へ生成 → 帰属表記の確認（`verify_attribution`）を順に行う。失敗した工程は stderr の `==> ` 行で分かる。`--clean` は既定の出力先 `_site/` を空にしてから生成する（非空のまま `--clean` なしで実行するとエラーで止まる）。工程ごとの詳細はこのファイルの上の「build-local.sh の工程」を参照する。

`THIRD-PARTY-LICENSES` はリポジトリへコミットする（生成サイトに上流 SSG の出力が含まれるため、MIT の著作権表示とライセンス文の同梱が必要。フッターの帰属表記とライセンスリンクは上流の出力のまま保持される）。法的助言ではなく、判断が必要な場合は法務に確認する。詳細はこのファイルの上の「THIRD-PARTY-LICENSES の扱い」。

## SKILL.md の冒頭の「仕組み」の元の段落

SKILL.md の冒頭から移した段落（SKILL.md は短くした版を載せている）。

仕組み: 生成器は fandhe-frontend の Rust 製 SSG（`FF_REV` 固定の匿名 `cargo install --git`・`--locked`・`--no-page-sections`）、ブランドは `site/nav.toml` の `[site]`（生成後の置換はしない。各キーの許容値は[上流ガイド](https://github.com/Fandhe-AI/fandhe-frontend/blob/b3e31ef663a98b6080feb98c84ade238d1074a08/docs/guides/docs-site-external-repos.md)が正）、デプロイは `Fandhe-AI/actions` の共通 reusable workflow（`pages-deploy.yml@latest`）。詳細はこのファイルの上の「仕組みの詳細（生成器・ブランド設定・デプロイ）」。
