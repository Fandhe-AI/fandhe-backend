<!-- source: skills/setup-github-pages/SKILL.md の更新フロー Step U1〜U3（SKILL.md から逐語で移した詳細） -->
<!-- 最終確認日: 2026-12-15 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# 更新フローの詳細（Step U1 の終了コード別の対処・Step U2 の復旧の判断・Step U3 の報告項目）

SKILL.md の「更新フロー（mode=update）」から移した詳細。手順の骨格・止める条件・承認境界は SKILL.md が正で、ここは各 Step の結果を読むときに開く。

## Step U1 の終了コード別の対処

- **exit 4 は、所有ファイルの書き込みが済んだ後の検証失敗**（実装の順序: 分類 → 書き込み → マニフェスト・`.gitignore` → 配置後の検証）。直して再実行した 2 回目の JSON は、書き込み系のキーが空になる。**再実行の JSON は、`check`・`warnings`・`missing` と、再実行で追加で作られた `created` を足すためだけに使い**（再実行の出力も同じ `record-json` で `${SNAP}` へ追記する）、U3 の報告と U2 の復旧は 1 回目と再実行を合わせたものを使う
- exit 0 で `missing` があり引数を付けて再実行する経路も同じ（1 回目の JSON を保持し、再実行の `created`・`warnings`・`check` を足す）
- exit 3 は 1 回目が**何も書かない**ので、`--update` 付きの再実行の JSON をそのまま使ってよい

`--branch` が既存の `pages.yml` と食い違うと `warnings` に載る。結果は終了コードで分岐する。

- **exit 0**: `missing`（欠落した利用者ファイル）があれば、利用者に再作成の要否を確認し、必要なら `--owner`・`--repo`・`--branch`・`--title`・`--tagline`（既存の `nav.toml` の `[site].tagline` の値、無ければ利用者に確認。`nav.toml` が保持される場合も引数は必須）を付けて再実行する（上記のとおり、1 回目の JSON を保持して再実行の分を足す）。`warnings` に「ローカルビルドで実行・読み込まれ得る」想定外ファイルの警告があれば、内容を利用者に示して了承を得るまで Step U2 へ進まない。Step U2 へ
- **exit 3（競合）**: **勝手に `--update` を付けない**。競合ごとに差分を確認して利用者に見せ、判断を仰ぐ。

  ```bash
  python3 -I -B "${SKILL_DIR}/scripts/scaffold.py" --target . --branch "<既定ブランチ>" --show-diff
  git log -p -n 3 --no-color --no-ext-diff --no-textconv -- <競合したファイルのパス> | head -200 | cat -v
  ```

  `git log -p` は利用者自身の編集の履歴を見るためで、git 管理下のオブジェクトを読むので symlink を辿らない（出力は `cat -v` と `head` で絞る）。`kind` ごとに扱いが違う（詳細は [`scaffold-reference.md`](scaffold-reference.md)）。
  - **`symlink` / `not_regular` / `unreadable` / `outside_root`**: `--update` では解消しない。手動で通常ファイルへ直す（`outside_root` は親ディレクトリの symlink が対象の外を指しているので、通常のディレクトリへ直す。`path` が `tools/docs-site-gen` / `tools/docs-site-gen/src` の `symlink` は、リンク先の中身を確認し、通常のディレクトリへ置き換える）。直してから再実行する
  - それ以外: 利用者の編集を残したい場合は手動で統合し、置き換えてよいと確認できたときだけ `--update` 付きで再実行する（編集を失わせる。実行前に差分を控える。この再実行の JSON を以降の報告に使う）
  - `pages.yml` の追加の監視パス: **区間のある版**は、利用者区間へ書き足してから再実行する。**旧版（区間なし）**は、`--update` の実行が追加 paths のうち検証を通ったものを自動で利用者区間へ移す（落とした分は `warnings` に出る）
