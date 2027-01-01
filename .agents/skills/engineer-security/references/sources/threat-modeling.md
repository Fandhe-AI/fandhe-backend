# engineer-security 出典台帳（脅威モデリング）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 脅威モデリングと弱点・攻撃の分類

### S013 Adam Shostack の 4 つの問い（本人の公式リポジトリ）

> These questions are designed to help people build better systems. They work less well for end-users of technology.

> The goal is not to do a good job at threat modeling, but to drive improvement to a system.

> The "building" frame draws people towards a waterfall approach with the attendant problems.

- 媒体・日付: Adam Shostack「Shostack's Four Question Frame for Threat Modeling」（GitHub の README。リポジトリの作成は 2020-10-08、最終の更新 2026-05-29。いずれも GitHub の API の表示）
- URL: https://github.com/adamshostack/4QuestionFrame
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: README に「If you need a license, please treat it as CC-BY」とあり、4 つの問いを CC-BY として扱う。引用は 1〜3 文に留める
- 要旨（本 skill の言葉）: 4 つの問いは、What are we working on? / What can go wrong? / What are we going to do about it? / Did we do a good job?。システムを作る人のための問いで、利用者向けには効きにくい。「building」でなく「working on」とするのは、作り終えてから考える滝の型に引き寄せないため。README は、本の初版（2014）から語を変えた点（you を we に、should を are に、「good enough」を時々尋ねる、など）も書く。マニフェストは 4 つ目に「enough」を足す（S014）。3 つの文言（本の初版・README・マニフェスト）を混ぜない。
- 使いどころ: 脅威モデリングの最初の型。問いの文言の出どころ（README の語）
- 備考: 区分の根拠・範囲: 本人のリポジトリ。README の最終の改訂日は頁に無い。

### S014 Threat Modeling Manifesto（2020 年頃）

> At the highest levels, when we threat model, we ask four key questions: 1. What are we working on? 2. What can go wrong? 3. What are we going to do about it? 4. Did we do a good enough job?

> A culture of finding and fixing design issues over checkbox compliance.

> Dialog is key to establishing the common understandings that lead to value, while documents record those understandings, and enable measurement.

> Hero Threat Modeler Threat modeling does not depend on one's innate ability or unique mindset; everyone can and should do it.

> Admiration for the Problem Go beyond just analyzing the problem; reach for practical and relevant solutions.

- 媒体・日付: Threat Modeling Manifesto（作業部会 15 名。Shostack を含む）。GitHub の初版の公開は 2020-11-17（GitHub の API の表示）。頁と PDF は現行の版。頁自体には公開年の表示が無い（頁に 2020 年の OWASP の講演への言及がある）
- URL: https://www.threatmodelingmanifesto.org/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY 4.0（頁と PDF に明記）
- 要旨（本 skill の言葉）: 脅威モデリングは、セキュリティとプライバシーに関する懸念を見つけるために、系の表現を分析すること。価値として、設計の問題を見つけて直す文化を、チェック項目の充足より重んじる。ほかの価値は、人と協力、理解の旅、実践、継続的な改善。原則として、早く頻繁に行い、組織の開発の進め方に合わせ、対話が共通の理解をつくり、文書がそれを記録して測れるようにする。反パターンに Hero Threat Modeler・Admiration for the Problem・Tendency to Overfocus・Perfect Representation を挙げる。方法論には中立で、手順書ではない。
- 使いどころ: 脅威モデリングの 4 つの問いと、価値・原則・反パターン。「網羅の儀式」「形だけの遵守」への批判の、宣言する側（実践者）の記述の一次。コンプライアンスと設計の関係（責任と誘因の項目の S071・S072）の根拠の 1 つ。
- 備考: 区分の根拠・範囲: 1 つ目の引用は PDF から引いた。同じ文は頁にもあるが、頁では「questions :」と空白が入る。宣言の原文で、宣言する側の自己批判を含む。

### S016 Adam Shostack の初心者向けの頁（脅威モデリングの定義）

> Threat modeling is a family of structured, repeatable processes that allows you to make rational decisions to secure applications, software, and systems.

> Threat modeling is the measure twice, cut once of cybersecurity.

