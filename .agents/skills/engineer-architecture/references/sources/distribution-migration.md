# engineer-architecture 出典台帳: 分散とデータ・段階的な移行

`../sources.md` から分けたファイル。S066・S067、S070、S074・S075、S078・S079、S082・S083、S085の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 分散とデータ

### S066 Leslie Lamport「Time, Clocks, and the Ordering of Events in a Distributed System」

> The relation "happened before" is therefore only a partial ordering of the events in the system.

- 媒体・日付: Communications of the ACM 21(7)、1978 年 7 月（PDF 内の巻号表示）
- URL: https://lamport.azurewebsites.net/pubs/time-clocks.pdf（Lamport 本人のサイト）
- 参考（引用の照合には使っていない。取得は 403 で拒否された）: https://dl.acm.org/doi/10.1145/359545.359563
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。ACM の著作権表示あり（PDF 内）。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、「先に起きた」の関係は、系の事象の部分順序にすぎない、という点だけ。論理時計による全順序への拡張は引用の範囲外）: 「先に起きた」は、部分順序にすぎない。 使いどころ（本 skill の整理）: 分散系の時刻・順序の扱い。時刻に頼る設計への注意は、本 skill の整理。 区分の根拠: 著者サイトの PDF。

### S067 Peter Deutsch「The Eight Fallacies of Distributed Computing」

> Essentially everyone, when they first build a distributed application, makes the following eight assumptions. All prove to be false in the long run and all cause big trouble and painful learning experiences.

> 1. The network is reliable 2. Latency is zero 3. Bandwidth is infinite 4. The network is secure 5. Topology doesn't change 6. There is one administrator 7. Transport cost is zero 8. The network is homogeneous

- 媒体・日付: James Gosling のサイト nighthacks.com にある頁（日付の表示なし）。もとは Sun の blog（blogs.sun.com/jag）にあった頁
- URL: https://nighthacks.com/jag/res/Fallacies.html
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。頁にライセンス表示なし。短い引用に留める。8 項目の一覧は事実の列挙として要旨で書く。 要旨（本 skill の言葉）: 分散システムで人が置きがちな 8 つの誤った前提。ネットワークは信頼できる・遅延はゼロ・帯域は無限・安全・構成は変わらない・管理者は 1 人・転送の費用はゼロ・均質、の 8 つ。 使いどころ（本 skill の整理）: ネットワーク越しの呼び出しを設計に持ち込むときの点検項目。 区分の根拠: ミラー。Sun の元頁は取得できず、Wayback の URL も 404 だった。 注意: Deutsch と Gosling のどちらが 8 つ目を足したかの記述は頁に無い。本 skill では「Deutsch が挙げた誤謬」と書き、成立の細部は断定しない。

### S070 Eric Brewer, "CAP Twelve Years Later: How the 'Rules' Have Changed"

> The "2 of 3" formulation was always misleading because it tended to oversimplify the tensions among properties.

> CAP prohibits only a tiny part of the design space: perfect availability and consistency in the presence of partitions, which are rare.

> The CAP theorem states that any networked shared-data system can have at most two of three desirable properties: consistency (C) equivalent to having a single up-to-date copy of the data; high availability (A) of that data (for updates); and tolerance to network partitions (P).

- 媒体・日付: IEEE Computer 掲載、InfoQ 再掲 2012 年 5 月 30 日（原稿に "first appeared in Computer magazine" とある）
- URL: https://www.infoq.com/articles/cap-twelve-years-later-how-the-rules-have-changed/
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。表示なし（InfoQ と IEEE Computer Society の掲載。著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: CAP は、ネットワーク分断があるときに、完全な可用性と一貫性を同時には取れないという制約である。禁じられるのは、その分断があるときの両立だけで、設計の空間のごく一部にすぎない。分断は稀だと記事は述べる（記事の観察であり、個別のシステムのネットワークで成り立つかは、観測や障害モデルで確かめる）。一貫性と可用性は、記事の定義（引用にある。「最大 2 つ」という定理の言い方は、最初から誤解を招いたと記事が述べる）で読む。 使いどころ（本 skill の整理）: 提唱者自身による CAP の言い直し（2012 年）。通常時の稼働率や成功率の目標とは別の概念、という整理は、引用の範囲外。「CP か AP か」で製品を分類する話への留保の根拠。引用は、製品の分類を直接は論じない。 区分の根拠: InfoQ 経由の再掲で照合した。IEEE 原版は取得しておらず、照合していない（凡例の B: 他媒体経由）。 注意: InfoQ 再掲の本文で照合した。IEEE 原版は未取得。

