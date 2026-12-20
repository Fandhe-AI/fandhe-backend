# REQ-9 後続 E2E 統合検証レポート — Outbox・同意ゲート実データモデル（イシュー #97）

イシュー #97「MS-6 後続 E2E 統合検証（Outbox Relay 完了待ち）」の受け入れ基準
「Outbox・同意ゲートの実データモデルで E2E 統合検証を完了する」に対する検証記録。
検証手段としていた `scripts/accept/hub-e2e-accept.sh`（`docs/design/outbox-consent-integration.md`
11.2 節の 4 検証項目を実装）は、一度も実測に使わないまま撤去した（次節）。

## 現状（2026-12-20 追記）

**4 つの検証項目はいまも未実測で、REQ-9 の「越境 0 件」は実データモデルでは確認できていない。**
したがって、この受け入れ基準は満たしていない。次節以降は Phase 1 の時点（2026-07-18）の記録で、
撤去したスクリプトの実行手順も当時のまま残してある。現在は実行できない。

### 検証スクリプトの撤去（#1365）

- 相手側のサービスが未完成で、スクリプトが仮に置いたテーブル・列・API の想定は実物と一致しない
- 検証の対象は相手側の DB とサービスだけで、このリポジトリのコードを通らない
- 相手側が完成し契約が確定したら、実物の契約に合わせて作り直す

### このリポジトリのテストで確認済みの範囲

いずれもインメモリのストアに対するテストで、実データモデルでの確認の代わりにはならない。

| 責務 | テスト（`crates/plugin-hub-wiring`） |
|------|------|
| 越境 0 件 | `tests/hub_acceptance.rs` の `cross_tenant_get_by_id_is_blocked_for_all_foreign_ids`・`list_endpoint_returns_only_own_tenant_rows`、`src/outbox.rs` の `list_for_org_does_not_leak_other_tenant_events` |
| テナントコンテキストなしで空 | `src/outbox.rs` の `list_for_org_none_returns_empty_even_with_events_present`・`list_for_org_empty_string_returns_empty` |
| 同意の判定（1 件ごと。未登録・取り消し済み・他テナントは拒否） | `src/consent.rs` の `is_granted_default_is_false_for_unregistered_pair`・`revoke_after_grant_causes_is_granted_to_return_false`・`is_granted_does_not_leak_across_org_boundary` |
| 未同意フィールドの除外（同意が無いテナントは全除外） | `src/consent.rs` の `filter_fields_keeps_only_granted_fields_with_values_and_order`・`filter_fields_removes_everything_for_org_without_consent`・`filter_fields_ignores_consent_of_other_org_or_service` |

- `scripts/accept/hub-wiring-accept.sh` が流すテストは `hub_acceptance` と `src/consent.rs` の `filter_fields` だけで、
  `src/outbox.rs` と `src/consent.rs` の残りのテストは含まない。すべてのテストは CI
  （`.github/workflows/ci.yml`）の workspace 全体のテストが流す

### Issue の経過（日付は日本時間）

- #97 は Phase 1（検証ハーネス・レポート様式の整備、PR #189）のマージと同時に、2026-07-19 に
  クローズされた。実測（Phase 2）の完了によるものではない
- Phase 2 の追跡は後続の #217 へ移した。本リポジトリだけで進められる作業（`OutboxStore` /
  `ConsentStore` の trait とインメモリ実装など）は #243 へ切り出し、完了している
- #217 は、前提（`micro-service-hub` 側の Outbox Relay・同意管理サービスの完了）が未充足のまま、
  2026-09-26 に見送り（not planned）としてクローズされた。実測は行っていない
- 前提が揃ったら #217 を reopen し、下の「着手条件」を満たしたうえで、検証スクリプトを作り直してから
  4 項目の実測を行う

## 状態: 前提待ち（未実施）

**本レポート作成時点（2026-07-18）では実測は未実施。** 実測完了とはみなさない。

- 前提となる `micro-service-hub` の Outbox Relay（MS-5、目標 2026-09-30）・同意管理
  サービス（MS-3、目標 2026-08-31）は roadmap 上の目標日に対しいずれも未到達
