# engineer-security 出典台帳（設計の原則）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 設計の原則

### S001 Saltzer と Schroeder「The Protection of Information in Computer Systems」（1975。設計の原則の位置づけ）

> Since no one knows how to build a system without flaws, the alternative is to rely on eight design principles, which tend to reduce both the number and the seriousness of any flaws: Economy of mechanism, fail-safe defaults, complete mediation, open design, separation of privilege, least privilege, least common mechanism, and psychological acceptability.

> As is apparent, these principles do not represent absolute rules--they serve best as warnings. If some part of a design violates a principle, the violation is a symptom of potential trouble, and the design should be carefully reviewed to be sure that the trouble has been accounted for or is unimportant.

- 媒体・日付: Saltzer・Schroeder の論文（MIT 公開版 Basic.html）。頁表示は 1974 年 10 月受理、1975 年 4 月改訂、1975 年の著作権表示。論文の頁表示は「Invited Paper」。掲載誌（Proceedings of the IEEE とされる）の巻号は、取得した頁から確認していない
- URL: https://web.mit.edu/Saltzer/www/publications/protection/Basic.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁表示は Copyright © 1975 by J. H. Saltzer。利用許諾の明示は未確認。短い引用に留める
- 要旨（本 skill の言葉）: 欠陥の無い系の作り方を誰も知らないので、欠陥の数と重さを減らす経験則として 8 つの原則を使う。原則は絶対の規則でなく警告であり、設計が原則に反していたら、問題の兆しとして見直す。
- 使いどころ: 設計レビューで原則を「違反の判定」でなく「見直しの合図」として使う。8 つの名前と文の逐語は、後世の要約や訳の孫引きにせず、ここから取る。心理的な受け入れやすさが 1975 年にすでに原則として書かれている点は、使いやすさと安全の議論（S087・S088）につなぐ。

### S002 Saltzer と Schroeder「The Protection of Information in Computer Systems」（1975。経済性・既定の拒否・完全な仲介）

> Economy of mechanism: Keep the design as simple and small as possible.

> Fail-safe defaults: Base access decisions on permission rather than exclusion.

> Complete mediation: Every access to every object must be checked for authority.

- 媒体・日付: Saltzer・Schroeder の論文（MIT 公開版 Basic.html）。頁表示は 1974 年 10 月受理、1975 年 4 月改訂、1975 年の著作権表示。論文の頁表示は「Invited Paper」。掲載誌（Proceedings of the IEEE とされる）の巻号は、取得した頁から確認していない
- URL: https://web.mit.edu/Saltzer/www/publications/protection/Basic.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁表示は Copyright © 1975 by J. H. Saltzer。利用許諾の明示は未確認。短い引用に留める
- 要旨（本 skill の言葉）: 保護の仕組みは小さく単純にする（不正な経路は普段の使い方で見つからないため、行ごとの検査が要る）。アクセスの判断は許可を基準にし、既定は拒否にする（許可の誤りは拒否側に倒れて早く見つかる）。すべての対象へのすべてのアクセスで権限を確かめる（権限の結果を覚えておく高速化は、権限の変更で更新されるか、疑って確かめる）。
- 使いどころ: 認可の設計レビュー。許可リスト型か拒否リスト型か、検査の抜けがないか
- 備考: 区分の根拠・範囲: 各原則の見出しの 1 文を引いた。本文の理由づけは引いていない。

### S003 Saltzer と Schroeder「The Protection of Information in Computer Systems」（1975。設計の公開・権限の分離・最小権限）

> The mechanisms should not depend on the ignorance of potential attackers, but rather on the possession of specific, more easily protected, keys or passwords.

> Separation of privilege: Where feasible, a protection mechanism that requires two keys to unlock it is more robust and flexible than one that allows access to the presenter of only a single key.

> Least privilege: Every program and every user of the system should operate using the least set of privileges necessary to complete the job.

