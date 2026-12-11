# イシュー #1143: HttpArena の運営状況と比較条件

`docs/design/world-fastest-plan.md` 13 節「推測・未確認の一覧」の最後の項目「HttpArena の運営状況と
比較条件」への回答。決定 9（外部での裏付けは公開ハーネスと生データで代替し、HttpArena は Phase 5 で
中身を確かめてから決める）の「中身を確かめる」部分にあたる。提出するかどうかの判断は #1144 の人手判断で、
本書は判断材料と推奨までを書く。計画文書・公開クレートは変更していない。

調査は読み取りのみ。HttpArena 側への PR・issue・コメント・ボットコマンドの投稿、アカウント作成、
先方のハーネスやコンテナの実行は行っていない。

## 1. 結論

| 論点 | 結果 |
|------|------|
| 運営状況 | **活発**。2026-12-10 まで毎日のようにコミットがあり、外部の提出 PR が数日で取り込まれている。ただし運営は実質 1 人に偏る（3 節） |
| 運営主体 | GitHub 組織 `http-arena`（2026-11-26 作成。それ以前は個人アカウント名義）。主要メンテナは `MDA2AV`。法人・スポンサーの記載は確認できず |
| 比較条件 | 単一機（Threadripper PRO 3995WX、64C/128T）の半分をサーバ、残り半分を負荷生成に使う。HTTP/1.1 の主負荷は gcannon（io_uring）。3 回測って最良値を採る |
| pipelining | **スコアに入らない参考表示**（faded column）。計画 12 章の再開条件（外部の場が pipelining を評価軸にしている）には**当たらない** |
| 提出方法 | `frameworks/<名前>/` に Dockerfile・meta.json・ソースを置く PR。計測は PR 上のコマンドで依頼し、先方の機械で実行される |
| 本計画との両立 | 既定構成・既定 DoS 上限のまま出せるプロファイルが限られる（接続数 10,000 の既定上限を超える負荷がある）。出すプロファイルを選べば両立する（6 節） |
| 推奨 | **保留**（再検討条件付き）。提出自体は可能で、場の質も高い。ただし #1064（Date）の反映前に出すと、後から数値が変わる比較が公開で残る（7・8 節） |

## 2. 調べた方法と日付

取得日はすべて 2026-12-12。検索に本リポジトリ名・組織名は含めていない。

- `gh repo view` / `gh api` による GitHub のメタデータ（作成日・最終 push・フォーク関係・ライセンス・コミット履歴・
  貢献者・PR の履歴・ツリー）
- http-arena.com のトップページ（WebFetch）
- 先方リポジトリ内のドキュメント原稿（`site/content/docs/**`）、`scripts/lib/profiles.sh`、`scripts/validate.sh`、
  `frameworks/{axum,hyper,ntex,actix}/` を `gh api` でテキストとして読んだ
- ドキュメントサイト本体の一部ページは WebFetch で要約しか返らなかったため、同じ内容を原稿で確かめた

要約系の情報（WebFetch の返答）は、原稿または `gh api` の値と突き合わせたものだけを事実として書く。

## 3. 運営状況

| 項目 | 値 | 出典 |
|------|-----|------|
| 本家リポジトリ | `http-arena/HttpArena`（`MDA2AV/HttpArena` は同じ repo へのリダイレクト） | `gh repo view`、homepage は http-arena.com |
| フォーク | `leocaolab/HttpArena` は本家のフォーク（`isFork: true`、最終 push 2026-10-28）。本家ではない | 同上 |
| 作成 | repo は 2026-03-04、組織は 2026-11-26 | `gh repo view`、`gh api orgs/http-arena` |
| 最終 push / 最終コミット | 2026-12-11 / 2026-12-10 | `gh api` |
| コミットの頻度 | 直近 100 件が 2026-11-22〜12-10（約 18 日）。1 日あたり 2〜17 件 | `gh api .../commits` |
| 貢献者 | 100 人超（取得できた一覧で 119 件）。上位は `MDA2AV` 1163、`BennyFranciscus` 385、`p8` 168 | `gh api .../contributors` |
| open PR | 49 件 | `gh api` の `Link` ヘッダ |
| 外部 PR の処理 | 直近の closed PR 100 件のうち 92 件が merge。merge までの中央値は約 53 時間 | `gh api .../pulls?state=closed` |
| ライセンス | MIT | `gh repo view` |
| アーカイブ | されていない | 同上 |
| 規模 | トップページの表示で、HTTP/1.1 の総合順位に 115 件、全体で 233 件。結果の最終更新は 2026-12-10（現行は「Alpha Round」） | http-arena.com |

