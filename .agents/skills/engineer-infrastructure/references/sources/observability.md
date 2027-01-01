# engineer-infrastructure 出典台帳（可観測性・計測）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 可観測性・計測（golden signals・USE・OpenTelemetry・Prometheus・3 本柱の議論）

### S018 Rob Ewaschuk「Monitoring Distributed Systems」（SRE 書籍 第 6 章、4 つの golden signals）

> The four golden signals of monitoring are latency, traffic, errors, and saturation. If you can only measure four metrics of your user-facing system, focus on these four.

- 媒体・日付: 『Site Reliability Engineering』初版 第 6 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/monitoring-distributed-systems/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 利用者に面したシステムで 4 つしか測れないなら、遅延・トラフィック・エラー・飽和を測る。遅延は成功した要求と失敗した要求を分けて見る。 使いどころ（本 skill の整理）: 最初に置く計測の選び方。資源側の USE（S019）との対比。 自称: Google の SRE の経験に基づく指針で、その会社の自称を含む。

### S019 Brendan Gregg「The USE Method」

> For every resource, check utilization, saturation, and errors. It's intended to be used early in a performance investigation, to identify systemic bottlenecks.

- 媒体・日付: brendangregg.com、頁末「Last updated: 24-Aug-2017」。頁の更新欄に「It was published in ACMQ as Thinking Methodically about Performance (2012)」とある
- URL: https://www.brendangregg.com/usemethod.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁にライセンス表示なし。未確認・短い引用に留める。 要旨（本 skill の言葉）: 資源（CPU・ディスク・バスなど）ごとに、利用率（忙しかった時間の割合）・飽和（さばけずに待っている仕事の量）・エラーを確かめる。調査の早い段階で、系全体のボトルネックを見つけるための方法。頁の「8 割の問題を 5% の労力で」は本人の経験の主張で、一般化しない。 使いどころ（本 skill の整理）: 性能の調査の最初の一手。要求側の golden signals（S018）との使い分け。

### S020 Prometheus「Instrumentation」（オンライン処理の主要な指標）

> The key metrics in such a system are the number of performed queries, errors, and latency.

> Online-serving systems should be monitored on both the client and server side.

- 媒体・日付: Prometheus 公式文書（Best practices）。頁に日付表示なし
- URL: https://prometheus.io/docs/practices/instrumentation/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッターは「All components are available under the Apache 2 License」。頁の原稿がある `prometheus/docs` リポジトリの LICENSE は Apache License 2.0（取得して確認）。短い引用に留める。 要旨（本 skill の言葉）: 即時の応答を待たれる系（オンライン処理）では、リクエスト数・エラー・遅延が主要な指標で、処理中の数も役に立つ。クライアント側とサーバー側の両方で測り、食い違いを調査の手がかりにする。オフライン処理・バッチは別の型で測る。 使いどころ（本 skill の整理）: 最初に何を計測するかを決める相談。

### S021 OpenTelemetry「Signals」

> Signals are system outputs that describe the underlying activity of the operating system and applications running on a platform.

- 媒体・日付: OpenTelemetry 公式文書。頁表示「Last modified March 10, 2026」
- URL: https://opentelemetry.io/docs/concepts/signals/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッター「© 2019-present OpenTelemetry Authors | Docs CC BY 4.0」。帰属を付けて短く引用する。 要旨（本 skill の言葉）: 信号は、OS とアプリの動きを外から見るための出力。頁が挙げる現行の信号は traces・metrics・logs・baggage で、events（log の一種）と profiles は開発中・提案段階と書かれている（取得時点の記述）。 使いどころ（本 skill の整理）: 「何を計測するか」を信号の種類で整理するとき。profiles の扱いは時点情報として断る。

### S022 OpenTelemetry「Observability primer」（可観測性と SLI・SLO）

> Observability lets you understand a system from the outside by letting you ask questions about that system without knowing its inner workings.

> A good SLI measures your service from the perspective of your users.

