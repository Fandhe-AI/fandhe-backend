# engineer-security 出典台帳（認証・認可・秘密情報・入出力）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 認証

### S027 OWASP「Authentication Cheat Sheet」

> Avoid requiring periodic password changes; instead, encourage users to pick strong passwords

> Allow usage of **all** characters including unicode and whitespace.

> An application should respond (both HTTP and HTML) in a generic manner.

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-10-04
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/684d6d9d9f1a0c680ad30219f46ae4e2debf9440/cheatsheets/Authentication_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0（リポジトリの LICENSE.md に SPDX 表記 CC-BY-SA-4.0）。帰属を付けて短く引用する
- 要旨（本 skill の言葉）: パスワードの強さの規則は、長さの下限・全文字種の許可・流出済みのものを弾くことを軸にし、文字種の組み合わせを強いる規則や定期変更の強制を避ける、と書く。頁は NIST SP 800-63B を引いて長さの具体の値を挙げるが、値は版で変わるので台帳に写さない。ログイン・パスワード回復・登録の応答は、アカウントの有無が分からないよう同じ形で返す。多要素認証は、パスワードに関する攻撃の大半への最も効く防御として勧める（頁は Microsoft の統計を引くが、事業者の自称で一般化しない）。パスキーは WebAuthn を土台にし、鍵が機器のハードウェアに保管されて取り出せない前提を置かず、確かめよと書く。
- 使いどころ: 認証の設計レビュー（パスワードの規則・回復・多要素・パスキーの導入）。NIST SP 800-63B の項（S099）と読み合わせる。
- 備考: 区分の根拠・範囲: 1 つ目の引用は、文の途中の節の切れ目まで。原文は続けて、多要素認証を有効にすることを、別の cheat sheet へのリンクの形で勧める（要旨として扱う）。2 つ目の `**all**` は原文の強調記号を除いた形で照合。照合の注記: 空白と、強調記号・リンク記号・商標記号を除いて比較して一致した引用がある（タグや記号が入る位置の空白の差）。

### S028 OWASP「Password Storage Cheat Sheet」

> Passwords should never be stored in plain text.

> Instead, they must be protected using strong, slow hashing algorithms such as Argon2id, bcrypt, or PBKDF2.

> A unique salt must be added to each password to prevent attackers from using precomputed lookup tables like rainbow tables.

> Fast hashing algorithms such as SHA-256 are not suitable for password storage because they allow attackers to perform large numbers of guesses quickly.

> Remember that once your password hashing method is selected, it will have to be upgraded in the future, so ensure that upgrading your hashing algorithm is as easy as possible.

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-10-30
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/87a1faf18a29a5c33d040b000eb3c60330c30b2c/cheatsheets/Password_Storage_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0
- 要旨（本 skill の言葉）: パスワードは、暗号化ではなく、遅くて計算資源を食う専用のハッシュで保存する。パスワードごとに固有の塩を足す。速いハッシュは推測の試行数を稼がせるので向かない。頁は、アルゴリズムごとのパラメータの最小値（取得時点）を挙げるが、版と時点で変わるので台帳に写さない。方式を選んだ後も更新することを前提にし、方式とコストの値を保存形式に含めて、新旧の混在期間を作れるようにする。古いハッシュからの移行には、次回のログインで再計算する方法と、既存のハッシュを新方式への入力にする方法があり、後者は弱くなる点を断っている。
- 使いどころ: 保存方式の見直しと移行の相談。値は出さず、頁の版と取得日を示して相談者が決める。
- 備考: 区分の根拠・範囲: 4 つ目の引用の原文は SHA と 256 の間が非改行ハイフン。直線のハイフンに揃えて照合。

### S032 FIDO Alliance「Passkeys」（概要の頁）

> FIDO standards use standard public key cryptography techniques to provide phishing-resistant authentication

- 媒体・日付: fidoalliance.org の頁。頁に日付なし（「© 2026」）。頁の数値は FIDO Alliance 自身・導入企業・ベンダーの自称で、取得時点の頁に出典の注記が付く
- URL: https://fidoalliance.org/passkeys/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に「Copyright © 2026 All rights reserved」。引用は 1 文に留める
- 要旨（本 skill の言葉）: FIDO の標準は、標準の公開鍵暗号を使ってフィッシングに強い認証を実現する、と団体が説明する。頁には、導入企業・調査会社の数値（フィッシングの減少、サインインの速さ、離脱率の改善など）が並ぶが、各社の自称で、測り方も異なるので使わない。
- 使いどころ: FIDO Alliance が自らの標準をどう位置づけているかの確認のみ。効果の根拠には WebAuthn の仕様（S102）と NIST の文書（S099）を使う。
- 備考: 区分の根拠・範囲: 団体の説明の頁。頁に並ぶ導入企業・ベンダー・団体自身の統計は自称で、一般化せず引用もしない（説明の部分は団体の文書なので A とした）。

