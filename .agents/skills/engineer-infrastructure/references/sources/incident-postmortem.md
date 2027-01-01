# engineer-infrastructure 出典台帳（事故対応と事後検証）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 事故対応と事後検証（指揮・重大度・様式・責めない文化・Cook・Allspaw）

### S033 Google SRE 本「Managing Incidents」（役割の分離と指揮）

> The incident commander holds the high-level state about the incident.

> The operations team should be the only group modifying the system during an incident.

- 媒体・日付: Site Reliability Engineering 第 14 章。「Written by Andrew Stribblehill」「Edited by Kavita Guliani」。頁フッター「Copyright © 2017 Google, Inc. Published by O'Reilly Media, Inc.」
- URL: https://sre.google/sre-book/managing-incidents/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: Google の事故管理は Incident Command System を元にしている（章の記述）。役割を分ける: 指揮（全体の状態を持ち、役割を割り振る。割り振っていない役割は指揮者が持つ）・作業（系を変更するのはこの班だけ）・連絡・計画。指揮の引き継ぎは明示的に行い、相手の了承を得るまで抜けない。Google の運用の自称。 使いどころ（本 skill の整理）: 事故の最中に誰が何をするかを決める様式。指揮者が自分で手を動かさない理由。

### S034 Google SRE 本「Managing Incidents」（宣言の条件）

> It is better to declare an incident early and then find a simple fix and close out the incident than to have to spin up the incident management framework hours into a burgeoning problem.

- 媒体・日付: Site Reliability Engineering 第 14 章。「Written by Andrew Stribblehill」「Edited by Kavita Guliani」。頁フッター「Copyright © 2017 Google, Inc. Published by O'Reilly Media, Inc.」
- URL: https://sre.google/sre-book/managing-incidents/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 事故は早めに宣言し、簡単に直れば閉じればよい。宣言の条件をあらかじめ決めておく。章の例は「2 つ目のチームが要るか」「顧客に見えているか」「1 時間集中して調べても解けないか」のどれかに当たれば事故とする、というもの（著者のチームの目安）。Google の運用の自称。 使いどころ（本 skill の整理）: 「どこから事故として扱うか」の相談。条件の例は相談者の組織に合わせて決め直す。

### S035 Google SRE ワークブック「Incident Response」（3 つの C と主な役割）

> The main roles in incident response are the Incident Commander (IC), Communications Lead (CL), and Operations or Ops Lead (OL).

- 媒体・日付: The Site Reliability Workbook 第 9 章。著者表示「By Jennifer Mace, Jelena Oertel, Stephen Thorne, and Arup Chakrabarti (PagerDuty) with Jian Ma and Jessie Yang」。Copyright © 2018 Google
- URL: https://sre.google/workbook/incident-response/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 事故対応の枠組みの共通の目的は「3 つの C」（対応を調整する・関係者と外部に伝える・統制を保つ）。主な役割は指揮・連絡・作業の 3 つで、連絡と作業は指揮に報告する。章は Google の枠組みと PagerDuty の枠組み（S037・S038・S040・S043・S016）の両方を扱う。Google（と共著の PagerDuty）の運用の自称。 使いどころ（本 skill の整理）: 小さな組織で役割を最小限に決める相談。

### S036 Atlassian「Incident Management Handbook」（事故の定義と incident manager）

> We define an incident as an event that causes disruption to or a reduction in the quality of a service which requires an emergency response.

> The incident manager is empowered to take any action necessary to resolve the incident, which includes paging anyone in the organization and keeping those involved in an incident focused on restoring service as quickly as possible.

- 媒体・日付: Atlassian の公開頁（handbook の Web 版）。頁に日付表示なし
- URL: https://www.atlassian.com/incident-management/handbook
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Copyright © 2026 Atlassian。未確認・短い引用に留める。 要旨（本 skill の言葉）: 事故は、サービスの中断か品質の低下で、緊急の対応を要するもの。解決はサービスが通常どおり動く状態に戻ったときで、根本原因の対処は事後検証で行う。incident manager は役割であって個人ではなく、役割を決めておくと人を入れ替えられる。Google の事故管理に倣ったと頁自身が書く。その会社の運用の自称。 使いどころ（本 skill の整理）: 「事故」と「解決」の定義を決める相談。復旧と恒久対策を分ける根拠。

### S037 PagerDuty Incident Response Guide（位置づけとライセンス）

> This documentation covers parts of the PagerDuty Incident Response process. It is a cut-down version of our internal documentation used at PagerDuty for any major incidents and to prepare new employees for on-call responsibilities.

