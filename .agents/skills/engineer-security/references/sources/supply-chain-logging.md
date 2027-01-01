# engineer-security 出典台帳（依存・ログと検知）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 依存とサプライチェーン

### S044 SLSA「About SLSA」（何を解き、何を解かないか）

> SLSA does not tell you whether the developers writing the source code followed secure coding practices.

> SLSA does not address organizations that intentionally produce malicious software, but it can reduce insider risks within an organization you trust.

- 媒体・日付: slsa.dev v1.2 の「About SLSA」
- URL: https://slsa.dev/spec/v1.2/about
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁フッター「© 2026 The Linux Foundation, under the terms of the Community Specification License 1.0」。帰属を付けて短く引用する
- 要旨（本 skill の言葉）: SLSA は、成果物が改ざんされていないこと、ソースへ遡れることの確信を得るための共通語彙と、段階的な改善の手引き。頁は、過去の大きな攻撃を例に挙げて必要性を述べるが、事例の再現には使わない。
- 使いどころ: SLSA の目的の説明。

### S045 SLSA「Tracks」と「Guiding principles」

> The primary purpose of the build track is to enable verification that the artifact was built as expected.

> Use levels to communicate security state and to encourage a large population to improve its security stance over time.

- 媒体・日付: slsa.dev v1.2（Tracks と Guiding principles の 2 頁）
- URL: https://slsa.dev/spec/v1.2/tracks
- URL: https://slsa.dev/spec/v1.2/principles
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁フッター「© 2026 The Linux Foundation, under the terms of the Community Specification License 1.0」。帰属を付けて短く引用する
- 要旨（本 skill の言葉）: ビルドの水準は、成果物の「来歴（provenance、何者が・どの手順で・何を入力にして作ったか）」の信頼性が、存在するだけの段階から、ビルドと来歴と成果物の改ざんへの防御が増す段階へ上がる。消費者は、期待する来歴を決め、実際の来歴と照合する。実装（期待の決め方・来歴の形式・検証の時点・失敗時の扱い）は、エコシステムや組織が決める。設計の原則として、信頼するのはプラットフォームで成果物は検証する、個人でなくコードを信頼する、推測より証明（attestation）を選ぶ、が挙がる。
- 使いどころ: 「署名すれば足りる」ではなく、来歴を検証側で照合する設計として説明する。SSDF（S096・S097）との対応は、頁が「SSDF への取り組みを測る手段」と述べる範囲で触れる。
- 備考: 区分の根拠・範囲: 1 つ目は Tracks の頁、2 つ目は Guiding principles の頁。

### S046 OpenSSF「Concise Guide for Developing More Secure Software」

> Do not push secrets to a repository.

> Tools shouldn't be the only mechanism, but they scale.

> Review before accepting changes.

- 媒体・日付: OpenSSF Best Practices Working Group。頁に「2023-06-14」の版日。取得した頁は、「cooldown」「polyfill.io の 2024 年の件」など後年の語を含むため、改訂を重ねた版と見られる（改訂日は頁に表示なし）
- URL: https://best.openssf.org/Concise-Guide-for-Developing-More-Secure-Software
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に再利用条件の表示なし（フッターは lfprojects.org の規約を指す）。未確認・短い引用に留める
- 要旨（本 skill の言葉）: 開発者向けの短い一覧。特権を持つ開発者の多要素認証、CI での道具の併用（道具だけに頼らない）、依存の選定前の評価（名前の取り違えを避ける）、パッケージ管理、自動テスト（否定的な試験を含む）、依存の脆弱性の監視と更新（公開直後は少し待つ運用に言及）、リポジトリに秘密を置かない、変更の審査、脆弱性の報告方法の明記、リリースの署名、SBOM、メモリ安全な言語の優先、本番のサイトが読み込む資源を自分のドメインに限る、などを並べる。道具やサービスは例示で、推奨ではないと頁が断る。
- 使いどころ: 小さなチームが最初に点検する項目の見取り図。項目ごとの深さは、OWASP の cheat sheet・SLSA・DS-202（S068）で補う。
- 備考: 照合の注記: 空白と、強調記号・リンク記号・商標記号を除いて比較して一致した引用がある（タグや記号が入る位置の空白の差）。

