# engineer-infrastructure 出典台帳（失敗の型・国内の資料・未検証）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 失敗の型（公開された事後検証。各社の自称）

### S120 AWS「Summary of the Amazon S3 Service Disruption in the Northern Virginia (US-EAST-1) Region」

> Unfortunately, one of the inputs to the command was entered incorrectly and a larger set of servers was removed than intended.

> in this instance, the tool used allowed too much capacity to be removed too quickly.

> we were unable to update the individual services' status on the AWS Service Health Dashboard (SHD) because of a dependency the SHD administration console has on Amazon S3.

- 媒体・日付: aws.amazon.com/message。2017 年 2 月 28 日の事象の要約（頁に公開日の表示は無い）
- URL: https://aws.amazon.com/message/41926/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© 2026, Amazon Web Services, Inc」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 手順書どおりの容量を減らす操作で、入力の誤りにより想定より多くのサーバーを外した。道具が多すぎる量を速すぎる速さで外せたことを認め、減らす速さを落とし、最低限の容量を割らない安全装置を足したと書く。障害の間、状態の公開の頁の管理画面が S3 に依存していたため、更新できなかった。 使いどころ（本 skill の整理）: 失敗の型「運用の道具に安全の下限が無い（人の入力ひとつで一括に効く）」と「障害を知らせる仕組みが、壊れた物に依存している」の根拠。個別の事故の内容は自称で、制作例の題材にはしない。 区分の根拠・範囲: 会社の自称。

### S121 John Graham-Cumming（Cloudflare）「Details of the Cloudflare outage on July 2, 2019」

> The SOP for a rule change specifically allows it to be pushed globally.

> But, by design, the WAF doesn't use this process because of the need to respond rapidly to threats.

- 媒体・日付: Cloudflare blog、2019 年 7 月 12 日公開（頁のメタデータ）。事象は 2019 年 7 月 2 日
- URL: https://blog.cloudflare.com/details-of-the-cloudflare-outage-on-july-2-2019/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© 2026 Cloudflare, Inc」の表示のみ。引用は短く。 要旨（本 skill の言葉）: ソフトウェアのリリースは、社内の拠点→少数の顧客→多数→全体と段階を踏むが、WAF の規則の変更は脅威に素早く対応するため、手順書の上で全体へ一度に出せることになっていた。その変更に入っていた正規表現が CPU を使い尽くし、世界中で処理が止まった（会社の説明）。 使いどころ（本 skill の整理）: 失敗の型「速さのために段階公開を迂回できる経路（設定・規則の変更）があり、そこから全体に一括で効く」の根拠。脆弱性・攻撃への対処の中身は security の持ち分で扱わない。 区分の根拠・範囲: 会社の自称。

### S122 Santosh Janardhan（Meta）「More details about the October 4 outage」

> Our systems are designed to audit commands like these to prevent mistakes like this, but a bug in that audit tool prevented it from properly stopping the command.

> the total loss of DNS broke many of the internal tools we'd normally use to investigate and resolve outages like this.

- 媒体・日付: Engineering at Meta、2021 年 10 月 5 日公開（頁のメタデータ）。事象は 2021 年 10 月 4 日
- URL: https://engineering.fb.com/2021/10/05/networking-traffic/outage-details/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© 2026 Meta」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 基幹網の容量を調べる定例の保守の命令が、意図せず基幹網の接続をすべて落とした。命令を止めるはずの監査の道具に不具合があった。DNS が失われたことで、ふだん障害の調査と復旧に使う社内の道具の多くも使えなくなり、通常の経路も帯域外の経路も落ちたので、人がデータセンターに出向いた（会社の説明）。 使いどころ（本 skill の整理）: 失敗の型「復旧の道具が、壊れた物に依存している（依存の循環）」と「安全装置そのものの故障」。S120 の状態の公開の頁の依存と並べて、型として示す。 区分の根拠・範囲: 会社の自称。

### S123 Google Cloud「Multiple GCP products are experiencing Service issues」の Incident Report（2025 年 6 月 12 日の事象）

