# engineer-architecture 出典台帳: 批判と揺り戻し

`../sources.md` から分けたファイル。S103〜S108の項目を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 批判と揺り戻し

### S103 DHH, "The Majestic Monolith"

> It’s the essence of cargo culting.

> we have just 12 programmers

> The patterns that make sense for organizations orders of magnitude larger than yours, are often the exact opposite ones that'll make sense for you.

- 媒体・日付: Signal v. Noise, 2016 年 2 月 29 日
- URL: https://signalvnoise.com/svn3/the-majestic-monolith/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。表示なし（ページ末は © 1999 - 2023 Basecamp）。引用は短く。 要旨（本 skill の言葉。引用が言うのは、cargo culting の本質という一文（何を指すかは引用の範囲外）、プログラマが 12 人だけという記述、桁違いに大きい組織に合う型は、自分に合う型とは正反対のことが多いという主張。マイクロサービス志向が何千人規模の組織には妥当という認識・Basecamp が 2003 年からモノリスで書いてきた経緯は、引用の範囲外）: 筆者は、桁違いに大きい組織に合う型は、自分の組織に合う型とは正反対のことが多いと言う。Basecamp のプログラマは 12 人と、同社の自称として述べる。 使いどころ（本 skill の整理）: 揺り戻しの意見側の代表。「組織の規模に合う型を選ぶ」の根拠。Basecamp の人数は 2016 年時点の自称で、一般化しない。 区分の根拠: (i)。記事の主題は、規模に合わない型を採ることへの反論（(i)）。1 つ目の引用は cargo culting の本質という一文で、何を指すかは引用に含まれない。2 つ目の引用は Basecamp のプログラマの数（12 人）。3 つ目の引用は、桁違いに大きい組織に合う型についての主張。 注意: 人数（12 人）は記事の記述で確認した。

### S104 Twilio Segment（Alexandra Noonan）, "Goodbye Microservices: From 100s of problem children to 1 superstar"

> Instead of enabling us to move faster, the small team found themselves mired in exploding complexity.

> As our velocity plummeted, our defect rate exploded.

> with 3 full-time engineers spending most of their time just keeping the system alive.

- 媒体・日付: Segment（現 Twilio）の開発者向けブログ, 2018 年 7 月 10 日
- URL: https://segment.com/blog/goodbye-microservices/
- URL（原稿）: https://www.twilio.com/en-us/blog/developers/best-practices/goodbye-microservices（Twilio ドメイン側の同記事のページ。この項目の引用の照合に使った）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。表示なし（ページ末は Copyright © 2026 Twilio Inc）。引用は短く。 要旨（本 skill の言葉。引用は、小さなチームが複雑さに足を取られたこと、速度が落ち欠陥が増えたこと、3 人の常勤が維持に追われたことの部分だけ。宛先ごとに分けた経緯・共有ライブラリの変更の波及・まとめた後の生産性・結論の節の記述は引用の範囲外）: Segment は宛先（destination）ごとに分けたサービスを多数運用したところ、共有ライブラリの変更の試験・展開が全体に波及し、速度が落ち、欠陥が増え、3 人の常勤が維持に追われた。宛先を 1 つのリポジトリ・1 つのサービスにまとめ、依存の版を 1 つに揃えたところ生産性が上がったと自称する。結論の節に「簡単な決定ではなかった」とも書く。 使いどころ（本 skill の整理）: 小さなチームでサービスを増やしすぎた失敗の型と、揺り戻しの公開事例。マイクロサービス一般の否定ではない。「宛先ごとのサービス」という分け方の話は、引用の範囲外。数値は同社の自称で、一般化しない。 区分の根拠: (ii)。会社の自称の記事。記事の記述が原文と一致することを確認した。

### S105 Shopify Engineering（Kirsten Westeinde）, "Deconstructing the Monolith"

> We chose to evolve Shopify into a modular monolith, meaning that we would keep all of the code in one codebase, but ensure that boundaries were defined and respected between different components.

> Each software architecture has its own set of pros and cons, and a different solution will make sense for an app depending on what phase of its growth it is in.

> It has been worked on for over a decade by more than a thousand developers.

- 媒体・日付: Shopify Engineering, 2019 年 2 月 21 日
- URL: https://shopify.engineering/deconstructing-monolith-designing-software-maximizes-developer-productivity
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は各権利者。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、モジュラーモノリス（1 つのコードベースの中で境界を定めて守る）へ進化させたこと、成長の段階によって適する解が変わること、十年超・千人超の開発者が関わったこと。Rails であること・境界が無く結合が非常に高かったこと・マイクロサービスを選ばなかったことは、引用の範囲外）: 十年超・千人超の開発者が触れたモノリスを、1 つのコードベースの中で境界を定めて守るモジュラーモノリスへ進化させた。成長の段階によって適する形は変わると述べる。 使いどころ（本 skill の整理）: モノリスの中で境界を定めて守る道の事例（マイクロサービスへ行かなかったという位置づけは、引用の範囲外）。「千人超」「十年超」は同社の自称で、小さな組織に当てはめない。 区分の根拠: (ii)。会社の自称の記事。記事の記述が原文と一致することを確認した。

### S106 Istio（Craig Box, Google）, "Introducing istiod: simplifying the control plane"

> Microservices are a great pattern when they map services to disparate teams that deliver them, or when the value of independent rollout and the value of independent scale are greater than the cost of orchestration.