- `gh repo view Fandhe-AI/micro-service-hub` は
  `Could not resolve to a Repository with the name 'Fandhe-AI/micro-service-hub'.`
  を返し、現在のアクセス権では進捗を直接確認できない。これは「未完了と断定できる
  根拠」ではなく「確認不能・人間確認要」の事実であり、両者を区別して記録する
- `docs/design/outbox-consent-integration.md` 11.1 節の未決事項（`outbox` テーブルの
  実カラム定義、`consent_grants` 実スキーマ/アクセス方式、`consent_revoked` ペイロード
  形式）も未確定

このため本 PR（Phase 1）は**検証ハーネス・レポート様式・判定記録の先行整備のみ**を
スコープとし、実測（Phase 2）は着手条件成立・ユーザー承認後に別途実施する
（対応可否判定は「可」＝Phase 1、Phase 2 は別途「条件付き可」として扱う。判定記録は
`_/local-plans/97-hub-e2e-verification.md`、`_/` 配下のためコミット対象外）。

**イシュー #97 はこのレポートをもってクローズしない。** 実測（Phase 2）完了まで open
のまま維持する（`.claude/rules/feature-modification.md` 完遂判定 3 条件のうち「受け入れ
基準充足」が本 PR の時点では未充足のため）。
（追記: この方針は実際の経過と異なる。現状は上の「現状」節を参照）

## 検証項目（計画対応表、11.2 節）

| 記号 | 検証項目 | 検証方法 | 期待結果 |
|------|---------|---------|---------|
| A | 越境アクセス時の 0 行（RLS フェイルクローズ） | テナント A のセッションコンテキスト（`SET LOCAL app.current_org_id`）でテナント B の `outbox` 行をパラメータクエリで参照、およびコンテキスト未設定時の同クエリ | 双方とも 0 行（PoC-6 と同型の越境遮断ケースを実データで再実行） |
| B | 同意フィルタの実データ整合 | 実 `consent_grants`（またはサービス API）に対しオプトイン済み/未設定/取り消し済みの 3 状態を用意し、期待集合（同意済みのみ抽出・未登録テナントは全除外）と照合 | 全 3 状態で期待集合と一致（オプトイン原則の実データ確認） |
| C | Outbox Relay 配送 | チェック A と同様にテナント A のセッションコンテキスト（`SET LOCAL app.current_org_id`）下で検証用イベントを `enqueue`（業務トランザクション内 INSERT 相当）し、同コンテキスト下で Relay によるポーリング配送（配送状態列の遷移）をタイムアウト付きで確認 | タイムアウト（既定 30 秒）以内に配送済みと確認できる（`FORCE ROW LEVEL SECURITY` 下でテナントコンテキスト未設定のまま enqueue/poll すると INSERT 失敗または偽陰性 0 件になりうるため、コンテキスト設定は必須） |
| D | RLS ポリシー・`SET LOCAL` の適用漏れ検知 | `pg_class.relforcerowsecurity` カタログ照会で `outbox` テーブルの `FORCE ROW LEVEL SECURITY` 適用を確認 | `relforcerowsecurity = t`（10 節 A05 の申し送り解消） |

## 実行環境（本レポート作成時点、Phase 1）

| 項目 | 値 |
|------|-----|
| 作成日 | 2026-07-18 |
| 対象コミット（作業ブランチ起点、`origin/main`） | `ac438e0`（イシュー #95 マージ時点） |
| rustc | 1.96.0 (ac68faa20 2026-05-25) |
| cargo | 1.96.0 (30a34c682 2026-05-25) |
| psql | 未導入（本 worktree に不在。検証ハーネスは前提チェック段で `exit 2` を返し PASS と偽らない） |
| curl | 8系（`/usr/bin/curl`、`--version` 未記録） |
| micro-service-hub 進捗確認 | `gh repo view Fandhe-AI/micro-service-hub` → 404（Could not resolve to a Repository）。確認不能・要人間確認 |

## 判定サマリー（Phase 1 時点）

前提環境変数（`HUB_E2E_PG_URI` / `HUB_E2E_CONSENT_API` / `HUB_E2E_ORG_A` /
`HUB_E2E_ORG_B`）を意図的に未設定として `scripts/accept/hub-e2e-accept.sh` を実行し、
fail-closed の陰性確認（未成立時に PASS を偽らないこと）のみを行った。

