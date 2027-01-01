# engineer-security 出典台帳（脆弱性の開示・プライバシー）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 脆弱性の扱いと開示

### S053 CERT/CC・SEI「The CERT Guide to Coordinated Vulnerability Disclosure」（CMU/SEI-2017-SR-022、2017 年 8 月）

> The CERT Coordination Center has been coordinating the disclosure of software vulnerabilities since its inception in 1988.

> As with so many questions that arise in the CVD process, there is no single right answer.

- 媒体・日付: SEI の特別報告書 CMU/SEI-2017-SR-022、August 2017（表紙）。著者は Householder・Wassermann・Manion・King
- URL: https://www.sei.cmu.edu/documents/1945/2017_003_001_503340.pdf（解説の頁は https://www.sei.cmu.edu/library/the-cert-guide-to-coordinated-vulnerability-disclosure/）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「Copyright 2017 Carnegie Mellon University. All Rights Reserved」。「Distribution Statement A: Approved for Public Release」。引用は短く
- 要旨（本 skill の言葉）: CERT/CC は 1988 年の発足以来、脆弱性の報告の開示を調整してきた。協調的な開示は、発見者から情報を集め、関係者間で共有を調整し、存在と緩和策を公に伝える工程。公開の時期（45 日か 90 日か 217 日か）には単一の正解がなく、会議の日程など多くの要因が絡む。完全な開示（脆弱性の全情報を公開する型）の利益と、その型の選び方も整理する。
- 使いどころ: 制度の経緯の一次（CERT 側）。個別の脆弱性は扱わない。Morris のワームから CERT/CC が生まれた因果は、取得した資料では確認できていない。
- 備考: 区分の根拠・範囲: CERT/CC 自身の自己説明。

### S054 Bruce Schneier「Full Disclosure」（Crypto-Gram、2001 年 11 月 15 日）

> Microsoft is leading the charge to restrict the free flow of computer security vulnerabilities.

> This is the classic "bug secrecy vs. full disclosure" debate.

- 媒体・日付: Crypto-Gram 2001 年 11 月 15 日号（頁の表示。当時 Counterpane Internet Security の創業者・CTO）
- URL: https://www.schneier.com/crypto-gram/archives/2001/1115.html
- 取得日: 2026-11-21
- 検証区分: C
- ライセンス: 「Copyright (c) 2001 by Counterpane Internet Security, Inc」の表示。引用は短く
- 要旨（本 skill の言葉）: 公開（full disclosure）と非公開（bug secrecy）の議論は古典的な論争で、Microsoft の担当者は、詳細を公開しないよう求める連合の構想を示した。著者は「Window of Exposure」の語で、脆弱性が見つかり、広まり、道具が書かれ、修正が出るまでの危険の推移を整理する。
- 使いどころ: 2001 年の時点の議論の対立軸の一次（論者の側）。協調的な開示の制度が、公開と非公開の中間として定着した背景。個別の脆弱性・道具の詳細は引用しない。
- 備考: 区分の根拠・範囲: 論争の当事者である論者の主張。Microsoft の Culp が書いた、公開を「情報の無秩序」と呼ぶ文章への応答。

### S055 Chris Evans・Ben Hawkes ほか「Feedback and data-driven updates to Google's disclosure policy」（Project Zero ブログ、2015 年 2 月 13 日）

> Disclosure deadlines have long been an industry standard practice.

> Deadlines appear to be working to improve patch times and end user security -- especially when enforced consistently.

- 媒体・日付: Project Zero のブログ、2015-Feb-13（頁の表示）。Google の組織の自己説明
- URL: https://projectzero.google/2015/02/feedback-and-data-driven-updates-to.html（元の URL は googleprojectzero.blogspot.com。取得時に転送された）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（著作権は各権利者。引用は短く）
- 要旨（本 skill の言葉）: 期限つきの開示は業界の標準的な慣行で、修正を早めて利用者の安全を高める。CERT の 45 日の方針などに言及し、Project Zero は 90 日の期限を適用し、Google 全体にも広げる。攻撃側の脆弱性研究への投資が守る側より大きいため、影響の大きい対象の脆弱性は先進的な攻撃者に既に知られていることが多い、とも書く。
- 使いどころ: 開示の期限の議論の、実践する側の一次。現行の方針の頁には、期限を 90 日から段階的に短くする計画（2027 年・2028 年の日付）が書かれている（時点情報。skill に数値を出さない）。
- 備考: 区分の根拠・範囲: Google の自己説明。データは同組織の自称で、第三者の検証ではない。

