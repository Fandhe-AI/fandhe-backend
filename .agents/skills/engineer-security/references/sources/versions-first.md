# engineer-security 出典台帳（版と時点（前半））

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 版と時点

### S093 OWASP ASVS の公式の頁（版と位置づけ）

> A framework of security requirements for designing, developing and testing modern web applications and web services.

> Since the identifiers may change between versions of the standard, it is preferable for other documents, reports, or tools to use the following format

- 媒体・日付: OWASP Application Security Verification Standard の公式サイト。頁の表示は「ASVS 5.0.0 Published 30 May 2025 Stable release」。GitHub のリリースは v5.0.0（2025-05-30）、前の安定版は v4.0.3（2021-10-28）（GitHub の API の表示）。最新の開発版（Bleeding Edge）は 2026-11-17 に更新されている
- URL: https://asvs.owasp.org/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: ASVS 5.0.0 の PDF に CC BY-SA 4.0（S094）。頁は未確認
- 要旨（本 skill の言葉）: ASVS は、web アプリと web サービスの設計・開発・試験のためのセキュリティ要件の枠。用途は、指標・設計の指針・調達の仕様。要件の識別子は版で変わりうるので、引用するときは版の接頭辞をつける（例は `v5.0.0-1.2.5` の形）。
- 使いどころ: ASVS の版と、要件を引く書式。「最新」を記憶で決めない（版の確認の結果は報告に記載）
- 備考: 区分の根拠・範囲: 2 つ目の文は、コロンの前で切った。コロンの後は `v<version>-<chapter>.<section>.<requirement>` の書式の説明。

### S094 OWASP ASVS 5.0.0 の本文（水準の考え方）

> Rather than the ASVS prescriptively stating what level an application should be at, an organization should analyze its risks and decide what level it believes it should be at, depending on the sensitivity of the application and of course, the expectations of the application's users.

> Level 1 is designed as the initial step to adopting the ASVS, providing the first layer of defense.

> Requirements have been rewritten to emphasize the prevention of security flaws rather than mandating specific technical implementations.

- 媒体・日付: OWASP ASVS 5.0.0（PDF の表示は May 2025。本文に「approximately 350 requirements across 17 chapters」とある。件数は出典の記述）
- URL: https://github.com/OWASP/ASVS/raw/v5.0.0/5.0/OWASP_Application_Security_Verification_Standard_5.0.0_en.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: CC BY-SA 4.0（PDF に「released under the Creative Commons Attribution-ShareAlike 4.0 International License」とある）。短い引用に留める
- 要旨（本 skill の言葉）: 水準（Level 1〜3）は ASVS が一律に指定せず、組織がリスク・アプリの機微さ・利用者の期待から決める。Level 1 は採用の第一歩、Level 2 は標準的な実践の包括、Level 3 は高保証。要件は、実装の指定でなく、欠陥の予防を述べるように書き直された。主要な版（5.0.0）は識別子ごと再編され、4.0.3 からの対応表がある。
- 使いどころ: 「どの水準を目指すか」を相談者の判断として扱う根拠。版をまたぐ比較

### S095 OWASP Top 10:2025（位置づけ・作り方・データの偏りの自己説明）

> The OWASP Top 10 is a standard awareness document for developers and web application security.

> This installment of the Top Ten remains data-informed, but not blindly data-driven.

> We do this for a fundamental reason: examining the contributed data is essentially looking into the past.

> The results in the data are largely limited to what the industry can test for in an automated fashion.