```
$ env -u HUB_E2E_PG_URI -u HUB_E2E_CONSENT_API -u HUB_E2E_ORG_A -u HUB_E2E_ORG_B \
    bash scripts/accept/hub-e2e-accept.sh
実行前提エラー: 以下の環境変数が未設定です（HUB_E2E_PG_URI HUB_E2E_CONSENT_API HUB_E2E_ORG_A HUB_E2E_ORG_B）
前提（micro-service-hub 側 Outbox Relay・同意管理サービスの稼働、接続情報の
安全な受け渡し）が成立するまで本スクリプトは実測できません。
docs/design/outbox-consent-integration.md 11.1/11.2 節・イシュー #97 参照。
$ echo $?
2
```

| 判定 | 基準 | 詳細 |
|------|------|------|
| （未実施） | A: 越境アクセス時の 0 行 | 前提未成立のため未実測 |
| （未実施） | B: 同意フィルタの実データ整合 | 前提未成立のため未実測。加えて同意管理サービス API 契約（11.1 節）未確定のため実装済み判定ロジック自体が SKIP を返す設計（`check_consent_filter_parity`） |
| （未実施） | C: Outbox Relay 配送 | 前提未成立のため未実測 |
| （未実施） | D: RLS ポリシー・`SET LOCAL` 適用漏れ検知 | 前提未成立のため未実測 |

**この表は「未実施」を「PASS」と混同しない（fail-closed）。実測は Phase 2 で行い、
本レポートを更新する。**

## ローカル代替環境での予行について

本 worktree には `docker`（共有デーモン、他の並列実装 worktree と共有）が導入されて
いるが、共有インフラへ新規コンテナを起動すると並列実行中の他イシューの作業に影響し
うるため、本 PR では実施しなかった（グローバル状態を変更しない運用制約）。また
`psql` クライアント自体が本 worktree に未導入であり、クエリ部分単体の疎通確認も
実施していない。予行を行う場合は隔離済みの使い捨て環境（専用コンテナ・専用
worktree）で実施し、実測（Phase 2）と混同しないことを明記した上で別途記録する。

## 着手条件（Phase 2、`.claude/rules/feasibility-guardrail.md` 6 節）

1. `micro-service-hub` 側 Outbox Relay（MS-5）・同意管理サービス（MS-3）の完了確認
   （人間によるアクセス権付与または進捗情報の提供が必要）
2. `docs/design/outbox-consent-integration.md` 11.1 節未決事項（`outbox` 実カラム
   定義・`consent_grants` 実スキーマ/アクセス方式・`consent_revoked` ペイロード形式）
   の確定情報入手
3. 検証用環境の接続情報（`HUB_E2E_PG_URI` 等）の安全な受け渡し（シークレットとして
   コミットしない経路での提供）

3 点すべて成立し、かつユーザー承認を得た上で対応可否 3 軸（実施可能か・安全か・
影響範囲が許容内か）を再判定してから Phase 2 に着手する。承認は 3 軸再判定を省略
しない（`.claude/rules/feasibility-guardrail.md` の運用どおり）。

## 検証コマンド一覧（Phase 2 実施時の再現手順）

```bash
# 4 検証項目をまとめて実行（着手条件成立後）
HUB_E2E_PG_URI="postgres://user:pass@host:5432/dbname" \
HUB_E2E_CONSENT_API="https://consent.example.internal" \
HUB_E2E_ORG_A="<org-a-uuid>" \
HUB_E2E_ORG_B="<org-b-uuid>" \
bash scripts/accept/hub-e2e-accept.sh

# 前提未成立時の fail-closed 陰性確認（実行前提エラー、exit 2）
env -u HUB_E2E_PG_URI -u HUB_E2E_CONSENT_API -u HUB_E2E_ORG_A -u HUB_E2E_ORG_B \
    bash scripts/accept/hub-e2e-accept.sh

# 構文・静的検証
bash -n scripts/accept/hub-e2e-accept.sh
shellcheck scripts/accept/hub-e2e-accept.sh
```

## 関連

- 設計・未決事項: `docs/design/outbox-consent-integration.md`（1.3 節・11 節）
- 前提タスク（クローズ済み）: TASK-9.1〜9.6（#61〜#65・#89）
- 対応可否判定記録: `_/local-plans/97-hub-e2e-verification.md`（ローカル、コミット対象外）