- 媒体・日付: Shostack + Associates「The Ultimate Beginner's Guide to Threat Modeling」。頁の公開日は表示なし（本文に「in 2022」の記述がある）
- URL: https://shostack.org/resources/threat-modeling
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認（頁末の著作権表示を確認していない）。短い引用に留める
- 要旨（本 skill の言葉）: 脅威モデリングは、構造のある繰り返せる手順の族で、アプリ・ソフトウェア・系を守るための判断を合理的にする。練習を重ねれば、問題が現実の害になる前に見つけて直せる、と書く。
- 使いどころ: 脅威モデリングの定義の言い方（本人の語）

### S017 Kohnfelder と Garg「The threats to our products」（1999 年、STRIDE の初出の文書）

> The S.T.R.I.D.E. security threat model should be used by all MS products to identify various types of threats the product is susceptible to during the design phase.

> S.T.R.I.D.E. stands for: Spoofing of user identity Tampering with data Repudiability Information disclosure (privacy breach) Denial of Service (D.o.S.) Elevation of privilege

> Identifying the threats is the first step in a proactive security analysis process.

- 媒体・日付: 文書の表示は「April 1, 1999 - By Loren Kohnfelder and Praerit Garg」。Microsoft の社内文書（Microsoft Security Task Force が定めた脅威モデル、と文中にある）。Shostack の頁が配る Word 版
- URL: https://shostack.org/files/microsoft/The-Threats-To-Our-Products.docx
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 未確認（Microsoft の社内文書の写し）。短い引用に留める
- 要旨（本 skill の言葉）: STRIDE は、設計の段階で製品が受けうる脅威の種類を洗い出すための分類として、Microsoft の製品チーム向けに定められた。6 つは、利用者の偽装・データの改ざん・否認（原文では Repudiability）・情報の開示・サービス拒否・権限の昇格。「最も弱い環を直す」という考え方が文中にある。後年の資料は「Repudiation」と綴る（S018）。
- 使いどころ: STRIDE の出どころ（1999 年、Kohnfelder と Garg）。語の変遷
- 備考: 区分の根拠・範囲: 著者本人でなく Shostack の頁が配る写し。docx の本文を取り出して照合した。

### S018 Microsoft Learn の STRIDE の説明（現行の語）

> To better help you formulate these kinds of pointed questions, Microsoft uses the STRIDE model, which categorizes different types of threats and simplifies the overall security conversations.

- 媒体・日付: Microsoft Learn「Threat Modeling Tool threats」。頁の表示は Last updated on 2022-08-25
- URL: https://learn.microsoft.com/en-us/azure/security/develop/threat-modeling-tool-threats
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める
- 要旨（本 skill の言葉）: STRIDE は、脅威の種類を分類して、セキュリティの会話を単純にする枠。頁は同社の道具の説明の中にある。
- 使いどころ: STRIDE の 6 分類の現行の語
- 備考: 区分の根拠・範囲: 事業者の公式文書。分類の表の語は「Spoofing・Tampering・Repudiation・Information Disclosure・Denial of Service・Elevation of Privilege」。

### S020 Bruce Schneier「Attack Trees」（Dr. Dobb's Journal、1999 年 12 月）

> Basically, you represent attacks against a system in a tree structure, with the goal as the root node and different ways of achieving that goal as leaf nodes.

> it becomes increasingly clear that the term "security" doesn't have meaning unless also you know things like "Secure from whom?" or "Secure for how long?"

> Clearly, what we need is a way to model threats against computer systems.

- 媒体・日付: Dr. Dobb's Journal、1999 年 12 月（頁の表示）。schneier.com の academic の頁
- URL: https://www.schneier.com/academic/archives/1999/12/attack_trees.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める。頁のコメント欄に Creative Commons の記述がある頁もあるが、コメントの利用許諾で、本文ではない
- 要旨（本 skill の言葉）: attack tree は、攻撃の目標を根に、目標を達する手段を子の節点に置く木。節点には OR（代替の手段）と AND（すべて要る段階）がある。葉に「可能・不可能」や「安価・高価」などの値を付けて、上の節点へ伝えると、目標に届く道が分かる。例は物理の金庫で、図の値は例示だと断る。「誰から・いつまで安全か」が分からない限り、「安全」の語には意味が無い、と書く。
- 使いどころ: 攻撃者の目標から逆に考える脅威の整理。脅威モデルの初期の方法の一次で、「Secure from whom?」の問いを、攻撃者像の前提として歴史の中心の問い（本 skill の整理）につなげる。図の中の具体例（金庫の例）は引用しない。

### S021 OWASP「Threat Modeling Cheat Sheet」

> There is no universally accepted industry standard for the threat modeling process, no "right" answer for every use case.

