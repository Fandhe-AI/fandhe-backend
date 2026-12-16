<!-- source: skills/setup-github-pages/SKILL.md の更新フロー Step U0・U1・U2・U3・U5（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-16 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# 更新フローのコマンドと本文（Step U0・U1・U2・U3・U5）

SKILL.md の「更新フロー（mode=update）」から移したコマンドのフェンスと、U2・U3 の本文。手順の骨格・止める条件・承認境界は SKILL.md が正で、ここは各 Step のコマンドを実行するときに開く。`SKILL_DIR` は SKILL.md と同じ意味（SKILL.md があるディレクトリの絶対パス）で、読み込んだ SKILL.md の場所から求める。

## Step U0 のコマンド

作業ツリーの確認と、origin との ahead / behind の確認（SKILL.md の Step U0 の判定規則に従う）。

```bash
test -z "$(git -c status.showUntrackedFiles=all -c core.fsmonitor=false status --porcelain)" \
  || { echo "作業ツリーがクリーンでない。退避またはコミットを依頼して中止"; exit 1; }
START_BRANCH="$(git branch --show-current)"   # 復旧で戻る先。値を控える（別シェルでは渡し直す）
test -n "${START_BRANCH}" || { echo "detached HEAD。ブランチへ移ってから再実行する（中止）"; exit 1; }
BASE="<Step 1 で解決した既定ブランチ>"
test "${START_BRANCH}" = "${BASE}" || { echo "既定ブランチ（${BASE}）ではなく ${START_BRANCH} にいる。利用者に確認する。了承がなければ中止。了承が得られたら BASE=\"${START_BRANCH}\" として続ける"; exit 1; }
# リモートを確認できないまま進まない。fetch・rev-list の失敗、数値でない結果は中止する
git -c core.fsmonitor=false fetch origin "${BASE}" || { echo "fetch に失敗。リモートを確認できないため中止（ネットワーク・認証・origin を確認する）"; exit 1; }
COUNTS="$(git -c core.fsmonitor=false rev-list --left-right --count "origin/${BASE}...${BASE}")" || { echo "rev-list に失敗。中止"; exit 1; }
read -r BEHIND AHEAD <<< "${COUNTS}"          # 「behind ahead」（origin より古い件数・未 push の件数）
[[ "${BEHIND}" =~ ^[0-9]+$ && "${AHEAD}" =~ ^[0-9]+$ ]] || { echo "ahead/behind を数値で取れない（${COUNTS}）。中止"; exit 1; }
if [ "${BEHIND}" -ne 0 ] || [ "${AHEAD}" -ne 0 ]; then
  echo "behind=${BEHIND} ahead=${AHEAD}。この数を利用者に示して確認する。了承が得られるまで更新用ブランチを作らない（了承後は、下の 2 つ目のブロックだけを実行する）"
  exit 1
fi
```

両方 0 のとき、または利用者の了承が得られたときのブランチ作成（SKILL.md の Step U0 の「両方 0 のときだけ…」の続き）。

```bash
NAME="chore/docs-pages-update-$(date +%Y%m%d)"; n=1
while git show-ref --verify --quiet "refs/heads/${NAME}"; do n=$((n+1)); NAME="chore/docs-pages-update-$(date +%Y%m%d)-${n}"; done   # 同名があれば連番
git -c core.fsmonitor=false -c core.hooksPath=/dev/null switch -c "${NAME}" "${BASE}"   # 起点を明示する。NAME も控える。対象リポジトリのフックを走らせない
```

## Step U1 のコマンド

scaffold の適用と記録。SKILL.md の Step U1 のとおり、書き込みが起きた最初の実行の JSON を保持し、同じコマンドを再実行して結果を取り直さない。

```bash
SNAP="$(mktemp)"; RESULT="$(mktemp)"     # 作業ツリーの外のファイル。値を控える（別シェルでは渡し直す）
bash "${SKILL_DIR}/scripts/update-snapshot.sh" guard "${SNAP}"   # scaffold の直前（HEAD を記録し、利用者が触ったパスに印を付ける。再実行の前にも毎回呼ぶ）
python3 -I -B "${SKILL_DIR}/scripts/scaffold.py" --target . --branch "<Step 1 で解決した既定ブランチ>" --json > "${RESULT}"; echo "exit=$?"
cat "${RESULT}"
# 書き込み直後の内容のハッシュを記録する（更新の取り消しで「書いたまま変わっていないか」を比べる基準。書き込みが無い実行は何も記録しない）
bash "${SKILL_DIR}/scripts/update-snapshot.sh" record-json "${SNAP}" < "${RESULT}"
```

exit 3 の差分確認（読み取りのみ。競合した履歴の確認コマンドは [`update-flow.md`](update-flow.md) に従う）:

```bash
python3 -I -B "${SKILL_DIR}/scripts/scaffold.py" --target . --branch "<既定ブランチ>" --show-diff
```

## Step U2 の本文

SKILL.md の Step U2 から移した本文（SKILL.md は短くした版を載せている）。

取り消しの前に、`restore --dry-run` の結果（戻す・消す・`ASK` の予定）と `git status --short` を利用者へ示して了承を取る。`bash "${SKILL_DIR}/scripts/update-snapshot.sh" restore "${SNAP}"` は、U1 の書き込み直後の記録（`${SNAP}`）と一致するファイルだけを戻す。一致しない・判定不能のものは触らず `ASK`（終了コード 4）として出し、**`ASK` が残っている間は `git switch`・`git branch -D` へ進まない**。`${SNAP}` が無い・HEAD が動いた等は何も戻さず `ASK-ALL`（終了コード 3）で止まり、すべて利用者に確認する。`git clean` や `git restore -- .` は使わない。手順の詳細は [`update-recovery.md`](update-recovery.md)「復旧の手順」に従う。

## Step U3 の本文

SKILL.md の Step U3 から移した本文（SKILL.md は短くした版を載せている）。

Step U1 の JSON をもとに、`FF_REV` の旧 → 新（`ff_rev`）・更新したファイル（`updated`）・保持（`kept`）・欠落（`missing`）・競合と解決（`conflicts`）・削除候補（`deprecated`）・`[site]` 移行案の状態（`site_migration`）・警告（`warnings`）・ローカルビルドの結果（Step U2 の終了コードと `verify ok`）を報告する。報告項目の全一覧と、`pages.yml` の build ジョブ名の変更の案内（旧名を required status check に登録しているリポジトリでは、更新 PR が「Expected」のまま待ち続ける。ruleset と classic branch protection の両方を確認して名前の更新を案内する。スキルは ruleset・branch protection を変更しない）は [`update-flow.md`](update-flow.md) の「Step U3 の報告項目」に従う。

## Step U5 のコマンド

Pages 設定の確認のみ（POST / PUT をしない。SKILL.md の Step U5 に従う）。

```bash
REPO="owner/repo"   # Step 1 と同じ値。別シェルでも安全なよう検証をやり直す
source "${SKILL_DIR}/scripts/check_repo.sh"
check_repo "${REPO}" || { echo "不正なリポジトリ指定: ${REPO}"; exit 1; }
gh api "repos/${REPO}/pages" --jq '.build_type'    # workflow であること
```
