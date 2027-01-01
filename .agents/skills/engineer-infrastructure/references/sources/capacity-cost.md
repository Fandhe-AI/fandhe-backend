# engineer-infrastructure 出典台帳（容量と負荷・費用）

> `references/sources.md` から分けた。索引と S 番号の対応は [sources.md](../sources.md) にある。

## 容量と負荷（過負荷・連鎖障害・タイムアウト・再試行）

### S064 Alejandro Forero Cuervo「Handling Overload」（SRE 書籍 第 21 章）

> Gracefully handling overload conditions is fundamental to running a reliable serving system.

> One option for handling overload is to serve degraded responses: responses that are not as accurate as or that contain less data than normal responses, but that are easier to compute.

> A well-behaved backend, supported by robust load balancing policies, should accept only the requests that it can process and reject the rest gracefully.

- 媒体・日付: 『Site Reliability Engineering』初版 第 21 章、sre.google の公開版（「Written by Alejandro Forero Cuervo」「Edited by Sarah Chavis」、頁表示 © 2017 Google, Inc.）
- URL: https://sre.google/sre-book/handling-overload/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: どれほど負荷分散を工夫しても、どこかは過負荷になる。処理できる分だけ受け、残りは上手に断る。過負荷のときに品質を落とした応答（精度や量を減らし、計算を軽くした応答）を返す設計を先に用意する。容量を「1 秒あたりの問い合わせ数」で表すと、問い合わせごとの費用の違いを見落とし、悪い指標になりやすい（章の記述）。資源（CPU など）で容量を測る。Google の運用の自称。 使いどころ（本 skill の整理）: 縮退運転・品質を落とした応答の設計。容量計画の単位を決める相談。「QPS で上限を決める」への留保。

### S065 Mike Ulrich「Addressing Cascading Failures」（SRE 書籍 第 22 章）

> A cascading failure is a failure that grows over time as a result of positive feedback.

> The most common cause of cascading failures is overload.

> Always use randomized exponential backoff when scheduling retries.

- 媒体・日付: 『Site Reliability Engineering』初版 第 22 章、sre.google の公開版（「Written by Mike Ulrich」、頁表示 © 2017 Google, Inc.）
- URL: https://sre.google/sre-book/addressing-cascading-failures/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY-NC-ND 4.0（頁末の表示）。改変（翻訳を含む）不可。短い逐語だけにとどめ、訳を載せない。本文では要旨で使う。 要旨（本 skill の言葉）: 連鎖障害は、一部の失敗が残りの負荷を増やし、正の帰還で広がる失敗で、原因で最も多いのは過負荷。再試行は無作為化した指数バックオフで行い、要求ごとに回数の上限を置き、プロセス全体の再試行の予算を持つ。期限（deadline）は呼び出しの上流で決めて下流へ伝える（各サーバーが独自の長い期限を決めない）。負荷を捨てる（load shedding）・機能を落として応じる（graceful degradation）を、いつ発動するかの指標とともに決める。本文の「1 分に 60 回」は例で、基準ではない。Google の運用の自称。 使いどころ（本 skill の整理）: 再試行・バックオフ・タイムアウトの設計の相談の中心の根拠。負荷の波及を止める設計。 区分の根拠・範囲: 1 つ目の直後の脚注番号「107」は含めていない。章頭の題辞は Dan Sandler・Ade Oshineye のもので引かない。

### S066 AWS（Amazon Builders' Library）「Timeouts, retries, and backoff with jitter」

> Retries are "selfish."

> When failures are caused by overload, retries that increase load can make matters significantly worse.

> Jitter adds some amount of randomness to the backoff to spread the retries around in time.

> In general, our view is that APIs with side effects aren't safe to retry unless they provide idempotency.

- 媒体・日付: Amazon Builders' Library の記事（現在は AWS Builder Center）。頁表示「Published Dec 5, 2019」。著者表示は「Marc」のみ（姓は頁から確認できず）
- URL: https://aws.amazon.com/builders-library/timeouts-retries-and-backoff-with-jitter/ → https://builder.aws.com/content/3EumjoZascWd1oZiEgL8ORlv3qE/timeouts-retries-and-backoff-with-jitter へリダイレクト
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁フッター「© 2026, Amazon Web Services, Inc.」。再利用条件は未確認・短い引用のみ。 要旨（本 skill の言葉）: 再試行は「利己的」で、呼ぶ側が成功の見込みを上げるために相手の時間をさらに使う。失敗がまれで一時的なら問題ないが、過負荷が原因の失敗では、再試行が負荷を上げて事態を大きく悪化させ、元の問題が去った後も復旧を遅らせる。バックオフだけだと失敗した呼び出しが同じ時刻に揃うので、ゆらぎ（jitter）を足して散らす。ゆらぎは再試行以外の定期処理にも足す。副作用のある API は冪等でなければ再試行しない。再試行はスタックの 1 か所で行う。Amazon の運用の自称。 使いどころ（本 skill の整理）: S065 と並べ、再試行の設計の規則を示す。失敗の型「再試行の嵐」の一般論の根拠。S123 の一斉の押し寄せ、S070 の準安定の失敗とつなぐ。 日付の注記: 公開年は頁の「Published Dec 5, 2019」で確かめた。著者の姓は確認できていない（記憶で補わない）。

