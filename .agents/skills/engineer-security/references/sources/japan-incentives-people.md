# engineer-security 出典台帳（国内の資料・責任と誘因・人物の言葉）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 国内の資料

### S062 IPA「情報セキュリティ 10 大脅威」

> 「情報セキュリティ10大脅威」は、前年に発生した社会的に影響が大きかったと考えられる情報セキュリティにおける事案から、IPAが脅威候補を選出し、情報セキュリティ分野の研究者、企業の実務担当者などのメンバーからなる「10大脅威選考会」が脅威候補に対して審議・投票を行い、決定したものです。

- 媒体・日付: IPA の頁。取得時点で 2014 年版から 2026 年版までの一覧がある（個別年の頁は取得していない）
- URL: https://www.ipa.go.jp/security/10threats/index.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: IPA のサイト利用規約（siteinfo.html）に、記事・図表は著作権法で保護され特に記載がない限り IPA に帰属、引用や転載では出所を明示、とある。個別の頁の使用条件は読んでいない。短い引用か要旨に留める
- 要旨（本 skill の言葉）: 前年に社会的に影響が大きかった事案から、専門家・実務者の選考会が投票で決めた一覧。つまり、設計の優先順位を決める分析ではなく、事案の影響の大きさに基づく普及啓発の資料（頁の性格づけによる）。順位や内容は年ごとに変わるので、台帳には順位を写さない。
- 使いどころ: 国内の経営層・非技術者への説明の入口として、位置づけを断って紹介する。系の設計判断の根拠にはしない（本 skill の整理）。

### S063 IPA「企業組織向けサイバーセキュリティ 相談・届出窓口一覧」

> IPAでは企業組織向けに、セキュリティインシデントに関する相談や、ウイルス・不正アクセス・脆弱性情報に関する届出を受け付ける窓口を設けております。

> ご相談いただく事案の調査や解析の実施は対応しておりません。

- 媒体・日付: IPA の頁。「公開日：2025年4月1日」「最終更新日：2025年4月15日」
- URL: https://www.ipa.go.jp/security/support/soudan.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: IPA のサイト利用規約（siteinfo.html）に、記事・図表は著作権法で保護され特に記載がない限り IPA に帰属、引用や転載では出所を明示、とある。個別の頁の使用条件は読んでいない。短い引用か要旨に留める
- 要旨（本 skill の言葉）: 組織向けの窓口は、初動の助言・専門業者一覧の紹介・他の相談先の紹介を受け付け、事案の調査や解析は行わない。国家支援型を含む標的型攻撃には専門チームが支援する。連絡の方法はメールで、連絡先に迷ったら「企業組織向けサイバーセキュリティ相談窓口」に連絡する。ウイルス・不正アクセス（ランサムウェアの感染事象・侵入の形跡など）は IPA への届出を依頼している（1990 年・1996 年の通商産業省告示が根拠）。脆弱性関連情報は別の受付（S058）。法的解釈・契約・端末やログの個別調査は承れない。頁は、インシデント対応の基本をまとめた「中小企業のためのセキュリティインシデント対応の手引き」を案内する（本文は未読）。メールアドレス・電話番号は台帳に写さない（頁で確かめる）。
- 使いどころ: 組織が侵害を疑うときの相談先の案内（相談の局面の分け方のうち、疑いや事故の最中）。skill は、窓口の存在と役割を示し、調査・法的判断は引き受けないと断る。

### S064 IPA「情報セキュリティ安心相談窓口」（個人向け）

> 「情報セキュリティ安心相談窓口」は、IPAが国民に向けて開設している、一般的な情報セキュリティ（主にウイルスや不正アクセス）に関する技術的な相談に対してアドバイスを提供する窓口です。

- 媒体・日付: IPA の頁。「最終更新日：2026年10月28日」
- URL: https://www.ipa.go.jp/security/anshin/about.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: IPA のサイト利用規約（siteinfo.html）に、記事・図表は著作権法で保護され特に記載がない限り IPA に帰属、引用や転載では出所を明示、とある。個別の頁の使用条件は読んでいない。短い引用か要旨に留める
- 要旨（本 skill の言葉）: 個人向け。頁の冒頭に「企業/組織の方は別のページから」と案内があり、組織は S063 の窓口。電話・メール・FAX・郵送・チャットボット（選択式）がある。承れない相談として、法的解釈、個別の依頼に基づく端末やログの調査、特定の製品やサービスの良否、他組織への連絡の仲介、犯罪者の検挙・捜査の要望などを挙げる。相談件数の推移の表（2017 年から 2025 年）が載るが、窓口の利用の件数で、攻撃の件数ではないので使わない。
- 使いどころ: 個人利用者に案内する窓口と、組織向けの窓口（S063）の取り違えを防ぐ。