- 媒体・日付: OpenTelemetry 公式文書。頁表示「Last modified April 23, 2026」
- URL: https://opentelemetry.io/docs/concepts/observability-primer/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Docs CC BY 4.0。 要旨（本 skill の言葉）: 可観測性は、内部を知らなくても外から問いを立てて系を理解できる性質。そのためには計装が要る。SLI は利用者の側から測るのがよく、SLO は SLI を事業上の価値に結びつけて信頼性を組織に伝える手段だと説明する。 使いどころ（本 skill の整理）: 監視（決めた項目を見る）と可観測性（未知の問いに答える）の違いを説明するとき。SLI を内部の資源ではなく利用者の体験で選ぶ根拠。

### S023 OpenTelemetry「Semantic Conventions」

> The benefit of using Semantic conventions is in following a common naming scheme that can be standardized across a codebase, libraries, and platforms.

- 媒体・日付: OpenTelemetry 公式文書。頁表示「Last modified September 28, 2026」
- URL: https://opentelemetry.io/docs/concepts/semantic-conventions/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Docs CC BY 4.0。 要旨（本 skill の言葉）: 操作やデータの種類ごとに共通の名前（属性名）を決めておくと、コード・ライブラリ・基盤をまたいで同じ名前で集計できる。traces・metrics・logs・profiles・resources のそれぞれに規約がある。 使いどころ（本 skill の整理）: 計測の名前を各チームが勝手に付けている相談。独自の名前を作る前に既存の規約を確かめる根拠。

### S024 OpenTelemetry「Sampling」（標本化の理由と head / tail）

> Sampling is one of the most effective ways to reduce the costs of observability without losing visibility.

> Tail sampling is where the decision to sample a trace takes place by considering all or most of the spans within the trace.

- 媒体・日付: OpenTelemetry 公式文書。頁表示「Last modified October 16, 2025」
- URL: https://opentelemetry.io/docs/concepts/sampling/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Docs CC BY 4.0。 要旨（本 skill の言葉）: trace は全件を残さなくても、代表性のある標本で系を観察できる。head sampling は早い段階（trace ID と割合）で決め、単純で効率がよい。tail sampling は trace のほぼ全体を見てから決めるので、「エラーを含む trace は必ず残す」「遅い trace を残す」といった条件を使える。代わりに仕組みが重い。 使いどころ（本 skill の整理）: 計測の費用を下げたい相談。フィルタや集約と違い、標本化は代表性を保つという区別。

### S025 Prometheus「Metric and label naming」

> refer to a single unit (e.g. do not mix seconds with milliseconds) and to a single quantity (e.g. do not mix request size with request duration).

> Remember that every unique combination of key-value label pairs represents a new time series, which can dramatically increase the amount of data stored.

- 媒体・日付: Prometheus 公式文書（Best practices）。頁に日付表示なし
- URL: https://prometheus.io/docs/practices/naming/
- URL（原稿）: https://github.com/prometheus/docs/blob/main/docs/practices/naming.md（頁の編集リンク）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッターは「All components are available under the Apache 2 License」。頁の原稿がある `prometheus/docs` リポジトリの LICENSE は Apache License 2.0（取得して確認）。短い引用に留める。 要旨（本 skill の言葉）: 1 つの指標は 1 つの単位・1 つの量にし、基本単位（秒・バイト）を使い、単位を接尾辞で示す（累積の数は `_total`）。ラベルの組み合わせごとに時系列が増えるので、利用者 ID やメールアドレスのような値の種類が多いもの（高カーディナリティ）をラベルにしない。 使いどころ（本 skill の整理）: 計測の名前と、費用が膨らむ原因（ラベルの爆発）の説明。 区分の根拠・範囲: 1 つ目の引用は箇条の「A metric name... ...MUST」に続く部分で、文の頭を省いている。

### S026 Prometheus「Histograms and summaries」

> If you can, use native histograms and prefer them over both classic histograms and summaries.

> Quantiles, whether calculated by the instrumented binary or on the Prometheus server, are estimated.

