# engineer-security 出典台帳（歴史と批判）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 歴史と批判

### S079 James P. Anderson「Computer Security Technology Planning Study」第 II 巻（1972）

> The panel cannot overemphasize its belief that "patching" of known faults in the design or implementation of existing systems without any better technical foundation than is presently available, is futile for achieving multilevel security.

> Attempts to "patch" an off-the-shelf system for security tend to obscure penetration routes, but have little impact on underlying security problems.

- 媒体・日付: 米空軍 Electronic Systems Division 向けの報告書（James P. Anderson & Co.）、Volume II。表紙は「October 1972」（OCR の読み。「J972」と崩れている）
- URL: https://csrc.nist.gov/files/pubs/conference/1998/10/08/proceedings-of-the-21st-nissc-1998/final/docs/early-cs-papers/ande72.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「Approved for public release; distribution unlimited」の表示（米政府向け報告書）。著作権の表示なし。引用は短く
- 要旨（本 skill の言葉）: 既存の系の「継ぎ当て」（既知の欠陥を直すこと）は、基礎の技術が変わらなければ、多段階の機密（multilevel security）を守る目的に対して無益だと、委員会が強く述べる。継ぎ当ては侵入の経路を見えにくくするが、根にある問題はほとんど動かさない。一方で、系の一部を選んで作り直すことは区別して認める。
- 使いどころ: 「見つけて直す」だけでは足りないという、1970 年代の主張の一次。対象は既存の系と市販の系の多段階の機密（multilevel security）で（依頼元は媒体の欄による）、今日の Web サービスにそのまま当てはまるとは限らない。「penetrate and patch」の語そのものは、この報告書の本文では確認できていない（末尾の未検証の表を見る）。
- 備考: 区分の根拠・範囲: OCR の文字列と一致。頁画像の目視照合は未了

### S080 Ross Anderson『Security Engineering』第 2 版（2008）第 26 章「System Evaluation and Assurance」: 継ぎ当ての再評価

> Penetrate-and-patch was the name given dismissively in the 1970s and 1980s to the evolutionary procedure of finding security bugs in systems and then fixing them; it was widely seen at that time as inadequate, as more bugs were always found.

> Like it or not, most software development is iterative, based on the build cycle discussed in Chapter 22.

- 媒体・日付: 書籍の第 2 版（2008。著者の頁の「The Second Edition (2008)」の表示）。第 26 章の無料公開版 PDF
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv2-c26.pdf（索引は https://www.cl.cam.ac.uk/archive/rja14/book.html）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 著者の頁に「Download for free here」の表示。著作権の表示は取得した章のテキストから見つからなかった。引用は短く
- 要旨（本 skill の言葉）: 「見つけて直す」は 1970〜80 年代には不十分だと軽んじて呼ばれ、形式手法で欠陥のない系を作る希望があった。しかし形式的な検証が効くのは小さく限られた系だけで、実際の開発は反復的なので、反復的な保証の進め方をどう運営するかが問いになる、と著者は書く。利害関係者の優先が食い違う（供給元は発見されないことを好む、研究者は責任ある開示の道を欲する、など）点を 7 つに分けて挙げる。
- 使いどころ: 1970〜80 年代に「見つけて直す」（原文は penetrate-and-patch）が広く不十分と見られたこと、著者がソフトウェア開発の多くを反復的だと述べること（著者の記述）。
- 備考: 区分の根拠・範囲: 著者本人の原文。節見出しは「26.4.4 Penetrate-and-Patch, CERTs, and Bugtraq」

### S081 米国防総省「Trusted Computer System Evaluation Criteria」（DoD 5200.28-STD、通称 Orange Book、1985）

> The criteria were developed with three objectives in mind: (a) to provide users with a yardstick with which to assess the degree of trust that can be placed in computer systems for the secure processing of classified or other sensitive information; (b) to provide guidance to manufacturers as to what to build into their new, widely-available trusted commercial products in order to satisfy trust requirements for sensitive applications;

