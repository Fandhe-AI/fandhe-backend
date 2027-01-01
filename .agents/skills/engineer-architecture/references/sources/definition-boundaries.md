# engineer-architecture 出典台帳: 定義と本質・境界とモジュール

`../sources.md` から分けたファイル。S002、S006〜S008、S010・S011、S013、S016・S017の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 定義と本質

### S002 Frederick P. Brooks, Jr.「No Silver Bullet - Essence and Accident in Software Engineering」（主張）

> There is no single development, in either technology or management technique, which by itself promises even one order-of-magnitude improvement within a decade in productivity, in reliability, in simplicity.

- 媒体・日付: IFIP 第 10 回世界計算機会議の予稿（1986）。複製の脚注に、The Mythical Man-Month 記念版（Addison-Wesley、1995）からの転載で、もとは同会議の予稿（Elsevier Science、1986、pp.1069-76）とある
- URL: https://worrydream.com/refs/Brooks_1986_-_No_Silver_Bullet.pdf
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。複製の PDF に著作権表示・許諾の記載は見つけられなかった。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、技術にも管理技法にも、10 年のうちに生産性・信頼性・単純さで 1 桁の改善すら約束する単独の技法は無い、という点だけ。本質の難しさと偶有の難しさの区別は引用の範囲外）: 10 年で、生産性・信頼性・単純さで 1 桁の改善を約束する単独の技法は無い。 使いどころ（本 skill の整理）: 新しい道具や流行りの構成で全部解決するという話への留保として、引用の言う範囲で紹介する。 区分の根拠: 個人サイト（worrydream.com）に置かれた複製で、出版社・IEEE の公式頁ではない。第三者の複製なので B。

### S006 Martin Fowler, "Who Needs an Architect?"（アーキテクチャの定義）

> So you might end up defining architecture as “things that people perceive as hard to change.”

- 媒体・日付: IEEE Software, 2003 年 7/8 月号（原稿の版権表示 0740-7459/03、"July/August 2003"）
- URL: https://martinfowler.com/ieeeSoftware/whoNeedsArchitect.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。版権表示は IEEE（原稿に IEEE の表示）。引用は短く。 要旨（本 skill の言葉。引用が言うのは、アーキテクチャを「変えにくいと人が感じるもの」と定義することもありうる、という点だけ。「重要なこと」・熟練した開発者が共有する理解・社会的な構成物・重要かどうかは開発者の判断、という部分は引用の範囲外）: アーキテクチャは「変えにくいと人が感じるもの」。 使いどころ（本 skill の整理）: 「アーキテクチャとは何か」を定義するときの置き方。定義の 1 つの紹介として使う。 区分の根拠: 著者サイトが公開する PDF で、引用が逐語で一致した。S095・S096 と同じ文書なので、同じ区分の A。役割を論じる論考で、名指しの主張・文書への反論を主題とせず、自社の事例や製品を述べる文書でもない（(i)(ii) に当たらない）。Ralph Johnson の投稿を引いた議論は引用の範囲外。

## 境界とモジュール

### S007 Larry Constantine の経歴ページ（history.computer.org の Computer Pioneers）経由の、結合度と凝集度

> The concept of coupling and cohesion developed by Constantine in the mid-1960s was first published in 1968 and repeated in the 1974 publication.

- 媒体・日付: history.computer.org の Larry L. Constantine の項（執筆日は表示なし）。頁は 1974 年の公刊を IBM Systems Journal の論文と書く
- URL: https://history.computer.org/pioneers/constantine.html
- URL（原稿）: https://history.computer.org/pioneers/pdfs/C/Constantine.pdf（同じ内容の PDF 版）
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、結合度と凝集度の概念を Constantine が 1960 年代半ばに考え、1968 年に公刊し、1974 年の公刊で繰り返した、という経歴ページの記述だけ。2 つの尺度の定義・研究の件数・オブジェクト指向への継承は引用の範囲外）: 結合度と凝集度は、1960 年代半ばに考えられ、1968 年と 1974 年に公刊されたと、経歴ページは書く。 使いどころ（本 skill の整理）: 経歴ページが述べる、考案と公刊の年を紹介するとき、原論文を読んだとは書かず、経歴ページ経由と明示する。 区分の根拠: 第三者による経歴の記述で、1974 年の原論文は取得できていない。引用は経歴ページの原文と一致。 注意: 1968 年の初出の本文も未確認。

