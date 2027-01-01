# engineer-architecture 出典台帳: 構成の選択・決定の記録・図と設計文書

`../sources.md` から分けたファイル。S019〜S027、S029〜S031、S039の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 構成の選択（モノリス・マイクロサービス）

### S019 Martin Fowler, "Service Oriented Ambiguity"

> SOA means so many different things to different people.

- 媒体・日付: martinfowler.com, 2005 年 7 月 1 日
- URL: https://martinfowler.com/bliki/ServiceOrientedAmbiguity.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁末は「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、SOA は人によって指すものが大きく違う、という点だけ。違いの中身と、意味のない概念になりつつあるという評価は引用の範囲外）: SOA は、人によって指すものが違う。 使いどころ（本 skill の整理）: 語が人によって違う意味で使われる例として、名前でなく中身で語る根拠にする。 区分の根拠: 著者サイトの記事。語の曖昧さを述べる記事で、名指しの特定の主張・文書への反論を主題とせず、自社の事例を述べる文書でもない（(i)(ii) に当たらない）。

### S020 Martin Fowler, "Microservices and the First Law of Distributed Objects"

> First Law of Distributed Object Design: “don't distribute your objects”.

- 媒体・日付: martinfowler.com, 2014 年 8 月 13 日（記事の書き出しに、Patterns of Enterprise Application Architecture で作った法則とある。同書の刊行年は原稿に明記なし）
- URL: https://martinfowler.com/articles/distributed-objects-microservices.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁末は「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、「分散オブジェクトの設計の第一法則」の文言が「don't distribute your objects」だという点だけ。記事は、分散オブジェクトの考えが 90 年代後半から 2000 年代初めに流行り、その後は支持を失ったと書き、マイクロサービスがこの法則に反するのかという問いに答える。この流行と結論は、原稿の文脈による本 skill の確認で、引用の範囲外）: 第一法則の文言は「オブジェクトを分散させるな」。 使いどころ（本 skill の整理）: 分散オブジェクトの考えと、マイクロサービスの関係を説明するとき、記事の記述として使う。 区分の根拠: 著者サイトの記事。自分が作った法則とマイクロサービスの関係を述べる記事で、名指しの他者の主張への反論を主題とせず、自社の事例でもない（(i)(ii) に当たらない）。

### S021 James Lewis・Martin Fowler「Microservices」

> These services are built around business capabilities and independently deployable by fully automated deployment machinery.

- 媒体・日付: martinfowler.com、2014 年 3 月 25 日
- URL: https://martinfowler.com/articles/microservices.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、事業の能力に沿って作られ、完全に自動化された配備の仕組みで独立に配備できるサービス、という点だけ。1 つのアプリを、各自のプロセスで動き、軽い仕組みで連携する小さなサービスの集まりとして作る型、という定義は、引用の範囲外）: 事業の能力に沿って切り、自動化した配備で独立に出せるサービス。記事は Conway の文言（Any organization that designs a system ... copy of the organization's communication structure）も引いており、その部分も照合できた（照合の記録。出典は S086）。 使いどころ（本 skill の整理）: マイクロサービスの定義（事業の能力に沿い、独立に配備できる）。チーム構成との関係は、引用の範囲外。

### S022 Martin Fowler「Monolith First」

> Almost all the successful microservice stories have started with a monolith that got too big and was broken up

> you should build a new application as a monolith initially, even if you think it's likely that it will benefit from a microservices architecture later on.

> even experienced architects working in familiar domains have great difficulty getting boundaries right at the beginning.

- 媒体・日付: martinfowler.com bliki、2015 年 6 月 3 日
- URL: https://martinfowler.com/bliki/MonolithFirst.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、成功したマイクロサービスの事例の多くが大きくなったモノリスを割った出発点を持つこと、新しいアプリはマイクロサービスの利益が見込めても最初はモノリスで作るべきこと、熟練した設計者でも熟知した領域で最初に境界を正しく引くのは難しいこと。最初から割った例は深刻な困難に陥りやすいこと・モジュール性を守ること・境界は動かしにくいことは、引用の範囲外）: 成功した例の多くは、大きくなったモノリスを割った出発点を持つ。最初はモノリスで作る。境界は最初は当てにくい。 使いどころ（本 skill の整理）: 新規開発でマイクロサービスから始めるかどうか。境界を後で決める論点。／モノリス先行か最初から分割かの相談。反対意見（S023）とセットで示す。／揺り戻しの理論面の根拠。事例の話の観察であり、反例もありうると添える。 注意: 事例の話の観察であり統計ではない。反対の立場は S023（Tilkov）にある。