- 媒体・日付: 米国防総省の標準。表紙は「December 26, 1985」（OCR の読み。「l985」と崩れている）。旧版 CSC-STD-001-83 を置き換える（表紙の表示）
- URL: https://csrc.nist.gov/files/pubs/conference/1998/10/08/proceedings-of-the-21st-nissc-1998/final/docs/early-cs-papers/dod85.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（米政府の標準。著作権の表示は見つからなかった）。引用は短く
- 要旨（本 skill の言葉）: 原典は目的を 3 つと書く。引用が示すのはそのうち (a) 利用者が信頼の度合いを測る物差しと (b) 製造者が新しい商用製品に何を作り込むかの指針で、3 つ目は引用に含めていない。機密その他の取り扱いに注意を要する情報の処理が前提。
- 使いどころ: 評価基準の時代の一次。評価が利用者の物差しと製造者への指針として設計されたこと（引用の範囲）を示す。機密その他の取り扱いに注意を要する情報の処理が前提であることは、引用の語による。良し悪しの評価には使わない（評価は S082 の Anderson を使う）。
- 備考: 区分の根拠・範囲: OCR の文字列と一致。頁画像の目視照合は未了

### S082 Ross Anderson『Security Engineering』第 2 版 第 26 章: Orange Book から Common Criteria へ・その限界への批判

> The Defense Department began to realise that the Orange Book wasn't making procurement any easier, and contractors detested having to obtain separate evaluations for their products in the USA, Canada and Europe.

> The work was substantially done in 1994-1995, and the European model won out over the U.S. and Canadian alternatives.

> In other words, the Criteria avoid all the hard and interesting bits of security engineering, and can easily become a cherry pickers' charter.

> The most common specific criticism (apart from cost and bureaucracy) is that the Criteria are too focused on the technical aspects of design

- 媒体・日付: 書籍の第 2 版（2008。著者の頁の「The Second Edition (2008)」の表示）。第 26 章の無料公開版 PDF。第 26 章 26.3.2「The Common Criteria」・26.3.3「What the Common Criteria Don't Do」
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv2-c26.pdf
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 著者の頁に「Download for free here」の表示。著作権の表示は取得した章のテキストから見つからなかった。引用は短く
- 要旨（本 skill の言葉）: 国防総省は Orange Book が調達を楽にしていないと気づき、請負側は国ごとの評価を何度も受けることを嫌った。作業の大半は 1994〜1995 年に行われ、欧州の方式が採られた、と著者は書く。批判は、適用範囲が技術の面に偏り、運用の手順との相互作用や使いやすさが範囲外になる点、変更に弱い点（更新のある製品は範囲外）、評価が狭い構成に限られる例が多い点。
- 使いどころ: 評価基準の盛衰の経緯と批判（C）。「評価の制度は、買い手・作り手・評価者の誘因の中で動く」という整理の根拠。Common Criteria の現状の評価・利点は、この項目の範囲外。
- 備考: 区分の根拠・範囲: 著者による評価・批判。history の部分は著者の記述で、CC の発行元〈共同体〉の一次は S083 の序文のみ

### S083 Common Criteria v3.1 Revision 5 Part 1（2017）の序文

> eliminate redundant evaluation activities; reduce/eliminate activities that contribute little to the final assurance of a product;

- 媒体・日付: Common Criteria for Information Technology Security Evaluation, Part 1, April 2017, Version 3.1 Revision 5（CCMB-2017-04-001）。序文は、v3.1 を v2.3（2005 年）以来の最初の大きな改訂と書く
- URL: https://www.commoncriteriaportal.org/files/ccfiles/CCPART1V3.1R5.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 参加した政府機関が共同で著作権を持ち、ISO/IEC に利用を許諾すると表示。それ以外の利用は各機関が保持と書く。引用は短く
- 要旨（本 skill の言葉）: 序文は v3.1 の目的に、評価作業の重複の除去と、最終的な保証にほとんど寄与しない作業の削減を挙げる。
- 使いどころ: 費用・官僚的という批判（S082）に対し、制度側も作業の整理を目的に掲げた、という事実の一次。版は R5 のみ取得（CC:2022 などの新しい版の有無は未確認。末尾の未検証の表を見る）。
- 備考: 区分の根拠・範囲: 制度の側の自己説明

