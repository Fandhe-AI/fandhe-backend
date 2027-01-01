# engineer-infrastructure 出典台帳（SLO・警報と当番）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## SLI・SLO・error budget

### S001 Chris Jones・John Wilkes・Niall Murphy（with Cody Smith）「Service Level Objectives」（SRE 書籍 第 4 章）

> a target value or range of values for a service level that is measured by an SLI.

> An easy way to tell the difference between an SLO and an SLA is to ask "what happens if the SLOs aren't met?": if there is no explicit consequence, then you are almost certainly looking at an SLO.

- 媒体・日付: 『Site Reliability Engineering』初版 第 4 章、sre.google の公開版（頁表示 © 2017 Google, Inc.、O'Reilly Media 刊）
- URL: https://sre.google/sre-book/service-level-objectives/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: SLI は提供している水準を測る量、SLO は SLI に対する目標の値や範囲、SLA は利用者との契約で、外したときの結果（返金・違約など）を伴う。外したときの明示の結果が無ければ、それは SLO である。 使いどころ（本 skill の整理）: SLI・SLO・SLA の区別。SLA の法的な効力には踏み込まない（法令・契約は対象外） 区分の根拠・範囲: 1 つ目は「An SLO is a service level objective」の後のコロンに続く定義の部分。原稿ではコロンの前に空白が入るため、コロンの後から引いた。

### S002 Chris Jones・John Wilkes・Niall Murphy（with Cody Smith）「Service Level Objectives」（SLO の数と内部の余裕）

> Choose just enough SLOs to provide good coverage of your system's attributes. Defend the SLOs you pick: if you can't ever win a conversation about priorities by quoting a particular SLO, it's probably not worth having that SLO.

> Using a tighter internal SLO than the SLO advertised to users gives you room to respond to chronic problems before they become visible externally.

- 媒体・日付: 『Site Reliability Engineering』初版 第 4 章、sre.google の公開版（頁表示 © 2017 Google, Inc.、O'Reilly Media 刊）
- URL: https://sre.google/sre-book/service-level-objectives/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: SLO は少なく、優先順位の議論で使えるものだけにする。利用者に示す SLO より内部の SLO を厳しくしておくと、外から見える前に慢性の問題に手を打てる。 使いどころ（本 skill の整理）: SLO を何本置くか。外向けと内向けの目標を分ける判断。 区分の根拠・範囲: 1 つ目の直後の脚注番号「17」は引用に含めていない。

### S003 Marc Alvidrez「Embracing Risk」（SRE 書籍 第 3 章、100% は目標にしない・ある点を超えると害になる）

> 100% is probably never the right reliability target: not only is it impossible to achieve, it's typically more reliability than a service's users want or notice.

> It turns out that past a certain point, however, increasing reliability is worse for a service (and its users) rather than better!

- 媒体・日付: 『Site Reliability Engineering』初版 第 3 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/embracing-risk/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 100% の信頼性は達成できず、利用者が求めも気づきもしない水準である。サービスの性質を、事業が取れるリスクに合わせる。ある点を超えると、信頼性を上げることはサービスにも利用者にも害になる（機能を出す速さを削り、費用を跳ね上げる）。章は、開発と SRE の間の落としどころが、ふつうは関わった技術者どうしの交渉のうまさで決まっているにすぎないことを、error budget を置く理由に挙げる。 使いどころ（本 skill の整理）: 可用性の目標を相談者と決める論点。「5 つの 9」を目標にしない根拠を推進側の原文で示す。目標値そのものは相談者が決める。序章の同じ趣旨の文と、error budget に経営の後ろ盾が要るという留保は S115。

### S004 Marc Alvidrez「Embracing Risk」（error budget）

> The error budget provides a clear, objective metric that determines how unreliable the service is allowed to be within a single quarter. This metric removes the politics from negotiations between the SREs and the product developers when deciding how much risk to allow.

> as long as the system's SLOs are met, releases can continue.