- 媒体・日付: Saltzer・Schroeder の論文（MIT 公開版 Basic.html）。頁表示は 1974 年 10 月受理、1975 年 4 月改訂、1975 年の著作権表示。論文の頁表示は「Invited Paper」。掲載誌（Proceedings of the IEEE とされる）の巻号は、取得した頁から確認していない
- URL: https://web.mit.edu/Saltzer/www/publications/protection/Basic.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁表示は Copyright © 1975 by J. H. Saltzer。利用許諾の明示は未確認。短い引用に留める
- 要旨（本 skill の言葉）: 保護は、攻撃者が仕組みを知らないことでなく、より守りやすい鍵やパスワードを持っていることに基づかせる（仕組みを多くの人が検証できる）。2 つの条件を満たさないと開かない形にすると、1 つの事故・欺き・背信では破れない。各プログラムと各利用者は、仕事に要る最小の権限で動く（誤りの損害を限り、監査の対象を減らす）。
- 使いどころ: 秘密にするものと公開してよいものの線引き。二人承認・権限分離・最小権限の根拠
- 備考: 区分の根拠・範囲: 1 つ目は「Open design: The design should not be secret」に続く文。見出しの直後の参照番号 `[27]` は含めていない。

### S004 Saltzer と Schroeder「The Protection of Information in Computer Systems」（1975。共通の仕組みを減らす・心理的な受け入れやすさ・作業量）

> Least common mechanism: Minimize the amount of mechanism common to more than one user and depended on by all users

> Psychological acceptability: It is essential that the human interface be designed for ease of use, so that users routinely and automatically apply the protection mechanisms correctly.

> Work factor: Compare the cost of circumventing the mechanism with the resources of a potential attacker.

- 媒体・日付: Saltzer・Schroeder の論文（MIT 公開版 Basic.html）。頁表示は 1974 年 10 月受理、1975 年 4 月改訂、1975 年の著作権表示。論文の頁表示は「Invited Paper」。掲載誌（Proceedings of the IEEE とされる）の巻号は、取得した頁から確認していない
- URL: https://web.mit.edu/Saltzer/www/publications/protection/Basic.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁表示は Copyright © 1975 by J. H. Saltzer。利用許諾の明示は未確認。短い引用に留める
- 要旨（本 skill の言葉）: 全利用者が頼る共通の仕組みは最小にする（共通の部分は全員に対して確かめる必要があり、誤りが全員に及ぶ）。利用者の心の中の保護の目的と、使う仕組みが近いほど誤りが減る。突破の費用を攻撃者の資源と比べる見方は、費用を直接計算できない仕組みが多いので限定的である、と論文自身が書く。
- 使いどころ: 使いやすさと安全の関係の出どころ。共有部品を増やさない判断。「作業量」の考え方の限界
- 備考: 区分の根拠・範囲: 1 つ目は、見出しの文の後の参照番号 `[28]` の手前で切った。3 つ目の Work factor と、記録による検知（compromise recording）は、論文が「物理の保安から借りたが、計算機には不完全にしか当てはまらない」と位置づける 2 つの追加の原則。

### S005 Kerckhoffs「La cryptographie militaire」（1883。6 つの desiderata のうち第 1・第 2）

> Le système doit être matériellement, sinon mathématiquement, indéchiffrable

> 2° Il faut qu'il n'exige pas le secret, et qu'il puisse sans inconvénient tomber entre les mains de l'ennemi ;

- 媒体・日付: Journal des sciences militaires, vol. IX, 1883 年 1 月号（第 I 部）。頁範囲 5-38 頁は Petitcolas の頁の表示。Petitcolas の HTML 転写。Petitcolas が英国図書館の複写から電子化した PDF（1 月・2 月の連載の第 1 部）でも照合した
- URL: https://www.petitcolas.net/kerckhoffs/la_cryptographie_militaire_i.htm
- URL: https://www.petitcolas.net/kerckhoffs/（第 1 部の PDF は同サイトの crypto_militaire_1.pdf）
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 原典は 1883 年の出版物。転写の頁の利用許諾は未確認。電子化版の頁は「Copyright © 1997-2026 by Fabien Petitcolas」の表示。短い引用に留める
- 要旨（本 skill の言葉）: 軍用の暗号が満たす 6 つの条件（desiderata）のうち、第 1 は「実質的に（数学的にでなくても）解読できない」こと、第 2 は「秘密を要さず、敵の手に落ちても支障がない」こと。残りの 4 つは、鍵の伝達と変更、電信への適用、携帯と一人での操作、使いやすさ。第 2 の条件は、系を秘密にしないという要求であり、鍵まで公開してよいという意味ではない。
- 使いどころ: 「仕組みの秘密に頼らない」設計の出どころを、一次の原文で示す。電信を使う軍の通信が前提であること（条件の 4 が電信、5 が持ち運び）を、本文で確かめられる。Petitcolas の英訳は「approximate」と本人が書く近似なので、日本語化するときは原文から訳すか、近似と明記する。Shannon の仮定との区別は S008。
- 備考: 区分の根拠・範囲: 転写の頁（HTML）と、OCR した電子化版（PDF）の文字列に一致した。どちらも印刷された原典そのものとの照合ではない。転写の頁の利用許諾は未確認。