### S085 Bruce Schneier「Secrecy, Security, and Obscurity」（Crypto-Gram、2002 年 5 月 15 日）

> This is true for cryptography, but the general relationship between secrecy and security is more complicated than Kerckhoffs' Principle indicates.

> In Kerckhoffs' day, there wasn't a large cryptographic community that could analyze and critique cryptographic systems, so there wasn't much benefit in publication.

> There is a continuum of secrecy requirements, and different systems fall in different places along this continuum.

> Cryptography, because of its mathematical nature, allows the designer to compress all the secrets required for security into a single key (or in some cases, multiple keys). Other systems aren't so clean.

- 媒体・日付: Crypto-Gram（月刊ニュースレター）2002 年 5 月 15 日号（頁の表示。当時 Counterpane Internet Security の創業者・CTO）
- URL: https://www.schneier.com/crypto-gram/archives/2002/0515.html
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 「Copyright (c) 2002 by Counterpane Internet Security, Inc」の表示。引用は短く
- 要旨（本 skill の言葉）: Kerckhoffs の原則は、秘密を鍵だけにせよという要求で、公開そのものの要求ではない。暗号では、数学の性質ゆえに秘密を 1 つの鍵に圧縮でき、公開して査読を受ける利益が大きい。しかし他の系（航空の保安など）は秘密が多数あり、1 つの鍵に圧縮できない。何を秘密にし何を気にしないかは連続体で、設計者が決める。秘密が多いほど壊れやすい。
- 使いどころ: 隠すことへの批判の範囲と限界の一次。暗号以外の系で「何を秘密にするか」を相談者が決めるときの、論点の整理に使う。「秘密が要る場所」と「単なる隠蔽」を分ける問いとして、数値や結論を出さない。
- 備考: 区分の根拠・範囲: 公開の設計への批判の「限界」を述べる側の本人の原文。本人の会社は当時、監視サービスを売っていた。

### S086 Ross Anderson『Security Engineering』第 2 版 第 26 章 26.4.3「Semi-Open Design」

> Where a fully open design isn't possible, you can often still get benefits by opting for a partly-open one.

- 媒体・日付: 書籍の第 2 版（2008。著者の頁の「The Second Edition (2008)」の表示）。第 26 章の無料公開版 PDF
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv2-c26.pdf
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 著者の頁に「Download for free here」の表示。著作権の表示は取得した章のテキストから見つからなかった。引用は短く
- 要旨（本 skill の言葉）: 完全な公開ができないときも、設計の骨格だけを公開し実装の細部は非公開にする、公開された基盤の上に独自の部品を載せる、といった中間の取り方で利益が得られる、と著者は書く。
- 使いどころ: 「公開か隠すか」の二分に陥らず、中間の設計があることの根拠。個別の例（製品名）は引用しない。
- 備考: 区分の根拠・範囲: 著者の見解。完全な公開が取れない系の現実的な選択肢。

### S087 Anne Adams・Martina Angela Sasse「Users are not the enemy」（1999）

> A closer analysis, however, revealed that such behavior is often caused by the way in which security mechanisms are implemented, and users' lack of knowledge.

> The result is that security departments typecast users as "inherently insecure": at best, they are a security risk which needs to be controlled and managed, at worst they are the enemy within.

> Unless security departments understand how the mechanisms they design are used in practice, there will remain the danger that mechanisms which look secure on paper fail in practice.