運営主体について確認できたこと・できなかったこと。

- 確認: 組織 `http-arena` の名称欄は空。サイトも運営者の法人名や governance を書いていない。計測待ち行列のページは
  `genhttp.run` ドメインにある（`benchmark-queue` の原稿）。
- 推測: 主要メンテナ `MDA2AV` の個人運営に近く、GenHTTP プロジェクトと関係がある（待ち行列のドメインと、`MDA2AV` が
  `genhttp-*` の PR を出していることから）。資金源・計測機の所有者は未確認。
- 推測: 1 人への偏りが大きい（コミットの過半が 1 人）ため、メンテナ 1 人の都合で更新が止まりうる。
  ただし外部貢献者が多く、ツールも公開されているため、止まっても過去の結果とハーネスは残る。
- 時間軸の注意: 組織化・大規模化が 2026-11 以降で、運用は約 9 か月。ルールの変更が速い（本書の `pipelined` の
  扱い変更が一例。先方の issue #1058 を原稿が参照している）。

## 4. 比較条件

### 4.1 ハードウェアと計測方法

| 項目 | 値 | 出典 |
|------|-----|------|
| 計測機 | 1 台。AMD Threadripper PRO 3995WX（Zen 2、64C/128T、1 NUMA、メモリ 257 GB） | `docs/hardware` |
| 割り当て | サーバ側 `0-31,64-95`（物理 32 コア、論理 64）。負荷生成側 `32-63,96-127`。DB 系は 3 分割 | 同上 |
| ネットワーク | Docker `--network host`。サーバと負荷生成は同一機の loopback | `docs/test-profiles` |
| 実行回数 | (プロファイル, 接続数) ごとに 3 回。**最良の 1 回を採る** | 同上 |
| 計測時間 | 既定 5 秒。`async` 系 10 秒、`latency-*` 20 秒 | 同上 |
| 計測の実行者 | 先方の計測機のみ。自己申告は受け付けない（トップページに「Nothing is self-reported」） | http-arena.com |
| 計測待ち | PR 上のコマンドで依頼。計測機は 1 台で、全実行が 1 本の待ち行列を通る | `benchmark-queue` |

本計画との関係（事実）: 計画 4.2 節・13 節が気にしていた「loopback で受信処理の CPU がどちらに計上されるか」は、先方も
同じ構成（同一機・loopback）。ただし先方は CPU を物理コアで分けて固定している。

### 4.2 負荷ツール

| 対象 | ツール | 出典 |
|------|--------|------|
| HTTP/1.1 の大半（baseline・limited-conn・async・json-comp・接続保持） | gcannon（io_uring 製の自前ツール） | `docs/load-generators` |
| HTTP/1.1 の TLS 系（static-tls・json-tls） | wrk | 同上 |
| 固定レート（latency-1m / latency-10k / 8gbit） | zrk（coordinated-omission 補正付き） | 同上 |
| HTTP/2・gRPC | h2load。HTTP/3 は h2load-h3 | 同上 |
| WebSocket | gcannon（`--ws`） | 同上 |

スレッド数は 64。baseline は閉ループ（各接続が 1 要求ずつ）で、本計画の M1（飽和時 RPS）に近い。固定レート系は
開ループに近く、本計画の M1' に対応しうる（推測。zrk の詳細は読んでいない）。

### 4.3 プロファイルと必須要件

HTTP/1.1 の plaintext で本計画の対象になりうるプロファイル（`scripts/lib/profiles.sh`）。