### S008 David L. Parnas「On the Criteria To Be Used in Decomposing Systems into Modules」

> Every module in the second decomposition is characterized by its knowledge of a design decision which it hides from all others. Its interface or definition was chosen to reveal as little as possible about its inner workings.

- 媒体・日付: Communications of the ACM 15(12)、1972 年 12 月（PDF 内の巻号表示を確認）
- URL: https://www.win.tue.nl/~wstomv/edu/2ip30/references/criteria_for_modularization.pdf
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。PDF の冒頭に「Copyright 1972, Association for Computing Machinery, Inc. General permission to republish, but not for profit, all or part of this material is granted, provided that reference is made to this publication」とある。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、2 つ目の分割では各モジュールが、他から隠す設計判断を知っていることで特徴づけられることと、インターフェースは中身をなるべく見せないように選ばれたこと。1 つ目の分割（処理の手順で分ける）との比較・変わりそうな判断や難しい判断という限定・変更に強いという評価は、引用の範囲外）: 各モジュールが、他から隠す設計判断を受け持つ。インターフェースは中身をなるべく見せないように決める。 使いどころ（本 skill の整理）: モジュール境界の切り方（情報隠蔽）。変更に強い分割の根拠としての使い方は、引用の範囲外。 注意: ACM Digital Library の頁は取得できなかった（403）。照合は大学の講義資料サイトにある PDF の複製。必要な一節だけを引用した（同じ PDF の別の箇所には OCR 由来の文字化けがあり、引用した箇所は化けていない）。DOI は本文から確認できていない。同じ PDF を A とする見方もありうるが、第三者の複製なので B にそろえた。

### S010 Dijkstra, EWD447 "On the role of scientific thought"

> It is what I sometimes have called "the separation of concerns", which, even if not perfectly possible, is yet the only available technique for effective ordering of one's thoughts, that I know of.

- 媒体・日付: E.W. Dijkstra Archive（テキサス大学）の EWD447 転記版。原稿末尾の日付は 1974 年 8 月 30 日（転記は Richard Walker、2010 年改訂）
- URL: https://www.cs.utexas.edu/~EWD/transcriptions/EWD04xx/EWD447.html
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、筆者が「関心の分離」と呼ぶことがあるものは、完全には可能でなくても、筆者の知るかぎり思考を効果的に整える唯一の手法である、という点だけ。「it」が指す内容は引用の範囲外）: 筆者が「関心の分離」と呼ぶことがあるものは、完全には可能でなくても、筆者の知るかぎり、思考を整える唯一の手法だと言う。 使いどころ（本 skill の整理）: 「関心の分離」の語の用例として紹介する。随筆の題は「On the role of scientific thought」で、ソフトウェア構造の設計論ではない（題による本 skill の確認）。構造設計の規範として引くときは、その旨を添える。 区分の根拠: 手書き原稿を、第三者（Richard Walker）が転記した版で、原稿との照合はしていない。第三者の写しなので B。引用は転記版の本文と一致。 注意: 語は「the separation of concerns」と明記されている。概念を Dijkstra が最初に言ったかは調べていない。

### S011 John Ousterhout『A Philosophy of Software Design』（著者のページと Clean Code との比較）

> The best methods are those that provide a lot of functionality but have a very simple interface

- 媒体・日付: 著者の GitHub リポジトリ「aposd-vs-clean-code」（Ousterhout と Robert Martin の議論の記録）。著者の Stanford のページには「In July of 2021 I released the Second Edition of A Philosophy of Software Design」とある
- URL: https://github.com/johnousterhout/aposd-vs-clean-code（Clean Code との比較の頁。この項目の引用の取得元）
- 参考（引用の照合には使っていない。第 2 版の記述の確認に使った）: https://web.stanford.edu/~ouster/cgi-bin/aposd.php
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。リポジトリ頁にライセンス表示を見つけられなかった。短い引用に留める。 要旨（本 skill の言葉。引用は method の部分だけ。深い・浅いモジュールと分けすぎの話は、method についての引用からの応用で、書籍の本文は未確認）: 簡単なインターフェースの裏に多くの機能を持たせるのが良い method だという一文が引用にある。深いモジュール・浅いモジュールの区別と、細かく分けすぎると絡み合うという見方は、method の引用からの応用で、書籍の本文は未確認。書籍の第 2 版（2021 年 7 月）が出ている。 使いどころ（本 skill の整理。method の引用からの応用で、引用の範囲外）: モジュールの分割の粒度。分けすぎの危険。インターフェースの複雑さを費用として数える。 区分の根拠: (i)。Robert Martin の『Clean Code』の主張への反論・比較を主題とするリポジトリ（Ousterhout と Martin の議論の記録）。本の本文そのものは未確認。 注意: 書名の「deep module」という語の原典の章は、書籍のため未確認。章番号は書かない。