- 媒体・日付: 論文の著者版（UCL Discovery の「CACM FINAL.pdf」。掲載誌は Communications of the ACM 42(12)、1999 とされる。掲載誌・巻号は検索結果の記述で、取得した PDF 本文には表示がない）
- URL: https://discovery.ucl.ac.uk/id/eprint/20247/2/CACM%20FINAL.pdf（著者版）。出版版は https://dl.acm.org/doi/10.1145/322796.322806（取得していない）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（著作権は各権利者。引用は短く）
- 要旨（本 skill の言葉）: セキュリティの部署は、利用者を管理すべき危険とみなしがちだが、利用者の回避行動の多くは、機構の実装の仕方と、利用者の知識の不足によって起きる。利用者が理解していない問題と、部署が利用者の認識・作業・必要を理解していない問題の両方があり、双方の意思疎通が足りない。調査は、パスワードに関する 139 人の調査と 30 の聞き取りに基づくと、検索結果は要約する（本文の数字は未確認）。
- 使いどころ: 「人が最も弱い」への批判の一次。「見た目は安全な機構が、使われ方で破れる」という注意。「Johnny」（S088）や Herley（S089）と並べて、使いやすさと安全の議論の経緯を書く。
- 備考: 区分の根拠・範囲: 著者版の原文。出版版との差は未確認。

### S088 Alma Whitten・J. D. Tygar「Why Johnny Can't Encrypt: A Usability Evaluation of PGP 5.0」（1999）

> User errors cause or contribute to most computer security failures, yet user interfaces for security still tend to be clumsy, confusing, or near-nonexistent.

> Security is usually a secondary goal.

- 媒体・日付: 8th USENIX Security Symposium、Washington, D.C.、1999 年 8 月 23〜26 日（PDF の表示）
- URL: https://www.usenix.org/legacy/publications/library/proceedings/sec99/full_papers/whitten/whitten.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「© 1999 by The USENIX Association」。教育・研究目的の非営利の複製は許可、の表示。引用は短く
- 要旨（本 skill の言葉）: 利用者の誤りがセキュリティの失敗の多くを生んでいるが、セキュリティの画面は不親切になりがち。論文は、安全には他の消費者向けソフトとは別の使いやすさの基準が要ると主張し、PGP 5.0 の事例研究（認知的な見通しの分析と実験）で確かめる。5 つの性質のうち最初は、安全は多くの場合は副次の目標、という「やる気のない利用者」の性質。
- 使いどころ: 使いやすさと安全の議論の一次。Saltzer の「心理的な受け入れやすさ」（S001）から 24 年後に、実装でその原則が守られているかを調べた例。事例は暗号の電子メールで、現代の認証にそのままは当てはまらない。

### S089 Cormac Herley「So Long, And No Thanks for the Externalities: The Rational Rejection of Security Advice by Users」（NSPW 2009）

> We argue that users' rejection of the security advice they receive is entirely rational from an economic perspective.

> The advice offers to shield them from the direct costs of attacks, but burdens them with far greater indirect costs in the form of effort.

- 媒体・日付: New Security Paradigms Workshop（NSPW）2009、2009 年 9 月 8〜11 日、Oxford（PDF の表示。「Copyright 2010 ACM」）。著者は Microsoft Research（PDF の表示）
- URL: https://www.nspw.org/2009/proceedings/2009/nspw2009-herley.pdf
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 「Copyright 2010 ACM」の表示。引用は短く
- 要旨（本 skill の言葉）: 利用者がセキュリティの助言を無視するのは、怠けのためでなく、経済の観点で合理的だ。助言は攻撃の直接の費用から守るが、努力という間接の費用を負わせる。被害は稀で一度きりだが、助言は全員に毎日の負担を課し、負担の合計が防ぐ害より大きくなりうる。論文は、パスワードの規則・フィッシングサイトの見分け・証明書の警告の 3 領域を検討する。
- 使いどころ: 「利用者に教育で解決させる」へのもう 1 つの批判の一次。Adams と Sasse（S087）が「実装と知識の不足」を原因としたのに対し、費用の分配の観点を足す。論文の中の個別の調査の数字は使わない。
- 備考: 区分の根拠・範囲: 利用者の拒否を合理的とみる論者の主張。本人の原文で逐語を確認。

### S090 OWASP「How to use the OWASP Top 10 as a standard」（Top 10:2021 の頁）

> The OWASP Top 10 is primarily an awareness document. However, this has not stopped organizations from using it as a de facto industry AppSec standard since its inception in 2003.

> If you want to use the OWASP Top 10 as a coding or testing standard, know that it is the bare minimum and just a starting point.

> OWASP discourages any claims of full coverage of the OWASP Top 10, because it's simply untrue.