- 媒体・日付: 『Site Reliability Engineering』初版 第 3 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/embracing-risk/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: error budget は、SLO から決まる「この期間にどこまで失敗してよいか」の量。開発と運用がリスクの量で揉めるのを、データで決める形に変える。SLO を守っている間は公開を続け、使い切ったら公開を止めて信頼性に投資する、という制御の輪になる。 使いどころ（本 skill の整理）: error budget の導入と、その方針の合意。経営の合意が無いと機能しない、という推進側自身の留保は S115。

### S005 Steven Thurgood・David Ferguson（with Alex Hidalgo・Betsy Beyer）「Implementing SLOs」（ワークブック 第 2 章）

> we generally recommend treating the SLI as the ratio of two numbers: the number of good events divided by the total number of events.

> Our experience has shown that 100% reliability is the wrong target

- 媒体・日付: 『The Site Reliability Workbook』第 2 章、sre.google の公開版（頁表示 © 2018）
- URL: https://sre.google/workbook/implementing-slos/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: SLI は「良い事象の数 ÷ 全事象の数」の比で表すのを勧める（成功した HTTP 要求の割合など）。0〜100% で揃うので、SLO と error budget に繋げやすい。 使いどころ（本 skill の整理）: SLI の定義の型。何を「良い事象」とするかの議論。 自称: 「Our experience has shown」は Google の経験の記述で、その会社の自称。

### S006 Steven Thurgood「Example Error Budget Policy」（ワークブック 付録 B、例の文書）

> This policy is not intended to serve as a punishment for missing SLOs. Halting change is undesirable; this policy gives teams permission to focus exclusively on reliability when data indicates that reliability is more important than other product features.

- 媒体・日付: 『The Site Reliability Workbook』付録 B、sre.google の公開版（文書内の表示は Date 2018-02-19、架空の「Example Game Service」の方針）
- URL: https://sre.google/workbook/error-budget-policy/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: error budget の方針は罰ではない。データが信頼性を優先すべきと示したとき、機能より信頼性に集中してよい、という許可を与える。例では、直近 4 週の予算を超えたら、最優先の修正とセキュリティの修正以外の変更を止める（4 週は例の値）。 使いどころ（本 skill の整理）: error budget の方針文書の書き方。止める条件・例外・見直しの日付を書く。 区分の根拠・範囲: 例の文書。Google の実際の方針ではない。

### S007 Treynor・Dahlin・Rau・Beyer「The Calculus of Service Availability」

> A service cannot be more available than the intersection of all its critical dependencies.

> If you have a critical dependency that does not offer enough 9s (a relatively common challenge!), you must employ mitigation to increase the effective availability of your dependency

- 媒体・日付: ACM Queue Vol. 15, issue 2、2017 年 5 月 17 日（頁の表示）
- URL: https://queue.acm.org/detail.cfm?id=3096459（直接の取得は 403）
- URL（原稿）: https://web.archive.org/web/20250105182530/https://queue.acm.org/detail.cfm?id=3096459（Internet Archive の保存版）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「Copyright © 2017 held by owner/author. Publication rights licensed to ACM.」（頁の表示）。引用は短く。 要旨（本 skill の言葉）: サービスの可用性は、欠かせない依存先すべての可用性を超えられない。Google の社内の目安は、依存先に自分より 9 を 1 つ多く求める「rule of the extra 9」。足りない依存先は、キャッシュ・失敗時に開く・品位を落として動く、などで実効の可用性を上げる。依存の段ごとに 9 を足していく、という読み方は誤りだとも書く。可用性は障害の頻度と長さ（検知と復旧の時間）の関数とする。 使いどころ（本 skill の整理）: 高すぎる SLO が成り立たない条件（依存先の可用性の上限）の根拠。相談者の目標値を出すのでなく、依存先の可用性から上限を算術で確かめる使い方（計算は本 skill の整理として明記）。 区分の根拠・範囲: 保存版の原文と一致。元サイトの現行の頁は 403 で未確認。

