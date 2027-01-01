# engineer-infrastructure 出典台帳（IaC・復旧）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## IaC と構成のずれ・GitOps

### S079 Martin Fowler「InfrastructureAsCode」（bliki）

> Infrastructure as code is the approach to defining computing and network infrastructure through source code that can then be treated just like any software system.

> But now we live the Cloud Age, where firing up a new server is a matter of seconds, requiring no more than an internet connection and a credit card.

- 媒体・日付: martinfowler.com の bliki、2016 年 3 月 1 日（頁の表示）
- URL: https://martinfowler.com/bliki/InfrastructureAsCode.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 基盤をソースコードで定義し、普通のソフトウェアと同じく版管理・試験・継続的な配信の対象にする。ハードを探して数か月かけた「鉄の時代」から、数秒でサーバーが立つ「クラウドの時代」へ移ったことが前提。小さな変更を頻繁に、サーバーに入って手で直さない、などの実務を挙げる。 使いどころ（本 skill の整理）: IaC の時代の前提（動的な基盤）を示す。手作業の設定が雪片のサーバーを生む話（S083）とつなぐ。

### S080 Kief Morris『Infrastructure as Code』第 3 版 第 1 章「What Is Infrastructure as Code?」

> A literal definition of Infrastructure as Code is the practice of provisioning and managing infrastructure using code rather than command-line tools or ClickOps GUIs.

> It is about applying the principles, practices, and tools of software engineering to infrastructure.

- 媒体・日付: O'Reilly Media、第 3 版（PDF の表示は「Copyright © 2025 Kief Morris. All rights reserved.」「2025-03-13: First Release」）。Thoughtworks が配布する第 1 章の抜粋（PDF に「This excerpt contains Chapter 1」「This work is part of a collaboration between O'Reilly and Thoughtworks」）
- URL: https://www.thoughtworks.com/content/dam/thoughtworks/documents/books/infra-as-code-3e-free-chapter.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「All rights reserved」。短い引用に留める。 要旨（本 skill の言葉）: 字義どおりには、手でコマンドや画面を操作する代わりにコードで基盤を用意・管理すること。それ以上に、ソフトウェア工学の原則・実践・道具を基盤に当てはめることを言う。手での操作は、変更のたびに実装の仕方がぶれ、一貫性と再現性を失う。 使いどころ（本 skill の整理）: IaC の定義。画面での手作業の変更（構成のずれの原因）を避ける論点。 区分の根拠・範囲: 出版社と著者の所属先が出した抜粋。

### S081 Morris『Infrastructure as Code』第 3 版 第 1 章（中心の実践）

> Define everything as code.

> Continually test and deliver all work in progress.

> Build small, simple pieces that can be changed independently.

- 媒体・日付: O'Reilly Media、第 3 版（PDF の表示は「Copyright © 2025 Kief Morris. All rights reserved.」「2025-03-13: First Release」）。Thoughtworks が配布する第 1 章の抜粋（PDF に「This excerpt contains Chapter 1」「This work is part of a collaboration between O'Reilly and Thoughtworks」）
- URL: https://www.thoughtworks.com/content/dam/thoughtworks/documents/books/infra-as-code-3e-free-chapter.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「All rights reserved」。短い引用に留める。 要旨（本 skill の言葉）: 中心の実践は 3 つ。すべてをコードで定義する、作業中のものを常に試して届ける、独立して変えられる小さく単純な部品で組む。章は「基盤はあまり変わらない」「先に作って後で自動化すればよい」「速さと品質は二者択一」を誤解として退ける。 使いどころ（本 skill の整理）: IaC の導入の順序。変更を前提に設計する論点。章は DORA の 4 指標にも触れる（指標の定義は S094〜S096 で DORA 自身の頁から引く） 区分の根拠・範囲: 箇条書きの 3 項目。原稿では各項の前に「•」がある。