- 媒体・日付: PagerDuty の公開文書。頁に日付表示なし
- URL: https://response.pagerduty.com/ → https://docs.pagerduty.com/ops-guides/incident-response-guide へリダイレクト
- URL（原稿）: https://github.com/PagerDuty/incident-response-docs（LICENSE を取得）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: about 頁に「This documentation is provided under the Apache License 2.0」。旧リポジトリの LICENSE は「Copyright 2016 PagerDuty, Inc.」の Apache License 2.0。著作権表示と LICENSE を添えれば改変・商用利用可。 要旨（本 skill の言葉）: PagerDuty の社内の事故対応の文書を削って公開したもの。当番・事故前・事故中・事故後・訓練の構成。その会社の運用の自称。本 skill の材料のうち、改変して様式に使ってよいと明示されている数少ない文書。 使いどころ（本 skill の整理）: 事故対応の様式の出典。製品の機能（Slack の操作など）の記述は使わない。

### S038 PagerDuty「Severity Levels」

> During an incident is not the time to discuss or litigate severities, just assume the highest and review during a postmortem.

- 媒体・日付: PagerDuty の公開文書。頁に日付表示なし
- URL: https://response.pagerduty.com/before/severity_levels/ → https://docs.pagerduty.com/ops-guides/incident-response-guide/severity-levels
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Apache License 2.0。 要旨（本 skill の言葉）: 重大度は「SEV」で表し、番号が小さいほど急ぐ。迷ったら高い方として扱い、議論は事後検証に回す。SEV-2 以上は「大事故」として手厚い対応にする。表の各 SEV の定義（顧客への影響・SLA など）は PagerDuty の製品と事業に合わせた自称で、そのまま使わない。 使いどころ（本 skill の整理）: 重大度の定義を作る相談。「迷ったら高く」を規則として先に決める様式。

### S039 Atlassian「Understanding incident severity levels」

> Incident severity levels are a measurement of the impact an incident has on the business.

- 媒体・日付: Atlassian の公開頁。頁に日付表示なし
- URL: https://www.atlassian.com/incident-management/kpis/severity-levels
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッター「Copyright © 2026 Atlassian」。再利用条件は未確認・短い引用に留める。 要旨（本 skill の言葉）: 重大度は事業への影響の大きさで決める。Atlassian の定義は 3 段階（SEV 1 は全顧客に影響・データ喪失など、SEV 2 は一部の顧客か中核機能、SEV 3 は回避策のある小さな不便）で、SEV 1・2 は時間を問わず当番を呼び、SEV 3 は業務時間で扱う、と書く。その会社の運用の自称で、段階の数と境界は組織ごとに決める。 使いどころ（本 skill の整理）: S038 と並べ、重大度の段階の数・境界が事業者ごとに違う例として示す。

### S040 PagerDuty「Incident Commander」

> Your job as Incident Commander is to coordinate the response, not make technical changes.

> You should not be performing any actions or remediations, checking graphs, or investigating logs.

- 媒体・日付: PagerDuty の公開文書。頁に日付表示なし（Training の節）
- URL: https://response.pagerduty.com/training/incident_commander/ → https://docs.pagerduty.com/ops-guides/incident-response-guide/incident-commander
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Apache License 2.0。 要旨（本 skill の言葉）: 指揮者は対応を調整する役で、技術的な変更をしない。グラフを見たりログを調べたりもしない。深い技術知識は要らない、とする。指揮者は会議から人を外す権限を持つ。その会社の運用の自称。 使いどころ（本 skill の整理）: 指揮者に一番詳しい技術者を当ててしまう組織への助言。S033 と同じ考え方を別の事業者が書いている例。

### S041 John Lunney・Sue Lueder「Postmortem Culture: Learning from Failure」（SRE 書籍 第 15 章）

> For a postmortem to be truly blameless, it must focus on identifying the contributing causes of the incident without indicting any individual or team for bad or inappropriate behavior.

> It is important to define postmortem criteria before an incident occurs so that everyone knows when a postmortem is necessary.

> Writing a postmortem is not punishment-it is a learning opportunity for the entire company.