### S008 AJ Ross・Matt Brown「Available . . . or not? That is the question—CRE life lessons」（Google Cloud blog）

> Rather than simply describing the target as a fixed number of nines, it's possible to relate the numeric target to the user experience in terms of total allowable downtime, frequency and duration of failure.

- 媒体・日付: Google Cloud blog、2017 年 1 月 27 日（頁の表示。2 人とも Customer Reliability Engineer）
- URL: https://cloud.google.com/blog/products/gcp/available-or-not-that-is-the-question-cre-life-lessons
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: 可用性の目標を「9 がいくつ」とだけ言うのでなく、許される停止の合計・障害の頻度・長さで利用者の体験に結びつけて言う。99.9% で 30 日なら 43.2 分が error budget、という算術を示す。記事はこの計画に MTBF・MTTR（平均）を使っている。 使いどころ（本 skill の整理）: 「9 の数」を利用者の体験に言い換える根拠。あわせて揺り戻しの例として使う: 2017 年の Google のこの記事は平均の MTTR で計画を立てるが、2021 年の Google の報告書（S116）は MTTR が判断に向かないと示す。2 つの文書の指標の扱いは食い違う（同年の S007 も MTTR を使って算術をしている）。Google の社内で扱いが変わったかどうかは未確認で、Davidovič の報告書は 1 人の著者の分析である。


## 警報と当番

### S009 Rob Ewaschuk「Monitoring Distributed Systems」（SRE 書籍 第 6 章、症状と原因）

> Your monitoring system should address two questions: what's broken, and why? The "what's broken" indicates the symptom; the "why" indicates a (possibly intermediate) cause.

- 媒体・日付: 『Site Reliability Engineering』初版 第 6 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/monitoring-distributed-systems/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 監視は「何が壊れているか（症状）」と「なぜか（原因）」の 2 つに答える。人を呼ぶ警報は症状に寄せ、単純で、明確な失敗を表すものにする。 使いどころ（本 skill の整理）: 警報を症状で鳴らすか原因で鳴らすか。ダッシュボードと警報の役割分担。 自称: 監視と警報の指針は Google の SRE の経験に基づく記述で、その会社の自称を含む。

### S010 Rob Ewaschuk「Monitoring Distributed Systems」（ページすべきもの）

> Every page should be actionable. Every page response should require intelligence. If a page merely merits a robotic response, it shouldn't be a page.

- 媒体・日付: 『Site Reliability Engineering』初版 第 6 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/monitoring-distributed-systems/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 人を起こす通知は、急いで対応でき、判断を要するものに限る。決まった手順で済む対応なら、通知でなく自動化の対象。急いで反応できるのは 1 日に数回までで、それを超えると疲弊する。 使いどころ（本 skill の整理）: 当番の負荷と警報の整理。警報の疲れ（alert fatigue）の論点。 自称: 「1 日に数回まで」などの目安は Google の SRE の経験に基づく記述で、その会社の自称。

### S011 Rob Ewaschuk「My Philosophy on Alerting」

> Pages should be urgent, important, actionable, and real.

> Every page should be actionable; simply noting "this paged again" is not an action.

- 媒体・日付: Google ドキュメントで公開された文書。文書内に「based my observations while I was a Site Reliability Engineer at Google」「Author: Rob Ewaschuk」とある。日付の表示は文書内に無い（冒頭に「the Hacker News post from mid-2014」への言及があるのみ）
- URL: https://docs.google.com/document/d/199PqyG3UsyXlwieHaqbGiWVa8eMWi8zzAn0YfcApr8Q/edit
- URL（原稿）: 同じ文書の `export?format=txt`（googleusercontent.com へリダイレクト）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 文書に表示なし。未確認・短い引用に留める。 要旨（本 skill の言葉）: 呼び出し（page）は、緊急・重要・対処できる・本物、の 4 つを満たすものだけにする。進行中か差し迫った利用者への影響を表すものに限る。うるさい警報は削る側に倒す（監視しすぎは監視不足より直しにくい）。原因ではなく症状で警報し、原因の情報は画面や呼び出しの本文に入れる。急がないが放置できないものは、呼び出し以外の仕組み（チケット等）で扱う。 使いどころ（本 skill の整理）: 警報の見直し・当番の負担の相談の中心の根拠。 区分の根拠・範囲: 文書の所有者は確認できない。Prometheus 公式頁 S012 がこの文書 ID にリンクしていること、SRE 本の監視の章が「Written by Rob Ewaschuk」で、文書冒頭がその章の土台だと書いていることで裏づけた。