> A threat model is something that should be maintained, updated and refined alongside the system.

> According to the Threat Modeling Manifesto, the threat modeling process should answer the following four questions:

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-10-12
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Threat_Modeling_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/ae965343cb82e6b8f42aff1ccee57c4fa0f171c2/cheatsheets/Threat_Modeling_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0
- 要旨（本 skill の言葉）: 脅威モデリングは、系を敵対者の視点で捉え、脅威を洗い出し、対応を決める、構造化された繰り返せる手順。設計の早い段階で始め、系と一緒に保守する（一度きりにしない）。問いは 4 つ（何に取り組んでいるか・何がまずくなりうるか・どう対処するか・十分にできたか）で、頁はこれを 4 つの工程（系のモデル化・脅威の特定・対応・検証）に当てる。系のモデル化は、データフロー図で信頼境界・データの流れ・保管場所・外部の主体を見えるようにするのが最も一般的。頁自体が、標準化された唯一の方法はないと断る。クラウドでは STRIDE などの伝統的な手法に調整が要る、という節もある。
- 使いどころ: 脅威モデリングの進め方の骨格（4 つの問い）。出どころ（Shostack・Manifesto）の一次は S013・S014・S016。
- 備考: 区分の根拠・範囲: 3 つ目は原文でマニフェストの名がリンク。リンク記号を除いた形で照合。

### S022 Nataliya Shevchenko「Threat Modeling: 12 Available Methods」（SEI ブログ、2018）

> Invented in 1999 and adopted by Microsoft in 2002, STRIDE is currently the most mature threat-modeling method.

- 媒体・日付: Software Engineering Institute（Carnegie Mellon University）のブログ、2018（頁の引用表記「Shevchenko, N., 2018: Threat Modeling: 12 Available Methods」）
- URL: https://www.sei.cmu.edu/blog/threat-modeling-12-available-methods/
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 表示なし（著作権は各権利者。引用は短く）
- 要旨（本 skill の言葉）: STRIDE は 1999 年に考案され、2002 年に Microsoft が採用した。データフロー図で系の登場物・出来事・境界を洗い出し、名前の頭文字の脅威の一般の型を当てはめる。成熟した方法と評価される一方、時間とともに脅威の表やバリエーションが増えた。
- 使いどころ: STRIDE の出どころの年の根拠（二次）。原典の著者・初出は未確認なので、本文で「SEI は 1999 年考案と書く」とだけ書く。ブログは 12 の方法の概観で、各方法の優劣は評価しない。
- 備考: 区分の根拠・範囲: STRIDE の原典〈Kohnfelder と Garg の社内文書とされる〉の配布の写しは S017 で確かめた。Microsoft が保管する原本とは照合していない。年は SEI の記述。

### S023 Shostack + Associates「Threat Modeling」の頁

> Most modern threat modeling approaches follow Shostack's Four Question Framework: What are we working on? What can go wrong? What are we going to do about it? Did we do a good job?

> Sometimes the diagram is even confused for the whole threat model.

- 媒体・日付: Shostack + Associates の頁（「© 2021-2026」の表示。公開年は未確認）
- URL: https://shostack.org/resources/threat-modeling
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「© 2021-2026 Shostack + Associates」の表示のみ。引用は短く
- 要旨（本 skill の言葉）: 近年の脅威モデリングの多くが、4 つの問い（何を作っているか、何がまずくなりうるか、どう対処するか、十分にできたか）に沿う。データフロー図は脅威モデルと同一視されるほど結びついているが、図を脅威モデルの全体と取り違えることがある。4 つの問いだけを問うのでも、何もしないよりずっとよい。
- 使いどころ: 4 つの問いの出どころの一次（本人側）。図が手段であって成果ではない、という注意の一次。「4 つの問いの初出の年」は頁から確認できていない。
- 備考: 区分の根拠・範囲: Shostack 本人の会社の頁。同社は研修・助言を売っており、利害がある。4 つの問いの考案は本人の枠組みと自称する。図と脅威モデルの取り違えの注意は、頁の持ち主自身の留保なので A とした。

### S024 CWE「FAQ」（弱点と脆弱性の違い、CAPEC との関係）

> A weakness is an underlying condition that can lead to vulnerabilities in a variety of products.

> While CWE is a list of software and hardware weakness types, Common Attack Pattern Enumeration and Classification (CAPEC™) is a list of the most common methods attackers use to exploit these weaknesses.