- 媒体・日付: 『Site Reliability Engineering』初版 第 15 章、sre.google の公開版（「Written by John Lunney and Sue Lueder」「Edited by Gary O' Connor」、頁表示 © 2017 Google, Inc.、O'Reilly Media 刊）
- URL: https://sre.google/sre-book/postmortem-culture/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 事後検証の目的は、記録を残し、寄与した原因を理解し、再発の可能性か影響を下げる予防策を入れること。責めない事後検証は、個人やチームを咎めず、事故に寄与した要因を探す。関わった人は手元の情報で善意に動いた、と前提する。書くこと自体は罰ではなく、会社全体の学びの機会である。事後検証を書く条件（利用者への影響・データの消失・手での介入・解決までの時間など）は事故の前に決めておく。章は、責めない文化は医療と航空から来たと書く（章の記述で、起源は確かめていない。U）。同じ書籍に事後検証の記入例（Example Postmortem）がある。Google の運用の自称。 使いどころ（本 skill の整理）: 事後検証の文化と、書く条件の事前の取り決め。事後検証の様式と、責めない書き方の根拠。「責めない」と説明責任の関係は S048・S049、上の層が犯人を探す場合の限界は S117。 区分の根拠・範囲: 章頭の題辞「The cost of failure is education.」は Devin Carraway のもので、章の著者の言葉ではない。引かない。3 つ目の原文のダッシュは正規化で半角ハイフンになっている。

### S042 Daniel Rogers ほか「Postmortem Culture: Learning from Failure」（ワークブック 第 10 章）

> Our experience shows that a truly blameless postmortem culture results in more reliable systems-which is why we believe this practice is important to creating and maintaining a successful SRE organization.

- 媒体・日付: 『The Site Reliability Workbook』第 10 章（著者表示は Daniel Rogers, Murali Suriar, Sue Lueder, Pranjal Deo, Divya Sudhakar with Gary O'Connor, Dave Rensin）、sre.google の公開版（頁表示 © 2018）
- URL: https://sre.google/workbook/postmortem-culture/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 事後検証の導入は手順の変更であると同時に文化の変更である。文化が崩れる兆し（形だけの事後検証など）を見て直す。 使いどころ（本 skill の整理）: 事後検証が形骸化する論点。S041 の書籍の章との組み合わせ。 区分の根拠・範囲: 「より信頼できるシステムになる」は Google の経験の記述で、自称。

### S043 PagerDuty「Postmortem Template」

> This page is intended to be reviewed during a postmortem meeting that should be scheduled within 5 business days of any event.

- 媒体・日付: PagerDuty の公開文書。頁に日付表示なし（After an Incident の節）
- URL: https://response.pagerduty.com/after/post_mortem_template/ → https://docs.pagerduty.com/ops-guides/incident-response-guide/postmortem-template
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Apache License 2.0。 要旨（本 skill の言葉）: 事後検証の様式の例。項目は、担当者・会議の日時・概要・何が起きたか・寄与要因・解決・影響（正確な数字で）・対応者（指揮者・記録係）・時系列（UTC）・うまくいったこと・うまくいかなかったこと・対応項目。会議は 5 営業日以内に先に入れる。日数と項目は PagerDuty の自称の運用。 使いどころ（本 skill の整理）: 事後検証の様式を作る相談の雛形の根拠（Apache 2.0 なので、出典を書けば改変して使える）。

### S044 Atlassian「Postmortems」（対応項目の期限）

> Designated "priority actions" have an agreed Service Level Objective (SLO) which is either 4 or 8 weeks, depending on the service, with reminders and reports to ensure they are completed.

- 媒体・日付: Atlassian の公開頁（handbook の事後検証の節）。頁に日付表示なし
- URL: https://www.atlassian.com/incident-management/handbook/postmortems
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: Copyright © 2026 Atlassian。未確認・短い引用に留める。 要旨（本 skill の言葉）: 事後検証の対応項目のうち優先のものに完了期限（4 週か 8 週）を付け、催促と報告で完了させる。事後検証は SEV 1・2 で必須、それ以外は任意。期限の値は Atlassian の自称の運用。同社の「blameless postmortem」の頁も、関係者は手持ちの情報で最善を尽くしたと仮定すると書く（S041 と同じ立場）。 使いどころ（本 skill の整理）: 事後検証が書きっぱなしになる相談。対応項目に期限と追跡を付ける様式。

### S045 Richard I. Cook「How Complex Systems Fail」（多重の失敗・縮退した状態での運転）

> Each of these small failures is necessary to cause catastrophe but only the combination is sufficient to permit failure.

> Complex systems run in degraded mode.

- 媒体・日付: Cognitive Technologies Laboratory, University of Chicago の文書。PDF の表示は「Copyright © 1998, 1999, 2000 by R.I.Cook, MD, for CtL」「Revision D (00.04.21)」
- URL: https://www.adaptivecapacitylabs.com/HowComplexSystemsFail.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 著作権は Cook。再配布の条件は頁に記載なし。短い引用に留める。 要旨（本 skill の言葉）: 複雑な系は多層に守られていて、破局には小さな失敗の重なりが要る。系は欠陥を抱えたまま、冗長性と人の働きで動き続けている。 使いどころ（本 skill の整理）: 事故の説明を 1 つの原因に絞らない論点。事後検証の前提。 区分の根拠・範囲: PDF の配布元 Adaptive Capacity Labs の頁に「Dr. Richard Cook co-founded Adaptive Capacity Labs with John Allspaw and David Woods. He died in August, 2022.」とある。著者が共同で創業した会社が置く原本として A。