### S012 Prometheus「Alerting」（警報の指針の要約と症状での警報）

> keep alerting simple, alert on symptoms, have good consoles to allow pinpointing causes, and avoid having pages where there is nothing to do.

> Aim to have as few alerts as possible, by alerting on symptoms that are associated with end-user pain rather than trying to catch every possible way that pain could be caused.

- 媒体・日付: Prometheus 公式文書（Best practices）。頁に日付表示なし
- URL: https://prometheus.io/docs/practices/alerting/
- URL（原稿）: https://github.com/prometheus/docs/blob/main/docs/practices/alerting.md
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッターは「All components are available under the Apache 2 License」。頁の原稿がある `prometheus/docs` リポジトリの LICENSE は Apache License 2.0（取得して確認）。短い引用に留める。 要旨（本 skill の言葉）: 頁は Rob Ewaschuk の文書（S011）を読むよう勧め、要点を「単純に保つ・症状で警報する・原因は画面で突き止める・何もすることがない呼び出しをしない」とまとめる。続けて、遅延とエラー率はスタックのなるべく上で見て、遅延での呼び出しは 1 か所に絞る、と書く。バッチは「最近成功していない」で、容量は人の手当てが要るものとして扱う。監視そのものの監視（メタ監視）も求める。 使いどころ（本 skill の整理）: 警報の数を減らす相談。原因ごとに警報を足していく運用への反論。

### S013 Steven Thurgood ほか「Alerting on SLOs」（ワークブック 第 5 章、SLO に基づく警報と、警報の評価の 4 つの軸）

> Precision is 100% if every alert corresponds to a significant event.

> an event that consumes a large fraction of the error budget.

> The proportion of events detected that were significant.

- 媒体・日付: 『The Site Reliability Workbook』第 5 章（著者表示は Steven Thurgood with Jess Frame, Anthony Lenton, Carmela Quinito, Anton Tolchanov, Nejc Trdin）、sre.google の公開版（頁表示 © 2018）
- URL: https://sre.google/workbook/alerting-on-slos/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: SLO に基づく警報は、error budget の大きな割合を消費する事象（significant event）で鳴らす。警報の作り方は、precision（鳴った警報のうち意味のあったものの割合）・recall（意味のある事象のうち検知できた割合）・検知までの時間・解除までの時間の 4 つで比べる。章は 6 つの作り方を、精度の低い順に並べて検討する。Google の運用の自称を含む。 使いどころ（本 skill の整理）: SLO と警報を結ぶ。「警報が多い／少ない」を precision と recall に分けて話す。消費の速さ（burn rate）で鳴らす様式は S014。 区分の根拠・範囲: 引用が言うのは、significant event の定義（引用 2）と precision の定義（引用 3）。recall の定義は引用ブロックに無く、要旨（頁の他の箇所）による。2 つ目は「significant event」の定義の部分。原稿では語の直後に空白とコロンが入るため、定義の部分だけ引いた。3 つ目は precision の定義の文。

### S014 Google SRE ワークブック「Alerting on SLOs」（多窓・多 burn rate の警報）

> A good guideline is to make the short window 1/12 the duration of the long window