- 媒体・日付: Prometheus 公式文書（Best practices）。頁に日付表示なし
- URL: https://prometheus.io/docs/practices/histograms/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッターは「All components are available under the Apache 2 License」。頁の原稿がある `prometheus/docs` リポジトリの LICENSE は Apache License 2.0（取得して確認）。短い引用に留める。 要旨（本 skill の言葉）: 分布の計測は、使えるなら native histogram を選ぶ。summary は分位点をクライアント側で計算するので、あとから別の窓・別の分位点で計算し直せず、複数のインスタンスの分位点を集約できない（頁の記述。逐語は文の途中で切れるため要旨に留める）。分位点は、計測する側のプログラムで計算しても Prometheus のサーバーで計算しても推定値と書く（引用 2）。誤差の出どころの区別（バケットの切り方など）は引用の範囲外。 使いどころ（本 skill の整理）: 「p99 を全インスタンスで出したい」相談。Prometheus の histogram と summary の文脈で、分位点が推定値であることの根拠。平均だけで遅延を語る話は、本 skill の整理。native histogram は Prometheus の機能名なので、製品の比較にはしない。

### S027 Charity Majors「Observability is a Many-Splendored Definition」（可観測性の定義）

> observability applied to software systems means having the ability to ask any question of your systems - understand any user's behavior or subjective experience - without having to predict that question, behavior or experience in advance.

> Observability is a borrowed term from mechanical engineering/control theory.

- 媒体・日付: charity.wtf（現在は Substack 上）、頁表示 Mar 03, 2020
- URL: https://charity.wtf/2020/03/03/observability-is-a-many-splendored-thing/（取得時に https://charity.wtf/p/observability-is-a-many-splendored-thing へ転送）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁末「© 2026 Charity Majors」。短い引用に留める。 要旨（本 skill の言葉）: 可観測性は制御理論から借りた語で、外から問いを投げて内部の状態を理解できるかを指す。ソフトウェアでは、事前に予想しなかった問い（未知の未知）にも答えられることを言う。メトリクス・ログ・トレースはデータの型で、可観測性そのものではない、と本人は書く。 使いどころ（本 skill の整理）: 監視と可観測性の区別。著者は可観測性の製品の会社 Honeycomb の共同創業者で、その立場からの主張である。 利害: 著者は可観測性の製品の会社 Honeycomb の共同創業者で、その立場からの定義である。

### S029 Peter Bourgon「Metrics, tracing, and logging」

> I think that the defining characteristic of metrics is that they are aggregatable

> I think that the defining characteristic of logging is that it deals with discrete events.

> I think that the single defining characteristic of tracing , then, is that it deals with information that is request-scoped.

- 媒体・日付: 個人ブログ、2017 年 2 月 21 日（頁の表示。2017 Distributed Tracing Summit に出た日の記事）
- URL: https://peter.bourgon.org/blog/2017/02/21/metrics-tracing-and-logging.html
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 計測（metrics）は集計できること、ログは個々の出来事を扱うこと、トレースは 1 つの要求の範囲に結びつくこと、をそれぞれの決め手とし、3 つを重なりのある図で整理した。運用の負担は計測が軽く、ログが重く、トレースはその間とも書く。 使いどころ（本 skill の整理）: 「3 本柱」の出どころとしてよく挙げられる記事の原文。ただしこの記事の本文に「pillar」の語は 0 件で、Bourgon は「柱」とは言っていない。「3 本柱」の命名者を Bourgon とする言い方（Majors のブログや検索の要約にある）は、この台帳の調査では確かめていない（U）。

### S030 Cindy Sridharan「Monitoring and Observability」

> What is the difference between "monitoring" and "observability", if any?

> whitebox monitoring is for the known, hard failure modes of a system

> "Observability" isn't a substitute for "monitoring" nor does it obviate the need for "monitoring"; they are complementary.