> The issue with this change was that it did not have appropriate error handling nor was it feature flag protected.

> Given the global nature of quota management, this metadata was replicated globally within seconds.

> Service Control did not have the appropriate randomized exponential backoff implemented to avoid this.

- 媒体・日付: Google Cloud Service Health の事象の頁の Incident Report。事象は 2025 年 6 月 12 日（頁の表示）。報告の公開日は頁から確定していない
- URL: https://status.cloud.google.com/incidents/ow5i3PPK96RduMcb1SsW
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 表示を確認していない（著作権は Google。引用は短く）。 要旨（本 skill の言葉）: 新しい機能のコードは地域ごとに順に出したが、失敗する経路は特定の方針の変更が入るまで通らず、段階公開の間に試されなかった。その変更は機能のフラグで守られておらず、方針のデータは全世界へ数秒で複製されたので、全地域で同時に落ちた。復旧の際、大きな地域では再起動したタスクが依存先へ一斉に押し寄せ、ランダムな指数的待機が無かったので、復旧が長引いた。報告は、全世界へ複製するデータも段階的に広げて確かめること、重要な変更を既定で無効のフラグで守ることを再発防止に挙げる。 使いどころ（本 skill の整理）: 失敗の型「コードは段階公開しても、設定・データが全体へ一括で広がる」と「復旧時の一斉の再試行」。段階公開は、コードだけでなく設定とデータにも要ることの根拠。 区分の根拠・範囲: 会社の自称。


## 国内の資料（IPA・デジタル庁）

### S125 IPA「情報システム基盤の復旧に関する対策の調査 報告書」（2012）

> 事業継続に最も影響の大きいシステムの目標復旧時間（RTO）、目標復旧レベル（RLO）、目標復旧時点（RPO）を策定している企業は 2 割程度にとどまっており

- 媒体・日付: IPA 技術本部ソフトウェア・エンジニアリング・センター、2012 年 7 月（PDF の表紙）
- URL: https://www.ipa.go.jp/files/000004636.pdf → https://www.ipa.go.jp/archive/files/000004636.pdf へリダイレクト
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 未確認・短い引用に留める。 要旨（本 skill の言葉）: 東日本大震災の前後の企業の復旧対策を調べた報告書。調査の時点では、最も重要なシステムについて RTO・RLO・RPO を決めている企業は 2 割程度だった。報告書は経済産業省の「IT サービス継続ガイドライン」を引いて復旧目標の設定を説明するが、そのガイドラインの原文はこの台帳の調査で確かめていない（孫引きになるので定義の出典にしない。定義は S090 を使う）。2012 年の調査で、現在の割合ではない。 使いどころ（本 skill の整理）: 国内でも復旧目標が決まっていないことが多い、という前提の材料（時点を断る）。RLO（目標復旧レベル）という国内で使われる語の紹介。 区分の根拠・範囲: 引用は文の途中まで。

### S126 IPA「情報処理システム高信頼化教訓活用ガイドブック（ITサービス編）」

> システム障害の情報は、サイバー攻撃に代表されるセキュリティ事故の情報に比べて、世の中で共有されているとは言い難い

- 媒体・日付: IPA、PDF に「© Information-Technology Promotion Agency, Japan. 2016 All Rights Reserved.」。紹介頁（アーカイブ）は、重要インフラ分野のシステム障害への対策の事業を 2013〜2019 年度に実施したと書く
- URL: https://www.ipa.go.jp/files/000051041.pdf → https://www.ipa.go.jp/archive/files/000051041.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: All Rights Reserved の表示。短い引用に留める。 要旨（本 skill の言葉）: システム障害の情報は、障害を起こした事業者の不名誉と受け取られ、組織の中ですら共有されないことがある。IPA は障害事例から教訓を作って共有する教訓集と、自社で教訓を作る・使うためのガイドブックを公開した。他社の障害を「対岸の火事」でなく「他山の石」にする、という趣旨。 使いどころ（本 skill の整理）: 国内で事後検証を社内外に共有する文化が薄い、という前提と、共有の様式の材料。 区分の根拠・範囲: 引用の直後に脚注番号が入るため、そこで切った。

