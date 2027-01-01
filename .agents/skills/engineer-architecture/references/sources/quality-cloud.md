# engineer-architecture 出典台帳: 品質特性・クラウド事業者の指針

`../sources.md` から分けたファイル。S047・S048、S051・S052、S055、S057〜S059、S061の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 品質特性とトレードオフ

### S047 arc42 ドキュメント（10 品質要求）

> you should know what qualities are really important for your stakeholders, in a specific and measurable way.

> Quality scenarios make quality requirements concrete and allow to decide whether they are fulfilled (in the sense of acceptance criteria).

> In literature, the idea of a quality attribute tree has also been described, which puts the generic term "quality" as the root and uses a tree-like refinement of the term "quality".

- 媒体・日付: 頁に日付表示なし
- URL: https://docs.arc42.org/section-10/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。引用元の頁（docs.arc42.org）のライセンスは確認できていない。別に、arc42 のライセンス頁（https://arc42.org/license）は、テンプレートそのものを CC BY-SA 4.0 とし、クレジットの表示・ライセンスへのリンク・変更の明示を求め、組織の外へ翻案を公開するときは同じライセンスで公開する（継承）と述べる（保存原稿で確認）。この条件は、テンプレートについてのもので、本頁の引用や翻案に及ぶとは確認できていないため、本頁は短い引用のみで扱う。 要旨（本 skill の言葉。引用が言うのは、利害関係者にとって本当に重要な品質を具体的・測定可能に把握すべきこと、品質シナリオが品質要求を具体にし満たしたかを判断できるようにすること、文献に品質ツリーという考え方が述べられていること。品質ツリーや品質シナリオを使うべき、は引用の範囲外）: 品質は、具体的・測定可能に把握する。品質シナリオは、要求を具体にする。品質ツリーは、文献にある考え方。 使いどころ（本 skill の整理）: 「速く」「安全に」を測れる形にするとき。 区分の根拠: arc42 の公式文書で、arc42 が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。

### S048 SEI, ATAM: Method for Architecture Evaluation（CMU/SEI-2000-TR-004）

> Because architectures are complex and involve many design tradeoffs.

- 媒体・日付: 2000-08-01
- URL: https://www.sei.cmu.edu/library/atam-method-for-architecture-evaluation/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁に「Request Permission to Use SEI Materials」の導線があり、許諾の条件は確認できなかった。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、アーキテクチャは複雑で、多くの設計上のトレードオフを伴う、という理由づけだけ。抄録は「なぜアーキテクチャの分析が要るか」への答えとして書く（原稿の文脈による本 skill の確認）。ATAM の手順、品質特性との関係は引用の範囲外。報告本文の PDF は未読）: アーキテクチャは複雑で、設計上のトレードオフが多い。 使いどころ（本 skill の整理）: トレードオフを品質特性の言葉で議論する場を設けるとき、トレードオフの存在の紹介として使う。 区分の根拠: SEI（CMU）の公式の報告書頁。方法を述べる文書で、(i)(ii) に当たらない。

### S051 Neal Ford・Rebecca Parsons・Patrick Kua「Building Evolutionary Architectures」（公式サイト）

> Evolutionary architectures make it explicit what "fit" means with as much automation as possible.

- 媒体・日付: evolutionaryarchitecture.com（頁末「© 2017」）
- URL: https://evolutionaryarchitecture.com/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁末は「All rights reserved」。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、進化的アーキテクチャは「適合」の意味を明示し、できる限り自動化する、という点だけ。増分で作ること・適応度関数という語・技術と業務の両方の変化に耐えることは、引用の範囲外）: 進化的アーキテクチャは、「適合」の意味を明示し、できる限り自動化する。自動で測定・検査する方法は、引用の範囲外。 使いどころ（本 skill の整理）: 構造の規則を自動で検査する論点。何を自動で測るかは、本 skill の整理（応用）。 区分の根拠: 書籍の公式サイトで、進化的アーキテクチャが何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。

### S052 Thoughtworks「Fitness function-driven development」

> Fitness functions describe how close an architecture is to achieving an architectural aim.

- 媒体・日付: Thoughtworks の記事（Paula Paul と Rosemary Wang 著）、2019 年 1 月 11 日
- URL: https://www.thoughtworks.com/en-us/insights/articles/fitness-function-driven-development
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。頁末に「© 2026 Thoughtworks, Inc.」とあり、ライセンスの表示は見つけられなかった。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、適応度関数は、アーキテクチャが目的にどれだけ近いかを記述する、という点だけ。テストで構造の目標を測ることは、引用の範囲外）: 適応度関数は、アーキテクチャが目的にどれだけ近いかを記述する。 使いどころ（本 skill の整理）: 適応度関数の定義の紹介。 区分の根拠: 手法を述べる記事の本文で、(i)(ii) に当たらない。記事は進化的アーキテクチャの定義を Ford・Parsons・Kua（2017）から引くが、その二次の引用は取っていない。

### S055 Martin Fowler, "Yagni"

> The common reason why people build presumptive features is because they think it will be cheaper to build it now rather than build it later.

> Even in this happy case, building the presumptive feature incurs two serious costs. The first cost is the cost of delayed value.

