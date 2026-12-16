<!-- source: skills/setup-github-pages/SKILL.md の検証（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-16 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# 検証の詳細（ローカル・更新フロー・CI と公開）

SKILL.md の「検証」から移した詳細。完了を宣言する前に、該当する確認を実際に実行して出力を確認する（5 段階ゲートは SKILL.md の「検証」）。

## 検証の項目

### ローカル

| 確認 | コマンド・期待値 |
|------|-----------------|
| ビルド全体 | `bash tools/docs-site-gen/build-local.sh --clean --write-third-party` が終了コード 0。末尾に `verify ok: HTML <n> 件に帰属表記あり` |
| 帰属表記 | 上の `verify ok` が帰属表記（Built with … docs-site と MIT / Apache-2.0 のリンク 2 本）を `index.html`・`404.html` ほか全ページで確認済み（ビルドが失敗すれば exit 非 0） |

ブラウザ確認（`base_path` 配下で配信されるため、同名ディレクトリ経由で配信する。ブランド表示・favicon・検索・テーマ切替・フッターの帰属表記・404 ページを目視する）の手順と、`verify ok` の補助になる目視の確認は [`local-build.md`](local-build.md) の「ブラウザ確認」と「帰属表記の目視補助」に従う。

### 更新フローの確認（mode=update）

適用の結果（Step U1 の JSON）は再実行で取り直さない。確認用の再実行は、適用の報告を保存した後に行う。

| 確認 | コマンド・期待値 |
|------|-----------------|
| 更新の適用 | Step U1 の `scaffold.py` が exit 0。JSON に `ff_rev`（旧 → 新）・`updated`・`check.ok: true` |
| 冪等 | 適用後にもう一度 `scaffold.py --target . --branch "<既定ブランチ>"` を実行して exit 0、`作成: なし` `更新: なし`（差分が出ない） |
| モード | `scaffold.py --target . --detect` が `mode=update` |
| ビルド | `bash tools/docs-site-gen/build-local.sh --clean --write-third-party` が exit 0、`verify ok` |
| Pages 設定 | `gh api "repos/${REPO}/pages" --jq '.build_type'` が `workflow` |

あわせて「ローカル」の帰属表記の確認・ブラウザ確認（ブランド表示・favicon・検索・テーマ切替）で、更新後のデザインが崩れていないことを見る。

### CI・公開

```bash
RUN_ID="$(gh run list --repo "${REPO}" --workflow pages.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
gh run watch --repo "${REPO}" "${RUN_ID}" --exit-status         # build → deploy が success
URL="$(gh api "repos/${REPO}/pages" --jq '.html_url')"
curl -sS -o /dev/null -w '%{http_code}\n' "${URL}"              # 200
```

`curl` が 404 のときは反映待ち（数十秒）を疑い、再実行しても 404 なら Pages の Source 設定と `base_path` を確認する。`deploy` ジョブが pending のままなら「よくある失敗」の `runner-label` を確認する。