### S046 Richard I. Cook「How Complex Systems Fail」（第 7 項、「根本原因」の否定）

> Post-accident attribution accident to a 'root cause' is fundamentally wrong. Because overt failure requires multiple faults, there is no isolated 'cause' of an accident.

- 媒体・日付: Cognitive Technologies Laboratory, University of Chicago の文書。PDF の表示は「Copyright © 1998, 1999, 2000 by R.I.Cook, MD, for CtL」「Revision D (00.04.21)」（発表の初出の年は表示から確定していない）
- URL: https://www.adaptivecapacitylabs.com/HowComplexSystemsFail.pdf
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 著作権は Cook。再配布の条件は頁に記載なし。短い引用のみ。 要旨（本 skill の言葉）: 大きな失敗には複数の欠陥がそろう必要があり、孤立した「原因」は無い。事故の後に「根本原因」を 1 つ挙げるのは、失敗の性質の技術的な理解ではなく、特定の局所的な力や出来事を責めたいという社会的・文化的な必要を映したものになりやすい。寄与した要因は複数あり、それぞれは単独では足りない。 使いどころ（本 skill の整理）: 事後検証の様式で「根本原因」の欄をどう扱うか。原因を 1 つに絞る運用への留保。根本原因批判の土台（S050・S051・S117 が依拠する）。原典は医療など複雑な系一般の話で、ソフトウェアに限らない点を添える。 区分の根拠: 根本原因という考え方への批判の側の主張なので C。 引用の注意: 引用の文は PDF の文言で、PDF には「attribution accident to」と語の重複がある。誤植を直さずに引く。PDF の配布元 Adaptive Capacity Labs は Cook が共同で創業した会社（S045）。

### S047 Cook「How Complex Systems Fail」（後知恵の偏り・安全は人が作る）

> Hindsight biases post-accident assessments of human performance.

> Failure free operations are the result of activities of people who work to keep the system within the boundaries of tolerable performance.

- 媒体・日付: Cognitive Technologies Laboratory, University of Chicago の文書。PDF の表示は「Copyright © 1998, 1999, 2000 by R.I.Cook, MD, for CtL」「Revision D (00.04.21)」（第 8 項・第 17 項）
- URL: https://www.adaptivecapacitylabs.com/HowComplexSystemsFail.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 著作権は Cook。再配布の条件は頁に記載なし。短い引用に留める。 要旨（本 skill の言葉）: 結果を知った後では、事前の兆候が実際より目立って見える。失敗の無い運転は、系を許容範囲に保とうとする人の日々の働きの結果である。 使いどころ（本 skill の整理）: 事後検証で「なぜ気づかなかったのか」と責める問いを避ける。うまくいった運用からも学ぶ。

### S048 John Allspaw「Blameless PostMortems and a Just Culture」（Etsy Code as Craft、just culture）

> Having a Just Culture means that you're making effort to balance safety and accountability.

- 媒体・日付: Etsy の技術ブログ Code as Craft、頁表示「By John Allspaw May 22, 2012」
- URL: https://www.etsy.com/codeascraft/blameless-postmortems（取得は 403 で拒否された）
- URL（原稿）: https://web.archive.org/web/20231129082139/https://www.etsy.com/codeascraft/blameless-postmortems/（Wayback Machine の 2023-11-29 の写し）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 写しの頁末は「Copyright 2023 Etsy」。短い引用のみ。 要旨（本 skill の言葉）: 責めない事後検証は、誰も責任を問われないという意味ではない。失敗の仕組みの状況面と、近くにいた人の判断の過程に焦点を当てて調べると、関わった人を罰するより組織は安全になる。安全と説明責任の釣り合いを取る。 使いどころ（本 skill の整理）: 「責めない」と「責任」の区別。just culture の語の出典の指し先（関連の書誌は Dekker の S052。Dekker の『Just Culture』は未確認で U）。「責めない振り返り＝無責任」という批判への答えとして、言い出した側の原文で使う。 区分の根拠: 公式頁は 403 で取れず、Internet Archive の保存版で照合した。この台帳の凡例では保存コピーとの照合も A とする。元サイトの現行の頁は未確認。

### S049 Allspaw「Blameless PostMortems and a Just Culture」（当事者が語る）