- 媒体・日付: Istio ブログ, 2020 年 3 月 19 日（Istio 1.5）
- URL: https://istio.io/latest/blog/2020/istiod/
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。表示なし（Istio ドキュメントのライセンスはページから確認できていない。U）。引用は短く。 要旨（本 skill の言葉。引用が言うのは、マイクロサービスが良い型になる 2 つの条件だけ。Istio の制御プレーンがどちらにも当たらないと利用者から聞いたこと・1.5 で複数の構成要素を 1 つのバイナリ istiod にまとめたことは、引用の範囲外）: マイクロサービスは、サービスが別々のチームに対応するとき、または独立した配備の価値と独立した拡大の価値を、オーケストレーションの費用と比べて上回るときに良い型。 使いどころ（本 skill の整理）: 「分ける条件」を言葉にしている点で、判断基準の出典になる。揺り戻しの事例としては使わない（制御プレーンの統合の記述は、台帳に引用していない）。 区分の根拠: (ii)。記事の主題は、自社の製品（istiod）の紹介。手法・指針の公式文書（S057〜S059）は、その指針が何であるかの一次資料なので A だが、この記事は自社の製品を自ら述べる文書なので C。記述が原文と一致することを確認した。

### S107 Prime Video Tech（Marcin Kolny）, "Scaling up the Prime Video audio/video monitoring service and reducing costs by 90%"

> Moving our service to a monolith reduced our infrastructure cost by over 90%.

> the way we used some components caused us to hit a hard scaling limit at around 5% of the expected load.

> The two most expensive operations in terms of cost were the orchestration workflow and when data passed between distributed components.

- 媒体・日付: Prime Video Tech ブログ, 2023 年 3 月 22 日
- URL: https://web.archive.org/web/20231230202019/https://www.primevideotech.com/video-streaming/scaling-up-the-prime-video-audio-video-monitoring-service-and-reducing-costs-by-90（Internet Archive の保存ページ。保存時点は 2023-12-30 20:20:19 UTC。この項目の引用の照合に使った。ページ表記は © 1996-2023 Amazon）
- 参考（取得できなかった元の URL）: https://www.primevideotech.com/video-streaming/scaling-up-the-prime-video-audio-video-monitoring-service-and-reducing-costs-by-90（元の記事。取得時点では元のサイトに接続できなかった）
- 取得日: 2026-11-20
- 検証区分: C
- 備考: ライセンス: 短い引用のみ。表示なし（著作権は Amazon。引用は短く）。 要旨（本 skill の言葉。引用が言うのは、サービスをモノリスへ移したらインフラ費用が 90% 超下がったこと、一部のコンポーネントの使い方のせいで想定負荷の約 5% で拡張の限界に当たったこと、費用が最も高い 2 つの操作がオーケストレーションのワークフローと分散コンポーネント間のデータの受け渡しだったこと。数千の同時ストリーム・Step Functions と Lambda・1 プロセスへの書き直し・状態遷移数・S3 の呼び出し・映像・音声の欠陥検出という対象は、引用の範囲外）: 90% 超は、同社の 1 つのサービス（記事の題名による監視サービス）のインフラ費用の削減で、開発や移行を含む総費用ではない。引用は「our service」と言い、Prime Video 全体の構成の話ではない。数値（"over 90%"）は同社チームの自称。 使いどころ（本 skill の整理）: 揺り戻しの公開事例の中心。モノリスへ移したらインフラ費用が 90% 超下がったという自称と、費用が最も高かった操作（オーケストレーションと、分散コンポーネント間のデータの受け渡し）を、同社チームの自称として示す。「サーバーレス・分散が合わないのは、データの受け渡しが多い処理」という限定は、本 skill の整理（引用は、費用が最も高い操作を述べるだけ）。「ケースごとに決める」旨と、拡張が縦方向になる代償は、引用に載せていないので、本 skill の根拠にしない。 区分の根拠: (ii)。同社チームの自称。アーカイブ版の原文と一致。元サイトの現行の記事の有無は未確認。 注意: アーカイブ版の原文と一致した。元ドメインには取得時に接続できず（名前解決できず）、元記事の現行の公開状況は未確認。

### S108 Fritzsch ほか, "Resist the Hype! Practical Recommendations to Cope With Résumé-Driven Development"

> we found empirical support for a tendency to overemphasize technology trends in résumés and the application process.

> This phenomenon has previously been reported anecdotally and somewhat humorously under the label Résumé-Driven Development (RDD).

- 媒体・日付: arXiv:2307.02850, 2023 年 7 月 6 日提出（IEEE Software 掲載版は未確認）
- URL: https://arxiv.org/abs/2307.02850
- 取得日: 2026-11-20
- 検証区分: A
- 備考: ライセンス: 短い引用のみ。arXiv の全文の HTML 版に「License: arXiv.org perpetual non-exclusive license」とある。Creative Commons の表示は見つけられなかった。短い引用に留める。 要旨（本 skill の言葉。引用が言うのは、著者らが、履歴書と応募の過程で技術の流行を過度に重視する傾向への実証的な裏づけを得たと述べる点と、この現象は以前から、履歴書駆動開発（RDD）の名で、逸話として、やや冗談めかして語られてきた、という点だけ。調査の人数・割合・標本は引用の範囲外）: 履歴書と応募の過程で、技術の流行を過度に重視する傾向に、実証的な裏づけがあると著者らは述べる。 使いどころ（本 skill の整理）: 実証の結果を紹介する用途は、履歴書と応募の場面に限る。技術選定への応用は、本 skill の整理である。 区分の根拠: 著者らが提出した論文の頁（arXiv は提出の場）で、抄録を引いた。他媒体の複製ではなく、(i)(ii) に当たらない。
