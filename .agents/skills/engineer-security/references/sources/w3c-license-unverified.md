# engineer-security 出典台帳（W3C の権利表示・未検証）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## W3C の文書の権利表示

本台帳が引用する W3C の文書の、URL・著作権表示・STATUS・ページがリンクするライセンスの記録である。2026-11-23 に各ページを取得して表記を写し、ページが指すライセンスの URL を開いて版を確かめた（各項目の取得日とは別）。本節は表記の記録であり、ライセンスの条件を満たすかの判断ではない。

| 番号 | 文書 | 著作権表示 | STATUS | ページがリンクするライセンス |
|---|---|---|---|---|
| S102 | [Web Authentication: An API for accessing Public Key Credentials - Level 3](https://www.w3.org/TR/webauthn-3/) | Copyright © 2026 World Wide Web Consortium. W3C® liability, trademark and permissive document license rules apply. | W3C Recommendation, 25 August 2026 | W3C Software and Document License（2023 版） |
| S104、S105 | [Web Authentication: An API for accessing Public Key Credentials - Level 3](https://www.w3.org/TR/2026/REC-webauthn-3-20260825/) | Copyright © 2026 World Wide Web Consortium. W3C® liability, trademark and permissive document license rules apply. | W3C Recommendation, 25 August 2026 | W3C Software and Document License（2023 版） |

### ライセンスの全文

#### W3C Software and Document License（2023 版）

https://www.w3.org/copyright/software-license-2023/

```text
By obtaining and/or copying this work, you (the licensee) agree that you have read, understood, and will comply with the following terms and conditions.

Permission to copy, modify, and distribute this work, with or without modification, for any purpose and without fee or royalty is hereby granted, provided that you include the following on ALL copies of the work or portions thereof, including modifications:

The full text of this NOTICE in a location viewable to users of the redistributed or derivative work.

Any pre-existing intellectual property disclaimers, notices, or terms and conditions. If none exist, the W3C software and document short notice should be included.

Notice of any changes or modifications, through a copyright statement on the new code or document such as "This software or document includes material copied from or derived from [title and URI of the W3C document]. Copyright © [$year-of-document] World Wide Web Consortium. https://www.w3.org/copyright/software-license-2023/"

Disclaimers

THIS WORK IS PROVIDED "AS IS," AND COPYRIGHT HOLDERS MAKE NO REPRESENTATIONS OR WARRANTIES, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO, WARRANTIES OF MERCHANTABILITY OR FITNESS FOR ANY PARTICULAR PURPOSE OR THAT THE USE OF THE SOFTWARE OR DOCUMENT WILL NOT INFRINGE ANY THIRD PARTY PATENTS, COPYRIGHTS, TRADEMARKS OR OTHER RIGHTS.

COPYRIGHT HOLDERS WILL NOT BE LIABLE FOR ANY DIRECT, INDIRECT, SPECIAL OR CONSEQUENTIAL DAMAGES ARISING OUT OF ANY USE OF THE SOFTWARE OR DOCUMENT.

The name and trademarks of copyright holders may NOT be used in advertising or publicity pertaining to the work without specific, written prior permission. Title to copyright in this work will at all times remain with copyright holders.
```

## 未検証・調査の限界

未検証（U）の項目は番号を振らず、事実・引用として使わない。次の表は、確かめられなかったもの・取得できなかったものと、skill での扱いである。

| 対象 | 状況 | 扱い |
|------|------|------|
| Saltzer と Schroeder の論文の掲載誌の巻・号・頁 | MIT の頁に掲載誌の書誌が出ていない（頁表示は 1974 年 10 月受理・1975 年 4 月改訂・1975 年の著作権のみ）。掲載誌は Proceedings of the IEEE とされるが、取得した頁で確かめていない | 「1975」と MIT の頁の表示だけを書く。一次で確かめるまで、巻号を書かない |
| Kerckhoffs の原典の紙面（大英図書館の写し）そのもの | Petitcolas の転写（HTML）と、電子化した PDF（OCR）を確認したが、紙面の画像は目視していない | 逐語は B と明記する。画像で確かめたら A に上げる |
| 「Kerckhoffs の原理」の 1 文（「鍵だけが秘密」の言い方）の出どころ | 原典の 6 項目には、この 1 文は無い。Petitcolas の解説（S007）が紹介するが、誰が最初に 1 文にしたかは確かめていない | 1 文を本人の言葉として使わない。第 2 の条件の原文（S005）を使う |
| 「Security through obscurity」の語の命名者・初出 | 取得した資料に最初の出典が無い。Schneier（S085）は、語を暗号の共同体が使う語として書くのみ | 命名者・初出を書かない |
| 「唯一の安全な計算機は電源を切ったもの」の類の名言 | 取得していない（出どころは未確認のまま） | 使わない |
| 「Security theater」の語の初出 | 2009 年の記事での定義（S078）だけを確かめた | 初出を書かない。2009 年の記事の定義として使う |
| 「Schneier's law」の Doctorow の原文、Babbage・Kahn の原文 | Schneier の頁（S077）を通した孫引きだけ | 「Schneier の説明によれば」と書く。Babbage・Kahn の文言は使わない |
| 4 つの問いの 2014 年の書籍（初版）での文言 | 書籍の本文は未取得。README の「変更点」の説明（S013）だけがある | 初版の文言を再構成しない。README・Manifesto・ホワイトペーパーの語を区別して引く |
| STRIDE の原典（Microsoft の社内文書）の紙面 | 1999 年の文書は Shostack の頁が配る Word 版（S017。区分 B）を取得した。Microsoft の原本との照合はしていない。年は文書内の日付と SEI の記述（S022）が一致 | 逐語は B と明記する |
| Kindervag（Forrester）の 2010 年の文書（ゼロトラストの語の考案） | NIST（S038）が語の考案者として挙げるだけで、原典は取得していない | 考案者・年を書かない。「NIST は〜と書く」と帰属を書く |
| Threat Modeling Manifesto と Shostack の頁の公開年 | 頁自体に年の表示が無い。GitHub の API の表示（初版の公開 2020-11-17）だけが取れた（S014） | 「2020 年ごろ（GitHub の表示）」と書く |
| Anderson「Why Information Security is Hard」の発表の場・発表年 | PDF の本文に会議名が無い。PDF の作成日（2001 年 10 月）と文中の参照から、2001 年ごろとした（S072） | 会議名は書かない。年は「2001 年ごろ」 |
| Adams と Sasse の掲載誌の表示 | 著者版の PDF（S087）の本文に掲載誌・巻号の表示が無い。CACM 42(12)、1999 は検索結果の記述。出版版との差は未確認 | 著者版の原文として引く。掲載誌は「とされる」と書く |
| OWASP Top 10:2025 の正式な公開日 | 公式の頁に日付の表示が無く、GitHub のリリース一覧にも無い。2025-12-24 の「RC 表示の除去」のコミットだけが取れた（S095） | 「2025 年版（公式サイトで現行の版）」と書き、日付を書かない |
| OWASP Top 10:2021 年版の本文、全版の項目の変化 | 2021 年版は使い方の頁（S090）だけ引いた。2003 年以降の全版の比較は行っていない | 2021 年版の文言は S090 の範囲だけ。版ごとの項目の変化は書かない |
| OWASP Cheat Sheet の頁ごとの版番号 | 頁に版番号も日付も表示されない | リポジトリの最終コミット日で代える（Git の履歴で確かめられる） |
| SSDF 版 1.2 の確定の有無 | 確定の記述が取れなかった（確定していない、とも確かめていない） | 版 1.1 を確定版、1.2 をドラフトと書き、確定の有無は取得日の時点で未確認と明記する |
| NIST SP 800-63 の他の部（63-4 の本体・63A・63C）と、63B（2017 年版）との差分、2013 年の 800-63-2 の本文 | 63B-4（S099）と 63B（2017 年版。S033）の引用以外は取得していない。800-63-2 は目次の確認のみ | 版の差分は、引用で示す範囲に限る |
| NIST SP 800-63B-4 の発行に関わる日付 | csrc の頁の発行月は July 2025、前の版の頁の置き換えの表示日は 2025-08-01、HTML 版のタイムスタンプは 2025-08-26（S099）。日付どうしの関係は確かめていない | 3 つを頁の表示として並べる。項目の媒体の欄のとおり |
| 「一人の人物の後悔の言葉」として流通するパスワード規則の話（NIST の旧版の著者） | 流通する出どころの記事（新聞）は取得していない。2017 年版の SHOULD NOT と、2025 年版の SHALL NOT（S033・S099）は一次で確認した | 後悔の言葉とその文面は使わない |
| 「penetrate and patch」の語の最初の出典 | 1972 年の報告書（S079）の本文にこの語は見つからない（「patching」の語はある）。Anderson の第 2 版（S080）は「1970 年代・80 年代に軽んじて呼ばれた」と書くだけ | 語の初出を書かない |
| Common Criteria の相互承認の範囲の縮小（2014 年ごろとされる）、CC の 1.0 版の年・ITSEC の年・CC:2022 の有無 | 共通の承認の枠組みの文書（2014 年の声明）が 403 と 404 で取得できなかった | 書かない |
| shift-left のセキュリティへの転用の経緯と批判 | 確認できた用例は 2001 年のテスト工程の記事（S092）。初出かどうかも未確認。批判の候補（Lancaster 大学の論文）は、取得が 2 回タイムアウトして読めなかった。他は製品を売る事業者や個人のブログで、基準（本人の原文で、利害を明示できるもの）に合わない | 2001 年の用例だけ書き、批判は書かない |
| 適合と安全のずれの出典 | 決済業界の標準の団体の頁に「適合は安全を保証しない」にあたる公式の文言が見つからない。米上院の侵害の報告書は 403、米政府の審査の報告書は 404 | 適合と安全のずれは、出典を取れていないので書かない |
| Secure by Design への外部の批判の一次、各社の誓約の中身と履行 | 作り手に責任を寄せる方針（S010）への外部の批判の一次は取れていない。誓約の履行は事業者の自称（S012） | 外部の批判として書かない |
| CISA の SBOM の 2025 年の更新が確定したか | 意見募集の頁（S049）のみ | 確定版は未確認と書く |
| Xia ほか（S051）の掲載会議・年 | arXiv のプレプリントとして取得。会議名・年は未確認 | 会議名を書かない |
| 国内の相談窓口の連絡先 | 電話番号・メールアドレスは、頁が画像にする・伏せるなどしており写していない。警察（サイバー事案の相談・被害の届出）・個人情報保護委員会（漏えい等の報告）・各業界の窓口は取得していない | 連絡先を台帳に書かない。窓口の名前と役割だけ（S063・S064・S065）。報告義務の判断は範囲外 |
| Privacy by Design の原典（Cavoukian の 7 原則） | 原典の頁の取得が拒否された | NIST の Privacy Framework が「privacy by design の概念を支える」と書く範囲（S060）だけ。原則の逐語は取らない |
| CWE・CAPEC の現行のリスト版 | 取得できた頁が古い版（CWE 5.0、CAPEC 3.9）を示す頁だった | 版を書かない。各サイトの最新版の頁で取り直す |
| OpenSSF の頁の改訂日とライセンス | 開発者向けの指針は版日が 2023-06-14 だが、後年の語を含む。ライセンスの表示は見つからなかった。Scorecard・Best Practices Badge の基準は、製品・認定の比較に進まない方針に従い、取得しただけで引用していない | 版日と時点を併記する。製品・認定の比較に進まない |
| SLSA v1.2 の水準ごとの要件（Build L1〜L3）の本文 | v1.1 の概要頁を取得しただけで、v1.2 の要件の頁は読んでいない | 水準の定義を使うときは、取り直す |
| IPA の頁ごとの使用条件、「安全なウェブサイトの作り方」の PDF の本文 | サイト全体の規約だけを読んだ。PDF 本体は取得していない（紹介の頁のみ） | 本文の個別の記述は引かない。使用条件は短い引用か要旨で足りる範囲にとどめる |
| 国内の個別資料（IPA「セキュア・プログラミング講座」・「中小企業のためのセキュリティインシデント対応の手引き」・「ウェブサイト運営者のための脆弱性対応ガイド」ほか） | 所在を確かめられなかったもの、または頁が案内するだけで本文は未読 | 使わない |
| 関連の書誌（Zhang・Monrose・Reiter、Komanduri ほか）の本文 | S035 の記事が結果を要約する研究と、組成規則の効果の研究。本文は取得していない | 数字（17% など）は Cranor の記事の要約として扱い、一般化しない。`SKILL.md` は数字を使わない |
| ライセンスの未確認 | Saltzer・Schneier・Anderson・CISA・IPA・JPCERT/CC・OpenSSF・NIST の一部の頁など、著作権表示のみ・表示なし・再利用の条件を確かめられなかったもの | 短い引用と要旨にとどめる |
| S084（Gates のメール。Wired の再掲）と S073 | 台帳に項目が無い（欠番）。S084 は引用が上限を超え、S073 は引用が「適合」を言わなかったため外した。原典は取り直していない | 歴史の節へ戻さない。番号は振り直さない。確かめるまで事実・引用として使わない |

調査の限界:

- 薄い主題: 「秘密情報」（S041）と「ログと検知」（S052）は、直接の実装の指針が薄い。本文は S046・S068・S070 などの関連の資料で補っている。ログの記録の中身・保持・改ざんへの備え、秘密情報の漏れた前提の備えの一次は集めていない。認可も OWASP の頁（S036）とゼロトラストの系譜が中心で、モデル（誰が何をできるか）の設計の一次は薄い
- 国内の資料が薄い: 厚いのは、脆弱性の届出・調整の制度（IPA・JPCERT/CC）と、政府情報システム向けのデジタル庁のガイドライン。薄いのは、アプリケーションの開発者向けの実装指針（IPA「安全なウェブサイトの作り方」は改訂第 7 版。近年の仕組みは範囲外と見る）、認証・認可・秘密情報・セッションの国内の一次、脅威モデリングの国内の一次である
- 事業者・団体の文書が多い: OWASP・OpenSSF・SLSA・FIDO Alliance の文書は、自組織の考え方・自称で、値・閾値はその時点の例である
- 批判の側の厚さ: 隠すことに頼る設計・Top 10・パスワードの規則・助言を断られる問題・SBOM・脅威モデリングの型は、両論が取れた。Secure by Design・ゼロトラストの語の使われ方は、推進側の記述だけが取れた
- 版と時点: ASVS は 5.0.0、Top 10 は 2025 年版、SSDF は 1.1（確定）と 1.2（ドラフト）、NIST SP 800-63B は第 4 版、SLSA は v1.2、WebAuthn は Level 3、IPA は第 7 版の時点の記述である。取得日は 2026-11-21。次の版が出たら、版と日付を取り直す
- 防御側に限る: 攻撃の実行手順・攻撃用の入力・個別の脆弱性・検知の回避は集めていない。AI を使った機能のセキュリティは、範囲に入れていない（頁の存在だけを S042 に書いた）