### S067 AWS Builders' Library「Using load shedding to avoid overload」

> Load shedding lets a server maintain its goodput and complete as many requests as it can, even as offered throughput increases.

- 媒体・日付: Amazon Builders' Library の記事。頁表示「Published Dec 5, 2019」。著者表示は「David」のみ（頁の alias は dyanacek）
- URL: https://aws.amazon.com/builders-library/using-load-shedding-to-avoid-overload/ → https://builder.aws.com/content/3Eun1EEyX6p2e3VYNyRLSJzLuMV/using-load-shedding-to-avoid-overload
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © 2026, Amazon Web Services, Inc.。未確認・短い引用に留める。 要旨（本 skill の言葉）: 受けた量（throughput）と、期限内に正しく返せた量（goodput）を分けて考える。負荷を捨てると、受ける量が増えても goodput を保てる。ただし捨てる処理にも費用があり、限界を超えると goodput は落ちる。負荷試験では goodput が頭打ちのまま保たれるかを見る。Amazon の運用の自称。 使いどころ（本 skill の整理）: 負荷試験の合否を何で見るかの相談。S064 と並べて示す。

### S068 AWS Builders' Library「Static stability using Availability Zones」

> In a statically stable design, the overall system keeps working even when a dependency becomes impaired.

- 媒体・日付: Amazon Builders' Library の記事。頁表示「Published Dec 5, 2019」。著者表示は「Mike」と「Furr, Mike」
- URL: https://aws.amazon.com/builders-library/static-stability-using-availability-zones/ → https://builder.aws.com/content/3K9SiqiJ369TGkkGzqPM95BuYWI/static-stability-using-availability-zones
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © 2026, Amazon Web Services, Inc.。未確認・短い引用に留める。 要旨（本 skill の言葉）: 依存先が壊れても、新しい判断や資源の追加をしないで動き続けられるようにする（静的安定性）。障害時に制御系（資源を作る・切り替える仕組み）に頼る設計は、その制御系も壊れていると回復できない。そのため容量を前もって多めに持つ（記事の例は 3 つの AZ で 50% 多く持つ）費用と引き換えになる。Amazon の運用の自称。 使いどころ（本 skill の整理）: 冗長化の設計で「障害時に自動で増やす」に頼る案への留保。

### S069 AWS Builders' Library「Workload isolation using shuffle-sharding」

> With shuffle sharding we create virtual shards of two workers each, and we assign our customers or resources, or whatever we want to isolate, to one of those virtual shards.

- 媒体・日付: Amazon Builders' Library の記事。頁表示「Published Dec 5, 2019」。著者表示は「Colm」のみ（頁の alias は colmmacc）
- URL: https://aws.amazon.com/builders-library/workload-isolation-using-shuffle-sharding/ → https://builder.aws.com/content/3F06NpJ8YeoIGP8VHTw4n81pFn8/workload-isolation-using-shuffle-sharding
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: © 2026, Amazon Web Services, Inc.。未確認・短い引用に留める。 要旨（本 skill の言葉）: 通常のシャーディングは、1 つのシャードの障害を他から切り離す。shuffle sharding は、顧客ごとに作業者の組み合わせ（仮想のシャード）を割り当て、組み合わせがほぼ重ならないようにして、1 顧客の問題が他の顧客に及ぶ範囲（blast radius）を小さくする。Amazon の運用の自称（Route 53 の例）。 使いどころ（本 skill の整理）: 多数の顧客を相乗りさせる系で、影響範囲を限る設計の相談。

### S070 Bronson・Aghayev・Charapko・Zhu「Metastable Failures in Distributed Systems」

> Metastable failures occur in open systems with an uncontrolled source of load where a trigger causes the system to enter a bad state that persists even when the trigger is removed.

> Paradoxically, the root cause of these failures is often features that improve the efficiency or reliability of the system.

