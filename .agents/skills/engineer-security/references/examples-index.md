# 制作例の一覧

`examples/` の制作例ごとの内容の説明表。どの例を先に読むかを選ぶときに開く。本文中の節名は、この付属ファイルか [SKILL.md](../SKILL.md) の同名の見出しを指す。出典の S 番号は[出典台帳](sources.md)で引く。

| 例 | ファイル | 内容 |
|---|---|---|
| 診療所の予約と問診の Web の脅威モデルの記録 | [examples/threat-model-clinic-booking.md](../examples/threat-model-clinic-booking.md) | 架空の診療所。設計の前。守るものと信頼境界から主な脅威を 4 件に絞った理由、対策と失うもの、残るリスクの受け入れ（人・理由・緩和策・期限）、「十分にできたか」と見直す条件の分け方。返答の文面と記録の本体 |
| 備品貸出アプリの認証と認可の方針の決定記録 | [examples/authn-authz-decision-equipment-loan.md](../examples/authn-authz-decision-equipment-loan.md) | 架空の社内アプリ。パスワードの方針（値は未決）、多要素の追加の判断、既定の拒否と要求ごとの強制、3 種の利用者の権限、未決の表と見直す条件。返答の文面と決定記録の本体 |
| 社内の経費精算 API の鍵の持ち方の設計レビュー | [examples/design-review-secrets-expense-api.md](../examples/design-review-secrets-expense-api.md) | 架空の社内 API。範囲を鍵の持ち方に絞り、点検表の「秘密情報」の 5 項目だけを判定して返す。いいえと不明（資料不足）の分け方、指摘 3 件と判定表の行番号の結び方、決める人と出来事で区切った期限つきの未決。返答の文面と判定表 |
