# engineer-infrastructure 出典台帳（配信の指標・設計の原則）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 配信の指標（DORA）

### S094 Nathen Harvey「DORA's software delivery performance metrics」（DORA の案内頁、5 つの指標）

> DORA has identified five software delivery performance metrics that provide an effective way of measuring the outcomes of the software delivery process.

> DORA's research has repeatedly demonstrated that speed and stability are not tradeoffs.

- 媒体・日付: dora.dev の Guides、署名「by Nathen Harvey」、頁末「Last updated: January 5, 2026」
- URL: https://dora.dev/guides/dora-metrics/（https://dora.dev/guides/dora-metrics-four-keys/ から転送）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0（頁末に明記）。出典を示せば要旨・訳も可。短い引用に留める。 要旨（本 skill の言葉）: 現行の 5 指標は、速さ（throughput）の側が「変更のリードタイム」「デプロイの頻度」「失敗したデプロイからの復旧時間」、不安定さ（instability）の側が「変更失敗率」「デプロイの手戻り率」。1 つのアプリ・サービスごとに測るのが向く。頁が引く Farley の文（Modern Software Engineering）は Farley の言葉で、DORA の文ではない。 使いどころ（本 skill の整理）: 配信の速さと安定の測り方。4 指標を Forsgren や Accelerate の逐語として扱わない（書籍は S097 の書誌のみ） 区分の根拠・範囲: DORA の公式頁。2 つ目は DORA の研究の主張で、自称。

### S095 Nathen Harvey「DORA's software delivery performance metrics」（よくある落とし穴）

> Setting metrics as a goal.

> These metrics are meant to be applied at the application or service level.

> Ignoring Goodhart's law and making broad statements like, "Every application must deploy multiple times per day by year's end," increases the likelihood that teams will try to game the metrics.

> Comparing metrics between vastly different applications (for example, a mobile app and a mainframe system) can be misleading.

- 媒体・日付: dora.dev の Guides、署名「by Nathen Harvey」、頁末「Last updated: January 5, 2026」
- URL: https://dora.dev/guides/dora-metrics/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0（頁末に明記）。出典を示せば要旨・訳も可。短い引用に留める。 要旨（本 skill の言葉）: 指標を目標にすると Goodhart の法則で操作されやすい（Goodhart の法則を無視して「年末までに全アプリで 1 日複数回デプロイ」のように言うと、チームが指標を操作しやすくなる）。1 つの指標だけを見る、業界を言い訳にする、性質の違うアプリどうし（モバイルアプリとメインフレームなど）を比べる、指標をチームごとに分断する、他チームと競う、測ることに費やして改善しない、を落とし穴に挙げる。指標は 1 つのアプリ・サービスの単位で使う。 使いどころ（本 skill の整理）: 指標が目標になる問題を、指標の出し手自身の注意として示す。チームの評価に使う話への留保。

### S096 Nathen Harvey「A history of DORA's software delivery metrics」（名称と数の変遷）

> The metric historically known as "mean time to recover (MTTR)" or "time to restore service" was renamed and redefined as failed deployment recovery time.

> To test this, they introduced a fifth metric: deployment rework rate.

- 媒体・日付: dora.dev の Insights、署名「by Nathen Harvey」、頁表示 January 2, 2026
- URL: https://dora.dev/insights/dora-metrics-history/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0。短い引用に留める。 要旨（本 skill の言葉）: 頁によれば、2014 年は 4 変数で始めたが変更失敗率が他と 1 つの構成概念にまとまらず 3 指標で定義した。2015 年に速さと安定の 2 面になった。2018 年に可用性を加えて SDO 性能と呼び、2021 年に信頼性へ広げた（2021 年の報告書が信頼性を「5 つ目の指標」と呼んだのは不正確だった、と頁は書く）。2023 年に MTTR を「失敗したデプロイからの復旧時間」へ改めた。変更が原因の障害と、データセンターの停止など外の原因の障害を分けるためである。2024 年に手戻り率を加え 5 指標になった。 使いどころ（本 skill の整理）: 年によって指標の名と数が違うことを書く根拠。「4 つの指標」「MTTR」と書かれた資料の時点を確かめる。 区分の根拠・範囲: DORA 自身による経緯の説明。各年の報告書の原文は未取得。 食い違い: Wikipedia「DevOps」は、2016 年の State of DevOps の報告書で DORA の指標が公表され、最初の State of DevOps の報告書は 2012 年（Puppet Labs）と書く（同頁に一次資料の要求の注あり）。dora.dev の記述と年が合わない。この台帳では dora.dev の記述だけを使い、Wikipedia の年は確かめていない（U）

### S097 Nicole Forsgren・Jez Humble・Gene Kim『Accelerate』（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: IT Revolution。書名『Accelerate: The Science of Lean Software and DevOps: Building and Scaling High Performing Technology Organizations』、出版社頁の表示で Publication Date March 27, 2018、288 頁、Paperback ISBN 9781942788331
- URL: https://itrevolution.com/product/accelerate/
- 取得日: 2026-11-20
- 検証区分: R
- 備考: ライセンス: 書籍。本文は引用しない。 要旨（本 skill の言葉）: DORA の研究をまとめた本（出版社頁の紹介の範囲。どの年の調査を含むかは本文で確かめていない）。4 指標の原典として指す先。現行の 5 指標とは違う（S096）。 使いどころ（本 skill の整理）: 4 指標の出典の指し先。本文の個別の主張・数値は未確認。 区分の根拠・範囲: 書誌のみ。