### S127 デジタル庁 DS-310「政府情報システムにおけるクラウドサービスの適切な利用に係る基本方針」（監視対象の見直し）

> 従来のオンプレミス環境では、サーバーやネットワークなどのインフラの状態を監視することが重要視されていたが、クラウド環境では、インフラの監視よりも、アプリケーションやサービスが正常に動作しているかを監視することが重要になる。

- 媒体・日付: デジタル庁、標準ガイドライン附属文書。策定日または最終改定日 2025-05-27（本文 PDF は 2025-06-19 更新）。位置づけ Normative
- URL: https://www.digital.go.jp/resources/standard_guidelines（一覧頁）
- URL（原稿）: https://www.digital.go.jp/assets/contents/node/basic_page/field_ref_resources/e2a06143-ed29-4f1d-9c31-0f06fca67afc/a612d406/20250619_resources_standard_guidelines_guideline_08.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: デジタル庁の著作権ポリシー頁に「特記されていない限りデジタル庁に帰属し、権利表記の記載がない限り「公共データ利用規約（第1.0版）」（PDL1.0）が適用」。出典の記載が条件。 要旨（本 skill の言葉）: 3.7「システム運用について」の 11 項目の一つ。クラウドでは、基盤の監視よりも、アプリとサービスが正常に動いているかの監視を重く見る。同じ節は、月次の運用報告書をダッシュボードでの確認に置き換えることも求める。用語の節は「定量的計測」を、監視・可観測性・可視化の 3 つで監視業務をサービスの改善へ高める考え方と定義する。政府情報システム向けの文書。 使いどころ（本 skill の整理）: S012・S011 の「症状で見る」と同じ方向を、国内の公的な文書で示すとき。

### S128 デジタル庁 DS-310（運用作業の自動化と費用の確認）

> 人手に頼っていた運用作業を自動化し、運用コストの削減とヒューマンエラーの防止を図る必要がある

> 無駄なコストが発生していないか、利用料金を定期的に確認するようにする必要がある。

- 媒体・日付: デジタル庁、標準ガイドライン附属文書 DS-310。策定日または最終改定日 2025-05-27（本文 PDF は 2025-06-19 更新）。位置づけ Normative。3.7 の 5) と 1)（S127 と同じ文書）
- URL: https://www.digital.go.jp/resources/standard_guidelines（一覧頁）
- URL（原稿）: https://www.digital.go.jp/assets/contents/node/basic_page/field_ref_resources/e2a06143-ed29-4f1d-9c31-0f06fca67afc/a612d406/20250619_resources_standard_guidelines_guideline_08.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: PDL1.0。 要旨（本 skill の言葉）: バックアップ・状態監視・警報の初期対応などは自動化し、自動でできる単純作業を人件費で行わない。利用料は定期的に確認し、使っていない資源の課金を止め、ピークに合わせた大きな資源を平常時に使わない（自動の増減を使う）。IaC で環境の変更を手作業から外す。運用作業は定期的に見直して手作業を減らす。 使いどころ（本 skill の整理）: 国内の公的な文書での、運用の自動化と費用の運用（S072〜S075 の FinOps と同じ方向）の根拠。 区分の根拠・範囲: 1 つ目の引用は文の途中まで。

### S129 Matthew Skelton・Manuel Pais『Team Topologies』第 2 版（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: IT Revolution（出版社）の書籍の頁。Matthew Skelton・Manuel Pais 著。出版社頁の表示で Publication Date September 23, 2025（第 2 版の刊行日 2025-09-23）。ISBN は Paperback が 9781966280002、eBook が 9781966280019
- URL: https://itrevolution.com/product/team-topologies-second-edition/
- 取得日: 2026-11-21
- 検証区分: R
- 備考: 書籍の本文は読んでいない。書誌（刊行日・版・ISBN）にだけ使う。出版社頁の原稿（HTML）を取得し、タグ除去と空白の正規化のうえで、「Publication Date September 23, 2025」「Paperback ISBN 9781966280002」「eBook ISBN 9781966280019」「2nd Edition」の表示を部分一致で照合した（2026-11-21）。https://itrevolution.com/product/team-topologies/ も同じ第 2 版の内容を返し、初版の刊行日は確かめられなかった。 区分の根拠・範囲: 書誌のみ。