### S013 Eric Evans「Domain-Driven Design Reference」（2015 年版 PDF）

> Explicitly define the context within which a model applies.

> Multiple models are inevitable, yet when code based on distinct models is combined, software becomes buggy, unreliable, and difficult to understand.

> Explicitly set boundaries in terms of team organization, usage within specific parts of the application, and physical manifestations such as code bases and database schemas.

> Apply Continuous Integration to keep model concepts and terms strictly consistent within these bounds, but don't be distracted or confused by issues outside.

- 媒体・日付: Domain Language, Inc.、2015 年（PDF 表紙に「© 2015 Eric Evans」）。冒頭の謝辞は 2014 年 6 月の日付
- URL: https://www.domainlanguage.com/ddd/reference/
- URL（原稿）: https://www.domainlanguage.com/wp-content/uploads/2016/05/DDD_Reference_2015-03.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 逐語可（出典明記・各条件に従う）。PDF（DDD_Reference_2015-03.pdf）と頁に「licensed under the Creative Commons Attribution 4.0 International License」（DDD Reference 本体。https://creativecommons.org/licenses/by/4.0/）。2004 年の書籍から抜き出した要約部分は、頁によれば CC BY 3.0 Unported（https://creativecommons.org/licenses/by/3.0/）。引用した箇所は Bounded Context の要約で、どちらの版が適用されるかは、保存した PDF と頁の本文から確定できなかった。出典を明示し、両方の版の条件に従う。出典を示せば逐語引用できる。ただし長い転載は避け、短い引用に留める。 要旨（本 skill の言葉）: 大きな系には複数のモデルが必ず現れる。モデルが通用する範囲（チーム・コード・DB スキーマ）を明示して境界づける。境界の内側では用語を厳密に揃える。 使いどころ（本 skill の整理）: 境界づけられた文脈（モデルが通用する範囲の明示）の用語。文脈図・腐敗防止層・サービス境界の根拠としての使い方は、引用の範囲外。

### S016 Robert C. Martin「The Clean Architecture」

> This rule says that source code dependencies can only point inwards .

> The outer circles are mechanisms. The inner circles are policies.

- 媒体・日付: The Clean Code Blog、2012 年 8 月 13 日（URL の日付による。頁本文には日付が出なかった）
- URL: https://blog.cleancoder.com/uncle-bob/2012/08/13/the-clean-architecture.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁にライセンス表示なし。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、ソースの依存は内向きだけという規則と、外側の円が仕組み・内側の円が方針であること。複数の構成案（hexagonal など）を 1 つにまとめる試みという位置づけは、引用の範囲外）: 内側の円を方針、外側を仕組みとし、ソースの依存は内向きだけにする（依存関係のルール）。 使いどころ（本 skill の整理）: 層・依存の向きの論点。業務ルールを枠組みから離す使い方は、引用の範囲外。 注意: 引用の末尾の「 .」は原稿の空白の位置のまま。

### S017 Azure Architecture Center: Anti-corruption Layer pattern

> Isolate the different subsystems by placing an anti-corruption layer between them. This layer translates communication between the two systems.

- 媒体・日付: 頁に日付表示なし（取得日の頁）
- URL: https://learn.microsoft.com/en-us/azure/architecture/patterns/anti-corruption-layer
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。Microsoft Learn の利用条件。原稿リポジトリ（MicrosoftDocs 側）は取得時点で GitHub の API と raw の双方が 404 で、ライセンス本文を確認できなかった。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉。引用は、サブシステムの間に置く翻訳の層の部分だけ。旧系・外部との関係と汚染の話は引用の範囲外）: 外部や旧系との間に翻訳の層を置き、新系のモデルを旧系・外部の設計に汚染させない。 使いどころ（本 skill の整理。引用の範囲外）: 旧系・外部 API の都合を新系に持ち込ませたくないとき。 区分の根拠: Azure Architecture Center のパターンの公式文書で、そのパターンが何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。