### S006 Kerckhoffs「La cryptographie militaire」（1883。「秘密」の意味）

> Et ici j'entends par secret, non la clef proprement dite, mais ce qui constitue la partie matérielle du système : tableaux, dictionnaires ou appareils mécaniques quelconques qui doivent en permettre l'application.

> Quant à la nécessité du secret, qui, à mes yeux, constitue le principal défaut de tous nos systèmes de cryptographie, je ferai observer qu'elle restreint en quelque sorte l'emploi de la correspondance chiffrée aux seuls commandants en chef.

- 媒体・日付: Journal des sciences militaires, vol. IX, 1883 年 1 月号（第 I 部）。頁範囲 5-38 頁は Petitcolas の頁の表示。Petitcolas の HTML 転写。Petitcolas が英国図書館の複写から電子化した PDF（1 月・2 月の連載の第 1 部）でも照合した
- URL: https://www.petitcolas.net/kerckhoffs/la_cryptographie_militaire_i.htm
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 原典は 1883 年の出版物。転写の頁の利用許諾は未確認。電子化版の頁は「Copyright © 1997-2026 by Fabien Petitcolas」の表示。短い引用に留める
- 要旨（本 skill の言葉）: Kerckhoffs は、第 2 の条件で言う「秘密」を、鍵そのものでなく、系の物としての部分（表・辞書・機械の装置）だと断る。秘密を要する系は、多くの人の手にあるほど危うくなり、暗号通信を総司令官だけに限ってしまう、というのが、彼の挙げる実用上の理由。
- 使いどころ: 「鍵は秘密、仕組みは公開前提」の分け方。系の秘密を前提にすると運用の範囲が狭まる、という論拠

### S007 Fabien Petitcolas の解説（Kerckhoffs の原則の英語の要約の位置づけ）

> This does not necessarily implies that the method should be public, but only considered as public during its creation.

> Here is an approximate English version of the principles that should apply to a crypto-system:

- 媒体・日付: Fabien Petitcolas「Kerckhoffs' principles from « La cryptographie militaire »」（頁末の表示 Copyright © 1997-2026 by Fabien Petitcolas）
- URL: https://www.petitcolas.net/kerckhoffs/
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 頁表示は Copyright © 1997-2026 by Fabien Petitcolas。利用許諾は未確認。短い引用に留める
- 要旨（本 skill の言葉）: Petitcolas は、広く引かれる「暗号化の方法は敵に知られている前提で、安全は鍵の選び方にある」という言い方は、方法を公開すべきだという意味ではなく、設計の時点で公開されたものと見なす、という意味だと注記する。彼の英語の 6 項目は「おおよその版」と本人が書く。
- 使いどころ: 「公開すべき」か「知られている前提」かの区別。英訳の孫引きを使わない理由
- 備考: 区分の根拠・範囲: Petitcolas の解釈と、彼の「おおよその英語版」。Kerckhoffs 本人の言葉ではない。原文に「implies」とある綴りのまま引いた。

### S008 Shannon「Communication Theory of Secrecy Systems」（敵は系を知っている、という仮定）

> To make the problem mathematically tractable we shall assume that the enemy knows the system being used.

> It might be objected that this assumption is unrealistic, in that the cryptanalyst often does not know what system was used or the probabilities in question.

