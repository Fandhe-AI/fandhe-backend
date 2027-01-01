# engineer-architecture 出典台帳: チームと構造・役割・失敗の型

`../sources.md` から分けたファイル。S086、S090、S092、S094〜S096、S098、S101の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## チームと構造（Conway の法則）

### S086 Melvin E. Conway「How Do Committees Invent?」（Datamation）

> organizations which design systems (in the broad sense used here) are constrained to produce designs which are copies of the communication structures of these organizations.

> Given any design team organization, there is a class of design alternatives which cannot be effectively pursued by such an organization because the necessary communication paths do not exist.

- 媒体・日付: Datamation、1968 年（著者サイトの転載頁に「Copyright 1968, F. D. Thompson Publications, Inc. Reprinted by permission of Datamation magazine」と明記。号の月は原稿から確認できていない）
- URL: https://www.melconway.com/Home/Committees_Paper.html
- 参考（照合には使っていない）: https://www.melconway.com/Home/pdf/committees.pdf（原誌のスキャン。取得したが OCR の質が低い。照合に使った文書は上の URL の転載頁）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。雑誌の著作権は出版社に帰属。転載は許諾つきと頁に明記。短い引用に留める。 要旨（本 skill の言葉）: システムを設計する組織は、その組織の連絡の構造をなぞった設計を出してしまう。組織の形は、取り得る設計の案を先に絞っている。 使いどころ（本 skill の整理）: チーム境界とモジュール・サービスの境界を一緒に決める論点。逆コンウェイ操作の前提。／Conway の法則の一次資料（1968 年）。後の「逆 Conway 操作」の話に進む前に、原論文の主張が「写る」であって「写せ」ではない点を押さえる。 区分の根拠: 著者本人のサイトにある転載。原誌の頁そのものではない点は注記。 注意: 原誌のスキャン PDF は OCR の質が低く、照合に使っていない（照合は著者サイトの転載頁）。Fowler の頁や記事が引く Conway の文は言い換えで、原文とは文言が違う。逐語はこの項目の原文を使う。

### S090 Martin Fowler, Conway's Law（逆コンウェイ）

> Here we deliberately alter the development team's organization structure to encourage the desired software architecture, an approach referred to as the Inverse Conway Maneuver

> The term "inverse Conway maneuver" was coined by Jonny LeRoy and Matt Simons in an article published in the December 2010 issue of the Cutter IT journal.

- 媒体・日付: 2022-10-20
- URL: https://martinfowler.com/bliki/ConwaysLaw.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。© Martin Fowler。短い引用のみ。 要旨（本 skill の言葉）: 望む構造に合わせてチーム構成を意図的に変える。用語は Jonny LeRoy と Matt Simons が作ったと Fowler の頁にある。 使いどころ（本 skill の整理）: 「逆コンウェイ」の定義の言い方。

### S092 MacCormack・Baldwin・Rusnak, "Exploring the duality between product and organizational architectures"

> In all of the pairs we examine, the product developed by the loosely coupled organization is significantly more modular than the product from the tightly coupled organization.

> Specifically, products tend to "mirror" the architectures of the organizations in which they are developed.

- 媒体・日付: Research Policy 41(8), 2012 年, pp.1309-1324
- URL: http://nrs.harvard.edu/urn-3:HUL.InstRepos:34403525（Harvard の機関リポジトリ DASH の抄録頁。この項目の引用の取得元）
- 参考（引用の照合には使っていない。書誌の確認に使った。抄録は途中で終わり、1 つ目の引用を含まない）: https://econpapers.repec.org/RePEc:eee:respol:v:41:y:2012:i:8:p:1309-1324
- 取得日: 2026-11-20
- 検証区分: B
- 備考: ライセンス: 短い引用のみ。DASH 頁の「Terms of Use」に、この論文は Open Access Policy Articles（OAP）の条件で公開されるとあるが、条件の中身は確認できなかった。 要旨（本 skill の言葉。引用が言うのは、抄録が、調べたすべての組み合わせ（対）で、緩く結合した組織の製品のほうが、密に結合した組織の製品より有意にモジュール性が高いと述べる点と、製品は、開発した組織の構造を「写す」傾向がある、という点だけ。2 つ目の引用を、抄録は先行研究が主張する関係として紹介する（原稿の文脈による本 skill の確認）。標本・測り方・差の大きさは引用の範囲外。本文は未取得）: 調べたすべての組み合わせでは、緩く結合した組織の製品のほうが、モジュール性が高いと抄録は述べる。 使いどころ（本 skill の整理）: この論文が報告したのは、調べた対の中でのモジュール性の差である。製品が組織の構造を写すという主張は、抄録が先行研究として紹介するもので、この論文が実証したことではない。製品の形に合わせて組織を変えれば良くなる、ことの証拠でもない（本 skill の注意。抄録の範囲外）。 区分の根拠: 機関リポジトリ（DASH）の抄録頁で、出版社の頁ではなく、本文も取得していない。第三者の写し・別の媒体なので B。 注意: DASH 頁の末尾に Creative Commons Attribution 4.0 International License（https://creativecommons.org/licenses/by/4.0/）の表示があるが、「Except where otherwise noted」付きの、サイト全体の表示である。この論文には上の OAP の条件が示されているので、CC BY としては扱わず、逐語可に入れない。

### S094 Team Topologies（Key concepts）

> Enabling team: helps a Stream-aligned team to overcome obstacles. Also detects missing capabilities.