- 媒体・日付: OWASP Top 10:2025（公式サイトの序文は「8th installment」）。頁に公開日の表示は無い。GitHub のリポジトリでは、2025-12-24 に「Removed RC」「Remove RC notice」のコミットがある（GitHub の API の表示。正式公開の日付と同じとは確かめていない）。前の版は 2021 年版と 2017 年版（プロジェクトの頁の表示）。データの寄贈者に事業者（Veracode・Semgrep・Bugcrowd など）が並ぶ。頁の脚注は「© Copyright 2021-2025」
- URL: https://top10.owasp.org/2025/0x00_2025-Introduction/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁末に「This work is licensed under a Creative Commons Attribution 3.0 Unported License」（Top 10 の版の頁）。短い引用に留める
- 要旨（本 skill の言葉）: Top 10 は、開発者と web アプリのセキュリティのための「認識のための文書」で、重大なリスクの広い合意を示す。2025 年版は、提供されたデータを順位づけに使い、一部は実務者の調査で補う（データは過去を見るので、検査が追いつかない新しい危険を拾うため）。10 項目は、アクセス制御の不備・設定の不備・ソフトウェアのサプライチェーンの失敗・暗号の失敗・インジェクション・安全でない設計・認証の失敗・ソフトウェアやデータの完全性の失敗・ログと警報の失敗・例外的な状況の不適切な扱い（新設）。SSRF はアクセス制御の項目に統合された。割合・件数は出典のデータで、一般化しない。並べ方の方法の自己説明: 10 の区分のうち 8 をデータから、2 を実務家の調査から選ぶ。理由は、寄せられたデータは過去を見ていて、新しい弱点が検査の道具に入るまで数年かかり、自動で検査できる範囲に偏るから。頻度（件数）は計算に入れず、各弱点を持つ応用の割合で数える。重大さの評価には CVE に付く評価値（CVSS の攻撃のしやすさと影響）を使うが、CVSS v4.0 は計算の形が変わったため今回は使えなかった。
- 使いどころ: Top 10 を「チェックリストの合格基準」でなく「認識のための一覧」として使う。ASVS との役割の違い。並べ方の根拠・データの偏りの、作り手の自己説明の一次。数値（件数・割合）は時点情報で、引用しない。版ごとの項目の変化（2025 版で供給網の失敗・例外の扱いが新設など）は、頁の本文を要約するにとどめる。外部の批判は S091、使い方への作り手の留保は S090。
- 備考: 区分の根拠・範囲: 1 つ目の引用はプロジェクトの頁 https://owasp.org/projects/top-ten と版の頁 https://top10.owasp.org/2025/ にも同じ文がある。方法と限界の説明は、OWASP 自身の自己説明（作り手の留保）なので A とした。

### S096 NIST SP 800-218 SSDF 版 1.1（2022 年 2 月・確定版）

> Following such practices should help software producers reduce the number of vulnerabilities in released software, reduce the potential impact of the exploitation of undetected or unaddressed vulnerabilities, and address the root causes of vulnerabilities to prevent future recurrences.

> PW.1.1: Use forms of risk modeling - such as threat modeling, attack modeling, or attack surface mapping - to help assess the security risk for the software.

> RV.3.3: Review the software for similar vulnerabilities to eradicate a class of vulnerabilities, and proactively fix them rather than waiting for external reports.

- 媒体・日付: NIST SP 800-218「Secure Software Development Framework (SSDF) Version 1.1」。頁の表示は Date Published: February 2022、履歴は 09/30/21 ドラフト・02/03/22 確定。CSWP 13（04/23/2020）を置き換える。DOI 10.6028/NIST.SP.800-218
- URL: https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-218.pdf（確定版の頁: https://csrc.nist.gov/pubs/sp/800/218/final）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: NIST SP 800-218 の PDF に「is not subject to copyright in the United States. Attribution would, however, be appreciated by NIST」の記述がある。米国外での扱いは確認していない。短い引用に留める
- 要旨（本 skill の言葉）: SSDF は、既存の開発手法に足せる、安全なソフトウェア開発の実践の中核。4 つの群は、組織の準備（PO）・ソフトウェアの保護（PS）・安全なソフトウェアの作成（PW）・脆弱性への対応（RV）。リスクのモデリング（脅威モデリング・攻撃のモデリング・攻撃面の対応づけ）は PW.1.1 に置かれ、類似の脆弱性を探して分類ごと直すのは RV.3.3。
- 使いどころ: 開発の工程の中でセキュリティを置く場所。脅威モデリングの位置づけの公式の根拠
- 備考: 区分の根拠・範囲: PDF の概要は「reduce the potential impact」だが、csrc の頁の概要は「mitigate the potential impact」と文言が違う。PDF の文を引いた。

### S097 NIST SP 800-218 Rev. 1（SSDF 版 1.2、初期の公開ドラフト）

> This document describes new and improved practices, tasks, and examples for the secure and reliable development, delivery, and improvement of software.

- 媒体・日付: NIST SP 800-218 Rev. 1 ipd「SSDF Version 1.2」。頁の表示は Date Published: December 17, 2025、Comments Due: January 30, 2026（意見募集は終了）
- URL: https://csrc.nist.gov/pubs/sp/800/218/r1/ipd
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: NIST のドラフトの頁。再利用条件の表示は確認していない（確定版の PDF の記述は SP 800-218 版 1.1 の項目に書いた）。短い引用に留める
- 要旨（本 skill の言葉）: 版 1.2 は、実践・作業・例の新規と改善を含むドラフトで、2025 年 12 月に公開され、意見募集が 2026 年 1 月末に終わった。取得日の時点で、確定したことは確かめられなかった。
- 使いどころ: SSDF の版の扱い。「最新」を記憶で決めない
- 備考: 区分の根拠・範囲: ドラフトであることが頁に明記される。確定版の有無は、S096 の確定版の頁に置き換えの表示が無いこと、SSDF の事業の頁に確定の記述が無いこと、から確定していないと見たが、確定の未確認が根拠であり、確かめた事実ではない。

