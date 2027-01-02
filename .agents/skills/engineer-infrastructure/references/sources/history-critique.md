# engineer-infrastructure 出典台帳（歴史・批判）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 歴史と時代区分

### S108 Werner Vogels（Amazon）、ACM Queue の対談「A Conversation with Werner Vogels」

> The traditional model is that you take your software to the wall that separates development and operations, and throw it over and then forget about it. Not at Amazon. You build it, you run it.

- 媒体・日付: ACM Queue Vol. 4, issue 4、2006 年 6 月 30 日（聞き手は Jim Gray。頁の表示で確認）
- URL: https://queue.acm.org/detail.cfm?id=1142065（直接の取得は 403）
- URL（原稿）: https://web.archive.org/web/20250105192458/https://queue.acm.org/detail.cfm?id=1142065（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© ACM, Inc」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 開発が作ったものを運用へ壁越しに投げる従来の型をやめ、作ったチームが運用までを受け持つ。開発者が日々の運用と顧客に触れることで、サービスの質が上がったと語る（Amazon の自称）。 使いどころ（本 skill の整理）: 「作った人が運用する」の早い時期の公開の発言（2006 年）。DevOps の語より前にあることを年表で示す。Amazon の規模・社内の組織が前提で、一般化しない。 区分の根拠・範囲: 保存版の原文と一致。元サイトの現行の頁は 403 で未確認。

### S109 John Allspaw・Paul Hammond「10+ Deploys Per Day: Dev and Ops Cooperation at Flickr」（Velocity 2009 の講演概要）

> Operations and development are disciplines that historically have been limited to a predictable list of responsibilities and have suffered from a culture of finger-pointyness.

- 媒体・日付: O'Reilly Velocity 2009（San Jose）の講演頁。2009 年 6 月 23 日（火）13:00 の枠（頁の表示 "1:00pm Tuesday, 06/23/2009" で確認）
- URL: http://en.oreilly.com/velocity2009/public/schedule/detail/7641（元の頁は http。直接は取得していない）
- URL（原稿）: https://web.archive.org/web/20100110115647/http://en.oreilly.com/velocity2009/public/schedule/detail/7641（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 開発と運用は、決まった責任の範囲に閉じ、互いを責め合う文化に苦しんできた。Flickr で両者の役割が混ざって良くなった理由と方法（一押しのデプロイ、アプリのログ、容量の把握、障害対応）を話す、という概要。概要の冒頭は Flickr の開発ブログの「1 週間で 18 人が 496 件の変更を 67 回デプロイ」の引用（Flickr の自称）。 使いどころ（本 skill の整理）: DevOps の起点として語られる講演の一次（概要）。「1 日 10 回以上のデプロイ」は数値の目標ではなく、協力の結果として語られた点を押さえる。 区分の根拠・範囲: 講演の概要文。スライド本体は取得できていない。

### S110 最初の devopsdays（ゲント、2009）

> The first devopsdays happened in Belgium - Ghent and was a great success.

- 媒体・日付: devopsdays の旧サイトの「Devopsdays Ghent 2009」の頁（頁に日付の表示なし。年は頁題の「2009」）。月日は未確認
- URL: https://legacy.devopsdays.org/events/2009-ghent/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 旧サイトは表示なし（引用は短く）。 要旨（本 skill の言葉）: 2009 年にベルギーのゲントで最初の devopsdays が開かれた。以後、各国に広がったことは、引用の範囲外で使わない。 使いどころ（本 skill の整理）: 年表の 2009 年。最初の devopsdays が開かれた時点（2009 年、頁題による）の根拠にとどめる。開催の月日は書かない（未確認）。 区分の根拠・範囲: 主催側の頁の原文。年は頁題のみ。創設者の記述は使わない。

### S111 Benjamin Treynor Sloss「Introduction」（Site Reliability Engineering、Google）— SRE の成り立ちと DevOps との関係

> SRE is what happens when you ask a software engineer to design an operations team.

> The term "DevOps" emerged in industry in late 2008 and as of this writing (early 2016) is still in a state of flux.

> One could equivalently view SRE as a specific implementation of DevOps with some idiosyncratic extensions.