| プロファイル | 接続数 | 内容 | スコア |
|--------------|--------|------|--------|
| `baseline` | 4,096 | `/baseline11` の GET・POST（Content-Length）・POST（chunked）の混合 | あり |
| `limited-conn` | 4,096 | 10 要求ごとに再接続 | あり（`scripts` の定義より。重みは未確認） |
| `uneven-con` | 64,000 | baseline を、一部の接続だけが忙しい状態で再測定 | あり（推測） |
| `async` | 32,000 | `/delay/{ms}` | あり（推測） |
| `latency-1m` / `latency-10k` | 1,024 | 固定レート。CPU・平均遅延・p99 から 0-100 点 | あり（1 プロファイル分の重みを共有） |
| `connections-1m` / `-5m` | 最大 100 万 / 500 万 | 保持接続数。500 万は許可リスト制 | 100 万はあり、500 万はなし |
| `json-comp` | 4,096 / 16,384 | 圧縮付き JSON | あり |
| `pipelined` | 4,096 | 深さ 16 | **なし（参考表示のみ）** |

TLS・HTTP/2・HTTP/3・gRPC・DB のプロファイルは、v1 スコープ外（`docs/design/v1-scope-tls-multipart.md`）または
本計画の比較対象外（決定 2）に当たるため、出せない。WebSocket は `websocket` feature で出せる可能性があるが、
要件（`/ws` の echo、接続数最大 16,384）の詳細は未確認。

応答ヘッダの要件: validator が確かめるのは `Content-Type: text/plain`（charset 付きも可）と、本文の値、断片化した
リクエストの再構成（全バイト位置での分割を含む）、反キャッシュの乱数入力。`scripts/validate.sh` に `Date` の
検査は見つからなかった（検索のみ。全行を読んではいない）。したがって `Date` 無しでも通る可能性が高い（推測）。

### 4.4 カテゴリ分けと集計

- 型（`meta.json` の `type`）: Flagship（本番実績あり）／Emerging／Experimental（既定では非表示）の 3 段階、
  別枠で Engine（アプリが載らない生ソケット等）と Infrastructure（nginx 等）。互いに別集計。
- 動作モード: `standard`（既定構成・本番文書にある設定のみ）と `tuned`（非既定の設定・実験フラグ可）。
  tuned は輪付きで同じ表に載る。
- Rust の例: axum は flagship・standard、hyper は engine、ntex・actix も登録あり。
- 集計: プロファイルごとに最良を 1,000 点とする正規化の合計（総合）。プロトコル族ごとの総合もある。
  「完成度」（ルーティング・ミドルウェア・リクエスト・レスポンス）の 4 軸のうち自前でないものごとに合計から 2.5% 減。
- `standard` の `baseline` 規則: 「フレームワークの標準 HTTP サーバを既定設定で使い、ワーカ数の調整・TCP チューニング・
  実験フラグは不可」（原稿）。

## 5. 提出の方法と条件

流れ（`docs/add-framework`、`directory-structure`、`meta-json`、`benchmark-queue`）。

1. `frameworks/<名前>/` に `Dockerfile`・`meta.json`・ソースを置く PR を出す。ポートは 8080（HTTP/1.1）など
   プロファイルごとに固定。データ・証明書は先方が読み取り専用でマウントする。
2. `meta.json` に表示名・言語・エンジン・`type`・`mode`・`completeness`・参加する `tests` を書く。
   `tests` に書いたプロファイルだけが計測される。
3. PR のコメントで `/benchmark -f <名前> [-t <テスト>]` を依頼する。計測機で実行され、結果は PR にコミットされ、
   merge で表に載る。コンプライアンス（`/spec`）と耐性（`/resilience`）は別コマンドで任意。
4. 待ち行列は依頼順を基本に、Flagship・Emerging は 4 時間分先に出る。直近の計測時間が長い人は後ろになる。

条件・負担（事実）:

- 提出物は先方の repo（MIT）に入る。依存は通常どおり crates.io から取れる（axum・ntex の `Cargo.toml` で確認）。
  公開版 0.6.1 を指せば出せる。git 参照を許すかは未確認。
- `standard` の最低条件は「HTTP を自前で実装していること」（`frameworks/_index`）。ルーターやミドルウェアは必須でない。
- 掲載後の保守: 規則としての義務は見つからなかった。実態として他者が版の更新 PR を出している
  （例: 「Update rack to latest」）。`maintainers` に GitHub ユーザー名を書くと、自分の entry を触る PR が通知される。
- 撤回の可否: 原稿に見当たらない（`enabled: false` で計測対象から外せるが、過去の結果が表から消えるかは未確認）。

## 6. 本計画の条件との両立