### S047 OpenSSF「Concise Guide for Evaluating Open Source Software」

> Every new dependency increases the attack surface (a subversion of the new dependency, or its transitive dependencies, may subvert the system).

> Unmaintained software is a risk; most software needs continuous maintenance.

- 媒体・日付: OpenSSF Best Practices Working Group。頁に「2025-03-28」の版日
- URL: https://best.openssf.org/Concise-Guide-for-Evaluating-Open-Source-Software
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁に再利用条件の表示なし（フッターは lfprojects.org の規約を指す）。未確認・短い引用に留める
- 要旨（本 skill の言葉）: 依存を足す前の評価の表。必要性（既存部品で足りないか）、真正性（本物の配布元か・名前の取り違えがないか）、保守と持続性（直近 12 か月の活動・リリースの有無）などを項目に分ける。頁は、道具や数値を例示とし、「優れた OSS でも一部の問いに弱いことがある」と断る。
- 使いどころ: 依存の追加の可否を、機能比較ではなく、攻撃面・真正性・保守の 3 点で整理するとき。

### S048 NTIA「The Minimum Elements For a Software Bill of Materials (SBOM)」（2021 年 7 月 12 日）

> SBOMs alone will not address the multitude of software supply chain and software assurance concerns faced by the ecosystem today.

- 媒体・日付: 米国 NTIA（商務省）の報告書、頁の表示は July 12, 2021（大統領令 14028 に基づく）
- URL: https://www.ntia.doc.gov/report/2021/minimum-elements-software-bill-materials-sbom（PDF は https://www.ntia.doc.gov/files/ntia/publications/sbom_minimum_elements_report.pdf）。いずれも取得時に ntia.gov へ転送された（公開機関の同一ドメインで確認）
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（米政府の出版物。引用は短く）
- 要旨（本 skill の言葉）: SBOM は、既知の脆弱性への対応を速く良くするが、供給網・ソフトウェアの保証の問題を単独で解決しない。「万能薬はない」と認める。報告が定める最低限の要素は、現時点で実現可能な範囲で、今後の拡張が起きる、とする。
- 使いどころ: SBOM の限界の、推進側の自己説明の一次（2021 年）。
- 備考: 区分の根拠・範囲: SBOM の最低要素を定める側の、自己の限界の説明。

### S049 CISA「2025 Minimum Elements for a Software Bill of Materials (SBOM)」の公開意見募集の頁（2025 年 8 月 22 日）

> CISA is requesting public comment on its updated guidance on Software Bill of Materials (SBOM) to reflect the current state of maturity in software transparency and supply chain security.

- 媒体・日付: CISA の頁、Publish Date August 22, 2025。意見募集の期間は 2025 年 10 月 3 日まで（頁の表示）
- URL: https://www.cisa.gov/resources-tools/resources/2025-minimum-elements-software-bill-materials-sbom
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（米政府の出版物。引用は短く）
- 要旨（本 skill の言葉）: 2021 年の NTIA の最低要素を土台に、ソフトウェアの透明性と供給網の安全の成熟度の現状に合わせた更新の草案への意見を募った。機械で処理できる形式の必要が増した、と書く。
- 使いどころ: SBOM の要素が時点で変わる文書である根拠。skill は版を固定せず、出典の版と日付を示す。
- 備考: 区分の根拠・範囲: 頁の記述。この更新の草案が確定したかは未確認。末尾の未検証の表を見る。

### S050 米国 Cyber Safety Review Board「Review of the December 2021 Log4j Event」（2022 年 7 月 11 日）

> The Board spoke with representative groups for organizations currently using SBOMs in their environments, and none reported having leveraged them to identify vulnerable deployments of Log4j. As designed today, SBOMs are limited, for example by variances in field descriptions and a lack of version information about catalogued components