### S074 Martin Kleppmann「Please stop calling databases CP or AP」（批判側）

> The CAP theorem is too simplistic and too widely misunderstood to be of much use for characterizing systems.

- 媒体・日付: Martin Kleppmann の blog、2015 年 5 月 11 日
- URL: https://martin.kleppmann.com/2015/05/11/please-stop-calling-databases-cp-or-ap.html
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 逐語可（出典明記・各条件に従う）。頁末に「Unless otherwise specified, all content on this site is licensed under a Creative Commons Attribution 3.0 Unported License」（CC BY 3.0 の表示を確認した。https://creativecommons.org/licenses/by/3.0/）。出典を示せば引用できる。ただし、skill の中では編集方針として、引用を短くする。 要旨（本 skill の言葉。引用が言うのは、CAP は単純化が過ぎ、誤解も多く、系の性質の記述にはあまり役立たない、という点だけ。データベースを CP や AP と呼ぶ分類への批判・より正確な枠組みへの誘導は、引用の範囲外）: CAP は、系の性質の記述には向かない。 使いどころ（本 skill の整理）: 「CAP だから」で選定を済ませる議論への留保。 区分の根拠: (i)。CAP を使った分類への批判を主題とする記事。Kleppmann 本人の文面で照合した。

### S075 Martin Kleppmann, "Please stop calling databases CP or AP"

> Consistency in CAP actually means linearizability , which is a very specific (and very strong) notion of consistency.

- 媒体・日付: 個人ブログ, 2015 年 5 月 11 日（原稿の "Published by Martin Kleppmann on 11 May 2015"）
- URL: https://martin.kleppmann.com/2015/05/11/please-stop-calling-databases-cp-or-ap.html
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 逐語可（出典明記・各条件に従う）。S074 と同じ頁で、頁末の CC BY 3.0 の表示（https://creativecommons.org/licenses/by/3.0/）は S074 に書いた。ただし、skill の中では編集方針として、引用を短くする。 要旨（本 skill の言葉。引用が言うのは、CAP の一貫性は線形化可能性という非常に強い一貫性の意味であること、という点だけ。CAP の可用性の定義・形式化の原文（Gilbert と Lynch。この台帳には書誌も載せていない）との対応・ACID の C とは別物であること・実用の「高可用」と一致しないこと・製品を CP/AP に分けるのは雑という結論は、引用の範囲外）: CAP の一貫性は線形化可能性という強い意味。 使いどころ（本 skill の整理）: CAP の一貫性の意味を確認する習慣の根拠。 区分の根拠: (i)。S074 と同じ批判の記事なので、同じ区分の C（SKILL.md は一貫性の意味を確かめるために使うが、使い方は区分に影響しない）。意味の指摘は原文で確認したが、「CP/AP の分類は無意味」という結論の当否は確認していない。 注意: 引用中の「linearizability ,」の空白は原文のまま。S074 と同じ頁で、2 つの項目の引用は合わせて 2 文（S074 が 1 文、この項目が 1 文）。

## 段階的な移行

### S078 Martin Fowler「Strangler Fig」

> the term "Strangler Fig" is now often used to describe a gradual approach to legacy modernization.

- 媒体・日付: martinfowler.com bliki、頁表示 2024 年 8 月 22 日（2004 年の原記事「Strangler Application」を改稿した版。2001 年のオーストラリアの旅行に由来すると頁に書かれている）
- URL: https://martinfowler.com/bliki/StranglerFigApplication.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、「Strangler Fig」の語が、段階的なレガシー刷新を指して使われることだけ。新しい系を古い系の周りに育てて少しずつ置き換えること・投資と効果が段階的に見えることは、引用の範囲外）: 段階的なレガシー刷新を指す語。 使いどころ（本 skill の整理）: レガシー刷新の進め方。全面書き換えを避ける論点は、引用の範囲外。 区分の根拠: 2024 年版の頁として。2004 年の初出の文面は未取得。 注意: 2024 年版の頁として。2004 年の初出の文面は未取得。

### S079 Martin Fowler, Strangler Fig

> The alternative that my colleagues and I prefer, is to do a gradual process of modernization.

> What's worse, much of that behavior is stuff that isn't really wanted, so building it is a waste.

