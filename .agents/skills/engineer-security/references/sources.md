# engineer-security 出典台帳

`engineer-security`（防御側のアプリケーションセキュリティの専門家）の `SKILL.md` と `references/` が根拠にする出典の台帳。設計の原則と原典（Saltzer と Schroeder・Kerckhoffs・Shannon・Anderson・Schneier・Shostack）、脅威モデリング、認証・認可・秘密情報・入力の実務の指針（OWASP の Cheat Sheet・ASVS・Top 10、NIST、IETF、W3C）、成果物の完全性と依存（SLSA・OpenSSF・SBOM）、脆弱性の開示、プライバシーの設計面、国内の公的資料（IPA・JPCERT/CC・デジタル庁）、歴史と批判から、`SKILL.md` が引く項目を主題ごとに並べた。引用原文・媒体と日付・URL・取得日・検証区分・ライセンスを記す。台帳は通読せず、番号で検索して該当の項目だけ読む。番号は振り直さない。欠番は欠番のままにする（この台帳に載せていない番号は、まだ引いていない項目である。項目の「使いどころ」や「要旨」が指す未掲載の番号も同じ）。

全 103 件。逐語の引用を持つ項目が 103 件（引用ブロックは 207 個）、書誌のみ・要旨のみ（本文を引用しない）の項目は無い。引用ブロックは、S 番号の項目の中で連続する `>` の行を 1 個と数える（各ファイルの冒頭の案内の `>` 行は数えない）。区分の内訳は A 91 件、B 6 件、C 6 件。未検証の項目は番号を振らず、末尾の「未検証・調査の限界」に表で置いた。

## 分割ファイルの索引

| ファイル | 節 | S 番号 |
|---|---|---|
| [legend-attribution.md](sources/legend-attribution.md) | 凡例、帰属上の注意 | — |
| [design-principles.md](sources/design-principles.md) | 設計の原則 | S001〜S012 |
| [threat-modeling.md](sources/threat-modeling.md) | 脅威モデリングと弱点・攻撃の分類 | S013〜S014、S016〜S018、S020〜S026 |
| [authn-authz-secrets-io.md](sources/authn-authz-secrets-io.md) | 認証、認可と信頼境界、秘密情報、入力と出力 | S027〜S028、S032〜S043 |
| [supply-chain-logging.md](sources/supply-chain-logging.md) | 依存とサプライチェーン、ログと検知 | S044〜S052 |
| [disclosure-privacy.md](sources/disclosure-privacy.md) | 脆弱性の扱いと開示、プライバシーの設計面 | S053〜S061 |
| [japan-incentives-people.md](sources/japan-incentives-people.md) | 国内の資料、責任と誘因（経済の観点）、人物の言葉の照合（Schneier ほか） | S062〜S065、S067〜S072、S075〜S078 |
| [history-critique.md](sources/history-critique.md) | 歴史と批判 | S079〜S083、S085〜S092 |
| [versions-first.md](sources/versions-first.md) | 版と時点（前半） | S093〜S102 |
| [versions-second.md](sources/versions-second.md) | 版と時点（後半） | S103〜S108、S110〜S113 |
| [w3c-license-unverified.md](sources/w3c-license-unverified.md) | W3C の文書の権利表示、未検証・調査の限界 | — |

- S 番号から引く: 上の表でファイルを選ぶ。または `grep -rn '^### S041' references/sources/`
- 節の名前（「凡例」「帰属上の注意」「調査の限界」など）で参照されているときは、表の「節」の欄で探す