- 媒体・日付: Site Reliability Engineering（Beyer ほか編、O'Reilly）の序章。執筆者 Benjamin Treynor Sloss、編集 Betsy Beyer（頁の表示）。本文に「as of this writing (early 2016)」。刊行年は保存した原稿では未確認。同じ sre.google には全面改稿の第 2 版の案内があり、ここで取ったのは初版の公開版の本文
- URL: https://sre.google/sre-book/introduction/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: SRE は、ソフトウェアの技術者に運用チームを設計させた結果だと Treynor は書く。2003 年に Google に入り 7 人の「Production Team」を率いた。運用の仕事（チケット・当番・手作業）を全体で 50% までに抑える上限を置いた。DevOps の語は 2008 年後半に出て 2016 年初めの時点でも定まっていないとし、SRE は DevOps の一つの実装とも見られると書く。序章の前の sysadmin の型（負荷が増えると人を増やす、開発と運用を分ける）は、SRE が置き換えようとした前提として書かれている。 使いどころ（本 skill の整理）: 時代区分の「作った人が運用する」と「SRE の書籍化」。SRE と DevOps の関係を、対立でなく推進者自身の言い方で示す。Google の規模・採用（ソフトウェア技術者の採用基準）が前提で、そのまま他社に移せる型ではない（本 skill の整理）。 自称: Google の社内の成り立ちの記述で、その会社（と執筆者本人）の自称。

### S112 Google SRE の書籍の一覧（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: sre.google の書籍の頁。『Site Reliability Engineering, 2nd Edition』（「completely rewritten edition」と表示。編者表示は Betsy Beyer, Chris Jones, Christof Leng, David Huska, Jennifer Petoff, Niall Richard Murphy）、『The Site Reliability Workbook』（編者表示は Betsy Beyer, Niall Richard Murphy, David K. Rensin, Kent Kawahara, Stephen Thorne）、『Building Secure & Reliable Systems』が載る
- URL: https://sre.google/books/
- 取得日: 2026-11-20
- 検証区分: R
- 備考: ライセンス: 頁の表示を書誌として使うだけ。本文は引用しない。 要旨（本 skill の言葉）: 公式の書籍一覧に、第 2 版（completely rewritten edition の表示）と編者が載っている。頁は「AI が本番環境をどう変えているか」も扱うと紹介する。この台帳の SRE の書籍の章の項目は初版の文言で、第 2 版で同じ文言が残っているかは確かめていない。 使いどころ（本 skill の整理）: skill で SRE の書籍を指すとき、どの版の文言かを書く根拠。 区分の根拠・範囲: 書誌のみ。

### S113 Team Topologies の「platform team」

> Platform team: a grouping of other team types that provide a compelling internal product to accelerate delivery by Stream-aligned teams

- 媒体・日付: 引用は書籍の本文ではなく、teamtopologies.com の Key Concepts の頁のもの（日付の表示なし。頁の下部に「Copyright © 2021-2026 Team Topologies group of companies」）。書籍（Skelton・Pais）の第 2 版の書誌は S129。初版の刊行年は未確認
- URL: https://teamtopologies.com/key-concepts
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「All Rights Reserved」の表示。引用は短く。 要旨（本 skill の言葉）: platform team は、流れに沿ったチーム（stream-aligned team）の配信を速めるための、魅力のある社内向けの製品を出すチームの集まり。チームの型は 4 つ、関わり方は 3 つ（協働・X as a Service・促進）とする。 使いどころ（本 skill の整理）: プラットフォームエンジニアリングの時代区分の組織の前提。「基盤を社内の製品として出す」の出どころ。チームの型の分け方は architecture の持ち分と重なるので、運用側（基盤を製品として扱う）の論点だけ使う。 区分の根拠・範囲: 概念の定義の頁。書誌は R。引用の出どころ（Key Concepts の頁）と書籍の版（第 2 版）は別で、引用が第 2 版の本文と同じ文言かは確かめていない。

### S114 CNCF TAG App Delivery「CNCF Platforms White Paper」

> Inspired by the cross-functional cooperation promised by DevOps, platform engineering has begun to emerge in enterprises as an explicit form of that cooperation.

> Platform teams that release features and experiences without feedback or that rely on top-down mandates to achieve adoption are almost certain to find resistance and resentment from their users and miss a lot of the promised value.

- 媒体・日付: CNCF TAG App Delivery の white paper（PDF のファイル名は v1.0。発行の年月日は頁・PDF のどちらでも確認できていない。頁の下部は「© 2025 The CNCF Authors」）
- URL: https://tag-app-delivery.cncf.io/whitepapers/platforms/
- URL（原稿）: https://github.com/cncf/tag-app-delivery/raw/main/platforms-whitepaper/v1/assets/platforms-def-v1.0.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0（頁の表示 "Documentation Distributed under CC BY 4.0"）。 要旨（本 skill の言葉）: platform engineering は、DevOps が約束した部門横断の協力を明示的な形にしたものとして、企業の中に出てきた（CNCF の見方）。製品チームが基盤の責任を背負いすぎて認知負荷が増えたことが動機。課題として、基盤を製品として扱い利用者と一緒に作ること、最初の機能と相手のチームを選ぶこと、経営の支持を得ることを挙げ、利用者の声を聞かない、または上からの命令に頼って採用させる基盤は、ほぼ確実に反発を受け、約束された価値の多くを逃すと書く。 使いどころ（本 skill の整理）: プラットフォームエンジニアリングの時代区分と、その失敗の型（命令で使わせる基盤）。「DevOps から生まれた」は CNCF の位置づけとして書き、因果の事実として書かない。