### S056 RFC 9116「A File Format to Aid in Security Vulnerability Disclosure」（2022 年 4 月）

> When security vulnerabilities are discovered by researchers, proper reporting channels are often lacking.

- 媒体・日付: IETF の RFC 9116（Category: Informational、April 2022。著者 E. Foudil・Y. Shafranovich）
- URL: https://www.rfc-editor.org/rfc/rfc9116.txt（情報頁は https://www.rfc-editor.org/info/rfc9116/）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「Copyright (c) 2022 IETF Trust and the persons identified as the document authors」の表示。引用は短く
- 要旨（本 skill の言葉）: 研究者が脆弱性を見つけても、報告の窓口が分からないことが多い。そこで、組織が脆弱性の開示の実践を記述する機械で読める形式（security.txt）を定める。標準化過程の文書ではなく、情報として公開されたもの。
- 使いどころ: 開示の制度が、報告の窓口の記述という運用の形に落ちた例。形式の詳細（フィールド・置き場所）は RFC の本文で確かめる。

### S057 IPA「情報セキュリティ早期警戒パートナーシップ」（英語頁）

> In July 2004, the notice from the Ministry of Economy, Trade and Industry on "Standards for Handling Software Vulnerability Information and Others" was issued to ensure appropriate handling of vulnerability-related information when a vulnerability is reported

- 媒体・日付: IPA（情報処理推進機構）の英語頁（「© 2026 Innovation Platform Agency, Japan (IPA)」の表示）。2004 年 7 月の経済産業省の告示を根拠に、ガイドラインで関係者の推奨行動を定めたと書く
- URL: https://www.ipa.go.jp/en/security/vulnerabilities/partnership.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「© 2026 IPA」の表示。引用は短く
- 要旨（本 skill の言葉）: 国内では、2004 年 7 月の経産省の告示（ソフトウェアの脆弱性情報の取扱いの基準）を受けて、早期警戒パートナーシップのガイドラインが作られた。IPA が届出の受付機関、JPCERT/CC が調整機関を務める。
- 使いどころ: 国内の協調的な開示の制度の起点の一次。国内の資料は薄い（この項目は IPA の英語頁 1 件のみ）。届出の手順・要件は S058・S059。
- 備考: 区分の根拠・範囲: 国内の制度の自己説明。英語頁。日本語の正規の頁は未取得。

### S058 IPA「脆弱性関連情報の届出受付」

> 脆弱性関連情報の適切な流通および対策の促進を図り、インターネット利用者に対する被害を予防することを目的として、2004年7月8日から 経済産業省の告示 に基づき策定された 情報セキュリティ早期警戒パートナーシップガイドライン(PDF:1.2MB) に則り運用しています。

- 媒体・日付: IPA の頁。頁の更新日の表示は確認していない。頁は、ガイドライン「2026 年版」と、告示（平成 29 年経済産業省告示第 19 号、最終改正令和 6 年経済産業省告示第 93 号）を案内する
- URL: https://www.ipa.go.jp/security/todokede/vuln/uketsuke.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: IPA のサイト利用規約（siteinfo.html）に、記事・図表は著作権法で保護され特に記載がない限り IPA に帰属、引用や転載では出所を明示、とある。個別の頁の使用条件は読んでいない。短い引用か要旨に留める
- 要旨（本 skill の言葉）: 国内の脆弱性の届出の頁。IPA が受付に関わり、JPCERT/CC が調整に関わる（経済産業省の告示による指定）。届出の種類で調整の分担が異なる。制度の頁で確かめる。対象は、国内で使われるソフトウェア製品の脆弱性と、主に国内からのアクセスが想定されるウェブサイトの固有のシステムの脆弱性。IPA が行わないこととして、発見者への秘匿の強制、製品開発者への対策の強制、運営者への修正の強制を挙げ、期待どおりの対応は保証できないと断る。届出はウェブフォームか電子メール。発見者と運営者の調整が難航したときも IPA に連絡できる。
- 使いどころ: 自分の系の脆弱性を外部から知らされたとき、あるいは他社の製品の脆弱性に気づいたときの国内の経路の説明。個別の脆弱性の内容には触れない。
- 備考: 区分の根拠・範囲: 引用の「経済産業省の告示」「情報セキュリティ早期警戒パートナーシップガイドライン」は原文でリンク。リンク記号を除き、空白の入り方を原文に合わせた。