### S065 JPCERT/CC「インシデントの報告のお願い」（報告の窓口と、対応できない依頼）

> JPCERT/CCは、技術的な立場からインシデントによる被害拡大や再発防止のために支援活動を行う組織です。

- 媒体・日付: JPCERT/CC の頁。頁の更新日の表示は確認していない
- URL: https://www.jpcert.or.jp/form/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に表示なし。未確認・短い引用に留める
- 要旨（本 skill の言葉）: インシデントの報告は Web フォームか電子メール（原則として電話は受け付けない）。報告情報は、報告者が特定されない形で四半期レポートや注意喚起に使われる。対応できない依頼として、捜査・取り締まり、法的な対応の代行（違法・有害情報や名誉毀損・プライバシー侵害情報の削除依頼）、個別の製品の利用方法のコンサルティングを挙げる。JPCERT/CC の活動は、個人や組織の利益の保証を目的にしない、と断る。
- 使いどころ: 組織が被害の報告・相談先を選ぶとき（IPA の窓口 S063 との役割の違い）。skill は報告の判断・法的対応を代行しない。

### S067 デジタル庁 DS-200「政府情報システムにおけるセキュリティ・バイ・デザインガイドライン」

> 事後的ではなく、予防的にセキュリティ対策を組み込むこと

> 初期設定値においてセキュリティが担保された状態を実現すること

> 利便性を損なわないように、セキュリティを確保すること

- 媒体・日付: デジタル庁。2024-01-31 の第 2 版（初版は 2022-06-30）。位置づけは Informative（参考とするドキュメント）。第 2 版の改定内容に、CISA のセキュア・バイ・デザイン・セキュア・バイ・デフォルトの原則の反映が含まれる
- URL: https://www.digital.go.jp/resources/standard_guidelines
- URL（原稿）: https://www.digital.go.jp/assets/contents/node/basic_page/field_ref_resources/e2a06143-ed29-4f1d-9c31-0f06fca67afc/7e3e30b9/20240131_resources_standard_guidelines_guidelines_01.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: コピーライトポリシー（最終更新 2026-05-12）に「特記されていない限りデジタル庁に帰属し、権利表記の記載がない限り「公共データ利用規約（第1.0版）」（PDL1.0）が適用」。出典の記載が条件、編集・加工した場合はその旨も記載する
- 要旨（本 skill の言葉）: 政府情報システムの企画から運用まで一貫してセキュリティ対策を実施するための手引き。基本方針は 6 つ（事後でなく予防的に・全ライフサイクルを保護・初期設定で安全・システム特性に応じて過不足なく・リスクの評価と管理・利便性を損なわない）。システム仕様だけでなくサービス仕様や人的ミスに起因する事故も考える。工程は、リスク分析・要件定義・セキュア調達・設計・実装・テスト・運用準備・運用。第 2 版は、システム利用者や開発者・運用者の「人に起因する脅威」を追記した。政府情報システム向けで、民間にそのまま適用する基準ではない。
- 使いどころ: 国内で、設計段階からのセキュリティ（セキュリティ・バイ・デザイン）を説明するときの公的な一次。CISA の Secure by Design（S010・S011・S012）との対応の根拠。
- 備考: 区分の根拠・範囲: 3 つの引用は 2.3「セキュリティ・バイ・デザインの基本方針」の 6 項目のうちの 3 つの見出し。PDF の改行を除いて照合。

### S068 デジタル庁 DS-202「CI/CD パイプラインにおけるセキュリティの留意点に関する技術レポート」

> 攻撃者はその価値に着目し標的にし始めている。

> シークレットを異なるフェーズ間で再利用することは、最小権限の原則から避けるべきである。

> 成果物を要保全情報として電子署名の付与及び検証を行い、全フェーズの完全性と真正性、それらの追跡性を確保する。