- 媒体・日付: 2024-08-22
- URL: https://martinfowler.com/bliki/StranglerFigApplication.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。© Martin Fowler。短い引用のみ。 要旨（本 skill の言葉。引用が言うのは、筆者らは段階的な刷新を好むことと、「that behavior」の多くは本当は求められていないもので、作るのは無駄だということ。「that behavior」が全面置換で作り直す既存の挙動を指すと読むのは、原稿の直前の文脈による本 skill の確認で、引用の範囲外。個々の挙動を廃止できるかの判断・全面置換との比較・仕様の把握が難しいこと・小さな追加から始めること・継ぎ目（seam）・移行用の一時的なコード・組織を変えないと同じ構造に戻ること（コンウェイの法則）は、引用の範囲外）: 段階的な刷新を好む。「that behavior」の多くは求められておらず、作るのは無駄だ（全面置換で作り直す既存の挙動と読むのは、本 skill の確認）。 使いどころ（本 skill の整理）: 一括の作り直しを求められたとき。

### S082 Martin Fowler「Branch By Abstraction」

> that allows you to release the system regularly while the change is still in-progress.

> We gradually move all client code over to use the abstraction layer until all interaction with the supplier is done by the abstraction layer.

> Once we are ready we switch that section of the client code to use the new supplier.

照合の範囲: 1 つ目の引用は、文の途中から始まる。もとの文は、冒頭の「Branch by Abstraction」の直後に頁の脚注番号が入り、前半は一致を確かめられなかったため、引用から外した。一致を確かめた後半だけを残した（頁の本文で逐語の一致を確認）。2 つ目と 3 つ目の引用は、全文が頁の本文と一致した。

- 媒体・日付: martinfowler.com bliki、2014 年 1 月 7 日
- URL: https://martinfowler.com/bliki/BranchByAbstraction.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、変更の途中でも、システムを定期的にリリースできること、供給元とのやり取りがすべて抽象の層を通るまで呼び出し側を少しずつ移すこと、準備ができたら呼び出し側のその区画を新しい供給元へ切り替えること。技法の名前と、大きな変更を段階的に進める技法だという文の前半・置き換えたい部分に抽象の層を挟むという説明・既存の実装を使う抽象・同じ抽象の背後で新しい実装を作ること・段階に分けた整理・用語の出どころ（Paul Hammant・Stacy Curl）は、引用の範囲外）: 変更の途中でも、システムを定期的にリリースできる。呼び出し側を抽象の層へ移し、区画ごとに新しい供給元へ切り替える。 使いどころ（本 skill の整理）: 大規模な置き換えを小さな手順に分ける論点。／内部の部品（ライブラリ・フレームワーク・モジュール）の入れ替え。Strangler は外部から見える境界の入れ替えで使い分ける（この使い分けは引用の範囲外）。 区分の根拠: 引用ブロックの 3 つの引用すべてが、頁の本文と逐語で一致した。 注意: 1 つ目の引用は、文の前半（技法の名前と、大きな変更を段階的に進める技法だという部分）を、脚注番号をまたぐため引用していない。そのため、この項目の本文の要旨でも、前半は引用の範囲外として扱う。

### S083 Danilo Sato, Parallel Change（Expand and Contract）

> is a pattern to implement backward-incompatible changes to an interface in a safe manner, by breaking the change into three distinct phases: expand, migrate, and contract.

- 媒体・日付: 2014-05-13
- URL: https://martinfowler.com/bliki/ParallelChange.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。© Martin Fowler。短い引用のみ。 要旨（本 skill の言葉。引用が言うのは、インターフェースの後方互換のない変更を、expand・migrate・contract の 3 つの段階に分けて安全に行うパターンであること。括弧内の説明（新旧併存・利用側を新へ・旧を除去）は引用の範囲外）: 後方互換のない変更を、拡張（新旧併存）・移行（利用側を新へ）・縮小（旧を除去）に分けて安全に行う。 使いどころ（本 skill の整理）: インターフェース（API）の後方互換のない変更。スキーマ変更への応用は、引用の範囲外。

### S085 Martin Fowler「Sacrificial Architecture」

> Essentially it means accepting now that in a few years time you'll (hopefully) need to throw away what you're currently building.

- 媒体・日付: martinfowler.com bliki、2014 年 10 月 20 日
- URL: https://martinfowler.com/bliki/SacrificialArchitecture.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁末は「© Martin Fowler」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、数年後には、いま作っているものを（うまくいけば）捨てる必要が出ると、いまのうちに受け入れること、という点だけ。置き換えやすさを今から考えること、捨てる系でも価値が出ることは引用の範囲外）: 数年後に（うまくいけば）捨てる必要が出ると、いまのうちに受け入れる。 使いどころ（本 skill の整理）: 作り直しを前提にした設計判断。永続を前提にしない論点。 区分の根拠: 著者サイトの記事。手法の説明で、(i)(ii) に当たらない。