### S082 Kief Morris『Infrastructure as Code』の版（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: O'Reilly Media。PDF の表示で第 1 版 June 2016、第 2 版 December 2020、第 3 版 March 2025、第 3 版の ISBN 978-1-098-15035-8。著者の頁は、第 1 版はサーバーの構成（Chef・Puppet など）、第 2 版はスタック（CDK・Terraform など）、第 3 版は使い方と組み立てに重心を置く、と説明する
- URL: https://infrastructure-as-code.com/book/
- 取得日: 2026-11-20
- 検証区分: R
- 備考: ライセンス: 書籍。本文は S080・S081 の抜粋の範囲だけ引く。 要旨（本 skill の言葉）: 版ごとに道具と重心が変わった。古い版の記述を今の前提として使わない。著者の頁は、IaC の語の早い使用例として 2009 年の Velocity での Andrew Clay-Shafer の講演などを挙げる（著者の調べた範囲の記述）。 使いどころ（本 skill の整理）: IaC の書籍を指すときに版を書く根拠。 区分の根拠・範囲: 書誌のみ。

### S083 Martin Fowler「SnowflakeServer」「PhoenixServer」（bliki）— 構成のずれ

> The result is a unique snowflake - good for a ski resort, bad for a data center.

> The primary advantage of using phoenix servers is to avoid configuration drift : ad hoc changes to a systems configuration that go unrecorded.

> The limitation is that re-applying configuration like this can only spot drift in areas that you've defined that the tools control.

- 媒体・日付: martinfowler.com の bliki。2 篇とも 2012 年 7 月 10 日（頁の表示）。「Phoenix Server」の語は同僚の Kornelis Sietsma の造語と頁の注にある
- URL: https://martinfowler.com/bliki/SnowflakeServer.html 、https://martinfowler.com/bliki/PhoenixServer.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 手で設定を重ねたサーバーは、再現も変更も難しい唯一無二の「雪片」になる。記録されない場当たりの変更（構成のずれ）を避けるには、サーバーを定期的に作り直す。構成管理の道具で定義を当て直す方法もあるが、道具が管理していると定義した範囲のずれしか見つけられない。両方を使うのがよいと書く。 使いどころ（本 skill の整理）: 構成のずれ（ドリフト）の定義と、「宣言して当て直す」方法の限界（定義の外のずれは直らない）を、推進側の原文で示す。宣言的な IaC への外部からの批判はこの台帳の調査では薄い（末尾の U・限界）。

### S084 Kief Morris「ImmutableServer」（bliki）と「Infrastructure as Code: The Automation Fear Spiral」

> In practice it's not possible to manage a server's configuration completely, so there is considerable scope for configuration drift, and unexpected changes to running servers.

> I lacked confidence in my automation because my servers were not consistent. My servers were not consistent because I wasn't running automation frequently and consistently.

- 媒体・日付: 「Immutable Server」、martinfowler.com の bliki、2013 年 6 月 13 日、筆者 Kief Morris（頁の表示。「Immutable Server」の語は同僚の Ben Butler-Cole の造語と注にある）（1 文目）。「The Automation Fear Spiral」、Thoughtworks のブログ、2016 年 1 月 19 日、筆者 Kief Morris（2 文目。本人のブログの初出の日付は未確認）
- URL: https://martinfowler.com/bliki/ImmutableServer.html 、https://www.thoughtworks.com/insights/blog/infrastructure-code-automation-fear-spiral
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 前者は「© Martin Fowler」の表示のみ、後者は表示を確認していない。引用は短く。 要旨（本 skill の言葉）: 構成管理の道具で定義を当て続けても、実際にはサーバーの構成を完全には管理できず、ずれと予期しない変化が残る。そこで、作ったら手を入れず、変更は元の像に入れて試し、置き換える（不変のサーバー）。後者では、サーバーがそろっていないから自動化を信用できず、自動化を頻繁に回さないからサーバーがそろわない、という「自動化への恐れの悪循環」を書き、小さく始めて監視と継続的な試験を足すことを勧める。 使いどころ（本 skill の整理）: IaC を入れても手作業が残り、ずれが育つ失敗の型。「道具を入れたのに無人で回せない」相談への見立て。

### S085 HashiCorp「Terraform: State」

> The primary purpose of Terraform state is to store bindings between objects in a remote system and resource instances declared in your configuration.

> Prior to any operation, Terraform does a refresh to update the state with the real infrastructure.

- 媒体・日付: Terraform 公式文書（Language）。頁に日付表示なし
- URL: https://developer.hashicorp.com/terraform/language/state
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁から確認できず。未確認・短い引用に留める。 要旨（本 skill の言葉）: state は、構成に書いた資源と、実在する資源との対応を保存するもの。操作の前に実在の状態を読み直して state を更新する。同じ文書の「Purpose of Terraform State」は、タグで対応を取る方式を初期に試して捨てた理由（タグを持てない資源がある）を書く。 使いどころ（本 skill の整理）: 「state を手で直してよいか」「state をどこに置くか」の相談の前提。製品の機能の比較はしない。 利害: 製品の開発元（HashiCorp）自身の文書。概念の説明だけに使い、製品の比較・選定の根拠にしない。