- 媒体・日付: 頁に日付表示なし。サイトのコピーライトは 2021-2026
- URL: https://teamtopologies.com/key-concepts
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。All Rights Reserved（頁末）。「use of Team Topologies materials」の頁は別にあるが、取得時には条件を確認できず。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉。引用が言うのは、イネーブリングチームは、ストリームアラインのチームが障害を乗り越えるのを助け、足りない能力も検出する、という点だけ。ほかのチーム型と相互作用様式は引用の範囲外）: イネーブリングチームは、障害の克服を助け、足りない能力を検出する。 使いどころ（本 skill の整理）: チームの分け方の一例の紹介。 区分の根拠: 手法の公式サイトの頁なので A（凡例の「公式文書の扱い」と同じ考え方。成果の主張は一般化しない）。

## アーキテクトの役割

### S095 Martin Fowler「Who Needs an Architect?」（IEEE Software）

> Improving the development team’s ability gives an architect much greater leverage than being the sole decision maker and thus running the risk of being an architectural bottleneck.

- 媒体・日付: IEEE Software 2003 年 7/8 月号（PDF 内の表示）
- URL: https://martinfowler.com/ieeeSoftware/whoNeedsArchitect.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。PDF に「© 2003 IEEE」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、開発チームの能力を高めるほうが、唯一の決定者になってアーキテクチャのボトルネックになる危険を負うより、アーキテクトの影響力が大きいという点だけ。アーキテクチャは重要なことの共有された理解であること・アーキテクトは重要なことを気にかける人であることは、引用の範囲外）: 判断を独占するより開発者を育てるほうが効く。 使いどころ（本 skill の整理）: アーキテクトの役割。決定の独占と指導の対比。「建築」の比喩への留保と、PDF にある「単一の頭脳が概念の統一性を保つ」という旧来像（Architectus Reloadus）への言及は、引用に載せていないので、本 skill の根拠にしない。 区分の根拠: 著者サイトが公開する PDF。S006・S096 と同じ文書なので、同じ区分の A（(i)(ii) に当たらない）。

### S096 Martin Fowler, "Who Needs an Architect?"（アーキテクトの価値の見方）

> an architect’s value is inversely proportional to the number of decisions he or she makes.

- 媒体・日付: IEEE Software、2003 年（S095 と同じ記事）
- URL: https://martinfowler.com/ieeeSoftware/whoNeedsArchitect.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。版権表示は IEEE。引用は短く。 要旨（本 skill の言葉。引用が言うのは、アーキテクトの価値は、本人が下す決定の数に反比例するという点だけ。重要な決定を全部下す「上から決める」型についての議論・チームの力を引き上げて決定を分ける「現場に入る」型を推すこと・筆者の所属会社の内部での見立てという限定は、引用の範囲外）: アーキテクトの価値は、本人が下す決定の数に反比例する。一般則として扱わない。 区分の根拠: 著者サイトが公開する PDF。S006・S095 と同じ文書なので、同じ区分の A（(i)(ii) に当たらない。文書の主題は役割の論考）。 使いどころ（本 skill の整理）: アーキテクトの役割の見方。この記事に "ivory tower" の語は無い（原稿で 0 件）。象牙の塔の語として引かない。 注意: 記事に「ivory tower」の語は無い（原稿で 0 件）。象牙の塔の語として引かない。

## 失敗の型と法則

### S098 Foote・Yoder, "Big Ball of Mud"

> A BIG BALL OF MUD is haphazardly structured, sprawling, sloppy, duct-tape and bailing wire, spaghetti code jungle

> Information is shared promiscuously among distant elements of the system, often to the point where nearly all the important information becomes global or duplicated.

- 媒体・日付: PLoP '97 / EuroPLoP '97（1997 年 9 月）。Washington University 技術報告 WUCS-97-34（原稿の頁に表示）。原稿の頁に「Saturday, June 26, 1999」の表示があるが、何の日付かは頁に書かれていない
- URL: http://www.laputan.org/mud/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、泥団子の特徴づけ（場当たりの構造など）と、遠い要素の間で情報が無秩序に共有され、重要な情報のほぼすべてがグローバルか重複になる、という点だけ。最も多い構造であること、なぜそうなるかの説明、パターン群は、論文の記述だが引用の範囲外）: 泥団子は、場当たりの構造で、情報が遠い要素の間で無秩序に共有される。 使いどころ（本 skill の整理）: 失敗の型の紹介。圧力のもとで成長した結果として説明するのは、本 skill の整理。年表は 1997 年。 区分の根拠: 公開サイト（laputan.org）にある論文の原稿。技法を述べる論文で、(i)(ii) に当たらない。 注意: 原文は句点の前に空白がある（"jungle ."）ため、1 つ目の引用では句点を落とし、前の部分だけを引いた。

### S101 Hyrum Wright, Hyrum's Law

> With a sufficient number of users of an API, it does not matter what you promise in the contract: all observable behaviors of your system will be depended on by somebody.

- 媒体・日付: hyrumslaw.com（年は表示なし）。命名者について "credit goes to Titus Winters for actually naming it as "Hyrum's Law"" と頁が書く
- URL: https://www.hyrumslaw.com/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、API の利用者が十分に多いと、契約で何を約束しても、システムの観測できる挙動はすべて誰かに当てにされる、という主張だけ。契約と実装の差が移行や変更を難しくする、は引用の範囲外）: 観測できる挙動は、利用者が多ければ誰かに当てにされる。 使いどころ（本 skill の整理）: 公開 API・内部 API の変更の難しさを言うとき、法則の紹介として使う。 区分の根拠: 本人のサイト。(i)(ii) に当たらない。 注意: 初出の年は頁に記載がなく未確認。命名者が Titus Winters であることは頁に書いてある。