- 媒体・日付: Bell System Technical Journal 28 巻 4 号、1949 年 10 月（archive.org の目録の表示。頁の開始は 656 頁）。archive.org が配る OCR 付き PDF
- URL: https://archive.org/details/bstj28-4-656
- 取得日: 2026-11-21
- 検証区分: B
- ライセンス: 利用許諾は未確認（目録に権利の表示なし）。短い引用に留める
- 要旨（本 skill の言葉）: Shannon は、理論を扱いやすくするための仮定として、敵が系（変換の族と鍵の確率）を知っているとする。実際には知らないことも多いという反論に、2 つの答えを書く（1 つ目は、暗号の種類の指定を鍵の一部と見なせば、仮定は見かけより弱い、という趣旨）。これは Kerckhoffs の第 2 の条件（S005）と動機も文脈も違う、別の仮定である。
- 使いどころ: Kerckhoffs と Shannon を混同しない。「敵は系を知っている」の出どころ
- 備考: 区分の根拠・範囲: archive.org の写し。公式の出版社の頁ではない。

### S009 Ross Anderson『Security Engineering』第 3 版 第 1 章「What Is Security Engineering?」

> Security engineering is about building systems to remain dependable in the face of malice, error, or mischance.

> To build really dependable systems, you need four things to come together.

- 媒体・日付: 『Security Engineering - A Guide to Building Dependable Distributed Systems』Third Edition、Wiley、2020（巻頭の表示 Copyright © 2020 by Ross Anderson, Published by John Wiley & Sons。ISBN 978-1-119-64278-7。序文の末は 2020 年 11 月、ケンブリッジ）。著者の頁の章 PDF
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv3-ch01.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 巻頭に「No part of this publication may be reproduced ... without ... permission」の類の留保。短い引用に留める
- 要旨（本 skill の言葉）: セキュリティ工学は、悪意・誤り・不運があっても頼れる系を作ること。足りない技能として、敵対的な思考を挙げる。頼れる系には、policy（何を達成するか）・mechanism（実装する仕組み）・assurance（仕組みにどれだけ頼れるか）・incentive（系を守り保つ人の動機）の 4 つが揃う必要がある、という枠を示す。
- 使いどころ: 「方針・仕組み・保証・動機」の 4 つで設計を見る枠
- 備考: 区分の根拠・範囲: 巻頭の PDF は https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv3-ch00.pdf。ISBN と著作権の表示はそこから確かめた。

### S010 CISA ほか「Shifting the Balance of Cybersecurity Risk: Principles and Approaches for Secure by Design Software」（2023 年 4 月初版、同年 10 月更新。公開頁と PDF）

> It expands on the three principles which are: Take Ownership of Customer Security Outcomes, Embrace Radical Transparency and Accountability, and Lead From the Top.

> Software manufacturers must be able to compete on the basis of security.

> The burden of security should not fall solely on the customer.

> Historically, software manufacturers have relied on fixing vulnerabilities found after the customers have deployed the products, requiring the customers to apply those patches at their own expense.