- 媒体・日付: Cyber Safety Review Board の報告書、Publication: July 11, 2022（表紙の表示）
- URL: https://www.cisa.gov/sites/default/files/publications/CSRB-Report-on-Log4-July-11-2022_508.pdf
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（米政府の出版物。引用は短く）
- 要旨（本 skill の言葉）: 聞き取った SBOM の利用組織のうち、Log4j の脆弱な展開の特定に SBOM を活用したと報告した組織はなかった。現状の SBOM は、項目の記述のばらつきや、部品の版の情報の欠如で限界があり、取り込み側の自動化も難しい。報告書は別の箇所で、正確な資産とアプリケーションの一覧の維持を勧告する（勧告 6）。
- 使いどころ: SBOM の実務の限界の、公的な報告書の一次。個別の脆弱性の中身（攻撃・悪用の方法）は引用しない。設計の教訓は「依存の把握に、形式だけでなく運用・資産の一覧が要る」。
- 備考: 区分の根拠・範囲: 公的な報告書の記述。ヒアリングした組織の自己申告に基づく。

### S051 Xia ほか「An Empirical Study on Software Bill of Materials: Where We Stand and the Road Ahead」（arXiv 2301.05362、2023 年）

> Although there are significant efforts from academia and industry to facilitate SBOM development, it is still unclear how practitioners perceive SBOMs and what are the challenges of adopting SBOMs in practice.

- 媒体・日付: arXiv のプレプリント（著者は CSIRO's Data61 など）。掲載された会議の有無・年は、取得した PDF から確認していない（ICSE 2023 とされるが未確認）
- URL: https://arxiv.org/pdf/2301.05362
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 表示なし（arXiv の頁のライセンス表示は未確認）。引用は短く
- 要旨（本 skill の言葉）: 学界・産業界の取り組みは多いが、実務者が SBOM をどう見ていて、採用の課題が何かは不明だった。17 人の聞き取りと 65 人の調査（15 か国）の混合の方法で、26 の見解を 3 つの話題に整理した。
- 使いどころ: SBOM の課題が、実務者の聞き取りに基づく研究の主題になっている（実務で課題が残る）ことの根拠。26 の見解の中身は読み込んでいない。
- 備考: 区分の根拠・範囲: 要旨の原文。研究の結果は取得したが、ここでは要旨のみ使う。

## ログと検知

### S052 OWASP Top 10:2025 の「安全でない設計」（A06）と「ログと警報」（A09）

> Note that there is a difference between insecure design and insecure implementation.

> Insecure design is a broad category representing different weaknesses, expressed as "missing or ineffective control design."

> Great logging with no alerting is of minimal value in identifying security incidents.

- 媒体・日付: OWASP Top 10:2025 の A06（Insecure Design）の頁と序文（A09 の説明）
- URL: https://top10.owasp.org/2025/A06_2025-Insecure_Design/
- 取得日: 2026-11-21
- 検証区分: A
- ライセンス: 頁末に「This work is licensed under a Creative Commons Attribution 3.0 Unported License」（Top 10 の版の頁）。短い引用に留める
- 要旨（本 skill の言葉）: 設計の欠陥と実装の欠陥は、原因・起きる時期・直し方が違うので、分けて扱う。安全でない設計は「欠けている、または効かない制御の設計」を指し、他の項目の原因のすべてではない。A06 の頁は、脅威モデリング・安全な設計のパターン・参照アーキテクチャの使用の増加を求める。ログを取るだけで警報が無ければ、事故の発見への価値は小さい（A09 の名称が「monitoring」から「alerting」に変わった理由）。
- 使いどころ: 設計と実装の区別。ログと警報の分担
- 備考: 区分の根拠・範囲: 1・2 つ目は A06 の頁。3 つ目は序文 https://top10.owasp.org/2025/0x00_2025-Introduction/ の A09 の説明。