### S098 NIST SP 800-63B-4（2025 年 7 月）の範囲と位置づけ

> This guideline focuses on the authentication of subjects who interact with government information systems over networks to establish that a given claimant is a subscriber who has been previously authenticated.

> This document defines technical requirements for each of the three authenticator assurance levels.

- 媒体・日付: NIST SP 800-63B-4「Digital Identity Guidelines: Authentication and Authenticator Management」。頁の表示は Date Published: July 2025、置き換え対象は SP 800-63B（03/02/2020）。頁に「Planning Note (10/06/2026): The Implementation Resource Hub for SP 800-63-4 is now available」とある
- URL: https://csrc.nist.gov/pubs/sp/800/63/b/4/final
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: NIST の csrc の頁。再利用条件の表示は確認していない（SP 800-63B-4 の PDF の記述は、パスワードの項に書いた）。短い引用に留める
- 要旨（本 skill の言葉）: 本指針の範囲は、政府の情報システムに、ネットワーク越しに接する主体の認証。技術要件を 3 つの認証保証水準ごとに定める。民間の製品・国内の制度へそのまま当てはまる規範ではなく、考え方と根拠の指し先として使う（位置づけは skill 側の言葉）。
- 使いどころ: 認証の指針の版と、適用の範囲

### S099 NIST SP 800-63B-4（2025 年）のパスワードの扱い

> Verifiers and CSPs SHALL NOT impose other composition rules (e.g., requiring mixtures of different character types) for passwords.

> Verifiers and CSPs SHALL NOT require subscribers to change passwords periodically. However, verifiers SHALL force a change if there is evidence that the authenticator has been compromised.

> Verifiers SHOULD permit claimants to use the "paste" function when entering a password to facilitate password manager use when password autofill APIs are unavailable.

- 媒体・日付: NIST SP 800-63B-4 の 3.1.1.2「Password Verifiers」の項。HTML 版は pages.nist.gov の公開版（取得時の頁のタイムスタンプは「Tue, 26 Aug 2025」。csrc の頁の表示は Date Published: July 2025）。前の版（SP 800-63B。2017 年版）の頁は、2025 年 8 月 1 日に 800-63-4 へ置き換えられたと表示する。csrc の頁の発行月（2025 年 7 月）、前の版の頁が置き換えを表示する日（2025 年 8 月 1 日）、HTML 版のタイムスタンプ（2025-08-26）は、頁の表示である。日付どうしの関係は確かめていない
- URL: https://pages.nist.gov/800-63-4/sp800-63b.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: SP 800-63B-4 の PDF に「is not subject to copyright in the United States. Attribution would, however, be appreciated by NIST」の記述がある。HTML 版の頁には再利用条件の表示が無い。米国外での扱いは確認していない。短い引用に留める
- 要旨（本 skill の言葉）: 文字種の組み合わせなどの構成規則を課さない。定期的な変更を求めない（侵害の証拠があれば変更させる）。貼り付けを許す（パスワード管理ソフトの利用を助けるため。自動入力の API が使えない場合）。同じ項に、長さの下限、ハッシュ化、ブロックリスト、レート制限の規定がある。長さの値は（本台帳には写さない）、2025 年 7 月版の値で、版で変わる。前の版（S033）では組成規則と定期変更の要求が SHOULD NOT で、本版で SHALL NOT に強まった。ヒントの保存や、知識ベースの認証（「最初のペットの名前は」のような質問）の利用も SHALL NOT。AAL3 は、フィッシング耐性があり秘密鍵が取り出せない暗号の認証器を要求する。
- 使いどころ: パスワードの規則の現行の指針（2026-11-21 時点）。版と日付（2017→2025）を併記し、将来の改訂は出典の版を取り直す。貼り付けの許可が、a11y の観点（designer-accessibility）と矛盾しないことの一次の根拠。前の版と他の機関の記述は S033・S034・S035。認証保証水準・多要素・パスキーは S102・S032、OWASP の読み方は S027。
- 備考: 区分の根拠・範囲: HTML 版を照合。引用の「paste」の引用符は直線形に揃えた。PDF の記述と HTML 版の頁の表示を分けて書いた。

### S100 IPA「安全なウェブサイトの作り方」（改訂第 7 版）

> 「安全なウェブサイトの作り方」は、IPAが届出(*1)を受けた脆弱性関連情報を基に、届出件数の多かった脆弱性や攻撃による影響度が大きい脆弱性を取り上げ、ウェブサイト開発者や運営者が適切なセキュリティを考慮したウェブサイトを作成するための資料です。

> なお、項番については、脆弱性の深刻度や攻撃による影響、届出状況を考慮して割り当てており、対策の優先順位を示すものではありません。