- 媒体・日付: デジタル庁。2024-03-29 初版。位置づけは Informative。別添として「CI/CD パイプラインによる Infrastructure as Code 実装例」（2025-06-30 掲載）
- URL: https://www.digital.go.jp/resources/standard_guidelines
- URL（原稿）: https://www.digital.go.jp/assets/contents/node/basic_page/field_ref_resources/e2a06143-ed29-4f1d-9c31-0f06fca67afc/33f31336/20240329_resources_standard_guidelines_guideline_01.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: コピーライトポリシー（最終更新 2026-05-12）に「特記されていない限りデジタル庁に帰属し、権利表記の記載がない限り「公共データ利用規約（第1.0版）」（PDL1.0）が適用」。出典の記載が条件、編集・加工した場合はその旨も記載する
- 要旨（本 skill の言葉）: CI/CD パイプライン自体が攻撃の標的になるという前提で、ローカル作業・ソース管理・ビルド・デリバリの各フェーズの保護を整理する。秘密情報の漏洩対策（リポジトリに記録させない・コミットしてしまったら閲覧できる全員が使えるので早急に回転する）、成果物の電子署名と検証、ビルドの実行範囲の制限、依存物の安全性、権限の分掌（パイプラインの管理者と利用者を分ける）、最小権限、ログの取得。短命のアクセストークンを都度発行する構成で、秘密情報の管理の負担と、漏洩したときの影響範囲を下げられる、と述べる。
- 使いどころ: 「CI/CD の権限と秘密情報」の相談に、国内の公的資料の一次を添える。SLSA（S101・S044・S045）・OWASP の秘密情報（S041）と読み合わせる。
- 備考: 区分の根拠・範囲: PDF の改行を除いて照合。

### S069 デジタル庁 DS-203「政府情報システムにおけるサイバーセキュリティに係るサプライチェーン・リスクの課題整理及びその対策のグッドプラクティス集」

> 政府情報システムに関連する主要なサプライチェーン・リスクとそのセキュリティ対策を説明する。

- 媒体・日付: デジタル庁。PDF の改定履歴は「2025年6月19日 初版決定」。一覧頁は「策定日または最終改定日：2025年6月30日」と表示（2 つの日付が食い違う。原因は未確認）。位置づけは Informative
- URL: https://www.digital.go.jp/resources/standard_guidelines
- URL（原稿）: https://www.digital.go.jp/assets/contents/node/basic_page/field_ref_resources/e2a06143-ed29-4f1d-9c31-0f06fca67afc/a547f9a6/20250630_resources_standard_guidelines_technical_report_01.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: コピーライトポリシー（最終更新 2026-05-12）に「特記されていない限りデジタル庁に帰属し、権利表記の記載がない限り「公共データ利用規約（第1.0版）」（PDL1.0）が適用」。出典の記載が条件、編集・加工した場合はその旨も記載する
- 要旨（本 skill の言葉）: 政府情報システムの関係者が、サプライチェーンに起因するインシデントのリスクを下げるための、主要なリスクと対策の説明。自組織だけでなく、サプライチェーン全体のリスクを考えるための課題整理とグッドプラクティスを示す（一覧頁の説明）。本文の対策の中身は読んでいない。
- 使いどころ: サプライチェーンの相談で、国内の公的な枠組みがあることの案内。内容を使う前に本文を精読する。
- 備考: 区分の根拠・範囲: 概要の 1 文。本文は未精読。

### S070 デジタル庁 標準ガイドライン群のセキュリティ関連の一覧（DS-201・DS-221・DS-222 ほか）

> 予防的なセキュリティ対策だけでなく、発見的な対策の強化が求められている。