- 媒体・日付: HotOS '21（2021 年 5 月 31 日〜6 月 2 日、論文の書誌欄）
- URL: https://sigops.org/s/conferences/hotos/2021/papers/hotos21-s11-bronson.pdf
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 「© 2021 Association for Computing Machinery」。個人・授業での複製は非営利なら許可、の表示。引用は短く。 要旨（本 skill の言葉）: 準安定の失敗は、負荷を制御できない開いた系で、きっかけが去っても悪い状態が続くもの。論文は、悪い状態を保たせる仕組みの代表に要求の再試行（仕事の増幅）を挙げ、look-aside のキャッシュも長い停止を招きうるとする。皮肉にも、その原因はしばしば効率や信頼性を上げるための機能である。未知の準安定の失敗に強い系を体系的に作る方法は未解決と書く。 使いどころ（本 skill の整理）: 「きっかけを取り除いたのに戻らない」障害の型の名前と枠組み。再試行・キャッシュを足す設計の相談で、裏目に出る条件を点検する根拠。なお批判側（S050・S046）が否定する「root cause」の語を、この論文は普通に使っている。語の使い方は分野・著者で揃っていない。

### S071 Little の法則（L = λW）

> （書誌のみ。本文は引用しない）

- 媒体・日付: John D. C. Little, "A Proof for the Queuing Formula: L = λW", Operations Research, 1961（書誌はこの台帳の調査では一次で確かめていない）
- URL: なし（論文の頁は取得していない）
- 取得日: なし
- 検証区分: R
- 備考: ライセンス: 逐語引用をしない。 要旨（本 skill の言葉）: 安定した系では、系の中にある平均の件数 = 到着率 × 平均の滞在時間。例: 1 秒あたり 200 件が来て平均 0.05 秒かかるなら、同時に処理中なのは平均 10 件（本 skill の計算）。教科書的な事実として使い、引用はしない。 使いどころ（本 skill の整理）: 同時接続数・スレッド数・接続プールの大きさを、到着率と遅延から見積もる相談。 書誌の注意: 著者・誌名・年は調査の記述で、一次で確かめていない（U の表）。引用しない。


## 費用（FinOps・クラウドの費用の議論）

### S072 FinOps Foundation「What is FinOps?」

> FinOps is an operational framework and cultural practice which maximizes the business value of technology, enables timely data-driven decision making, and creates financial accountability through collaboration between engineering, finance, and business teams.

- 媒体・日付: FinOps Foundation の公開頁。頁表示「FinOps Foundation Technical Advisory Council Updated: November 2026」
- URL: https://www.finops.org/introduction/what-is-finops/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 頁に CC BY 4.0 の表示がある。利用・翻案には帰属の表示が条件。 要旨（本 skill の言葉）: FinOps は、技術・財務・事業のチームが協力して、技術の事業上の価値を最大にし、データに基づく判断を早くし、費用の責任を明らかにする運用の枠組みと文化。中心は文化で、各自が自分の費用と使用量に責任を持ち、中央の少人数がそれを支える。 使いどころ（本 skill の整理）: 費用の相談を「削減」ではなく「価値と責任」の言葉で始めるとき。

### S073 FinOps Foundation「FinOps Principles」

> Unit economic and value-based metrics demonstrate business impact better than just aggregate or categorized technology spend.

> Technical teams must consider cost as a first class metric from the beginning of the software development lifecycle.

- 媒体・日付: FinOps Framework の頁。頁に日付表示なし
- URL: https://www.finops.org/framework/principles/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0（頁の表示。帰属が条件）。 要旨（本 skill の言葉）: 原則は、チームで協力する・事業の価値が技術の判断を動かす・各自が使用に責任を持つ・費用のデータは早く正確に共有する・中央で支える・変動費のモデルを活かす、など（取得時点の頁の並び）。費用・品質・速さのトレードオフを意識して決める。費用は開発の初めから第一級の指標として扱う。 使いどころ（本 skill の整理）: 費用を運用の後工程の話にしない根拠。単位あたりの指標を勧める根拠。

### S074 FinOps Foundation「FinOps Phases」

> FinOps is performed by working iteratively on the Framework Capabilities through three phases: Inform, Optimize and Operate.

- 媒体・日付: FinOps Framework の頁。頁に日付表示なし
- URL: https://www.finops.org/framework/phases/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0。 要旨（本 skill の言葉）: 見える化と配賦（Inform）→ 改善の余地を探す（Optimize）→ 実行と定着（Operate）の 3 段を、短い周期で繰り返す。小さく始め、繰り返しの周期を縮めていく。段階は一方通行ではない。 使いどころ（本 skill の整理）: 費用の改善の進め方の型。最初に配賦（どのチームの費用か）を見えるようにする根拠。

### S075 FinOps Foundation「Unit Economics」

> Unit economics is often discussed in terms of marginal cost (unit cost metrics) and, where feasible, marginal revenue (unit revenue metrics).