| 先方の条件 | 本計画の条件 | 判定 | 根拠 |
|------------|--------------|------|------|
| `baseline` 4,096 接続、`limited-conn` 4,096、`latency-*` 1,024 | 既定の接続上限 10,000（`crates/core/src/server.rs` の `DEFAULT_MAX_CONNECTIONS`）、AC8 | **両立** | 上限内。上限を上げずに出せる |
| `uneven-con` 64,000、`async` 32,000、`json-comp` 16,384、`connections-1m` | 同上 | **不可（既定のままでは）** | 既定上限 10,000 を超える。上げれば `tuned` 扱いで、AC8（上限を緩めた数値を最速の根拠にしない）に反する。出さない |
| `standard` は既定構成、ワーカ数・TCP 調整は不可 | AC8、既定構成 | **両立** | fandhe の既定構成をそのまま出せる。ワーカ数などの調整が必要になる場合は、`tuned` として別 entry にするか出さない |
| 応答は `Content-Type: text/plain` と本文のみ検査 | AC6（`Date` 付与） | **両立（先方は未検査と推測）** | 先方が `Date` を要求しない。AC6 は本計画側の要件。`#1064` の反映後に出せば、本計画の公平性の要件も満たす |
| LTO・`codegen-units`（先方の axum は thin LTO、ntex は fat LTO） | L6a（ビルド設定） | **両立** | ビルド設定は entry 側の自由（Dockerfile）。ただし `standard` の「既定構成」との境界は先方のレビューで決まる（不明） |
| 範囲は多言語・多プロトコルの総合順位 | 決定 2（まず Rust の HTTP/1.1 に限る） | **条件付き** | 総合順位は TLS・HTTP/2 等を含み、fandhe は出せない。HTTP/1.1 のプロファイル別の表と、言語別の絞り込みを根拠にする |
| `pipelined` は参考表示のみ（深さ 16、スコア対象外） | 決定 1（M2 は計測のみ、L2・S2・ADR-2 は保留） | **再開条件に当たらない** | 計画 12 章の再開条件は「外部の場が pipelining を評価軸にしていると分かった時点」。先方は評価軸にしていない。この判定は #1144 でも確認されたい |
| 3 回中最良値を採る、5 秒計測 | M1（飽和）・A/A | **注意** | 最良値は上振れに寄る。本計画の中央値評価とは異なる。先方の数値は本計画の数値と直接並べない |
| コンプライアンス（Http11Probe）の点数が列として載る（総合には入らない） | AC9（hyper / httparse との差分） | **参考** | 任意。受け入れ判定は AC9 が担い、先方の点数は外部証跡として使える |

## 7. 提出した場合の公開範囲と影響

- 結果の公開: 順位・RPS・（任意で）コンプライアンス点が、先方サイトと `site/data/` に恒久的に載る。fandhe の名前で
  actix・axum・ntex 等と並べて比較される。
- 再現性: 先方の機械（Threadripper 1 台）と先方のツール・設定で測られる。本計画の公開ハーネス（Phase 5 の 2）で
  測る数値とは機械・ツール・集計（最良値と中央値）が異なる。**どちらを正とするかは別に決める必要がある**
  （推測: 本計画の数値を正とし、先方の数値は第三者による外部裏付けとして併記する形が整合する）。
- 運用負担: 先方の規則・ツールの変更への追随（変更が速い）。fandhe の版の更新は PR で出す。
- リスク:
  - 古い数値が残る: 提出後に fandhe の実装が改善・変更されても、再提出するまでは古い版の数値が載る。
  - 未飽和・カテゴリ違いの数値が独り歩きする: 出すプロファイルを絞ると総合順位は低く見える（推測。総合は全プロファイルの
    正規化値の合計で、出さないプロファイルは 0 扱いに近い）。
  - 提出物に含めるのは公開済みのコードと設定だけにする（秘密情報を含めない）。

## 8. 選択肢と推奨（#1144 への引き渡し）

### (1) 提出する

- 利点: 第三者の場で再現できる外部裏付けが得られる。Rust 勢（actix・axum・ntex）と同じ土俵で並ぶ。計測機は先方持ちで、
  専有機の費用（計画 13 節の未確認項目）が不要。