- 媒体・日付: The Site Reliability Workbook 第 5 章。著者表示「By Steven Thurgood with Jess Frame, Anthony Lenton, Carmela Quinito, Anton Tolchanov, and Nejc Trdin」。頁フッター「Copyright © 2018 Google, Inc. Published by O'Reilly Media, Inc.」
- URL: https://sre.google/workbook/alerting-on-slos/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: error budget の消費の速さ（burn rate）で警報し、長い窓と短い窓の両方が閾値を超えたときだけ鳴らす。短い窓は、まだ消費が続いているかを確かめて、解除を早くするためのもの。章の例は、呼び出しの水準を「1 時間と 5 分の両方で 14.4 倍」とし、予算の 2% を消費した時点で鳴る、とする。数値は 30 日の error budget と、誤り率の閾値 0.001（式の `14.4*0.001`。99.9% の SLO に当たると読める）を前提にした例で、そのまま一般の基準にしない（本 skill の整理）。Google の運用の自称を含む。 使いどころ（本 skill の整理）: SLO から警報を作る様式。具体の倍率は相談者の SLO と窓から計算し直すよう案内する。 区分の根拠・範囲: 引用は文の途中まで。図の参照が続く。

### S015 Google SRE ワークブック「On-Call」

> Being on-call means being available during a set period of time, and being ready to respond to production incidents during that time with appropriate urgency.

> We target a maximum of two incidents per on-call shift

- 媒体・日付: The Site Reliability Workbook 第 8 章。著者表示「By Ollie Cook, Sara Smollett, Andrea Spadaccini, Cara Donnelly, Jian Ma, and Garrett Plasky (Evernote) with Stephen Thorne and Jessie Yang」。Copyright © 2018 Google
- URL: https://sre.google/workbook/on-call/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 当番は、決めた期間、本番の事故に適切な速さで応じられる状態でいること。章は呼び出しの量（pager load）が多すぎれば是正が要るとし、Google では 1 回の当番で事故 2 件までを目標にして、事後の対応の時間を確保すると書く。2 件は Google の運用の自称で、一般の基準ではない。 使いどころ（本 skill の整理）: 当番の負担の上限を決める相談。上限を「数」で決めて、超えたら何をするかを先に決める様式。 区分の根拠・範囲: 2 つ目の引用は文の途中まで。直後に脚注番号が入る。

### S016 PagerDuty「Being On-Call」

> Do not hesitate to escalate if you cannot figure out the cause within a reasonable timeframe, or if the service / alert is something you have not tackled before.

- 媒体・日付: PagerDuty の公開文書。頁に日付表示なし（On Call の節）
- URL: https://response.pagerduty.com/oncall/being_oncall/ → https://docs.pagerduty.com/ops-guides/incident-response-guide/being-oncall
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Apache License 2.0。 要旨（本 skill の言葉）: 当番の責任は、準備・受けて判断する（急ぎか、大事故に上げるか、別チームか）・ためらわずに上げる、など。自分の専門でなければ別のチームに回す。その会社の運用の自称。 使いどころ（本 skill の整理）: 当番の決めごと（上げる条件）を作る相談。

### S017 Vivek Rau「Eliminating Toil」（SRE 書籍 第 5 章）

> Toil is the kind of work tied to running a production service that tends to be manual, repetitive, automatable, tactical, devoid of enduring value, and that scales linearly as a service grows.

> Our SRE organization has an advertised goal of keeping operational work (i.e., toil) below 50% of each SRE's time.

- 媒体・日付: 『Site Reliability Engineering』初版 第 5 章、sre.google の公開版（頁表示 © 2017）
- URL: https://sre.google/sre-book/eliminating-toil/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: toil は、本番の運用に伴う、手作業で繰り返し、自動化でき、その場しのぎで、後に価値が残らず、サービスの規模に比例して増える仕事。会議や人事の事務は toil でなく overhead と区別する。50% の上限は Google の SRE 組織が掲げた目標（自称）で、一般の基準ではない。 使いどころ（本 skill の整理）: 運用の仕事を toil とそれ以外に分ける。自動化の優先順位。 区分の根拠・範囲: 章頭の題辞は Carla Geisser の言葉として載っているもので、章の著者の言葉ではない。引かない。