- 媒体・日付: FinOps Framework の Capability の頁（Quantify Business Value / Unit Economics）。頁に日付表示なし
- URL: https://www.finops.org/framework/capabilities/unit-economics/
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: CC BY 4.0。 要旨（本 skill の言葉）: 技術の使用と費用が製品・サービスの価値にどう効くかを、単位あたりの指標で追う。組織の目標から単位の指標と KPI を決め、資源の効率の指標と事業の指標を区別する。単位あたりの費用（例: 1 注文あたりの費用）は、増え方を見るためのもの。 使いどころ（本 skill の整理）: 総額が増えたときに、利用の増加によるものか効率の悪化かを分ける相談。単価・割引の数値は取り込まない。

### S076 Sarah Wang・Martin Casado（a16z）「The Cost of Cloud, a Trillion Dollar Paradox」

> You're crazy if you don't start in the cloud; you're crazy if you stay on it.

> we're not making a case for repatriation one way or the other; rather, we're pointing out that infrastructure spend should be a first-class metric

- 媒体・日付: a16z.com、2021 年 5 月 27 日（頁の表示）
- URL: https://a16z.com/the-cost-of-cloud-a-trillion-dollar-paradox/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 表示なし（頁のメタデータに著作権者 a16z・2021）。引用は短く。 要旨（本 skill の言葉）: クラウドは始めるには最適だが、規模が大きくなると費用が利益率を圧迫する、という逆説を示す。引き上げを勧めるのでなく、基盤の費用を一級の指標として早くから最適化せよと書く。引き上げは最も資源を食う一部の負荷に限り、段階的に、混在で、とも書く。 使いどころ（本 skill の整理）: 費用の相談で「クラウドか自社機か」の二択にしない根拠（費用を指標として扱う）。結論は一般化しない。 区分の根拠・範囲: 分析・主張。数値〈時価総額への影響の推計など〉は a16z の推計で、この台帳の調査では確かめていない。 利害: a16z はベンチャー投資会社。記事の結びは、クラウドの機材と最適化されていないコードの間に基盤の分野の最大の機会がある、と投資の観点で書く。

### S077 Corey Quinn「The Trillion-Dollar Paradoxical Arguments of a16z」

> Dropbox is the poster child for cloud repatriation, in no small part because there are so few companies actually repatriating workloads.

> That's not most companies, and that's not most workloads.

- 媒体・日付: Last Week in AWS blog、2021 年 6 月 16 日（頁の表示）
- URL: https://www.lastweekinaws.com/blog/the-trillion-dollar-paradoxical-arguments-of-a16z/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 「© 2026 L9 Labs, Inc」の表示のみ。引用は短く。 要旨（本 skill の言葉）: a16z の数字には異を唱えないとしつつ、引き上げの代表例の Dropbox は、予測しやすい単一の巨大な負荷という特殊な例で、ほとんどの会社・ほとんどの負荷には当てはまらないと批判する。引き上げに要る設備投資・人員が費用の比較から抜けやすいこと、技術者の手間を費用の削減より成長に使う会社が多いことも挙げる。 使いどころ（本 skill の整理）: 引き上げの事例を一般化しない根拠。負荷の形（予測しやすさ・規模）と運用の人材を先に確かめる。 区分の根拠・範囲: S076 への批判。 利害: Quinn は Duckbill の Chief Cloud Economist で、AWS の費用の改善を業とする（頁の著者紹介と本文の記述）

### S078 David Heinemeier Hansson（37signals）「Why we're leaving the cloud」「We have left the cloud」

> Renting computers is (mostly) a bad deal for medium-sized companies like ours with stable growth.

> The cloud excels at two ends of the spectrum, where only one end was ever relevant for us.

> And crucially, we've been able to do this without changing the size of the operations team at all.

- 媒体・日付: HEY World（本人のブログ）。「Why we're leaving the cloud」2022 年 10 月 19 日（1・2 文目）、「We have left the cloud」2023 年 6 月 23 日（3 文目）
- URL: https://world.hey.com/dhh/why-we-re-leaving-the-cloud-654b47e0 、https://world.hey.com/dhh/we-have-left-the-cloud-251760fb
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉）: クラウドが得意なのは、ごく小さく負荷の少ない段階と、負荷の振れが極端に大きい場合の両端で、成長が安定した中規模の自社には当てはまらなかった、と DHH は書く。クラウドに移っても運用チームを減らせた組織を聞いたことがない、とも書く。翌年、6 か月で自社機へ移し終え、運用チームの人数を変えずにできたと報告した（自称）。 使いどころ（本 skill の整理）: 費用の揺り戻しの事例として、どんな条件（負荷が読める・中規模・運用の人材がいる・アプリが既にコンテナ化済み）で語られているかを示す。「クラウドをやめれば安くなる」の一般化には使わない。architecture の DHH の記事（モノリス）とは別の論点。 区分の根拠・範囲: 経営者本人の意見と、自社の事例の自称。費用の削減額〈年 150 万ドル以上という本人の概算〉や人員の話は自称で、第三者の検証はない。