- 欠点: 今出すと `Date` 未付与（AC6）の数値が公開で残る。出せるプロファイルが `baseline`・`limited-conn`・`latency-*`
  程度に絞られる。
- 前提: `standard`・既定構成・既定 DoS 上限のまま、接続上限内のプロファイルだけを `tests` に書く。

### (2) 提出しない

- 利点: 運用負担と、最良値・5 秒計測という本計画と異なる方式の数値が独り歩きするリスクがない。
- 欠点: 決定 9 が代替とした「公開ハーネス + 生データ」だけが外部裏付けになる。第三者の場を使えない。
- 前提: Phase 5 の 2（#1142）の公開ハーネスが予定どおり完成すること。

### (3) 保留

- 利点: 提出に使う版を #1064 反映後・Phase 3 の結果が出た後にできる。提出は PR の追加で出せ、後からでも更新 PR で
  追随できる（他者の更新 PR が多数ある）ため、待つ損失は小さい（推測）。
- 欠点: 場の規則が速く変わる（Alpha Round）ため、再検討時に条件を再確認する手間が増える。
- 再検討条件: #1064（`Date`）が crates.io の公開版に反映されたとき、かつ Phase 3 の M1 の結果が出たとき。
  どちらも満たさなければ、Phase 5 の 2（#1142）の完了時に再検討する。

### 推奨

**(3) 保留**。理由は次のとおり（いずれも本書の事実に基づく）。

1. 場は活発で、提出の費用も小さい（先方の機械・PR 方式・外部 PR の中央値約 53 時間）。したがって (2) の「提出しない」を
   選ぶ理由は弱い。
2. 一方、今出すと `Date` 未付与の数値が公開で残る（6 節）。AC6 は本計画が公平性のために置いた要件で、#1064 が反映されて
   から出すほうが整合する。
3. 提出に使う版は、Phase 3 の改善が入った後のほうが数値に意味がある（推測）。再提出は更新 PR で足りる。
4. 提出する場合も、出すプロファイルは既定上限内の `baseline`・`limited-conn`・`latency-*` に限り、`standard` で出す。

判断は #1144 で人が行う。

## 9. 未確認として残ったこと

- 運営主体の資金源・計測機の所有者、運営者の連絡先（調べていない。連絡は取っていない）。
- `limited-conn`・`uneven-con`・`async` のスコア対象かどうかと重み（総合の重みの表は読んでいない）。
- `Date` を validator が検査するかの全行確認（`grep` のみ）。
- `standard` の `baseline` 規則（ワーカ数の調整不可）が、fandhe の既定のスレッド数設定とどう整合するか。先方のレビューの運用に依る。
- git 参照の依存の可否。提出済み entry の撤回の可否と、撤回後の結果の扱い。
- WebSocket プロファイルの詳細要件（fandhe の `websocket` feature で通るか）。
- 先方の数値（Rust 勢の実測 RPS）。本書では読んでいない。比較の意味づけは #1144 の判断後に必要になれば行う。
- 検索サマリが示したテストプロファイル数の食い違い（16・18・24・30）は、ドキュメントの原稿を一次情報として扱い、
  トップページの「30 プロファイル」と `profiles.sh` の定義（約 30 件）が概ね一致することで解消した。厳密な数は確認していない。

## 10. 出典（すべて取得日 2026-12-12）

- https://www.http-arena.com （トップページ。WebFetch）
- https://github.com/http-arena/HttpArena （`gh repo view`、`gh api` の commits / contributors / pulls / contents）
- https://github.com/leocaolab/HttpArena （フォークであることの確認）
- 先方 repo 内の原稿: `site/content/docs/hardware/_index.md`、`load-generators/_index.md`、`test-profiles/_index.md`、
  `test-profiles/h1/{baseline,pipelined,connections}/`、`add-framework/{_index,directory-structure,meta-json,benchmark-queue}.md`、
  `add-framework/implementation-rules/**`、`scoring/{_index,completeness,composite-score}.md`、
  `test-profiles/compliance/_index.md`
- 先方 repo 内のスクリプトと entry: `scripts/lib/profiles.sh`、`scripts/validate.sh`、`frameworks/{axum,ntex,hyper}/`
- 本リポジトリ: `docs/design/world-fastest-plan.md`（4.2・11・12・13 節）、`crates/core/src/server.rs`