## Well-Architected・設計の原則

### S102 AWS「Design principles」（Well-Architected Framework、Reliability）

> Changes to your infrastructure should be made using automation.

> Replace one large resource with multiple small resources to reduce the impact of a single failure on the overall workload.

- 媒体・日付: AWS Well-Architected Framework（docs.aws.amazon.com）。同じ枠組みの Release notes に「Framework update (11-16-2026)」「The six individual pillar whitepapers have been consolidated into a single unified AWS Well-Architected Framework document.」とある。旧来の柱ごとの白書の頁（reliability-pillar/design-principles.html など）は「This whitepaper is for historical reference only」と表示されている
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/rel-design-principles.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Notices の頁に「Copyright © 2026 Amazon Web Services, Inc. or its affiliates」と、情報提供のみで約束をしない旨。再利用の条件は未確認・短い引用に留める。 要旨（本 skill の言葉）: 信頼性の設計原則は 5 つ。失敗から自動で回復する（指標は技術の値でなく事業の価値で測る）、回復の手順を試す、横に広げて単一の失敗の影響を小さくする、容量を推測しない、変更を自動化で管理する。 使いどころ（本 skill の整理）: 信頼性の設計の点検項目。AWS の製品に依らない原則の部分だけを使う。 区分の根拠・範囲: 統合後の Framework の頁から引用。旧白書の頁の文言とは混ぜない。

### S103 AWS「Design principles」（Well-Architected Framework、Operational excellence）

> Automated deployment techniques together with smaller, incremental changes reduces the blast radius and allows for faster reversal when failures occur.

> In the cloud, you can employ automation safety by configuring guardrails, including rate control, error thresholds, and approvals.

- 媒体・日付: AWS Well-Architected Framework（docs.aws.amazon.com）。同じ枠組みの Release notes に「Framework update (11-16-2026)」「The six individual pillar whitepapers have been consolidated into a single unified AWS Well-Architected Framework document.」とある。旧来の柱ごとの白書の頁（reliability-pillar/design-principles.html など）は「This whitepaper is for historical reference only」と表示されている（統合後の Framework の Cloud Workloads の下）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/ops-design-principles.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Notices の頁に「Copyright © 2026 Amazon Web Services, Inc. or its affiliates」と、情報提供のみで約束をしない旨。再利用の条件は未確認・短い引用に留める。 要旨（本 skill の言葉）: 運用の設計原則は、行動につながる可観測性、安全に自動化する（速さの制限・エラーの閾値・承認という歯止め）、頻繁で小さく戻せる変更、手順を頻繁に見直す、失敗を予期する、すべての運用の出来事から学ぶ、など。 使いどころ（本 skill の整理）: 公開の安全（小さく・戻せる変更）と、自動化に歯止めを付ける論点。 区分の根拠・範囲: 統合後の頁。旧白書の頁にも近い文があるが、「Organize teams around business outcomes」が旧白書側だけにあるなど、項目が違う。指針: AWS の自社の枠組みの原則で、普遍の正解ではない。

### S104 AWS「Design principles」（Well-Architected Framework、Cost optimization）

> Define and track metrics that correlate workload costs with business outcomes.

> Design workloads with cost visibility in mind, enabling detailed tracking and attribution of resource costs.

- 媒体・日付: AWS Well-Architected Framework（docs.aws.amazon.com）。同じ枠組みの Release notes に「Framework update (11-16-2026)」「The six individual pillar whitepapers have been consolidated into a single unified AWS Well-Architected Framework document.」とある。旧来の柱ごとの白書の頁（reliability-pillar/design-principles.html など）は「This whitepaper is for historical reference only」と表示されている
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/cost-design-principles.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Notices の頁に「Copyright © 2026 Amazon Web Services, Inc. or its affiliates」と、情報提供のみで約束をしない旨。再利用の条件は未確認・短い引用に留める。 要旨（本 skill の言葉）: 費用の設計原則は、クラウドの財務管理を開発と運用に組み込む、需要に合わせて消費する、費用を事業の成果と結び付けて測る、管理された基盤と自動化を使う、費用を細かく割り当てて見えるようにする、の 5 つ。 使いどころ（本 skill の整理）: 容量と費用の相談で「誰の・どの機能の費用か」を見えるようにする論点。単価・割引は時点情報で取り込まない。 区分の根拠・範囲: 統合後の頁。旧白書の頁は文言が大きく違い、例えば「75%」の節約の例は旧白書の頁だけにある。旧白書の数値は引かない。

### S106 Werner Vogels「10 Lessons from 10 Years of Amazon Web Services」

> Failures are a given and everything will eventually fail over time

> We needed to build systems that embrace failure as a natural occurrence even if we did not know what the failure might be.

- 媒体・日付: All Things Distributed（本人のブログ）、頁表示 March 11, 2016
- URL: https://www.allthingsdistributed.com/2016/03/10-lessons-from-10-years-of-aws.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁末「© 2026 All Things Distributed」。短い引用に留める。 要旨（本 skill の言葉）: 機器も OS もいずれ壊れる、を前提にする。規模が大きいと、わずかな確率の誤りも現実に起きる。失敗が何かを知らなくても、失敗を自然なこととして受け止める系を作る。AWS の事例の部分は自称。 使いどころ（本 skill の整理）: 失敗を前提にする設計の出典。よく流通する「Everything fails all the time」の代わりに、この文を使う（U の表） 区分の根拠・範囲: 「2. Expect the unexpected」の節。