- 媒体・日付: OWASP Top 10:2021 の頁（頁の脚注は「© Copyright 2021-2025」。2021 版の頁を 2026-11-21 に取得）
- URL: https://top10.owasp.org/2021/A00_2021_How_to_use_the_OWASP_Top_10_as_a_standard/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: Creative Commons Attribution 3.0 Unported（頁の表示）
- 要旨（本 skill の言葉）: Top 10 は本来は意識を高める文書だが、2003 年の登場以来、事実上の標準として使われてきた。標準として使うなら最低限の出発点にすぎず、「危険を書いたもので、検査しやすい問題を書いたものではない」ので、例えば設計の不備（A04）は多くの検査の範囲外になる。検証できる標準が要るなら ASVS を使い、道具が Top 10 を網羅するという主張は事実でない、と述べる。
- 使いどころ: 「Top 10 を満たせば安全」という誤用への、作り手側の一次。標準として使うときの文書の選び方（Top 10 か ASVS か）の相談で使う。表中の用途の区分の細目は引用していない。
- 備考: 区分の根拠・範囲: OWASP 自身の留保。一覧の作り手の自己説明。

### S091 Daniel Miessler「OWASP Top 10 Lists are Art, Not Science」（2017 年 6 月 13 日）

> When vendors submit datasets they're HIGHLY skewed.

> The truth about these projects (and I've been on a few) is that the teams tend to be highly confused about what the goal ultimately is.

- 媒体・日付: 個人のブログ（2017 年 6 月 13 日。OWASP Summit 2017 のデータ収集の討議の後に書いたと本文）
- URL: https://danielmiessler.com/blog/owasp-top-10-lists-are-art-not-science
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 「© 1999 - 2026 Daniel Miessler」の表示。引用は短く
- 要旨（本 skill の言葉）: 事業者が出すデータは、事業の都合・得意な弱点・提出の形がばらばらで強く偏っている。それを少数のボランティアが正規化して一覧にするが、これは科学ではなく、そうと伝えられていない。一覧の目的（リスクの列挙か、開発者の過ちの予防か、CISO の優先順位づけか）をチームが取り違えている。目的が CISO の優先順位づけなら、なぜ侵害のデータを使わないのか、とも問う。
- 使いどころ: Top 10 のデータの偏りへの批判の一次（2017 年時点）。2021・2025 版が方法を変えている点（S095）と対にして、「批判された点が版でどう扱われたか」を書く。批判は 2017 年の版に対するもので、現行の版に当てはまるかは別。
- 備考: 区分の根拠・範囲: OWASP の一覧の作り手の内側にいた人物の批判。本人の記述の逐語を確認したが、主張の正しさは確認していない。

### S092 Larry Smith「Shift-Left Testing」（Dr. Dobb's Journal、2001 年 9 月 1 日）

> Shift-left testing is how I refer to a better way of integrating the quality assurance (QA) and development parts of a software project.

- 媒体・日付: Dr. Dobb's Journal、September 01, 2001、著者 Larry Smith（頁の表示）
- URL: https://web.archive.org/web/20161226050454/http://www.drdobbs.com/shift-left-testing/184404768（元の URL: http://www.drdobbs.com/shift-left-testing/184404768。現行の公開状況は未確認）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「Copyright © 2016 UBM, All rights reserved」の表示（保存時点の頁）。引用は短く
- 要旨（本 skill の言葉）: shift-left testing は、品質保証（QA）と開発を、より低い管理の階層で結びつけて統合する、よりよい進め方を指す著者の言い方。両者を結べば、試験の計画を広げつつ、人手と設備を（場合によっては桁で）減らせると主張する。
- 使いどころ: 2001 年の記事で shift-left testing の語を使った用例（確認できた用例）。初出かどうかと、セキュリティ分野への転用の経緯（誰が・いつ）は未確認（末尾の未検証の表を見る）。批判（責任の転嫁・認知の負荷）の一次は取れていない（末尾の未検証の表を見る）。
- 備考: 区分の根拠・範囲: 保存版の原文と一致。元サイトの現行の頁は未確認