## 未検証・調査の限界

未検証（U）の項目は番号を振らず、事実・引用として使わない。次の表は、確かめられなかったもの・取得できなかったものと、skill での扱いである。

| 対象 | 状況 | 扱い |
|------|------|------|
| Werner Vogels「Everything fails all the time」の逐語 | 本人のブログ（S106）には無い。2021 年の CACM の対談・2008 年の報道で使われた旨が検索で見えたが、頁は 403 で、検索結果の要約は原稿にならない | 使わない。S106 の 2016 年の文を使う |
| 『Site Reliability Engineering』第 2 版の刊行年・ISBN・本文 | 書籍の頁（S112）に「completely rewritten edition」と編者だけが出ている | 第 2 版の文言は引かない。SRE 書籍の項目は初版の文言と明記する |
| SRE 書籍の章頭の題辞（Carraway・Geisser・Sandler・Oshineye など）と「Hope is not a strategy.」 | 題辞は章の著者の言葉ではない。「Hope is not a strategy.」は、序章の題辞が「Traditional SRE saying」、第 3 章が「Google SRE's unofficial motto」と書く（照合済み）が、言い出した人は不明 | 引かない。章の著者・特定の人の言葉として流通する場合も原文扱いしない |
| 「3 本柱（three pillars）」の命名者・初出 | Bourgon の 2017 年の記事（S029）に pillar の語は 0 件。誰が最初に言ったかは未確認。Sridharan の記事（S030）が触れる Twitter の可観測性チームの「four pillars」の元記事、Sigelman の KubeCon 2018 の講演「Three Pillars, Zero Answers」の資料も未取得（検索の要約のみ） | 命名者・初出を書かない |
| Etsy Code as Craft の Allspaw の記事の公式頁 | 403。S048・S049 は Internet Archive の保存版で照合した | 公式頁が取れたら URL（原稿）を見直す |
| how.complexsystems.fail の運営者 | 頁から確かめられなかった | HTML 版の文言は引かない（S045・S046） |
| Sidney Dekker 本人の文と『Just Culture』の版・刊行年 | Routledge の頁と思われる URL は 404。本人のサイトは書名と事業の紹介だけ。S051・S117 の記事が引く Dekker の文は孫引き | 書誌は S052 だけ。Dekker の文は引かない |
| Cindy Sridharan『Distributed Systems Observability』（O'Reilly） | 書籍は取得していない | S030 のブログ記事だけを使う |
| DORA の各年の報告書（2014〜2025）の本文と水準の帯 | 未取得。S096 は DORA 自身による経緯の説明 | 年ごとの変化は「DORA の頁によれば」と書く。水準の帯（elite など）の数値は使わない |
| DORA の指標の年についての Wikipedia の記述 | Wikipedia「DevOps」は、2016 年の State of DevOps の報告書で指標が公表され、最初の報告書は 2012 年（Puppet Labs）と書く（同頁に一次資料の要求の注あり）。dora.dev の記述と合わない | 使わない。年表には dora.dev の記述（S096）だけを使う |
| Brendan Gregg の ACM Queue の記事「Thinking Methodically about Performance」（2012） | 本人の頁の更新欄の記述のみ。ACM の頁は未取得 | 書誌は「本人の頁によれば」と書く（S019） |
| Kief Morris の O'Reilly の書籍頁と「Configuration drift」の記事（2012 年頃とされる） | 書籍頁は 403（版の表示は S080 の抜粋 PDF と S082 の本人の頁で代えた）。kief.com の記事の URL は 404。DZone の転載は取得していない | 記事は引かない |
| Goodhart の法則の原典 | Wikipedia 経由の孫引き（1975 年の Goodhart の論文の文と、1997 年に Strathern が引いた言い方）。原典は未取得 | 名前として触れるだけにし、文言は引かない。指標が目標になる問題は S095 |
| VOID の報告書（2021・2022）の本文と数値 | thevoid.community は JavaScript で描画され、本文を取得できなかった。数値は二次の記事の要約でしか見ていない | Nash 本人の回答（S117）だけを使い、数値は引かない |
| Alex Hidalgo「Throw Away Your Nines」（P99 CONF 2022） | 紹介記事は 403。講演の資料も未取得 | 使わない |
| 宣言的な IaC への外部からの批判 | 本人の原文で、利害を明示できる一次の批判は見つけられなかった（製品の開発元の記事や個人の不満の記事のみ） | 推進側の限界の記述（S083〜S087）にとどめる |
| 「5 つの 9」への外部からの批判 | 推進側（Google）自身の留保は取れたが、外部の批判の一次資料は取れていない | 外部の批判として書かない（S003・S007・S008・S115 は推進側の留保） |
| Incident Command System が 1968 年に消防から始まったという記述 | ワークブックの章（S035）の中の記述で、一次で確かめていない | 年と起源を書かない |
| 責めない文化が医療・航空から来たという記述 | SRE 書籍の章（S041）の中の記述で、一次で確かめていない | 起源として書かない |
| Rob Ewaschuk の文書の日付 | 文書内に日付が無い。2014 年半ばの Hacker News への言及があるだけ | 年は書かない（S011） |
| NISC（現在は cyber.go.jp）の「政府機関等における情報システム運用継続計画ガイドライン」 | 旧 URL はトップ頁へ転送され、本体の PDF に届かなかった | 国内の RTO の定義の公的な一次は未取得。定義は S090 |
| 中小企業庁「中小企業 BCP 策定運用指針」 | 取得が 403 で拒否された | 使わない |
| 経済産業省「IT サービス継続ガイドライン」 | S125 の報告書が引く形でしか確かめていない（孫引き） | 定義の出典にしない |
| IPA「情報処理システム高信頼化教訓集（ITサービス編）」本編 | 紹介頁と活用ガイドブック（S126）だけを読んだ。教訓の個々の内容は未読 | 教訓の内容は使わない。実在の障害事例を例の題材にしない |
| Little の法則の原論文（John D. C. Little, "A Proof for the Queuing Formula: L = λW", Operations Research, 1961 とされる） | 論文の頁は取得していない。著者・誌名・年は調査の記述で、一次で確かめていない | 教科書的な事実として要旨だけを使い（S071、R）、書誌を引用の根拠にしない |
| AWS Builders' Library の著者の姓 | 頁の表示名（Marc・David・Colm・Mike）だけ。記事は builder.aws.com へ移転済み | 姓を記憶で補わない（S058・S063・S066〜S069） |
| AWS Well-Architected の柱の白書の頁と、統合後の同名の BP 頁 | 旧白書の頁は「historical reference only and will be deprecated」。統合後の同名の BP 頁は 404。コスト・運用の柱の BP 頁は引用していない | S091・S092 は廃止予定の頁と断る。移転先が取れたら取り直す |
| devopsdays ゲントの年と月日 | 年は頁題による 2009 年。月日は確かめていない | 月日は書かない |
| 年の未確認 | Team Topologies 初版、CNCF Platforms white paper の発行年、SRE 書籍の刊行年（本文は「early 2016」の執筆とだけ）、Cook の文書の初出、Google Cloud の障害の報告（S123）の公開日 | 年を書かない |
| ライセンスの未確認 | Atlassian・AWS・martinfowler.com・principlesofchaos.org・IPA・Terraform の文書・個人のブログなど、著作権表示はあるが再利用の条件を確かめられないもの | 短い引用と要旨にとどめる |