- **exit 4**: `nav.toml` の `[site]` に必須キー（`brand`・`repository_url`・`tagline`・`copyright`・`version_badge`・`brand_mark`）が無い、`nav.toml` が欠落している等。所有ファイルは書き込み済み。旧 `brand.toml` が残っていれば JSON の `site_migration`（人間向け出力は stderr）に `[site]` の案が出る（`nav.toml`・`brand.toml` は書き換えない・削除しない。`applied` は常に false）。`site_migration.status` で分岐する: `proposal` は案を利用者と確認して `nav.toml` の既存 `[site]` へキー単位で反映する（`entries` の `state` が `add` のキーは追記、`replace` のキーは既存の行を置き換える。同名キーを重複させると check_site が拒否する）。`needs_input`（旧 `tagline` が空）は利用者にサイトの説明文を確認し、`__SGP_TAGLINE__` の行を置き換える（既定値は補わない）。`invalid`・`unreadable` は `problems` のキーを旧 `brand.toml` で直すか `nav.toml` へ手で追記する。`migrated` は案内のみ。**自動運転（非対話）では反映せず、案と `problems` を「要対応」として報告する**。反映後に同じコマンドを再実行する（JSON の扱いは上記。詳細は [`scaffold-reference.md`](scaffold-reference.md)）
- **exit 2**: JSON の `error` を読み、指摘（symlink・適用対象外・`.gitignore` の不備・親パスが通常ファイルなど）を直す。書き込み前の検査で止まった場合は何も書かれていない。書き込みの途中の OS エラーなら、失敗したファイルは未変更か未作成のままで、それ以前に書けた分が JSON の `created` / `updated` に残る（原因を直して同じコマンドを再実行する。書けたファイルは `same`、未着手の更新は自動更新、未作成は新規作成になり収束する）。`error` が一時ファイル（`.<名前>.<乱数>.sgp-tmp`）を消せなかったと伝えたら、内容を確認して手動で削除する（プロセスの強制終了で残ることもある。削除してよい）

## Step U2 の復旧の判断

取り消しの前に、`restore --dry-run` の結果（戻す・消す・`ASK` の予定）と `git status --short` を利用者へ示して了承を取る。手順の詳細は [`update-recovery.md`](update-recovery.md)「復旧の手順」に従う。判定は、U1 の書き込み直後に記録した内容（`${SNAP}`）との**比較**で行い、`bash "${SKILL_DIR}/scripts/update-snapshot.sh" restore "${SNAP}"` が**記録と一致するファイルだけ**を戻す（HEAD にあれば復元、HEAD に無いと確定できれば削除）。一致しない・消えた・symlink に変わった・基準を信頼できない・判定不能のものは触らず `ASK` として出す（終了コード 4。**`ASK` が残っている間は `git switch`・`git branch -D` へ進まない**）。利用者に差分を示して個別に判断を仰ぐ。`${SNAP}` が無い・HEAD が動いた・リポジトリのローカル設定に filter 等があるときは、何も戻さず `ASK-ALL`（終了コード 3）で止まり、すべて利用者に確認する。利用者編集ファイルは記録も削除もしない。`git clean` や `git restore -- .` は使わない。

## Step U3 の報告項目

Step U1 の JSON をもとに、次を利用者へ報告する。

- `FF_REV` の旧 → 新（`ff_rev.old` / `ff_rev.new`）
- 更新したファイルと理由（`updated`）、保持したファイル（`kept`）、欠落（`missing`）、競合と解決（`conflicts`）、削除候補（`deprecated`）、旧構成の生成物の案内（`legacy_artifacts`）、`[site]` 移行案の状態（`site_migration`）、警告（`warnings`）
- `manifest_recreated` が true なら、旧版（マニフェストなし）からの移行であり、以後は未編集の所有ファイルが自動更新になること
- ローカルビルドの結果（Step U2 の終了コードと `verify ok`）
- 更新で `pages.yml` の build ジョブ名が `build: docs site (SSG + linkcheck)` に変わる（旧名は末尾が `+ rebrand)`）。旧名を required status check に登録しているリポジトリでは check 名が変わり、更新 PR が「Expected」のまま待ち続けるため、ruleset と classic branch protection の両方を確認し、旧名が登録されている側の required status check を新名へ更新するよう案内する（ruleset は `required_status_checks` の `context`、branch protection は `required_status_checks.checks` の `context`）。スキルは ruleset・branch protection を変更しない。利用者が PUT で更新する場合は、ruleset は `integration_id`、branch protection は `app_id` の束縛を保持する