### S086 HashiCorp「Purpose of Terraform State」（Terraform の公式文書）

> State is a necessary requirement for Terraform to function.

> Early prototypes of Terraform actually had no state files and used this method. However, we quickly ran into problems.

- 媒体・日付: developer.hashicorp.com の Terraform の言語の文書（取得時の最新は v1.17.x と頁の表示。頁の日付は無し）
- URL: https://developer.hashicorp.com/terraform/language/state/purpose
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 表示を確認していない（著作権は HashiCorp。引用は短く）。 要旨（本 skill の言葉）: 宣言した設定と実在の資源を結びつけるには、何らかの対応表（状態）が要る。状態を持たずに毎回実物を調べる方式は、複雑さを別の場所へ移すだけだと開発元は説明する。初期の試作は状態のファイルを持たずに資源のタグで対応を取ろうとしたが、タグを付けられない資源があってすぐ行き詰まった。チームで使うときは状態を共有し、ロックで同時実行を防ぐことを勧める。 使いどころ（本 skill の整理）: 「宣言的」な IaC でも、宣言と実物の間に状態という第 3 の物が要り、その持ち方（共有・ロック・ずれ）が運用の論点になることの根拠。特定の製品を選ぶ助言には使わない。 区分の根拠・範囲: 開発元自身の説明。製品の文書であり、他の方式との比較の根拠には使わない。 利害: 製品の開発元（HashiCorp）自身の説明。

### S087 HashiCorp「terraform plan」（refresh-only と構成のずれ）

> It is not recommended to use -target for routine operations, since this can lead to undetected configuration drift and confusion about how the true state of resources relates to configuration.

- 媒体・日付: Terraform 公式文書（CLI）。頁に日付表示なし
- URL: https://developer.hashicorp.com/terraform/cli/commands/plan
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 未確認・短い引用に留める。 要旨（本 skill の言葉）: refresh-only の計画は、Terraform の外で行われた変更に state を合わせることだけを目的とする（頁の説明）。一部の資源だけを対象にする操作を日常的に使うと、検出されない構成のずれ（drift）が残る。コマンドの使い方には立ち入らない。 使いどころ（本 skill の整理）: 管理画面での手作業の変更（ずれの原因）を、どう検出し、どちらに合わせるかを決める相談。 利害: 製品の開発元（HashiCorp）自身の文書。コマンドの使い方には立ち入らない。

### S089 OpenGitOps「GitOps Principles」と用語集（drift・reconciliation）

> Software agents continuously observe actual system state and attempt to apply the desired state.

> When a system's actual state has moved or is in the process of moving away from the desired state, this is often referred to as drift.

- 媒体・日付: OpenGitOps（CNCF の GitOps Working Group）。原則は v1.0.0（頁表示）
- URL: https://opengitops.dev/
- URL（原稿）: https://github.com/open-gitops/documents
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: `LICENSE.md` に「Except as otherwise noted, the content of this repo is licensed under the Creative Commons Attribution 4.0 License」。帰属が条件。 要旨（本 skill の言葉）: GitOps の 4 原則は、望む状態を宣言で書く・版を付け変更不能な形で全履歴を残す・エージェントが自動で取りに行く（pull）・実際の状態を見続けて望む状態へ合わせる（reconcile）。用語集は、実際の状態が望む状態から離れることを drift と呼び、意図した変更でも意図しないずれでも、差があれば合わせにいくとする。 使いどころ（本 skill の整理）: 構成のずれを「直すべき差」として扱う考え方の根拠。GitOps を採るかどうかの判断は相談者の規模による（本 skill の整理）。


## 復旧（RTO・RPO・訓練・カオスエンジニアリング）

### S090 NIST SP 800-34 Rev. 1「Contingency Planning Guide for Federal Information Systems」（RTO・RPO・MTD）

> RTO defines the maximum amount of time that a system resource can remain unavailable before there is an unacceptable impact on other system resources, supported mission/business processes, and the MTD.

> The RPO represents the point in time, prior to a disruption or system outage, to which mission/business process data can be recovered (given the most recent backup copy of the data) after an outage.

