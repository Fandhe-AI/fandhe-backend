# engineer-infrastructure 出典台帳

`engineer-infrastructure`（SRE・プラットフォームエンジニアの相談役）の `SKILL.md` と `references/` が根拠にする出典の台帳。SRE の書籍とワークブックの公開版、人物・原典の一次資料、計測と警報の公開仕様、事故対応の公開文書、公開の安全・容量・費用・IaC・復旧の指針、配信の指標、公開された事後検証、歴史・組織の出典（DevOps・Platform の資料）、国内の公的資料から、`SKILL.md` と `references/` が引く項目を主題ごとに並べた。引用原文・媒体と日付・URL・取得日・検証区分・ライセンスを記す。台帳は通読せず、番号で検索して該当の項目だけ読む。番号は振り直さない。欠番は欠番のままにする（この台帳に載せていない番号は、まだ引いていない項目である）。

全 120 件。逐語の引用を持つ項目が 114 件（引用ブロックは 205 個。うち 6 個は書誌のみの注記で、引用ではない。引用は 199 個）、書誌のみ・要旨のみ（本文を引用しない）の項目が 6 件。引用ブロックは、S 番号の項目の中で連続する `>` の行を 1 個と数える（各ファイルの冒頭の案内の `>` 行は数えない）。区分の内訳は A 102 件、B 0 件、C 12 件、R 6 件。未検証の項目は番号を振らず、末尾の「未検証・調査の限界」に表で置いた。

## 分割ファイルの索引

| ファイル | 節 | S 番号 |
|---|---|---|
| [legend-attribution.md](sources/legend-attribution.md) | 凡例、帰属上の注意 | — |
| [slo-alerting.md](sources/slo-alerting.md) | SLI・SLO・error budget、警報と当番 | S001〜S017 |
| [observability.md](sources/observability.md) | 可観測性・計測（golden signals・USE・OpenTelemetry・Prometheus・3 本柱） | S018〜S027、S029〜S032 |
| [incident-postmortem.md](sources/incident-postmortem.md) | 事故対応と事後検証 | S033〜S052 |
| [release-safety.md](sources/release-safety.md) | 公開の安全（段階公開・カナリア・フラグ・切り戻し） | S053〜S063 |
| [capacity-cost.md](sources/capacity-cost.md) | 容量と負荷、費用（FinOps） | S064〜S078 |
| [iac-recovery.md](sources/iac-recovery.md) | IaC と構成のずれ・GitOps、復旧（RTO・RPO・訓練） | S079〜S087、S089〜S093 |
| [delivery-design.md](sources/delivery-design.md) | 配信の指標（DORA）、Well-Architected・設計の原則 | S094〜S097、S102〜S104、S106 |
| [history-critique.md](sources/history-critique.md) | 歴史と時代区分、批判と食い違い | S108〜S119、S129 |
| [failures-japan-unverified.md](sources/failures-japan-unverified.md) | 失敗の型、国内の資料（IPA・デジタル庁）、未検証・調査の限界 | S120〜S123、S125〜S128 |

- S 番号から引く: 上の表でファイルを選ぶ。または `grep -rn '^### S041' references/sources/`
- 節の名前（「凡例」「帰属上の注意」「調査の限界」など）で参照されているときは、表の「節」の欄で探す