- 媒体・日付: martinfowler.com, 2015 年 5 月 26 日。XP に由来する（同記事: "Yagni is a way to refer to the XP practice of Simple Design"、起源は Kent Beck と Chet Hendrickson の会話と脚注にある）
- URL: https://martinfowler.com/bliki/Yagni.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用は、見込みの機能を作る理由と、遅れる価値の費用の部分だけ。作る費用・持ち越す複雑さの費用・変えやすさが前提という話は引用の範囲外）: 今は要らない機能を「先に作ると安い」と思って作るのは、作る費用・遅れる価値の費用・持ち越す複雑さの費用を払う。Yagni は要らないものを作らないことで、設計をしないことではなく、変えやすさ（リファクタリング・テスト）が前提になる。 使いどころ（本 skill の整理）: 過剰設計への批判の定番。「将来のため」の抽象化を止める根拠。変えやすさ（リファクタリング等）が前提だという趣旨も同記事にある（要旨。詳細は記事で確認のこと）。 区分の根拠: 記事の記述。XP 側の原典は未取得。 注意: XP 側の原典は未取得。

## クラウド事業者の指針と配備の原則

### S057 AWS Well-Architected Framework（トップ頁）

> The process for reviewing an architecture is a constructive conversation about architectural decisions, and is not an audit mechanism.

- 媒体・日付: 2026-11-16 最終更新（頁表示）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.html
- URL（原稿）: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.md
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。著作権は Amazon Web Services, Inc. 等に帰属（ページ末尾の Copyright 表記）。再利用の許諾条件は取得時には確認できず。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉）: アーキテクチャのレビューは監査ではなく、判断をめぐる建設的な対話として行う。 使いどころ（本 skill の整理）: レビューを裁く場にしない言い方の根拠。 区分の根拠: Well-Architected の公式文書で、その指針が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。

### S058 AWS Well-Architected Framework（分散するアーキテクチャ）

> Instead of centralizing architecture decisions, distribute architectural capability to the teams that build and operate workloads.

- 媒体・日付: 2026-11-16 最終更新（頁表示）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.html
- URL（原稿）: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.md
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。著作権は Amazon Web Services, Inc. 等に帰属（ページ末尾の Copyright 表記）。再利用の許諾条件は取得時には確認できず。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉。引用が言うのは、判断を中央に集めず、作って運用するチームにアーキテクチャの能力を分ける、という点だけ。標準・参照アーキテクチャ・専門家のレビュー・自動検査で支えることは、引用の範囲外）: アーキテクチャ判断を中央の担当に集めず、作って運用するチームに能力を分ける。 使いどころ（本 skill の整理）: 中央の設計審査会か、チームへの権限委譲かを問われたとき。 区分の根拠: Well-Architected の公式文書で、その指針が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。

### S059 AWS Well-Architected Framework（進化的アーキテクチャ）

> Design for change rather than designing for a fixed end state.

- 媒体・日付: 2026-11-16 最終更新（頁表示）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.html
- URL（原稿）: https://docs.aws.amazon.com/wellarchitected/latest/framework/framework.md
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。著作権は Amazon Web Services, Inc. 等に帰属（ページ末尾の Copyright 表記）。再利用の許諾条件は取得時には確認できず。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉。引用が言うのは、固定の最終形ではなく変化を前提に設計する、という点だけ。判断をなるべく可逆にすること・計測で仮定を検証すること・カナリアやフィーチャーフラグで小さく試すことは、引用の範囲外）: 固定の最終形ではなく変化を前提に設計する。 使いどころ（本 skill の整理）: 最初に完全な設計を求められたとき。 区分の根拠: Well-Architected の公式文書で、その指針が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。

### S061 AWS Well-Architected Framework（信頼性の柱）

> Resilience is the ability of a workload to recover from infrastructure or service disruptions, acquire computing resources dynamically to meet demand, and mitigate disruptions such as misconfigurations or transient network issues.

- 媒体・日付: 頁に日付表示なし（取得日の頁）
- URL: https://docs.aws.amazon.com/wellarchitected/latest/framework/reliability.html
- URL（原稿）: https://docs.aws.amazon.com/wellarchitected/latest/framework/reliability.md
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。著作権は Amazon Web Services, Inc. 等に帰属（ページ末尾の Copyright 表記）。再利用の許諾条件は取得時には確認できず。短い引用のみ・要旨を基本とする。 要旨（本 skill の言葉。引用が言うのは、レジリエンスの定義だけ。信頼性の柱の中心がレジリエンスであること・ほかの柱も信頼性に効くことは、引用の範囲外）: レジリエンスは、障害からの回復、需要に応じた資源の動的な確保、設定の誤りや一時的なネットワークの問題といった障害の緩和を含む能力。数値目標はこの頁の引用範囲では確認していない。 使いどころ（本 skill の整理）: レジリエンスを、回復だけでなく、資源の確保と障害の緩和まで含めて説明するとき。可用性との関係の説明は、引用の範囲外。復旧時間は、回復の側面を測る指標の 1 つとして扱う（本 skill の整理）。 区分の根拠: Well-Architected の公式文書で、その指針が何であるかの一次資料なので A（(i)(ii) に当たらない。成果の主張や他の手法との比較は一般化しない）。