- 媒体・日付: CISA（米国）と米国・国際のパートナー（頁の記述で「CISA and 17 U.S. and international partners」。日本は JPCERT/CC と NISC を含む）が共同で公開。頁の Revision Date は October 25, 2023、初版は April 2023。公開頁の説明文と、PDF の本文から引いた。別の取得先の PDF（SecureByDesign_1025_508c.pdf。TLP:CLEAR の表示、目次に 3 つの原則・Secure by Design の戦術・Secure by Default の戦術・顧客向けの推奨がある）は、文字の抽出が欠けたため引用の照合に使っていない
- URL: https://www.cisa.gov/resources-tools/resources/secure-by-design
- URL: https://www.cisa.gov/sites/default/files/2023-10/SecureByDesign_1025_508c.pdf
- URL: https://www.cisa.gov/sites/default/files/2023-10/Shifting-the-Balance-of-Cybersecurity-Risk-Principles-and-Approaches-for-Secure-by-Design-Software.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認（CISA の頁の利用許諾の明示を確かめていない。PDF は TLP:CLEAR の表示。米政府の出版物で、著作権の表示は見つからなかった）。短い引用に留める
- 要旨（本 skill の言葉）: 製造者向けの共同の指針。3 つの原則は、顧客の安全の成果に責任を持つ・徹底した透明性と説明責任・上層部が率いる。2023 年 10 月の更新で、原則を示す方法を拡充した。製造者がセキュリティで競えることを求める。事業者・組織の自称・取り組みは、事実として一般化しない。従来は、供給元が展開後に見つけた脆弱性を直し、顧客が自費で適用してきたが、それは「修正を作っては適用する」悪循環で、設計で断つ（PDF の本文）。secure by design と secure by default を分ける。secure by default は、箱から出してすぐ、設定の変更がほぼ要らずに安全に使え、安全機能が追加費用なしで使えるもの、という趣旨（別の取得先の PDF の趣旨で、逐語は照合していない）。「あとから足す（bolted on）のでなく、初めから組み込む（baked in）」という言い回しが本文にある。
- 使いどころ: Secure by Design の 3 原則と版（2023 年 10 月）。国内の共同署名者（JPCERT/CC・NISC）の存在。責任の置き場所を、利用者から作り手へ移す方針の一次（政府の方針）。S072 の誘因の議論と関わる論点（本 skill の整理）。この方針への外部の批判は、一次を取れていない（末尾の未検証の表を見る）。「各社の誓約の履行」は、事業者の自称。
- 備考: 区分の根拠・範囲: 頁の説明文の引用（1・2 つ目）と、PDF の本文の引用（3・4 つ目）。政府機関の方針文書で、作り手に責任を寄せる方針の自己説明。

### S011 CISA「Secure by Design」の入口の頁

> we have allowed a system where the cybersecurity burden is placed disproportionately on the shoulders of consumers and small organizations and away from the producers of the technology

> Products designed with Secure by Design principles prioritize the security of customers as a core business requirement, rather than merely treating it as a technical feature.

> Out-of-the-box, products should be secure with additional security features such as multi-factor authentication (MFA), logging, and single sign-on (SSO) available at no extra cost.

- 媒体・日付: CISA の Secure by Design の頁（頁に公開日の表示は無い）
- URL: https://www.cisa.gov/securebydesign
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認（CISA の頁の利用許諾の明示を確かめていない。PDF は TLP:CLEAR の表示。米政府の出版物で、著作権の表示は見つからなかった）。短い引用に留める
- 要旨（本 skill の言葉）: セキュリティの負担が、技術の作り手でなく、消費者と小さい組織に偏っている、という問題の立て方。顧客の安全を、技術の機能でなく事業の要件として扱う。多要素認証・ログ・シングルサインオンなどの追加の安全機能を、追加費用なしで、箱を開けた状態で使えるようにする。米国の政府機関の方針で、民間の製品の規範ではない。
- 使いどころ: 責任を作り手に置く考え方。既定の安全（secure by default）
- 備考: 区分の根拠・範囲: 1 つ目は文の途中から引いた。前に「As a nation,」が付く。

### S012 CISA「Secure by Design Pledge」

> This pledge is voluntary and not legally binding.

> The pledge is structured with seven goals.

> Join CISA and over 200 software manufacturers by committing to take specific, measurable actions in line with secure by design principles.

- 媒体・日付: CISA の Secure by Design Pledge の頁と入口の頁（頁に公開日の表示は無い。署名者の数は CISA の頁の記述で、取得日の時点の自称）
- URL: https://www.cisa.gov/securebydesign/pledge
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認（CISA の頁の利用許諾の明示を確かめていない。PDF は TLP:CLEAR の表示。米政府の出版物で、著作権の表示は見つからなかった）。短い引用に留める
- 要旨（本 skill の言葉）: 企業向けのソフトウェア（オンプレミス・クラウド・SaaS）の製造者による、任意の誓約で、法的拘束力は無い。IoT の機器や消費者向けの製品は対象外。目標は 7 つ（頁の目標の見出しに、多要素認証・既定のパスワードの削減・脆弱性の分類全体の削減などがある）。署名者の取り組みは、各社が公開する自称であり、効果として一般化しない。
- 使いどころ: 誓約の性格（任意・自称）。製造者の公約と、製品の安全の実測を混同しない
- 備考: 区分の根拠・範囲: 3 つ目は入口の頁 https://www.cisa.gov/securebydesign の文。