- 媒体・日付: デジタル庁の標準ガイドライン群の一覧頁。DS-201（リスク分析、2023-03-31）、DS-210（ゼロトラストアーキテクチャ適用方針、2022-06-30）、DS-212（ゼロトラストにおける属性ベースアクセス制御、2023-03-31）、DS-220（サイバーセキュリティフレームワーク導入、2023-03-31）、DS-221（脆弱性診断導入ガイドライン、2024-02-06）、DS-222（脅威の検知・対応のためのログ取得・分析導入ガイドブック、2026-03-31）の策定日・概要が載る。位置づけはいずれも Informative
- URL: https://www.digital.go.jp/resources/standard_guidelines
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: コピーライトポリシー（最終更新 2026-05-12）に「特記されていない限りデジタル庁に帰属し、権利表記の記載がない限り「公共データ利用規約（第1.0版）」（PDL1.0）が適用」。出典の記載が条件、編集・加工した場合はその旨も記載する
- 要旨（本 skill の言葉）: DS-201 は、ベースラインと事業被害を組み合わせたリスク分析の手順（DS-200 の事例）。DS-221 は、脆弱性診断を選び調達するための基準と指針。DS-222 は、サイバー攻撃と内部不正の検知と対応のためのログ分析のポイント。DS-210・DS-212 は、境界型だけでは防ぎきれないという前提でのゼロトラストの適用方針と、属性ベースのアクセス制御。民間の相談者が自分の系にそのまま当てはめる基準ではない（政府情報システム向け）。
- 使いどころ: 国内の公的な文書の目次として、診断の調達・ログの分析・ゼロトラストの個別の相談に案内する。本文は取得して確かめてから使う。
- 備考: 区分の根拠・範囲: 引用は DS-222 の概要。一覧頁の記述であり、各 PDF の本文は未取得。

## 責任と誘因（経済の観点）

### S071 Ross Anderson『Security Engineering』第 3 版 第 8 章「Economics」

> if the people who guard a system are not the people who suffer when it fails, then you can expect trouble.

- 媒体・日付: 『Security Engineering - A Guide to Building Dependable Distributed Systems』Third Edition、Wiley、2020（巻頭の表示 Copyright © 2020 by Ross Anderson, Published by John Wiley & Sons。ISBN 978-1-119-64278-7。序文の末は 2020 年 11 月、ケンブリッジ）。著者の頁の章 PDF。第 8 章
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/SEv3-ch08.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 巻頭に「No part of this publication may be reproduced ... without ... permission」の類の留保。短い引用に留める
- 要旨（本 skill の言葉）: 2000 年ごろから、セキュリティの失敗は、技術の誤りよりも、動機の誤りによることが多いと分かってきた。守る人が失敗の損害を負わないなら問題が起きる。仕組みが責任を移すために設計されることもあり、さらに悪くなる。
- 使いどころ: 誰が費用を負い、誰が損害を負うかを、設計の論点にする

### S072 Ross Anderson「Why Information Security is Hard - An Economic Perspective」（2001 年ごろ）

> In this note, I put forward a contrary view: information insecurity is at least as much due to perverse incentives.

> In general, where the party who is in a position to protect a system is not the party who would suffer the results of security failure, then problems may be expected.

- 媒体・日付: Ross Anderson（ケンブリッジ大学計算機研究所）。PDF の作成日は 2001 年 10 月（PDF のメタデータの表示）。文中の参照に 2001 年の文書がある。発表の場（会議名）は頁から確かめていない（末尾の未検証の表を見る）
- URL: https://www.cl.cam.ac.uk/archive/rja14/Papers/econ.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める
- 要旨（本 skill の言葉）: 情報セキュリティの不全は、技術の不足と同じ程度に、歪んだ動機で説明できる。外部性・情報の非対称・モラルハザード・逆選択・責任の転嫁・共有地の悲劇などの経済の言葉で説明できる例を並べる。例の技術（Windows 2000 や当時の評価制度）は 2001 年の時点のもの。
- 使いどころ: 動機と責任の分布を見る論点。「誰が費用を払い、誰がリスクを負うか」を問う根拠の一次。Secure by Design（S010）の「責任を作り手へ」の背景として使う。事例は時点情報として扱う。

## 人物の言葉の照合（Schneier ほか）

### S075 Schneier「The Process of Security」（Information Security、2000 年 4 月）と Crypto-Gram 2000 年 5 月 15 日号

> Security is a process, not a product.

> Products provide some protection, but the only way to effectively do business in an insecure world is to put processes in place that recognize the inherent insecurity in the products.

