# engineer-infrastructure 出典台帳（公開の安全）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 公開の安全（段階公開・カナリア・フラグ・Expand/Contract・切り戻し）

### S053 Rhandeev Singh・Sebastian Kirsch（with Vivek Rau）「Reliable Product Launches at Scale」（SRE 書籍 第 27 章、段階的な公開）

> Any change represents risk, and risk should be minimized in order to assure reliability of a system.

> Almost all updates to Google's services proceed gradually, according to a defined process, with appropriate verification steps interspersed.

- 媒体・日付: 『Site Reliability Engineering』初版 第 27 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/reliable-product-launches/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 変更はどれもリスクである。一斉に公開せず、決めた手順で少しずつ広げ、各段で確かめる（少数の機械に入れて一定時間観察し、問題が無ければ広げる）。 使いどころ（本 skill の整理）: 段階公開・ロールアウトの段の設計。公開の安全。 区分の根拠・範囲: 2 つ目は Google の自社の運用の記述で、自称。

### S054 Dinah McNutt「Release Engineering」（SRE 書籍 第 8 章、hermetic なビルド）

> If two people attempt to build the same product at the same revision number in the source code repository on different machines, we expect identical results.

- 媒体・日付: 『Site Reliability Engineering』初版 第 8 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/release-engineering/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: リリース工学は、セルフサービス・高い公開の速度・hermetic（再現できる）なビルド・方針と手順の強制を原則とする。同じ版を別の機械で作っても同じ結果になることを求める。 使いどころ（本 skill の整理）: 再現できるビルド・成果物の扱い。切り戻しの前提。 自称: Google の社内のリリース工学の記述で、その会社の自称。

### S055 Martin Fowler「Continuous Delivery」

> Continuous Delivery is a software development discipline where you build software in such a way that the software can be released to production at any time.

- 媒体・日付: martinfowler.com bliki、頁表示 30 May 2013
- URL: https://martinfowler.com/bliki/ContinuousDelivery.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉）: 継続的デリバリーは、いつでも本番へ出せる状態を保つ作り方。機能を足すより出せる状態を保つことを優先し、変更ごとに本番への準備ができているかの速い自動の返答を得る。継続的デプロイ（実際に毎回出す）とは区別する。 使いどころ（本 skill の整理）: 公開の安全の土台。配信の頻度の議論。

### S056 Danilo Sato「Canary Release」

> Canary release is a technique to reduce the risk of introducing a new software version in production by slowly rolling out the change to a small subset of users before rolling it out to the entire infrastructure and making it available to everybody.

- 媒体・日付: martinfowler.com bliki、頁表示 25 June 2014、著者表示 Danilo Sato
- URL: https://martinfowler.com/bliki/CanaryRelease.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉）: カナリアリリースは、新しい版を一部の利用者へ少しずつ出してから全体へ広げ、本番に入れるリスクを下げる技法。切り戻しは利用者を旧版へ戻す経路の切り替えで済む。対象の選び方は無作為・社内の利用者から・属性で、など。本番の環境で容量を試せる利点もある、と頁は書く。 使いどころ（本 skill の整理）: カナリアの定義。SRE のワークブックの定義（S057）と並べる。 区分の根拠: 著者は Sato。Fowler の発言として扱わない。

### S057 Alec Warner・Štěpán Davidovič（with Alex Hidalgo ほか）「Canarying Releases」（ワークブック 第 16 章）

> We define canarying as a partial and time-limited deployment of a change in a service and its evaluation. This evaluation helps us decide whether or not to proceed with the rollout.

> We strongly advise running only one canary deployment at a time.

- 媒体・日付: 『The Site Reliability Workbook』第 16 章（著者表示は「By Alec Warner and Štěpán Davidovič with Alex Hidalgo, Betsy Beyer, Kyle Smith, and Matt Duftler」）、sre.google の公開版（頁表示 © 2018 Google, Inc.）
- URL: https://sre.google/workbook/canarying-releases/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: カナリアは、変更を一部に、時間を限って入れ、評価して、広げるか決めること。試験環境は本番と同じではなく、欠陥の一部は本番に届くので、新しい版をまず本番の一部の流量に当て、欠陥を小さな影響で早く見つける。変更を受けた側（カナリア）と残り（対照群）の指標を分けて比べる。カナリアは同時に 1 つだけ走らせる。危険にさらす error budget は、時間とカナリアの大きさで限られる。対象はソフトウェアの公開に限らず、設定やデータの変更も含む。Google の運用の自称を含む。 使いどころ（本 skill の整理）: 段階公開の設計の中心の根拠。カナリアの大きさ・時間・評価の指標。「対照群と比べる」を判定の様式にする。Fowler の頁の定義（S056）と並べる。

### S058 AWS Builders' Library「Automating safe, hands-off deployments」

> If the change causes a negative impact in the one box, the pipeline automatically rolls back the change and doesn't promote it to the rest of the prod stages.

- 媒体・日付: Amazon Builders' Library の記事。頁表示「Published Jun 18, 2020」。著者表示 Clare Liguori
- URL: https://aws.amazon.com/builders-library/automating-safe-hands-off-deployments/ → https://builder.aws.com/content/3ErTKQOTKc5NIw031UePBPxTQ6I/automating-safe-hands-off-deployments
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © 2026, Amazon Web Services, Inc.。未確認・短い引用に留める。 要旨（本 skill の言葉）: 本番は波（リージョン・AZ の組）に分けて順に出し、各波の最初は 1 台（one box）に出す。悪影響が出れば自動で切り戻し、次の段へ進めない。Amazon の運用の自称で、1 台が受ける割合（記事は最大 1 割程度）などの値はその会社の例。 使いどころ（本 skill の整理）: 段階公開を自動の判定と切り戻しまで含めて設計する相談。