- 媒体・日付: NIST Special Publication 800-34 Rev. 1、2010（PDF 内の改訂履歴に 2010-05-21 の項）。著者 Marianne Swanson ほか
- URL: https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-34r1.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: PDF に「It may be used by nongovernmental organizations on a voluntary basis and is not subject to copyright.」（米国政府の著作物）。 要旨（本 skill の言葉）: MTD は業務の停止を受け入れられる合計の時間。RTO はシステムの資源が止まっていられる最大の時間で、MTD に収まるよう決める。RPO はどの時点のデータまで戻せるかで、許せるデータの喪失の量であり、MTD には含まれない。米国連邦政府向けの文書。 使いどころ（本 skill の整理）: RTO・RPO の定義の一次。RTO と RPO を混ぜて「何時間で戻す」だけを決める相談への補正。

### S091 AWS Well-Architected 信頼性の柱「REL13-BP01 Define recovery objectives for downtime and data loss」

> In order to guide how you respond and recover from failures, define a Recovery Time Objective (RTO) and Recovery Point Objective (RPO) for each workload.

- 媒体・日付: AWS Well-Architected Framework の信頼性の柱の頁。頁の冒頭に「This whitepaper is for historical reference only and will be deprecated in the future. All updated guidance and best practices now live in the Well-Architected Framework whitepaper.」とある。framework 側の同名頁（`framework/rel_planning_for_recovery_objective_defined_recovery`）は 404 で取得できなかった
- URL: https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/rel_planning_for_recovery_objective_defined_recovery.html
- URL（原稿）: 同じ頁の `.md` 版
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 未確認・短い引用に留める。 要旨（本 skill の言葉）: ワークロードごとに RTO と RPO を決める。避けるべき型として、目標を決めていない・根拠なく決める・事業の要求より緩い・事業の要求より厳しすぎて実装が高く複雑になる・0（無停止・無損失）のような達成できない目標・依存先の目標と合わない、を挙げる。災害復旧の白書（同じ断り書きあり）も同じ定義を書く。AWS の指針で、その会社の運用の自称を含む。 使いどころ（本 skill の整理）: 目標の決め方の相談。厳しすぎる目標も誤りだという根拠。 区分の根拠・範囲: 廃止予定の頁。

### S092 AWS Well-Architected 信頼性の柱「REL12-BP05 Conduct game days regularly」

> Game days simulate events in production-like environments to test systems, processes, and team responses.

- 媒体・日付: AWS Well-Architected Framework の信頼性の柱の頁。頁の冒頭に「This whitepaper is for historical reference only and will be deprecated in the future.」の断り書きがある（S091 と同じ断り書き）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/rel_testing_resiliency_game_days_resiliency.html
- URL（原稿）: 同じ頁の `.md` 版
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 未確認・短い引用に留める。 要旨（本 skill の言葉）: ゲームデイは、本番に近い環境で事象を起こし、システム・手順・チームの対応を試す。本番で対応する同じチームを参加させ、定期的に行って習慣にする。同じ柱の REL12-BP04は、障害注入の前に定常状態を測れる出力で定義するよう書く。AWS の指針で、その会社の運用の自称を含む。 使いどころ（本 skill の整理）: 復旧手順を「書いたが試していない」状態の相談。 区分の根拠・範囲: 廃止予定の頁。

### S093 Principles of Chaos Engineering

> Chaos Engineering is the discipline of experimenting on a system in order to build confidence in the system's capability to withstand turbulent conditions in production.

- 媒体・日付: principlesofchaos.org。頁表示「Last Update: 2019 March」。著者名の表示は頁に無い
- URL: https://principlesofchaos.org/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁に表示なし。未確認・短い引用に留める。 要旨（本 skill の言葉）: 実験の手順は、定常状態を測れる出力で定義する → 対照群と実験群で定常状態が続くと仮説を立てる → 現実の事象（サーバーの停止・ディスクの故障・回線の切断など）を入れる → 両群の差を探して仮説を反証する。原則として、内部の属性ではなく出力に着目する・現実の事象を選ぶ・本番で行う・自動化して続ける・影響範囲（blast radius）を最小にする、を挙げる。 使いどころ（本 skill の整理）: 障害注入を「壊してみる」ではなく仮説の検証として設計する相談。本番で行うかは、影響範囲を限れるかで相談者が決める（本 skill の整理）。
