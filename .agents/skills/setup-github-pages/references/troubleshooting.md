<!-- source: skills/setup-github-pages/SKILL.md のよくある失敗（SKILL.md から逐語で移した表） -->
<!-- 最終確認日: 2026-12-15 -->
<!-- 取得状況: ✅ SKILL.md の記述を変更せずに移した（相対リンクだけ references/ 内の書き方へ直した。挙動の正は scripts/ と tests/） -->

# よくある失敗と回避策

SKILL.md の「よくある失敗」から移した表。エラーや想定外の挙動に当たったときに開く。

| 問題 | 回避策 |
|------|--------|
| `cargo install --git` が認証失敗する | 上流は submodule 非依存化済みで、匿名の `cargo install --git` が通る。`build-local.sh` は `GIT_TERMINAL_PROMPT=0` で認証待ちを避けて即時に失敗させる。まず `git -C / config --get-regexp '^url\..*\.insteadof$' >/dev/null && echo あり` で `url."git@github.com:".insteadOf "https://github.com/"` のような書き換え規則が無いか有無だけ確認する。「あり」は GitLab 等の無関係な規則でも出るため、規則の存在を示すだけで github.com への適用は保証しない（FF_URL への適用有無は、規則の値を出さずに判定する `build-local.sh` の失敗時案内が見る。案内が出れば適用あり）。（`>/dev/null` を外さない。設定キーに `user:token@` 等の認証情報が含まれ得て、表示するとログに残る）。あると cargo が ssh で取得しようとし、ssh-agent 認証ができず `failed to authenticate` で止まる。回避策は `CARGO_NET_GIT_FETCH_WITH_CLI=true` を付けて `build-local.sh` を実行すること（git CLI も書き換えに従うため、書き換え先の認証が通る環境が前提）。`build-local.sh` は失敗時にこの案内を stderr へ出すが、環境変数は匿名取得の前提を変えないため自動では付けない。GitHub ホステッドランナーの CI では起きない。書き換えが無ければネットワーク・`FF_REV` の commit が上流に存在するかを確認し、再試行する |
| deploy ジョブが永久に pending | reusable workflow の `runner-label` 既定は `self-hosted`。`pages.yml` では必ず `runner-label: ubuntu-latest` を明示する（テンプレートは設定済み。消さない） |
| `site/assets/` に `site.css` 等を置いてビルドエラー | 予約アセット名（`references/site-format.md`）を避ける。`check_site.py` が具体名を報告する |
| リンク切れで生成が失敗し `_site/` に何も出力されない | fail-closed 仕様。出力されたエラーの 1 件ずつを直す（存在しない `#anchor`・nav 未登録の `.md`・存在しない絶対パス） |
| ページ内リンクが公開後に 404 | 絶対パスリンクに `base_path`（`/<repo>`）が無い。`[x](/<repo>/usage/)` と書くか、`[x](./usage.md)` を使う |
| 画像が表示されない | 上流は画像非対応（`![a](x)` は `!` とリンクになる）。表・コードブロックで代替する |
| `verify` が「帰属表記が無い」で失敗する | 上流 DOM が変わったか、`[site]` 以外の経路で帰属表記が消えた。スキル保守者は [`maintenance.md`](maintenance.md) の「FF_REV の更新手順」で帰属パターンを再確認する。対象リポジトリ側の利用者は更新を取り消してスキル側の修正を待つ（Step U2） |
| `build-local.sh` が「LICENSE-MIT の取得に失敗」で止まる | `raw.githubusercontent.com` へ到達できない、または `FF_REV` の commit に `LICENSE-MIT` が無い。ネットワークを確認して再試行する。`THIRD-PARTY-LICENSES` は変更されない |
| `scaffold.py` が「競合」で exit 3 になる | スキル所有ファイルが配置後に編集されている、またはマニフェストが無い（旧版配置・別用途）。`--show-diff` で差分を確認して利用者に見せ、編集を残すなら手動統合、置き換えてよいときだけ `--update`。**`kind` が `symlink` / `not_regular` / `unreadable` / `outside_root` の競合は `--update` でも解消しない**ので、手動で通常ファイルへ直す。旧版からの移行は `--update` 1 回でマニフェストが書かれ、以後は未編集なら自動更新される。`pages.yml` の追加 paths は利用者区間へ書く |
| `pages.yml` に足した `paths` が更新で競合する・消える | 区間の外へ書いている。`sgp:user-paths:begin` と `end` の間（利用者区間）へ書く。旧版（区間なし）の追加 paths は初回の更新で区間へ移る |
| 更新したのにスキルの新しい変更が反映されない | スキル側が更新されていない（`npx skills update` 等でスキルを最新にしてから再実行する）。マニフェストが不正で無視されている場合は警告が出る |
| `scaffold.py` の更新が exit 2（既定ブランチを決められない） | 既存の `pages.yml` から `branches` を読めない（編集済み）。`--branch <既定ブランチ>` を付ける |
| `scaffold.py` が exit 4（check_site 失敗） | 利用者編集ファイル（nav.toml）の不備。`[site]` の必須キーが無い場合は、不足キーと追記例が表示されるので追記する（旧 brand.toml からの読み替えは Step U の exit 4 を参照） |
| `build-local.sh` が「シンボリックリンクのため、書き込み・削除をしない」「対象リポジトリの外へ解決される」で止まる | `target`・`target/docs-site-install`・`THIRD-PARTY-LICENSES`・出力先のいずれかが symlink（または親が外を指す）。通常のファイル・ディレクトリに置き換える |
| `build-local.sh` が「`docs-site` が生成されていない」「`cargo install` が失敗」で止まる | ネットワーク・`rust-toolchain.toml`・`.cargo/` の設定を確認して再試行する（認証失敗なら上の `cargo install --git` の行を参照）。初回は上流のビルドに時間がかかる |
| `build-local.sh` が「出力先が既に存在し空ではない」で止まる | `--clean` を付ける（既定の `_site/` のみ削除対象） |
| build は成功するが deploy だけ失敗する | Pages の Source が「GitHub Actions」でない。Step N4 を実行する（更新フローでは自動で実行せず、利用者の了承を取る） |
| `${{ }}` を `run:` に書き足してしまう | env 経由で渡す（式の直書きはインジェクション経路になる） |