### S059 Martin Fowler「Blue Green Deployment」

> Blue-green deployment also gives you a rapid way to rollback - if anything goes wrong you switch the router back to your blue environment.

> So first apply a database refactoring to change the schema to support both the new and old version of the application, deploy that, check everything is working fine so you have a rollback point, then deploy the new version of the application.

- 媒体・日付: martinfowler.com bliki、頁表示 1 March 2010
- URL: https://martinfowler.com/bliki/BlueGreenDeployment.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉）: できるだけ同じ本番環境を 2 つ持ち、片方で最後の確認をしてから経路を切り替える。問題があれば経路を戻せば切り戻せる。ただし、切り替え中の取引の扱いと、データベースの互換は別に考える必要がある、と頁は書く。データベースは、先にスキーマを新旧両方の版に対応させて公開し、切り戻せる点を作ってからアプリの新版を出す。旧版向けの対応は落ち着いてから外す。 使いどころ（本 skill の整理）: 切り替え・切り戻しの設計。切り戻しを妨げるのはデータベースの変更だ、という論点の根拠。データの移行が絡む場合の留保。

### S060 Pete Hodgson「Feature Toggles (aka Feature Flags)」

> Toggles introduce complexity.

> However toggles do come with a carrying cost.

> Savvy teams view their Feature Toggles as inventory which comes with a carrying cost, and work to keep that inventory as low as possible.

- 媒体・日付: martinfowler.com の記事、著者表示 Pete Hodgson。頁の改訂履歴で、2016 年 1 月 19 日に初回を掲載し 2016 年 2 月 8 日に最終回、最終改訂 2017 年 10 月 9 日（feature flag を同義語として明記した改訂）
- URL: https://martinfowler.com/articles/feature-toggles.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉）: フラグはコードを変えずに振る舞いを変えられる強い技法で、公開（release）と配備（deploy）を分けられる。ただし複雑さを持ち込み、持ち続ける費用がかかる。種類は release・experiment・ops・permissioning で、寿命と動的さが違う。フラグは数を絞り、在庫として扱い、要らなくなったら消す。期限を付ける、期限切れで試験を落とす、といった運用もある。 使いどころ（本 skill の整理）: 機能フラグの導入と後始末。フラグの増えすぎ・棚卸し・寿命の相談。切り戻しをフラグで行う場合の前提。 区分の根拠: 著者は Hodgson。Fowler の発言として扱わない。 日付の注記: 頁の改訂履歴で上の日付を確かめた。

### S061 Danilo Sato「ParallelChange」（expand and contract）

> is a pattern to implement backward-incompatible changes to an interface in a safe manner, by breaking the change into three distinct phases: expand, migrate, and contract.

- 媒体・日付: martinfowler.com の bliki。2014-05-13。著者 Danilo Sato
- URL: https://martinfowler.com/bliki/ParallelChange.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © Martin Fowler。未確認・短い引用に留める。 要旨（本 skill の言葉）: 互換性の無い変更を、広げる（新旧を両方受ける）・移す（使う側を移す）・縮める（旧を外す）の 3 段に分ける。データベースのリファクタリングも、この型の主要な適用先として挙げる。 使いどころ（本 skill の整理）: スキーマ変更・API 変更を止めずに行う手順の型。 区分の根拠・範囲: 引用は文の途中から。主語は「Parallel change, also known as expand and contract,」で、リンクの空白を避けるため後半だけを引いた。

### S062 Pramod Sadalage・Martin Fowler「Evolutionary Database Design」（移行期間）

> A transition phase is a period of time when the database supports both the old access pattern and the new ones simultaneously.

- 媒体・日付: martinfowler.com の記事。2016-05 に全面改稿（初出 2003-01）。著者 Pramod Sadalage と Martin Fowler（頁の著者紹介）
- URL: https://martinfowler.com/articles/evodb.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © Martin Fowler。未確認・短い引用に留める。 要旨（本 skill の言葉）: 互換性のある変更（NULL を許す列の追加など）は、アプリより先に入れられる。互換性の無い変更（表の分割など）は、新旧の使い方を両方受ける移行期間を置く。移行期間はビューなどで作れる。 使いどころ（本 skill の整理）: S061 のデータベース版。移行期間をいつ閉じるかを計画に入れる根拠。

### S063 AWS Builders' Library「Ensuring rollback safety during deployments」

> We found that the most common reason for not being able to roll back is a change of protocol.

- 媒体・日付: Amazon Builders' Library の記事。頁表示「Published Dec 5, 2019」。著者表示 Sandeep Pokkunuri
- URL: https://aws.amazon.com/builders-library/ensuring-rollback-safety-during-deployments/ → https://builder.aws.com/content/3F04j2yRAAMBuPSPs50xwXZqg01/ensuring-rollback-safety-during-deployments へリダイレクト
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッター「© 2026, Amazon Web Services, Inc.」。未確認・短い引用に留める。 要旨（本 skill の言葉）: 切り戻せない原因で最も多いのは、プロトコル（データの形式・通信の取り決め）の変更。対策は 2 段の配備で、まず新しい形式を読めるようにする版を全体に出し、次に新しい形式で書き始める版を出す。こうすれば、どちらの段でも前の版へ戻せる。Amazon の運用の自称。 使いどころ（本 skill の整理）: S059・S061 と同じ論点を、通信と保存の形式で示す例。