### S033 NIST SP 800-63B（2017 年版）「Digital Identity Guidelines: Authentication and Lifecycle Management」（2017 年 6 月。2020 年 3 月の更新を含む。800-63-4 に置き換え済み）

> Verifiers SHOULD NOT impose other composition rules (e.g., requiring mixtures of different character types or prohibiting consecutively repeated characters) for memorized secrets. Verifiers SHOULD NOT require memorized secrets to be changed arbitrarily (e.g., periodically).

> Research has shown, however, that users respond in very predictable ways to the requirements imposed by composition rules

- 媒体・日付: NIST Special Publication 800-63B、June 2017、「Includes updates as of 03-02-2020」（表紙）。頁には「This revision of NIST SP 800-63 has been superseded by NIST SP 800-63-4 as of August 1, 2025」と表示。著者に William E. Burr を含む（表紙）
- URL: https://pages.nist.gov/800-63-3/sp800-63b.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示は「This publication is available free of charge」のみ。米政府の出版物（著作権の表示は見つからなかった）。引用は短く
- 要旨（本 skill の言葉）: 検証側は、文字種の混在などの組成規則を課すべきでなく、利用者に恣意的な（たとえば定期的な）変更を求めるべきでない（SHOULD NOT）。ただし、漏洩の証拠があれば変更を強制する（SHALL）。付録は、組成規則に対して利用者は予測しやすい対応をすると説明する（付録の例は「password」が大文字と数字の要求で別の形になる、という趣旨で、具体の文字列は引用しない）。
- 使いどころ: 2017 年版の規定（SHOULD NOT）。2013 年の 800-63-2 は付録 A で「エントロピーと強さの推定」を扱う（目次で確認。本文の組成規則の要求の節は取得していないので、2013 年版との比較はしない）。強さの数値は書かず、出典の版と日付を示す。
- 備考: 区分の根拠・範囲: 発行元の文書。2 つ目は付録 A.3「Complexity」の説明。

### S034 英国 NCSC「Password policy: updating your approach」（コレクションの頁）

> Regular password changing harms rather than improves security.

- 媒体・日付: NCSC（英国の National Cyber Security Centre）の頁。「Reviewed 19 November 2018、Version 1.0」（頁の表示）。「Don't enforce regular password expiry」の見出しの下
- URL: https://www.ncsc.gov.uk/collection/passwords/updating-your-approach
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（取得した頁のテキストから見つからなかった。英国政府の文書の許諾は未確認）。引用は短く
- 要旨（本 skill の言葉）: 30・60・90 日などの定期変更は利用者に負担を課し、復旧の費用もかかる。新しいパスワードは古いものの小さな変形になりやすく、盗まれたパスワードはすぐ悪用され、変更しても侵害があったかは分からない、と理由を挙げる。
- 使いどころ: 国際比較の一次（英国）。NIST と同じ方向であることを示す。国内のパスワード規則の指針の一次は取れていない（末尾の未検証の表を見る）。
- 備考: 区分の根拠・範囲: 政府機関の指針。

### S035 Lorrie Cranor「Time to rethink mandatory password changes」（FTC の Office of Technology の記事、2016 年 3 月 2 日）

> There is also evidence from interview and survey studies to suggest that users who know they will have to change their password do not choose strong passwords to begin with and are more likely to write their passwords down.

> The UNC researchers found that for 17% of the accounts they studied, knowing a user's previous password allowed them to guess their next password in fewer than 5 guesses.

