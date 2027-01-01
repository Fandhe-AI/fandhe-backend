# engineer-architecture 出典台帳

この台帳は、番号（S 番号。D 番号を持つ台帳は D 番号も）を変えずに、主題別のファイルへ分けた。番号で検索して、下の表から該当のファイルを開き、そのファイルの中で番号を検索する。通読しない。

## 凡例

検証区分の意味、照合の方法、引用の字形、ライセンス欄の読み方、帰属上の注意は [sources/legend.md](sources/legend.md) にある。

## 出典の置き場（番号からファイルを引く）

| ファイル | 含む番号・節 | 主題（探すときに開く） |
|---|---|---|
| [legend.md](sources/legend.md) | 凡例・帰属上の注意 | 検証区分の意味・照合の方法・引用の字形・ライセンス欄の読み方・帰属上の注意を確かめるとき |
| [definition-boundaries.md](sources/definition-boundaries.md) | S002、S006〜S008、S010・S011、S013、S016・S017（節: 定義と本質、境界とモジュール） | Brooks の No Silver Bullet・Fowler のアーキテクチャの定義・Parnas のモジュール分割・Dijkstra・Ousterhout・DDD・Clean Architecture・腐敗防止層を探すとき |
| [composition-adr-diagrams.md](sources/composition-adr-diagrams.md) | S019〜S027、S029〜S031、S039（節: 構成の選択（モノリス・マイクロサービス）、決定の記録（ADR）、図と設計文書（C4・arc42・設計文書）） | Fowler の Microservices・Monolith First・Microservice Trade-Offs / Premium / Prerequisites・Tilkov の批判・Nygard と Fowler の ADR・C4 を探すとき |
| [quality-cloud.md](sources/quality-cloud.md) | S047・S048、S051・S052、S055、S057〜S059、S061（節: 品質特性とトレードオフ、クラウド事業者の指針と配備の原則） | arc42 の品質要求・ATAM・進化的アーキテクチャ（fitness function）・Yagni・AWS Well-Architected Framework を探すとき |
| [distribution-migration.md](sources/distribution-migration.md) | S066・S067、S070、S074・S075、S078・S079、S082・S083、S085（節: 分散とデータ、段階的な移行） | Lamport・分散コンピューティングの 8 つの誤謬・CAP（Brewer・Kleppmann）・Strangler Fig・Branch by Abstraction・Parallel Change・Sacrificial Architecture を探すとき |
| [teams-roles-failures.md](sources/teams-roles-failures.md) | S086、S090、S092、S094〜S096、S098、S101（節: チームと構造（Conway の法則）、アーキテクトの役割、失敗の型と法則） | Conway の法則と逆コンウェイ・MacCormack らの構造の同型性・Team Topologies・Who Needs an Architect?・Big Ball of Mud・Hyrum の法則を探すとき |
| [criticism.md](sources/criticism.md) | S103〜S108（節: 批判と揺り戻し） | DHH の Majestic Monolith・Segment・Shopify・Istio（istiod）・Prime Video のモノリスへの回帰の事例・履歴書駆動開発への警告（Fritzsch ほか）を探すとき |
| [unverified.md](sources/unverified.md) | 節: 未検証・調査の限界 | 未検証の伝聞と、調査の限界を探すとき |

番号から引くときは「含む番号・節」の列で範囲を見つけ、そのファイルを `### S番号` で検索する。番号の範囲は項目の見出しから作った（欠番は含まない）。主題から探すときは「主題」の列で選ぶ。

## 未検証・調査の限界

未検証の項目は番号を持たず、事実・引用として使わない。表と、調査の限界の節は [sources/unverified.md](sources/unverified.md) にある（この台帳の末尾にあたる）。