### S129 Matthew Skelton・Manuel Pais『Team Topologies』第 2 版（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: IT Revolution（出版社）の書籍の頁。Matthew Skelton・Manuel Pais 著。出版社頁の表示で Publication Date September 23, 2025（第 2 版の刊行日 2025-09-23）。ISBN は Paperback が 9781966280002、eBook が 9781966280019
- URL: https://itrevolution.com/product/team-topologies-second-edition/
- 取得日: 2026-11-21
- 検証区分: R
- 備考: 書籍の本文は読んでいない。書誌（刊行日・版・ISBN）にだけ使う。出版社頁の原稿（HTML）を取得し、タグ除去と空白の正規化のうえで、「Publication Date September 23, 2025」「Paperback ISBN 9781966280002」「eBook ISBN 9781966280019」「2nd Edition」の表示を部分一致で照合した（2026-11-21）。https://itrevolution.com/product/team-topologies/ も同じ第 2 版の内容を返し、初版の刊行日は確かめられなかった。 区分の根拠・範囲: 書誌のみ。

## 批判と食い違い（推進側の留保・平均の指標への批判・運用の前提）

### S115 Benjamin Treynor Sloss「Introduction」（SRE 書籍 序章、100% を目標にしない・error budget には経営の後ろ盾が要る）

> 100% is the wrong reliability target for basically everything (pacemakers and anti-lock brakes being notable exceptions).

> the decision to stop releases for the remainder of the quarter once an error budget is depleted might not be embraced by a product development team unless mandated by their management.

- 媒体・日付: 『Site Reliability Engineering』初版の序章（執筆 Benjamin Treynor Sloss、編集 Betsy Beyer）、sre.google の公開版（頁表示 © 2017 Google, Inc.、O'Reilly Media 刊）
- URL: https://sre.google/sre-book/introduction/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁の表示）。改変（翻訳を含む）不可。短い逐語のみ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 利用者と自社の間にある端末・家庭の回線・通信事業者などのほうがずっと不安定なので、99.999% と 100% の差は利用者に見えない。100% はほぼすべてにとって誤った目標である（ペースメーカーと ABS は例外）。目標を何 % にするかは技術の問いでなく製品の問いだと書く。error budget を使い切ったら四半期の残りのリリースを止める、という決めごとは、製品の開発側の経営が命じない限り受け入れられないかもしれない、とも書く。 使いどころ（本 skill の整理）: 「5 つの 9」を目標にしない根拠を推進側の原文で示す。error budget が機能しない条件（経営の合意が無い）を、推進側自身の注意として示す。外部からの批判ではない点を区別する。Embracing Risk 章の同じ趣旨の文は S003。 区分の根拠: 推進側自身の留保で、推進側の原文なので A。

### S116 Štěpán Davidovič「Incident Metrics in SRE: Critically Evaluating MTTR and Friends」

> these statistics are poorly suited for decision making or trend analysis in the context of production incidents

> The problem is not specific to the metric being an arithmetic mean; I've demonstrated the same problem with median and other metrics.

- 媒体・日付: O'Reilly の報告書（Google との協業）。初版 2021 年 3 月、初出 2021-03-19（PDF の書誌頁）。sre.google に紹介頁と PDF
- URL: https://sre.google/resources/practices-and-processes/incident-metrics-in-sre/
- URL（原稿）: https://sre.google/static/pdf/IncidentMeticsInSre.pdf
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 「Copyright © 2021 O'Reilly Media, Inc. All rights reserved.」（PDF の表示）。引用は短く。 要旨（本 skill の言葉）: モンテカルロ法の模擬と統計の分析で、MTTR・MTTM などの平均の指標は、本番の障害については改善の評価にも傾向の把握にも向かないと示した。平均でなく中央値でも同じで、原因は障害の件数が少なく長さのばらつきが大きいこと。障害の一生の中の狭い問い（検知までの時間など）に分けて測ること、指標が言いたいことを示せるかを試してから使うことを勧める。 使いどころ（本 skill の整理）: MTTR を目標・成果の指標にしている相談への根拠。「平均をやめて中央値にすれば良い」という反論への答え（同じ問題がある）。 区分の根拠・範囲: MTTR を使う慣行への批判。推進側〈Google〉の中から出た批判。