- 媒体・日付: FTC の技術ブログ（Lorrie Cranor、当時 Chief Technologist。2016 年 3 月 2 日。頁の表示）
- URL: https://www.ftc.gov/policy/advocacy-research/tech-at-ftc/2016/03/time-rethink-mandatory-password-changes
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（米政府機関の頁。引用は短く）
- 要旨（本 skill の言葉）: 変更を強制すると、利用者は古いものの小さな変形を選びやすく、強いものを選ばず書き留めやすい。すでに侵害された場合、変更で攻撃者を止められる見込みは小さい。FTC の長年の助言（リスク評価に基づく）の見直しとして書かれた。
- 使いどころ: 規則の見直しを、規制当局側の技術担当者が書いた例。数字（17% など）は特定の研究の結果の要約で、一般化しない。
- 備考: 区分の根拠・範囲: 著者本人の記述。2 文目は UNC の研究（Zhang・Monrose・Reiter、CCS 2010）の結果を Cranor が要約したもので、その研究の原文は取得できていない（関連の書誌は備考）。関連の書誌（本文は取得していない。引用していない）: Yinqian Zhang・Fabian Monrose・Michael K. Reiter「The security of modern password expiration: an algorithmic framework and empirical analysis」（ACM CCS 2010、pp. 176-186）。https://dl.acm.org/doi/10.1145/1866307.1866328。著者の頁の URL（cs.unc.edu）は 404 で取得できず、本文の逐語は取っていない。この記事が結果を要約する。関連の書誌（本文は取得していない。引用していない）: Komanduri ほか「Of Passwords and People: Measuring the Effect of Password-Composition Policies」（組成規則の効果の研究。NIST 800-63B-4 の参考文献に [Composition] の項があることは確認した）。本文は取得していない。

## 認可と信頼境界

### S036 OWASP「Authorization Cheat Sheet」

> Even when no access control rules are explicitly matched, the application cannot remain neutral when an entity is requesting access to a particular resource.

> Validating permissions correctly on just the majority of requests is insufficient.

> Authorization is distinct from authentication which is the process of verifying an entity's identity.

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-10-09
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Authorization_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/cfd69aabc7e6090867afdc440f838b3a97cca21b/cheatsheets/Authorization_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0
- 要旨（本 skill の言葉）: 認可は、要求された操作がその主体に許可されているかを確かめることで、認証（身元の確認）とは別。頁の推奨は、最小権限、既定の拒否（許可の理由を説明できる状態にする）、すべての要求で確かめる（一部の経路だけの検査は不十分）、RBAC より属性・関係に基づく制御を優先、参照 ID が推測されても取れないようにする（水平方向の権限昇格の防止）、静的な資源にも検査を入れる、検査の場所を正す、失敗時は安全側に倒す、記録する、認可の論理の単体・結合テストを書く。頁が挙げる「最小権限の見直し（権限の積み上がり）」は、デプロイ後も定期的に行う。
- 使いどころ: 認証と認可を分ける説明。参照 ID の扱い（水平方向の昇格）を設計の言葉で説明する（攻撃の手順には入らない）。CWE の分類（S026）と並べて読む。

### S037 NIST SP 800-207「Zero Trust Architecture」（2020 年 8 月。位置づけの頁）

> Zero trust assumes there is no implicit trust granted to assets or user accounts based solely on their physical or network location (i.e., local area networks versus the internet) or based on asset ownership (enterprise or personally owned).

> Zero trust is a response to enterprise network trends that include remote users, bring your own device (BYOD), and cloud-based assets that are not located within an enterprise-owned network boundary.

- 媒体・日付: NIST SP 800-207「Zero Trust Architecture」。頁の表示は Date Published: August 2020
- URL: https://csrc.nist.gov/pubs/sp/800/207/final
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: NIST の csrc の頁。再利用条件の表示は確認していない。SP 800-218 と SP 800-63B-4 の PDF にある「米国では著作権の対象外」の記述は、この文書では確認していない。短い引用に留める
- 要旨（本 skill の言葉）: ゼロトラストは、物理・ネットワークの場所や資産の所有者だけを根拠にした暗黙の信頼を与えない。静的な境界でなく、利用者・資産・資源を守る方向へ防御を移す。認証と認可はセッションの前の、別々の機能。語の使われ方の変遷は S039・S040・S038。
- 使いどころ: 「境界の内側は安全」という前提を置かない設計の根拠。ゼロトラストの語の公式の定義

### S038 NIST SP 800-207「Zero Trust Architecture」（2020 年 8 月。PDF の本文と、語の整理）

> ZT is not a single architecture but a set of guiding principles for workflow, system design and operations that can be used to improve the security posture of any classification or sensitivity level

