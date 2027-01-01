# Repository Structure: ルート直下のファイル

`CLAUDE.md` の Repository Structure から原文のまま移したツリーの一部。CLAUDE.md には各エントリの冒頭だけを残した。

```
├── CLAUDE.md              # Claude Code 運用ガイド
├── AGENTS.md              # 横断的設計規約（TASK-2.3）+ AI エージェント向け変更ガイド
│                            # （モジュール境界・変更手順・判定基準・エスカレーション基準、TASK-11.3）
├── README.md
├── LICENSE-MIT            # MIT ライセンス（デュアルライセンスの一方、イシュー #94）
├── LICENSE-APACHE         # Apache License 2.0（デュアルライセンスの一方、イシュー #94）
├── CONTRIBUTING.md        # 貢献ガイド（開発フロー・コミット規約・設計原則・ライセンス同意、イシュー #94）
├── skills-lock.json       # 導入スキルのロック
├── .codex/                # Codex 用の hooks（`hooks.json`。`.claude/settings.json` の hooks と同じ内容）
├── Makefile               # 開発タスクの入口（setup / build / test / lint / audit / docker-*。
│                            # CI と同一コマンドをローカル再現、`make help` で一覧。薄い入口で
│                            # 複数行処理は scripts/ へ。編集方針は .claude/rules/makefile.md）
├── lefthook.yml           # git hooks 定義（pre-commit: staged .rs の rustfmt --check、commit-msg:
│                            # Conventional Commits 検証。`make hooks` で配線。編集方針は
│                            # .claude/rules/git-hooks.md）
├── .editorconfig          # エディタ設定統一（Rust 4 スペース・YAML/TOML 等 2 スペース）
├── .gitattributes         # `* text=auto eol=lf` でチェックアウト時の改行を LF に正規化
│                            # （`fuzz/corpus/**`・CRLF フィクスチャは `-text` で除外、
│                            # Windows matrix ランナーでの `cargo fmt --check` 偽陽性防止、
│                            # イシュー #679）
├── Dockerfile             # 開発用コンテナイメージ（rust:slim + rustfmt/clippy。本番配布用ではない）
├── compose.yaml           # 開発用 Docker Compose（`make docker-shell` / `make docker-test`。
│                            # cargo レジストリ・target をボリュームで高速化）
├── Cargo.toml             # cargo workspace ルート（TASK-1.1 で構築、resolver = "3"）。
│                            # `[workspace.package] version` + `[workspace.dependencies]`
│                            # （内部 15 クレートを path + version で定義）で lockstep
│                            # バージョン・path 依存の version 併記を一元管理し、各クレートは
│                            # `version.workspace = true` + `{ workspace = true }` で継承する
│                            # （イシュー #452。`docs/design/crates-io-release.md` 7.2 節参照）
├── rust-toolchain.toml    # stable + rustfmt/clippy
├── THIRD-PARTY-LICENSES    # 生成サイトに含まれる fandhe-frontend docs-site 出力（MIT）の帰属表記。
│                            # `build-local.sh --write-third-party` が生成する
```