### S059 JPCERT/CC「脆弱性情報ハンドリングとは？」

> 脆弱性情報ハンドリングとは、公表前の脆弱性関連情報を必要に応じて公開することで、脆弱性情報の悪用、または障害を引き起こす危険性を最小限に食い止めるためのプロセスです。

- 媒体・日付: JPCERT/CC の頁。「最終更新: 2026-10-01」。同じ頁にガイドラインの版の一覧（2014 年版から 2026 年版）。2026 年版の公開日は 2026-10-01
- URL: https://www.jpcert.or.jp/vh/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に表示なし。未確認・短い引用に留める
- 要旨（本 skill の言葉）: 公表前の脆弱性関連情報を、製品開発者に連絡して対応（パッチ・回避策）を依頼し、海外の関係機関とも連携して公表日を調整する枠組み。JPCERT/CC の頁。届出の受付は IPA、周知は脆弱性対策情報ポータル JVN。届出の種類で調整の分担が異なる。制度の頁で確かめる。協調的な開示（coordinated disclosure）の国内の制度の一次。個別の脆弱性は書かない。
- 使いどころ: 脆弱性の受け付け窓口（セキュリティポリシーの連絡先）を置くとき、国内の調整の枠組みへ案内する。

## プライバシーの設計面

### S060 NIST「Privacy Framework: A Tool for Improving Privacy through Enterprise Risk Management, Version 1.0」

> to enable better privacy engineering practices that support privacy by design concepts and help organizations protect individuals' privacy

> Deriving benefits from data while simultaneously managing risks to individuals' privacy is not well-suited to one-size-fits-all solutions.

- 媒体・日付: NIST CSWP（Cybersecurity White Paper）、2020-01-16（Version 1.0）。DOI: 10.6028/NIST.CSWP.01162020
- URL: https://nvlpubs.nist.gov/nistpubs/CSWP/NIST.CSWP.01162020.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 文書に「法的な効力を持たず、公衆を拘束しない」旨の表示。再利用条件は未確認・短い引用に留める
- 要旨（本 skill の言葉）: 自発的に使う、リスクと成果に基づく枠組み。プライバシーのリスクを、システム・製品・サービスの運用におけるデータの処理（収集から廃棄までの全期間）の結果として、個人が経験しうる問題（尊厳に関わる影響から、差別・経済的損失・身体的な害まで）として考える。サイバーセキュリティのリスクの管理だけではプライバシーのリスクを管理するのに十分でなく、サイバーセキュリティの事案と無関係に生じるプライバシーのリスクがある、と述べる。構造は、コア（機能・分類・小分類）・プロファイル・実装の水準の 3 つ。法令の判断ではなく、設計と組織の管理の言葉で書かれている。
- 使いどころ: 収集の最小化・保存・アクセス制御・削除を、セキュリティの侵害とは別の軸のリスクとして整理する。法令（個人情報保護法・GDPR など）への適合の判断はしない。
- 備考: 区分の根拠・範囲: 1 つ目の引用は文の途中から。原文の ’ は直線形に揃えた。空白と、強調記号・リンク記号・商標記号を除いて比較して一致した引用がある（タグや記号が入る位置の空白の差）。

### S061 NIST Privacy Framework の頁（1.1 の策定状況）

> The NIST Privacy Framework (PF) is a voluntary tool developed in collaboration with stakeholders intended to help organizations identify and manage privacy risk to build innovative products and services while protecting individuals' privacy.

- 媒体・日付: nist.gov の頁。取得時点で「PF 1.1 IPD（Initial Public Draft）」の案内が前面にあり、1.0 のコアを 1.1 のコアへ対応づける表（Mapping）、1.1 の新しいカテゴリー・小分類の情報、Data Governance and Management Profile へのリンクがある。1.1 の最終版の公開は確認していない
- URL: https://www.nist.gov/privacy-framework
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認・短い引用に留める
- 要旨（本 skill の言葉）: 版は 1.0（2020）が確定版で、1.1 は草案が公開されている。
- 使いどころ: 版の断り書き。「最新版」を記憶で決めない。
- 備考: 区分の根拠・範囲: 時点の情報。1.1 は草案段階。