> The work of the Jericho Forum in 2004 publicized the idea of deperimeterization-limiting implicit trust based on network location and the limitations of relying on single, static defenses over a large network segment

> The concepts of deperimeterization evolved and improved into the larger concept of zero trust, which was later coined by John Kindervag

- 媒体・日付: NIST Special Publication 800-207、August 2020（表紙・書誌欄の表示）。著者は Scott Rose・Oliver Borchert・Stu Mitchell・Sean Connelly
- URL: https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-207.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「available free of charge」の表示。米政府の出版物（著作権の表示は本文に「copyright in the United States」の語の言及があるが、全文は未確認）。引用は短く
- 要旨（本 skill の言葉）: ゼロトラストは、防御を静的な網の境界から、利用者・資産・資源へ移す一連の考え方の総称。網の位置や資産の所有だけで暗黙の信頼を与えない。単一の製品ではなく、指針の集まりで、技術の全面置き換えだけでは達成できない旅である。Jericho Forum の 2004 年の非境界化の考え方が起点の 1 つで、後に Kindervag が語を作ったと書く。
- 使いどころ: 「ゼロトラスト」の語の使われ方に対する、発行元の整理（単一の製品ではない）の一次。「製品の名前に付いた『ゼロトラスト』」と、考え方の総称としての語を分けて話す根拠。製品の比較・選定は書かない。
- 備考: 区分の根拠・範囲: NIST の文書。語の使われ方の整理を含む。Kindervag の原典〈Forrester〉は取得していない。末尾の未検証の表を見る。

### S039 Jericho Forum「Jericho Forum Commandments」（版 1.2、2007 年 5 月）

> Whereas boundary firewalls may continue to provide basic network protection, individual systems and data will need to be capable of protecting themselves.

- 媒体・日付: Jericho Forum（The Open Group 傘下の団体）の命題集、Version 1.2、May 2007、「Copyright © 2007, Jericho Forum」（PDF の表示）
- URL: https://collaboration.opengroup.org/jericho/commandments_v1.2.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 「Copyright © 2007, Jericho Forum」。引用は短く
- 要旨（本 skill の言葉）: 境界の防火壁は基本的なネットワークの保護には使えるが、個別の系とデータが自分を守れる必要がある。保護は守る資産に近いほど容易。保護の機構は、全体に行き渡り、単純で、拡大でき、管理しやすくなければならない。
- 使いどころ: ゼロトラストの前史（非境界化）の一次。NIST SP 800-207（S038）が、Jericho Forum の 2004 年の活動を前史として挙げる。2004 年の原典は取得していない。
- 備考: 区分の根拠・範囲: 団体の文書。団体の目的は「de-perimeterized future」への備えと本文が書く。

### S040 Rory Ward・Betsy Beyer「BeyondCorp: A New Approach to Enterprise Security」（;login:、2014）

> However, this security model is problematic because, when that perimeter is breached, an attacker has relatively easy access to a company's privileged intranet.

- 媒体・日付: ;login:, Vol. 39, No. 6 (2014), pp. 6-11（Google Research の頁の表示）。著者は Google
- URL: https://research.google/pubs/beyondcorp-a-new-approach-to-enterprise-security/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（著作権は各権利者。引用は短く）
- 要旨（本 skill の言葉）: ほぼすべての企業が境界の防火壁を使うが、境界が破られると攻撃者は特権の社内網に比較的容易に届く。モバイルとクラウドで境界の維持は難しくなった。Google は特権の社内網の要件を外し、社内の応用をインターネットへ移す別の方法を取る。
- 使いどころ: ゼロトラストの実装の一例（会社の自称）の一次。効果の検証ではなく、規模の大きい会社で、利用者・端末の管理が整っている前提。他の組織に合うかは別の問い。
- 備考: 区分の根拠・範囲: 要旨の原文。Google の自社の取り組みの自称。論文本文は未取得。

## 秘密情報

### S041 OWASP「Secrets Management Cheat Sheet」

> Many organizations have them hardcoded within the source code in plaintext, littered throughout configuration files and configuration management tools.

> You should regularly rotate secrets so that any stolen credentials will only work for a short time.