- 媒体・日付: Information Security 誌のコラム、2000 年 4 月（頁の表示）。schneier.com の essays の頁。同じ文は Crypto-Gram 2000 年 5 月 15 日号（頁の表示。当時 Counterpane Internet Security の創業者・CTO）にもある。この文の前後は「欠陥は避けられない」「次の製品・更新・パッチに期待する人が多い」という文脈
- URL: https://www.schneier.com/essays/archives/2000/04/the_process_of_secur.html
- URL: https://www.schneier.com/crypto-gram/archives/2000/0515.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める。頁のコメント欄に Creative Commons の記述がある頁もあるが、コメントの利用許諾で、本文ではない
- 要旨（本 skill の言葉）: 製品が一定の保護を与えるとしても、安全でない世界で事業を行うには、製品の不完全さを前提にした手順を置く。次の製品・更新・パッチなら今度は安全だ、という期待に頼らない。
- 使いどころ: 「安全は製品でなく過程」の出どころ（孫引きの名言を、本人の文で置き換える）。孫引きで流通する言葉の一次確認。本 skill で使うなら、前後の文脈（製品への盲信への批判）を添える。ここから「製品を買うことは無意味」と読めるわけではない。
- 備考: 区分の根拠・範囲: この文言が、2000 年 4 月のコラムと 2000 年 5 月 15 日号に載っていることを確かめた。これが初出かどうかは確かめていない。Crypto-Gram の 4 月号では同じ語を確認できなかった。

### S076 Bruce Schneier Crypto-Gram 1998 年 10 月 15 日「Memo to the Amateur Cipher Designer」

> Anyone, from the most clueless amateur to the best cryptographer, can create an algorithm that he himself can't break.

> What is hard is creating an algorithm that no one else can break, even after years of analysis.

- 媒体・日付: Crypto-Gram、1998 年 10 月 15 日号（頁の表示。Copyright (c) 1998 by Bruce Schneier）
- URL: https://www.schneier.com/crypto-gram/archives/1998/1015.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 号の冒頭に「Copyright (c) 1998 by Bruce Schneier」。利用許諾の詳細は未確認。短い引用に留める
- 要旨（本 skill の言葉）: 自分で破れない暗号を作るのは、誰でもできて難しくない。難しいのは、他の誰にも何年もの分析の後でも破られないものを作ることで、それを示せる方法は、最善の暗号研究者による長年の分析しかない。
- 使いどころ: 自作の暗号・独自の認証方式を作らず、検証された仕組みを使う理由

### S077 Bruce Schneier「"Schneier's Law"」（ブログ、2011 年 4 月 15 日）

> In 2004, Cory Doctorow called this Schneier's law

> Anyone can invent a security system that he himself cannot break.

> It's not that people believe they can create an unbreakable cipher; it's that people create a cipher that they themselves can't break, and then use that as evidence they've created an unbreakable cipher.

- 媒体・日付: Schneier on Security のブログ、2011 年 4 月 15 日（頁の表示「Posted on April 15, 2011」）
- URL: https://www.schneier.com/blog/archives/2011/04/schneiers_law.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める。頁のコメント欄に Creative Commons の記述がある頁もあるが、コメントの利用許諾で、本文ではない
- 要旨（本 skill の言葉）: 名前は Schneier が自分でつけたのでなく、2004 年に Cory Doctorow が「Schneier's Law」と呼んだ、と Schneier が書く。内容は S076 の 1998 年の文を言い直したもので、Schneier 自身が「考え方は自分より古い」と述べる（その先行の引用は、この頁を通した孫引きで、取得した範囲では確かめていない）。重点は、自分が破れないことを、破れない証拠にしてしまう誤り。
- 使いどころ: 「Schneier's law」の出どころと、Schneier 自身の語。名前の由来は Doctorow（本人の説明による）
- 備考: 区分の根拠・範囲: Schneier 本人の文だけを引いた。この頁には、Doctorow・Kahn・Babbage の文が載るが、Schneier が引く孫引きなので、引用に使わない。

### S078 Bruce Schneier「Beyond Security Theater」（New Internationalist、2009 年 11 月）

> Security theater refers to security measures that make people feel more secure without doing anything to actually improve their security.

- 媒体・日付: New Internationalist、2009 年 11 月（頁の表示）
- URL: https://www.schneier.com/essays/archives/2009/11/beyond_security_thea.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 未確認。短い引用に留める。頁のコメント欄に Creative Commons の記述がある頁もあるが、コメントの利用許諾で、本文ではない
- 要旨（本 skill の言葉）: security theater は、安心感を与えるだけで、実際の安全を高めない保安策。本記事の例は物理の保安で、アプリのセキュリティへ広げるのは本 skill の解釈になる。
- 使いどころ: 「見せるための対策」と「効く対策」を分ける言い方。物理の保安の文脈と明記する
- 備考: 区分の根拠・範囲: 対テロの文脈の記事。この語の初出ではなく、この記事での定義。初出は確かめていない。