- 媒体・日付: cwe.mitre.org の FAQ。頁表示の著作権「© 2006-2026, The MITRE Corporation」。CWE のリスト版は、取得した `data/index.html` が古い版（5.0、頁の更新日 2024-11-19）を示したため、現行の版は確かめていない（末尾の未検証の表を見る）
- URL: https://cwe.mitre.org/about/faq.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: MITRE の著作権。FAQ は、研究・開発・商用に無料で使えるが CWE Terms of Use に従う、と書く。未確認の細部あり。短い引用に留める
- 要旨（本 skill の言葉）: 弱点（weakness）は、複数の製品で脆弱性につながりうる根本の条件。脆弱性（CVE に載るもの）は、特定の製品での、弱点の具体的な事例。CWE の目的は、設計・実装の早い段階で弱点を避けるよう作り手に教えることで、攻撃者に有利になるという懸念より利益が大きいと FAQ は論じる。識別子は 4 種（Category・Compound Element・View・Weakness）で、Weakness は抽象度で Pillar・Class・Base・Variant に分かれる。
- 使いどころ: 「脆弱性の ID（CVE）」と「弱点の類型（CWE）」を区別して説明する。レビューの指摘に CWE の番号を添えるときの位置づけ。
- 備考: 区分の根拠・範囲: 2 つ目の引用は「CAPEC™」の商標記号を含む原文のまま。

### S025 CAPEC「FAQ」（攻撃パターンの定義）

> An attack pattern is a description of the common attributes and approaches employed by adversaries to exploit known weaknesses in cyber-enabled capabilities.

- 媒体・日付: capec.mitre.org の FAQ。頁の更新日表示「2019-04-04」、著作権「© 2007-2026」。取得した `data/index.html` は CAPEC List Version 3.9（559 件）と表示するが、その頁の更新日は 2019-09-30 で古い可能性があり、現行の版は確かめていない（末尾の未検証の表を見る）
- URL: https://capec.mitre.org/about/faq.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: MITRE の著作権。Terms of Use に従う。短い引用に留める
- 要旨（本 skill の言葉）: 攻撃パターンは、敵対者が既知の弱点を突くときの共通の特徴と方法の記述で、設計パターンを破壊の側に当てはめたもの。現実の攻撃事例の分析から作られる。CAPEC は ATT&CK と別に、攻撃の知識を整理する 2 つの方法の 1 つ（頁は比較の頁へ案内する）。防御側は、攻撃の手順ではなく、「どの設計上の前提が破れるか」を考える入口に使う（本 skill の整理）。
- 使いどころ: 脅威の洗い出しで、攻撃の類型の名前を借りる。実行の手順は出さない。

### S026 CWE「2025 CWE Top 25 Most Dangerous Software Weaknesses」と方法

> The "2025 CWE Top 25 Most Dangerous Software Weaknesses" list was calculated by analyzing public vulnerability information in Common Vulnerabilities and Exposures (CVE™) Records for CWE root cause mappings .

- 媒体・日付: cwe.mitre.org。一覧の頁の更新日 2025-12-15。方法の頁は、2024-06-01 から 2025-06-01 に公開された CVE 記録（39,080 件）を対象にしたと書く
- URL: https://cwe.mitre.org/top25/archive/2025/2025_cwe_top25.html
- URL: https://cwe.mitre.org/top25/archive/2025/2025_methodology.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: MITRE の著作権。短い引用に留める
- 要旨（本 skill の言葉）: 一覧は、公開された脆弱性の記録（CVE）に付いた弱点の分類から算出したもの。取得時点の上位に、クロスサイトスクリプティング・SQL インジェクション・CSRF・認可の欠落・範囲外の書き込みなどが並ぶ（順位は年ごとに変わる。台帳には順位を写さない）。認可の欠落・不正な認可・アクセス制御の不備の項が複数あり、S036 の認可の論点と対応する。
- 使いどころ: 「Top 25 を満たせば安全」という誤用の訂正（一覧は公開された記録から算出したもので、網羅のチェックリストではない）。年と対象期間を添えて示す。
- 備考: 区分の根拠・範囲: 引用は方法の頁。「mappings」の後の空白は、リンクの記号を除いた正規化の副作用で、原文では「mappings」の直後の語がリンク。空白と、強調記号・リンク記号・商標記号を除いて比較して一致した引用がある（タグや記号が入る位置の空白の差）。