> When secrets are no longer required or potentially compromised, you must securely revoke them to restrict access.

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-11-08
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/d6474de095dedba6caf536fdf8926d6ae53f3cfc/cheatsheets/Secrets_Management_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0
- 要旨（本 skill の言葉）: 秘密情報（API キー・DB の資格情報・SSH 鍵・証明書など）は、ソースや設定ファイルに平文で置かず、保存・配布・監査・回転を一か所で扱う。頁は、中央化と標準化、アクセス制御、回転の自動化、メモリ上の扱い、監査、作成・回転・失効・期限切れの寿命、停止時の備え（緊急用の手順・バックアップ）、CI/CD での置き場所（ツール内・秘密情報の管理系・CI/CD から触れない）、クラウド・コンテナでの注入に節を分ける。
- 使いどころ: 秘密情報の置き場所・回転・漏れたときの手順（失効）の相談。製品の選定には進まない（頁はクラウド各社のサービスの節を持つが引用しない）。

## 入力と出力

### S042 OWASP Cheat Sheet Series（プロジェクトの位置づけ・ライセンス）

> The OWASP Cheat Sheet Series was created to provide a concise collection of high value information on specific application security topics.

> Attribution-ShareAlike 4.0 International

- 媒体・日付: OWASP Cheat Sheet Series の公式サイト。頁に公開日・版の表示は無い（項目ごとに更新される）。LICENSE.md はリポジトリ OWASP/CheatSheetSeries のもの（最新コミット 2026-11-19）。サイトの索引頁に、ASVS・MASVS・Proactive Controls・Top 10 との対応表（索引）がある
- URL: https://cheatsheetseries.owasp.org/
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/5d79a8ac36f7706fc8b1ac45f84d30ce7be2c7e7/LICENSE.md（ライセンスの引用の原稿。1 つ目の引用は上の URL の頁の本文で照合した）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0（頁末の表示と LICENSE.md の「Attribution-ShareAlike 4.0 International」）。本 skill の本文へ長く写すと継承条件が生じうるので、短い引用と要旨に留める
- 要旨（本 skill の言葉）: 項目ごとに簡潔にまとめた実務の指針の集まりで、各項目は専門家が書く。認証・セッション・パスワードの保存・認可・秘密情報などの項目がある。サイトの索引は、使い方別に一覧を持つ。取得時点の一覧に、Authorization の派生頁（Patterns・Testing・Regression Testing など）、CI CD Security、Abuse Case、Credential Stuffing Prevention、Cookie Theft Mitigation、Dependency Graph SBOM、Business Logic Security などが並ぶ。AI を使った機能の頁（AI Agent Security など）もある。頁の数と名前は時点で変わる。
- 使いどころ: 個別の対策の根拠の指し先。ASVS（要件）と Top 10（認識）との使い分け。cheat sheet の版を示すときの書き方（リポジトリの日付）と、派生頁の存在の確認。
- 備考: 区分の根拠・範囲: 頁の目的の文と、LICENSE.md の表示。個別の cheat sheet の内容は、それぞれの項目に置いた。

### S043 OWASP「Input Validation Cheat Sheet」

> Do not try to recognize every malicious string.

> A schema check after parsing cannot protect a parser that has already exhausted resources.

> a valid account identifier does not mean the caller may access that account.

- 媒体・日付: OWASP Cheat Sheet Series。頁に版番号なし。リポジトリの当該ファイルの最終コミット 2026-11-16
- URL: https://cheatsheetseries.owasp.org/cheatsheets/Input_Validation_Cheat_Sheet.html
- URL（原稿）: https://raw.githubusercontent.com/OWASP/CheatSheetSeries/3db59175ef9bf46e8a31c72a7ca70cf00cd790cc/cheatsheets/Input_Validation_Cheat_Sheet.md
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0
- 要旨（本 skill の言葉）: 入力の検証は、構文（型・形式）と意味（その操作で筋が通るか）の両方を、項目ごとの規則（許可リスト）で行う。拒否リストで悪い文字列を言い当てようとしない。構造化データはスキーマで検証し、未知の項目の扱いを明示する。検証は SQL の呼び出しや出力の符号化の代わりにならず（パラメータ化した問い合わせ・文脈に合った出力の符号化は別に行う）、認可も別に確かめる。
- 使いどころ: 「入力を検証すれば安全」という誤解の訂正。検証・出力の符号化・認可を層として分けて説明する。構造化された入力の大きさの制限を、解析の前に置く判断（2 つ目の引用が言うのは、解析の後の検査の限界まで。前に置く判断は本 skill の整理）。
- 備考: 区分の根拠・範囲: 3 つ目の引用は文の途中から。