> ただし、「ウェブ健康診断仕様」の診断は、検査パターンを絞り込んだ診断ですので、脆弱性が検出されなかった場合でも、安全宣言には繋がりません。

- 媒体・日付: 独立行政法人 情報処理推進機構（IPA）の頁。頁の表示は「最終更新日：2021年3月31日」、日本語版は「2021年3月31日改訂第7版第4刷公開」。英語版は 2011 年 12 月 26 日の改訂第 5 版（頁の表示）
- URL: https://www.ipa.go.jp/security/vuln/websecurity/about.html
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: IPA のサイト利用規約（siteinfo.html）に、記事・図表は著作権法で保護され特に記載がない限り IPA に帰属、引用や転載では出所を明示、とある。個別の頁の使用条件は読んでいない。短い引用か要旨に留める
- 要旨（本 skill の言葉）: IPA に届いた脆弱性関連情報（届出の多いもの・影響の大きいもの）を基にした、開発者・運営者向けの資料。第 1 章はウェブアプリケーションのセキュリティ実装（SQL インジェクション・OS コマンド・インジェクション・パス名パラメータの未チェック・セッション管理の不備・クロスサイト・スクリプティング・CSRF・HTTP ヘッダ・インジェクション・メールヘッダ・インジェクション・クリックジャッキング・バッファオーバーフロー・アクセス制御や認可制御の欠落の 11 種）で、根本的な解決策と保険的な対策に分ける。第 2 章は運用面（パスワードの取扱いなど 7 項目）、第 3 章は失敗例、巻末にチェックリスト。項番は優先順位ではない。「ウェブ健康診断」は検査パターンを絞っているので、何も検出されないことは安全の宣言にならない。近年の仕組み（SPA・API・クラウド・サプライチェーン・パスキーなど）は範囲外と見る（本 skill の整理）。2021 年 3 月以降の更新は頁から確かめていない。
- 使いどころ: 国内の相談者が最初に当たる基礎資料としての位置づけ。優先順位は自分の系で決める、診断は安全の保証にならない（実測の診断の限界を、一次の文で示す）、という 2 点の根拠。
- 備考: 区分の根拠・範囲: 資料の紹介の頁。資料の PDF の本文は取得していない。

### S101 SLSA「Specification v1.2」

> SLSA is a specification for describing and incrementally improving supply chain security, established by industry consensus.

- 媒体・日付: slsa.dev。頁表示「Status: Approved」。取得時点の最新は v1.2。v1.1 の頁は「Retired」の表示
- URL: https://slsa.dev/spec/v1.2/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁フッター「© 2026 The Linux Foundation, under the terms of the Community Specification License 1.0」。帰属を付けて短く引用する
- 要旨（本 skill の言葉）: SLSA は、サプライチェーンのセキュリティを段階的に高めるための仕様で、水準（level）で保証の強さを示す。v1.2 は、成果物のビルドを扱う Build Track に加え、ソースの作り方を扱う Source Track を持つ。v1.1 との違いは、Source Track の追加・脅威モデルの更新・仕様の構成の変更（頁の「What's new」による）。
- 使いどころ: 「SLSA の何段目か」を問われたときの版の確認。v1.1 までの Build Track だけを前提にした記述を、そのまま使わない。

### S102 W3C「Web Authentication: An API for accessing Public Key Credentials - Level 3」

> This specification defines an API enabling the creation and use of strong, attested, scoped, public key-based credentials by web applications, for the purpose of strongly authenticating users.

- 媒体・日付: W3C Recommendation、2026-08-25（Level 3）。前版は Level 2（2021-04-08）・Level 1（2019-03-04）。取得時点の最新が Level 3
- URL: https://www.w3.org/TR/webauthn-3/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に「© 2026 World Wide Web Consortium. W3C liability, trademark and permissive document license rules apply.」。W3C の文書ライセンスに従い、帰属を付けて短く引用する
- 要旨（本 skill の言葉）: 公開鍵の資格情報を、依存当事者（Relying Party）ごとに範囲を限って作り、認証器に結びつけて使う API。ブラウザが認証器へのアクセスを仲介し、ユーザーの同意なしに操作は行われない。同期される多機器の資格情報（いわゆる「同期パスキー」）による、フィッシングに強いサインインの利用場面を 1 章で示す。登録の例は S105。認証器の機能と証明（attestation）の仕様も含む。
- 使いどころ: パスキーの技術的な土台の説明。WebAuthn はパスキーを支える仕様、という位置づけ。依存当事者ごとに範囲が限られる設計。
- 備考: 区分の根拠・範囲: 原文は「scoped」にリンクが付く。リンク記号を除き、空白を原文に合わせた。照合の注記: 空白と、強調記号・リンク記号・商標記号を除いて比較して一致した引用がある（タグや記号が入る位置の空白の差）。
