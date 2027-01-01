# engineer-architecture 出典台帳: 未検証・調査の限界

`../sources.md` から分けたファイル。「未検証・調査の限界」を収める。凡例（検証区分の意味）は [legend.md](legend.md)、番号とファイルの対応は [sources.md](../sources.md) の表にある。

## 未検証・調査の限界

未検証（U）の項目は番号を振らず、事実・引用として使わない。次の表は、確かめられなかったもの・取得できなかったものと、skill での扱いである。

| 対象 | 状況 | 扱い |
|------|------|------|
| Brooks の No Silver Bullet の公式な版（IEEE Computer 1987 年 4 月号） | IEEE 頁は取得できたが本文は無く、照合に使えなかった。S002 は個人サイトの複製（B） | 公式な版へ差し替えるまで B のまま |
| Stevens・Myers・Constantine 1974 の論文本文（IBM Systems Journal） | 取得できていない。結合度・凝集度は経歴ページ経由（S007、B）にとどまる。1968 年の初出も本文未確認 | 原論文を読んだとは書かない |
| オブジェクト指向・SOA の歴史の一次資料 | Fowler の記事（S019・S020）にとどまる。1990 年代の CORBA などの一次資料は未取得 | Fowler の記事の記述として書く |
| Hyrum の法則の初出の年 | hyrumslaw.com から確認できなかった。命名者が Titus Winters であることはページに書いてある（S101）。Software Engineering at Google 版は未取得 | 年は書かない |
| 履歴書駆動開発（RDD）の語の初出 | 確認できていない。arXiv の抄録は「逸話・冗談として語られてきた」とだけ書く（S108） | 初出を書かない |
| SEI の品質特性シナリオ（六要素）と ATAM の手順 | 書誌頁と抄録のみ確認（S048）。報告書本文は未読 | シナリオの要素や ATAM の手順は台帳に書かない |
| MacCormack らの論文本文 | 論文の PDF は取得が拒否された。抄録の範囲のみ（S092） | 抄録の範囲で書く |
| 逆コンウェイ操作の初出（LeRoy と Simons、Cutter IT journal、2010 年 12 月号） | Fowler の頁の記述経由のみ。原本は未確認（S090） | 「Fowler によれば」と書く |
| Conway 原論文の掲載号の月（Datamation 1968 年 4 月とする説明） | 原稿から確認できていない（年のみ確認。S086） | 年だけ書く |
| Parnas 1972 の ACM Digital Library の頁 | 403 で取得不可。S008 は大学サイトの PDF の複製（B）。ACM の DOI は本文から確かめられなかった | URL は大学の PDF とし、DOI は書かない |
| Fowler の「Strangler Application」2004 年の初出 | 取得せず。S078 は 2024 年に改稿した頁 | 2004 年の初出の文面は引かず、時点を「2024 年の改稿版」と書く |
| Deutsch の Sun の元頁と、第 8 の誤謬の追加者 | Sun の元頁は 404（Wayback も 404）。S067 はミラー（B） | 「Deutsch が挙げた」と書き、成立の細部は断定しない |
| CAP Twelve Years Later の IEEE 原版 | InfoQ の再掲で照合した。IEEE 原版は取得しておらず、照合していない。S070 は B（S070） | 区分 B のまま。原版へ差し替えるまで、本人の発言として逐語で示さず、要旨にする |
| Branch by Abstraction の Paul Hammant 原典 | Fowler の頁の記述のみ。原典の頁は未取得（S082） | 原典の記述として引かず、Fowler の頁として引く |
| Fowler の「ivory tower」（象牙の塔）の語 | "Who Needs an Architect?" に無い（原稿で 0 件。S096） | 象牙の塔批判の一次資料は別途探す。Fowler の記事の語として引かない |
| Prime Video の元記事の現行の公開状況 | 元のドメインに接続できなかった（Internet Archive の保存で取得）。事例はいずれも各社の自称（S107） | 費用・人数の数値を一般化しない |
| Azure Architecture Center の原稿リポジトリとライセンス | 原稿リポジトリは GitHub の API・raw・HTML のいずれも 404 で、LICENSE を確認できなかった（S017） | 逐語引用は短くし、再配布可と書かない |
| Istio ドキュメントのライセンス | 頁から確認できなかった（S106） | 短い引用にとどめ、再配布可と書かない |
| CAP の形式化の原典（Gilbert と Lynch の論文） | 本文を照合できていない。この台帳に書誌も載せていない（S075 は解説記事） | SKILL.md は一貫性・可用性の厳密な定義を断定せず、原典で確かめるよう書く |
| AWS Well-Architected の原稿とライセンス | 公開の原稿リポジトリは見つからず、ライセンス表示も無い（S057・S058・S059・S061） | 短い引用と要旨にとどめる |