### S117 Courtney Nash（VOID）、InfoQ の聞き取り「Analyzing Incident Data across Organizations: Courtney Nash on the VOID」

> if an individual SRE or incident responder conducts a blameless postmortem and seeks to learn from their incidents, and folks higher up the chain want someone to pin it on, that will still define the culture in which incidents are evaluated.

> The biggest result in the VOID report we published in late 2021 is that MTTR (Mean Time to Remediate) isn't what you think it is .

> One possible shift is to talk about "contributing factors" instead of a root cause, which is a small language change that can facilitate a much bigger psychological/organizational change.

- 媒体・日付: InfoQ、2022 年 6 月 28 日（聞き手 Matt Campbell。頁の表示）。VOID（Verica Open Incident Database）の報告書そのものは取得できていない（thevoid.community の頁は JavaScript で描画され、本文を取れなかった）
- URL: https://www.infoq.com/articles/analyzing-incident-data/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 「© 2006-2026 C4Media Inc」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 個々の当番が責めない振り返りをしても、上の層が「誰のせいか」を求めれば、それが障害の評価の文化を決めてしまう。2021 年末の VOID の報告書の一番の結果は、MTTR が思われているものではないこと。障害の長さのデータは右に長く裾を引くので、平均はデータを代表しない。根本原因の代わりに「寄与した要因」と言い換えることを、小さな言葉の変更で大きな組織の変化を促すものとして挙げる。 使いどころ（本 skill の整理）: 責めない振り返りの形骸化（現場だけ責めない、上は犯人を探す）の根拠。MTTR 批判の、公開事例を集めたデータからの補強（S116 と並べる）。報告書の数値は取得していないので、本 skill では数値を引かない。 区分の根拠・範囲: Nash 本人の回答の部分だけ。InfoQ の編集の「Key Takeaways」と聞き手の文、Nash が引く Dekker・Kitchens・Allspaw の文は使わない。

### S118 Vanessa Huerta Granda「Making Sense out of Incident Metrics」（Learning from Incidents）

> Without providing any context, saying that an organization with a number of complex systems had 60 incidents that on average last 45 minutes doesn't tell us much about the org's stability or the systems' ability to recover.

> while metrics such as MTTR or incident count may not tell the whole story, having that number may be a starting point to understanding our systems.

- 媒体・日付: Learning from Incidents（learningfromincidents.io）のブログ、2021 年 5 月 28 日（頁の表示）
- URL: https://www.learningfromincidents.io/posts/looking-beyond-the-metrics（直接は接続できなかった）
- URL（原稿）: https://web.archive.org/web/20241210024154/https://www.learningfromincidents.io/posts/looking-beyond-the-metrics（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 文脈なしに「60 件、平均 45 分」と言っても安定性や回復の力は分からない。一方で、MTTR や件数は全体を語らないが、系を理解する入口にはなりうる。経営が好む数字を定期的に見て、障害の分析から得た文脈を添えて示す、という使い方を書く。 使いどころ（本 skill の整理）: MTTR 批判の行き過ぎへの留保（「捨てろ」ではなく「文脈なしに使うな」）。経営に数字を求められる相談者への現実的な落としどころ。LFI は「障害についての通念を問い直す共同体」と自己紹介している（冒頭頁）。 区分の根拠・範囲: 留保側。保存版の原文と一致。元サイトの現行の公開状況は未確認。

### S119 Martin Fowler「MicroservicePrerequisites」（bliki）— マイクロサービスの運用の前提

> In particular with microservices there are serious consequences for operations, who now have to handle an ecosystem of small services rather than a single, well-defined monolith.

> Consequently if you don't have certain baseline competencies, you shouldn't consider using the microservice style.

- 媒体・日付: martinfowler.com の bliki、2014 年 8 月 28 日（頁の表示）
- URL: https://martinfowler.com/bliki/MicroservicePrerequisites.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© Martin Fowler」の表示のみ。引用は短く。 要旨（本 skill の言葉）: マイクロサービスは運用に重い帰結がある。速い資源の用意（数時間でサーバーを立てる）、基本の監視（技術の異常と業務の異常）、速いデプロイ（数時間以内のパイプライン）、そして開発と運用の密な協力が無いなら、この方式を考えるべきでない。少数のサービスで始めて、運用の体力を育ててから数を増やせと書く。 使いどころ（本 skill の整理）: 分割の相談のうち運用側の論点（分ける前に運用の体力があるか）。分割の判断そのものは architecture の持ち分なので、本 skill では前提の点検だけに使う。