- 媒体・日付: Medium、2017 年 9 月 5 日（頁の表示）
- URL: https://copyconstruct.medium.com/monitoring-and-observability-8417d1952e1c（直接の取得は 403）
- URL（原稿）: https://web.archive.org/web/20231104150559/https://copyconstruct.medium.com/monitoring-and-observability-8417d1952e1c（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 監視と可観測性の違いを問い、内部の情報に基づく監視は「事前に分かっている、はっきりした壊れ方」に向くとする。監視は系の全体の健康を示すのに向き、「全部を監視する」は反面の型になりうる。可観測性は、予想できない壊れ方を、文脈を持った細かい事実から調べる（デバッグする）ためのもの。可観測性は監視の代わりではなく、両者は補い合うと書く。道具を入れても使われない例を挙げ、道具の成否は組織・文化・人・既存の道具で決まるとも書く。可観測性の語は、数年前に Twitter の技術ブログで初めて見たと書く。 使いどころ（本 skill の整理）: 監視と可観測性を対立させない根拠（補い合う）。「全部を計測する」相談への留保。Sridharan の書籍『Distributed Systems Observability』は取得していない（U）。 区分の根拠・範囲: 保存版の原文と一致。元サイトの現行の頁は 403 で未確認。

### S031 Ben Sigelman「The "Three Pillars of observability" that weren't」

> First things first: Metrics, Logs, and Traces are not "the three pillars of observability." They are just the raw materials - the *telemetry* - and we must reframe our discussion of observability around use cases and problems-to-solve.

- 媒体・日付: Medium（LightstepHQ）、2021 年 3 月 20 日。もとは X（Twitter）の連投と頁にある
- URL: https://medium.com/lightstephq/the-three-pillars-of-observability-that-werent-435bbe22a27c
- URL（原稿）: https://web.archive.org/web/20250813211245/https://medium.com/lightstephq/the-three-pillars-of-observability-that-werent-435bbe22a27c（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 計測・ログ・トレースは可観測性の「柱」ではなく原材料（テレメトリ）にすぎない。議論を、使い道と解く問題（新しい機能を安心して出す、SLO の違反を減らす）から組み直すべきだと書く。 使いどころ（本 skill の整理）: 「3 種類のデータをそろえたから可観測性がある」という相談への留保。製品の選定の助言には使わない。 区分の根拠・範囲: 保存版の原文と一致。 利害: 頁の著者欄に Lightstep の共同創業者・CEO、OpenTelemetry・OpenTracing の共同の作り手とある。連投の中に自社の製品への言及があり、その部分は引用していない。

### S032 Charity Majors「How many pillars of observability can you fit on the head of a pin?」

> "Signal" is a technical term. "Pillar" is a marketing term.

> When engineers talk about pillars of observability, they're just talking about signals and signal types, and "pillar" is a perfectly acceptable colloquialism for "signal".

- 媒体・日付: charity.wtf（現在は Substack 上）、頁表示 Oct 30, 2025。1 つ目は記事の副題
- URL: https://charity.wtf/2025/10/30/the-pillar-is-a-lie/（取得時に https://charity.wtf/p/the-pillar-is-a-lie へ転送）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 頁末「© 2026 Charity Majors」。短い引用のみ。 要旨（本 skill の言葉）: 「柱」は売るための言葉で、技術の言葉は「シグナル」だと書く。技術者が「柱」と言うのは信号の種類の口語で構わないが、売り手が「柱」と言うときは別の製品を売ろうとしている。「プロファイリングは 4 本目の柱か」は技術の問いでなく、ある会社の売り込みについての問いだ、とも書く。信号の種類ごとに別の保存先に分けると、同じ情報を何重にも持ち、つなぎ目が上級者の頭の中にしか残らない、と批判する。 使いどころ（本 skill の整理）: 可観測性の語の流行を整理する。信号の種類ごとに道具が分かれ、調べるときに行き来している相談への見立て（つなぎ目のデータを残す）。製品の選定の助言には使わない。 区分の根拠: 3 本柱という言い方への批判の側の主張なので C（この台帳の凡例では批判・留保の側を C とする）。 利害: Majors は記事の中で Honeycomb を自分の側の会社として挙げ、その保存の方式（unified storage）を推している（可観測性の製品の会社の共同創業者。S027）。製品の宣伝の部分と、俗語を含む文は引用していない。