### S023 Stefan Tilkov, Don't start with a monolith（批判側）

> I’m firmly convinced that starting with a monolith is usually exactly the wrong thing to do.

- 媒体・日付: 2015-06-09
- URL: https://martinfowler.com/articles/dont-start-monolith.html
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。© Martin Fowler サイト掲載（著者 Stefan Tilkov）。短い引用のみ。 要旨（本 skill の言葉。引用が言うのは、モノリスから始めるのはたいてい正に誤ったやり方だと確信している、という点だけ。新しく作る時点こそ分割を考えるべきという主張・後回しにできるという考えへの反対・対象領域を十分知っていることが前提という共通点は、引用の範囲外）: モノリスから始めることに強く反対する。 使いどころ（本 skill の整理）: Monolith First への反対論を並べるとき。 区分の根拠: (i)。Monolith First への反論を主題とする記事（批判側）。

### S024 Martin Fowler「Microservice Trade-Offs」

> Like any architectural style, microservices bring costs and benefits. To make a sensible choice you have to understand these and apply them to your specific context.

- 媒体・日付: martinfowler.com、2015 年 7 月 1 日（頁表示 01 July 2015）
- URL: https://martinfowler.com/articles/microservice-trade-offs.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用は、費用と利益を文脈に当てはめて選ぶ部分だけ。利点と費用の個別の項目は引用の範囲外）: 利点（モジュール境界の強化・独立した配備・技術の多様性）と費用（分散・結果整合性・運用の複雑さ）を並べ、文脈で選ぶ。 使いどころ（本 skill の整理）: 分割の得失を表で並べる論点。

### S025 Martin Fowler「Microservice Premium」

> microservices introduce complexity on their own account. This adds a premium to a project's cost and risk - one that often gets projects into serious trouble.

- 媒体・日付: martinfowler.com bliki（日付は頁から抽出できず）
- URL: https://martinfowler.com/bliki/MicroservicePremium.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、マイクロサービスが自ら複雑さを持ち込み、プロジェクトの費用とリスクに割増を乗せ、しばしば深刻な困難に陥らせること。複雑な系でしか見合わないという条件は、引用の範囲外）: マイクロサービスは、費用とリスクに割増を乗せる。 使いどころ（本 skill の整理。引用の範囲外）: 小さな系にマイクロサービスを勧めない判断。／「分割の代償」の語。揺り戻しの事例（S104 以降）を読む前の枠組み。 注意: 筆者（Fowler）の主張で、実測の根拠ではない。

### S026 Martin Fowler「Microservice Prerequisites」

> if you don't have certain baseline competencies, you shouldn't consider using the microservice style.

> it's essential that a monitoring regime is in place to detect serious problems quickly.

> Rapid application deployment: with many services to manage, you need to be able to quickly deploy them, both to test environments and to production.

- 媒体・日付: martinfowler.com bliki、2014 年 8 月 28 日
- URL: https://martinfowler.com/bliki/MicroservicePrerequisites.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、基本の能力が無ければマイクロサービスを検討すべきでないこと、重大な問題を速く見つける監視の体制が要ること、迅速なアプリの配備が要ること。迅速な環境の用意は、引用の範囲外）: 基本の監視・迅速なアプリの配備といった下地が無ければ、マイクロサービスは選ばない。 使いどころ（本 skill の整理）: 採用前の運用能力の点検項目。

## 決定の記録（ADR）

### S027 Michael Nygard「Documenting Architecture Decisions」

> Small, modular documents have at least a chance at being updated.

> Numbers will not be reused.

- 媒体・日付: Cognitect blog、2011 年 11 月 15 日
- URL: https://www.cognitect.com/blog/2011/11/15/documenting-architecture-decisions
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。ページ末尾に、権利放棄の文言（has waived all copyright and related or neighboring rights）の表示がある。CC0 の名称は頁から確認できていないため、本 skill では短い引用のみで扱う。 要旨（本 skill の言葉。引用が言うのは、小さく分けた文書には、少なくとも更新される見込みがあることと、番号は再利用しないこと。力関係（背景）と 1 つの決定を残すこと・リポジトリに置くこと・取り消した決定の記し方・長い文書は更新されないことは、引用の範囲外）: 小さな文書には更新される見込みがある。番号は再利用しない。 使いどころ（本 skill の整理）: ADR の番号と、小さな文書を勧める理由。書式・置き場所・状態は、引用の範囲外。

