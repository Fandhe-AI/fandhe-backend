<!-- source: skills/setup-github-pages/SKILL.md の新規構築フロー（確認項目の表・Step N1・N4 のコマンド）（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-16 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# 新規構築フローの詳細（確認項目・Step N1 と N4 のコマンド）

SKILL.md の「最初にユーザーへ確認すること」と「新規構築フロー（mode=new）」から移した表とコマンドのフェンス。手順の骨格・止める条件・承認境界（Pages の変更は管理者権限と、5-b は利用者の明示的な了承が前提）は SKILL.md が正で、ここは該当 Step のコマンドを実行するときに開く。`SKILL_DIR` は SKILL.md と同じ意味（SKILL.md があるディレクトリの絶対パス）で、読み込んだ SKILL.md の場所から求める。

## 最初にユーザーへ確認すること（確認項目の表）

| 項目 | 既定・注意 |
|------|-----------|
| 対象リポジトリ（`owner/repo`） | 作業ディレクトリの `origin` から推定して提示する |
| サイト title | フッターのブランド名と、トップページの見出しに使う |
| `base_path` | プロジェクトサイトは `/<リポジトリ名>`（自動導出し、変更しない）。リポジトリ名が `<owner>.github.io` の場合のみ空 |
| ブランド表示 | ヘッダーのブランド名（64 文字以内）・タグライン（必須。空にできない）・著作権表記・言語（`ja` 等）・バージョン badge（空なら非表示）・favicon の 1 文字と色（既定 `#2b6cb0`。白文字を載せるため暗めの色） |
| ナビ構成 | セクションとページの一覧。既存の Markdown（`README.md`・`docs/`）を公開する場合は、そのパス |
| 公開範囲の了解 | 上記のとおりサイトは公開される。公開してよい内容か |

## Step N1 のコマンド

```bash
python3 -I -B "${SKILL_DIR}/scripts/scaffold.py" \
  --target . \
  --owner "<owner>" --repo "<repo>" --branch "<既定ブランチ>" \
  --title "<サイト title>" --brand "<ブランド名>" \
  --tagline "<タグライン>" --copyright "© 2026 <名義>" \
  --lang ja --favicon-letter "<英数字1文字>" --favicon-color "#2b6cb0"
```

終了コードは「scaffold.py の概要と終了コード」節のとおり。配置されるもの（`FF_REV`・`build-local.sh` 等のスクリプト・マニフェスト・`pages.yml`・`site/`・`rust-toolchain.toml`・`.gitignore` の追記）の一覧は [`scaffold-reference.md`](scaffold-reference.md) の「新規構築で配置されるもの」に従う。`brand.toml`・旧構成の wrapper は配置しない（旧構成のリポジトリに残っていれば、`--detect` と更新が「削除候補」として表示する。自動では削除しない）。

## Step N4 の 5-a のコマンド

```bash
REPO="owner/repo"   # Step 1 と同じ値
source "${SKILL_DIR}/scripts/check_repo.sh"
check_repo "${REPO}" || { echo "不正なリポジトリ指定: ${REPO}"; exit 1; }
status_of() { awk 'NR==1{print $2}'; }   # `gh api -i` の 1 行目（HTTP/x NNN）から status を取る

perm="$(gh repo view "${REPO}" --json viewerPermission --jq '.viewerPermission')"
[[ "${perm}" == "ADMIN" ]] || { echo "管理者権限が無い（perm=${perm:-?}）。Settings → Pages を手動設定するようユーザーへ案内して中止"; exit 1; }

code="$(gh api -i "repos/${REPO}/pages" 2>/dev/null | status_of)"
case "${code}" in
  404)
    post="$(gh api -i -X POST "repos/${REPO}/pages" -f build_type=workflow 2>/dev/null | status_of)"
    [[ "${post}" == "201" ]] || { echo "Pages 有効化に失敗（HTTP ${post:-?}）。中止"; exit 1; }
    echo "Pages を workflow 方式で有効化した（HTTP 201）" ;;
  200)
    bt="$(gh api "repos/${REPO}/pages" --jq '.build_type')"
    if [[ "${bt}" == "workflow" ]]; then
      echo "既に workflow 方式で有効（変更なし）"
    else
      echo "現在の build_type=${bt}。既存の公開設定を置き換えることになるため、ここで停止する（5-b へ）"
      gh api "repos/${REPO}/pages" --jq '{build_type, source, html_url}'
      exit 3
    fi ;;
  *) echo "判定不能 (HTTP ${code:-?})。認証・権限を確認する。中止"; exit 1 ;;
esac
```

## Step N4 の 5-b のコマンド

SKILL.md の 5-b のとおり、5-a が表示した設定を利用者に伝えて明示的な了承を得てから実行する。

```bash
REPO="owner/repo"   # 5-a と同じ値。別シェルで実行されても安全なよう、検証と権限確認をここでもやり直す
source "${SKILL_DIR}/scripts/check_repo.sh"
check_repo "${REPO}" || { echo "不正なリポジトリ指定: ${REPO}"; exit 1; }
perm="$(gh repo view "${REPO}" --json viewerPermission --jq '.viewerPermission')"
[[ "${perm}" == "ADMIN" ]] || { echo "管理者権限が無い（perm=${perm:-?}）。中止"; exit 1; }
put="$(gh api -i -X PUT "repos/${REPO}/pages" -f build_type=workflow 2>/dev/null | awk 'NR==1{print $2}')"
[[ "${put}" == "204" ]] || { echo "切り替えに失敗（HTTP ${put:-?}）。中止"; exit 1; }
[[ "$(gh api "repos/${REPO}/pages" --jq '.build_type')" == "workflow" ]] || { echo "切り替え後も build_type が workflow でない。中止"; exit 1; }
echo "workflow 方式へ切り替えた"
```