> A funny thing happens when engineers make mistakes and feel safe when giving details about it: they are not only willing to be held accountable, they are also enthusiastic in helping the rest of the company avoid the same error in the future.

- 媒体・日付: Etsy の技術ブログ Code as Craft、頁表示「By John Allspaw May 22, 2012」
- URL: https://www.etsy.com/codeascraft/blameless-postmortems
- URL（原稿）: https://web.archive.org/web/20231129082139/https://www.etsy.com/codeascraft/blameless-postmortems/（Wayback Machine の 2023-11-29 の写し）
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 写しの頁末は「Copyright 2023 Etsy」。短い引用のみ。 要旨（本 skill の言葉）: 安心して詳細を話せると、当事者は説明責任を引き受け、再発防止にも積極的になる。当事者は自分の誤りに最も詳しいので、対策づくりに加わるべきである。記事は、何をすべきだったかを言うより、その時なぜそれが妥当に見えたかを探る「Second Story」を勧める。 使いどころ（本 skill の整理）: 事後検証の場の進め方。当事者を対策づくりに入れる。 区分の根拠: S048 と同じ（保存版で照合したため A）。

### S050 John Allspaw「Each necessary, but only jointly sufficient」

> This is actually a fallacy, because for complex systems: there is no root cause.

> Management wants an answer to why it happened quickly, and they might even look for a reason to punish someone for it.

- 媒体・日付: 個人ブログ Kitchen Soap、2012 年 2 月 10 日（頁の表示）
- URL: https://www.kitchensoap.com/2012/02/10/each-necessary-but-only-jointly-sufficient/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 「© 2026 Kitchen Soap」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 複雑な系の障害には単一の根本原因は無く、原因はそれぞれ必要だが、そろって初めて足りる。単一の原因と一直線の連鎖に還元したくなるのは、説明しやすく、「直せば二度と起きない」と安心できるからで、経営が早く答えを求めて罰する相手を探すこと、当事者が失敗の話題を早く終わらせたいこと、後知恵の偏りが、その単純化を後押しする。5 つのなぜにも同じ限界があるが、原因の調べ方を開いて持つこと自体は良いとも書く。 使いどころ（本 skill の整理）: 根本原因という考え方への批判の、運用の分野の早い時期の原文。事後検証が「原因の一行」と「誰か」に収束する形骸化の兆候として使う。

### S051 John Allspaw「The Infinite Hows (or, the Dangers Of The Five Whys)」

> The Five Whys is such an approach that I think we should discard.

> Asking "why?" too easily gets you to an answer to the question "who?"

- 媒体・日付: Kitchen Soap、2014 年 11 月 14 日（頁の表示。O'Reilly Radar にも載せたと冒頭にある）
- URL: https://www.kitchensoap.com/2014/11/14/the-infinite-hows-or-the-dangers-of-the-five-whys/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 「© 2026 Kitchen Soap」の表示のみ。引用は短く。 要旨（本 skill の言葉）: 5 つのなぜは捨てるべきだと Allspaw は書く。「なぜ」は「誰が」に行き着きやすく、一本の因果の鎖に閉じ込める。代わりに「どのように」を聞き、当事者それぞれの語り（どう確信を得たか、どんな時間の圧力があったか）を集める。冒頭で、この批判は Todd Conklin・Sidney Dekker・Nancy Leveson に多くを負うと断っている。 使いどころ（本 skill の整理）: 事後検証の進め方の批判。「なぜ」を重ねる様式を、相談者の組織で使っているときに、問いの立て方を変える根拠として。Dekker の文は記事中の引用なので使わない（U）。

### S052 Sidney Dekker『The Field Guide to Understanding 'Human Error'』第 3 版（書誌のみ）

> （書誌のみ。本文は引用しない）

- 媒体・日付: CRC Press（Routledge の頁）、出版社頁の表示で 3rd Edition、Copyright 2014、248 Pages
- URL: https://www.routledge.com/The-Field-Guide-to-Understanding-Human-Error/Dekker/p/book/9781472439055
- 取得日: 2026-11-20
- 検証区分: R
- 備考: ライセンス: 書籍。本文は引用しない。 要旨（本 skill の言葉）: 「人の誤り」を原因でなく、系の問題の症状として見る立場の本。出版社頁の紹介は、系は少数の当てにならない人がいなければ安全だ、という見方を古い見方として扱う。 使いどころ（本 skill の整理）: 責めない事後検証・just culture の理論の指し先。本文の個別の主張は未確認。 区分の根拠・範囲: 書誌のみ。ISBN は頁の本文の表示から確かめていない。URL に含まれる番号を ISBN として書かない。