### S029 Michael Nygard, Documenting Architecture Decisions（様式）

> If a later ADR changes or reverses a decision, it may be marked as "deprecated" or "superseded" with a reference to its replacement.

- 媒体・日付: 2011-11-15
- URL: https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。ページ末尾に、権利放棄の文言（has waived all copyright and related or neighboring rights）の表示がある。CC0 の名称は頁から確認できていないため、本 skill では短い引用のみで扱う。（S027 と同じ頁）。 要旨（本 skill の言葉。引用が言うのは、後の ADR が決定を変更・覆すとき、元の ADR に「deprecated」や「superseded」を付け、置き換え先への参照を付けることがある、という点だけ。Title・Context・Decision・Status・Consequences の 5 部の様式・順に採番すること・1〜2 頁・full sentence で書くこと・結果を良いものだけでなく全部書くことは、引用の範囲外）: 置き換えられた ADR に、状態と置き換え先への参照を付けることがある。 使いどころ（本 skill の整理）: 置き換えの状態と参照の書き方を示すとき。Nygard 型の様式全体を示すとき（MADR・Azure との比較）は、引用の範囲外。

### S030 Martin Fowler「Architecture Decision Record」

> An Architecture Decision Record (ADR) is a short document that captures and explains a single decision relevant to a product or ecosystem.

> the act of writing them helps to clarify thinking, particularly with groups of people.

- 媒体・日付: martinfowler.com bliki、2026 年 3 月 24 日
- URL: https://martinfowler.com/bliki/ArchitectureDecisionRecord.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、ADR が 1 つの決定を短い文書に捉えて説明するものであることと、書く行為が、特に複数人での考えの整理に効くこと。文脈・決定・影響とともに記すこと・決定が変わっても書き換えず後継の決定へ結ぶこと・記録としての効用は、引用の範囲外）: 1 つの決定を短く記す。書く行為自体が考えの整理に効く。 使いどころ（本 skill の整理）: 決定の記録の取り方。／ADR を勧める理由（書く行為が考えの整理に効く）。記録としての効用は、引用の範囲外。

### S031 Martin Fowler, Architecture Decision Record（superseded）

> Once an ADR is accepted, it should never be reopened or changed - instead it should be superseded.

- 媒体・日付: 2026-03-24
- URL: https://martinfowler.com/bliki/ArchitectureDecisionRecord.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。© Martin Fowler。短い引用のみ。 要旨（本 skill の言葉。引用が言うのは、受理した ADR は再び開いたり変えたりせず、置き換えるべきことだけ。判断がどれだけ続いたかの履歴になることは、引用の範囲外）: 受理後は書き換えず、置き換える。 使いどころ（本 skill の整理）: 運用ルール。

## 図と設計文書（C4・arc42・設計文書）

### S039 Simon Brown「C4 model」（公式サイト）

> The C4 model is an easy to learn, developer friendly approach to software architecture diagramming

> A set of hierarchical abstractions - software systems , containers , components , and code .

> A set of hierarchical diagrams - system context , containers , components , and code .

> An additional set of supporting diagrams - system landscape , dynamic , and deployment .

> Notation independent . Tooling independent .

- 媒体・日付: c4model.com（トップ頁と FAQ）。日付の表示なし
- URL: https://c4model.com/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 逐語可（出典明記・各条件に従う）。頁に「This website and example diagrams are licensed under a Creative Commons Attribution 4.0 International License」。出典を示せば引用・翻案できる（CC BY 4.0。https://creativecommons.org/licenses/by/4.0/）。 要旨（本 skill の言葉）: システム・コンテナ・コンポーネント・コードの 4 階層の抽象と、システムコンテキスト・コンテナ・コンポーネント・コードの図、補助の図（landscape・dynamic・deployment）で構成する。記法と道具には依存しない。作者は Simon Brown で、UML や 4+1 ビューに着想を得て簡素化したと FAQ が述べる（作者と着想は引用の範囲外。FAQ の頁で確認）。 使いどころ（本 skill の整理）: 構成図の描き方、図の粒度、読み手ごとの図の使い分け。 注意: FAQ の頁で、作者名と UML・4+1 への言及、ライセンス表示を確認した。 区分の根拠: C4 の公式サイトで、C4 が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。
