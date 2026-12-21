//! 同意ゲート（`(org_id, service, info_type)` 単位のオプトイン状態）のストレージ抽象。
//!
//! `docs/design/outbox-consent-integration.md` §4.1 の trait 境界をそのまま実装する。コアは本 trait を
//! 知らず、利用側サービスがインメモリ or PostgreSQL 実装を選んで注入する。
//!
//! # オプトイン原則（デフォルト非共有、フェイルクローズ）
//!
//! [`ConsentStore::is_granted`] は判定不能（未登録テナント・未登録 `(service, info_type)`）の
//! 場合も拒否側（`Ok(false)`）に倒す（§8）。保存先に問い合わせられない場合は
//! `Err(ConsentError::Storage)` を返してよいが、`Ok(true)` は同意を確認できたときだけ返す。
//! 呼び出し側は `Err` を拒否として扱う。
//!
//! # 呼び出し位置
//!
//! [`crate::gate::TenantGate`] の判定通過**後**にハンドラ層から呼ばれ、`RequestGate::check` の同期 API
//! 制約の対象外（§4.2）。インメモリ実装は I/O を伴わないため §4.1 どおり同期 `fn`（非同期 DB クライアント
//! では変更が必要、§4.2）。
//!
//! # 応答からの除外
//!
//! 応答を返す前に [`filter_fields`] を通すと、同意済みのフィールドだけが残る。
//!
//! # `OutboxStore` との関係
//!
//! `ConsentStore::revoke` の取り消しを他サービスへ伝播する場合は、呼び出し元が
//! [`crate::outbox::OutboxStore::enqueue`] で `consent_revoked` を発火する（§8）。[`ConsentStore`] 自体は
//! `OutboxStore` に依存せず、同意管理サービスの実 API にも依存しない（[`InMemoryConsentStore`] は `std` のみ）。

use std::collections::HashMap;
use std::sync::Mutex;

/// `(org_id, service, info_type)` の組（同意状態のキー）。
type ConsentKey = (String, String, String);

/// [`ConsentStore`] 操作の失敗理由。
///
/// 表示は固定文言で、接続情報などの詳細を含まない。原因は実装側が機密を除いてログに
/// 記録してから返すこと。`#[non_exhaustive]` のため、`match` には `_` の腕が要る。
///
/// ```
/// use fandhe_backend_plugin_hub_wiring::consent::ConsentError;
///
/// let e = ConsentError::Storage;
/// assert_eq!(e.to_string(), "同意状態の保存先の操作に失敗しました");
/// match e {
///     ConsentError::Storage => {}
///     _ => {}
/// }
/// ```
///
/// 外部 crate から `_` の腕なしで網羅するとコンパイルできない。
///
/// ```compile_fail
/// use fandhe_backend_plugin_hub_wiring::consent::ConsentError;
///
/// let e = ConsentError::Storage;
/// match e {
///     ConsentError::Storage => {}
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConsentError {
    /// 保存先の操作に失敗した（接続断・タイムアウト等）。原因は持たない。
    Storage,
}

impl std::fmt::Display for ConsentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage => f.write_str("同意状態の保存先の操作に失敗しました"),
        }
    }
}

impl std::error::Error for ConsentError {}

/// 同意ゲート（`(org_id, service, info_type)` 単位のオプトイン状態）
/// ストレージ抽象。
///
/// `docs/design/outbox-consent-integration.md` §4.1 のシグネチャそのもの。
/// 実装はオプトイン原則（デフォルト非共有）をフェイルクローズとして守る
/// こと（§8）。
pub trait ConsentStore: Send + Sync {
    /// `(org_id, service, info_type)` の同意状態を判定する。
    ///
    /// 判定不能（未登録テナント等）はオプトイン原則により拒否側
    /// （`false`）に倒す。`org_id` は必須パラメータであり、暗黙のデフォルト
    /// テナントを持たせない（§6.2）。空文字列 `org_id` は
    /// [`OutboxStore::list_for_org`](crate::outbox::OutboxStore::list_for_org)
    /// の読み出し側ガードと対称に、実装が明示的にガードし登録状態に
    /// 関わらず常に `false`（フェイルクローズ）を返すこと。
    ///
    /// 保存先に問い合わせられないときは `Err(ConsentError::Storage)` を返してよい。
    /// `Ok(true)` は同意を確認できたときだけ返す。呼び出し側は `Err` を同意なしとして扱う。
    fn is_granted(
        &self,
        org_id: &str,
        service: &str,
        info_type: &str,
    ) -> Result<bool, ConsentError>;

    /// 同意取り消し時に呼び出す。実装は Outbox への `consent_revoked`
    /// イベント発火を責務に含めてよい（§8）。
    ///
    /// `Err` は「取り消しが記録されていない」を意味する。呼び出し側は成功とみなさず、
    /// 再試行するかエラーとして扱い、`consent_revoked` を発火済みにしない。
    fn revoke(&self, org_id: &str, service: &str, info_type: &str) -> Result<(), ConsentError>;
}

/// テスト・スパイク用のインメモリ [`ConsentStore`] 実装（PoC-6 相当、§4.1）。
///
/// `Mutex<HashMap<(org_id, service, info_type), bool>>` で同意状態を保持
/// する。未登録の組は `is_granted` が `false`（オプトイン原則の既定値）を
/// 返す。PostgreSQL 実装（同意管理サービスの `consent_grants` テーブル参照）
/// は利用側サービスが提供する（本クレートに sqlx 等を追加しない、
/// .claude/rules/pay-for-what-you-use.md）。
///
/// **実運用での利用は禁止**（プロセス内メモリのみで永続化されず、
/// プロセス再起動で同意状態が失われるため。[`crate::audit::MemoryAuditSink`]
/// と同型の注意事項）。
#[derive(Debug, Default)]
pub struct InMemoryConsentStore {
    grants: Mutex<HashMap<ConsentKey, bool>>,
}

impl InMemoryConsentStore {
    /// 空の `InMemoryConsentStore` を作る（同意皆無 = 全拒否の初期状態）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_hub_wiring::consent::{ConsentStore, InMemoryConsentStore};
    ///
    /// let store = InMemoryConsentStore::new();
    /// assert!(!store.is_granted("org-a", "crm", "email").unwrap());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// テスト・初期データ投入用: `(org_id, service, info_type)` を同意済みに
    /// する。
    ///
    /// 空文字列 `org_id` で登録しても、[`Self::is_granted`] は読み出し側の
    /// 明示ガードにより常に `false` を返す（フェイルクローズ、§7・§8）。
    ///
    /// # Panics
    ///
    /// 内部 `Mutex` が poison 状態の場合に panic する（テスト・スパイク
    /// 専用の型であり本番運用を想定しない、[`Self`] doc の禁止事項）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_hub_wiring::consent::{ConsentStore, InMemoryConsentStore};
    ///
    /// let store = InMemoryConsentStore::new();
    /// store.grant("org-a", "crm", "email");
    /// assert!(store.is_granted("org-a", "crm", "email").unwrap());
    /// ```
    pub fn grant(&self, org_id: &str, service: &str, info_type: &str) {
        self.grants
            .lock()
            .expect("InMemoryConsentStore mutex poisoned")
            .insert(
                (
                    org_id.to_string(),
                    service.to_string(),
                    info_type.to_string(),
                ),
                true,
            );
    }
}

impl ConsentStore for InMemoryConsentStore {
    /// 登録済みかつ `true` の場合のみ `Ok(true)` を返す。未登録の組・
    /// [`Self::revoke`] 済みの組は `Ok(false)`（オプトイン原則のフェイル
    /// クローズ）。空文字列 `org_id` は
    /// [`OutboxStore::list_for_org`](crate::outbox::OutboxStore::list_for_org)
    /// と対称の明示ガードにより、[`Self::grant`] で登録済みであっても常に
    /// `Ok(false)` を返す（暗黙のデフォルトテナントへのフォールバックを
    /// 防ぐ、§6.2・§7・§8）。
    ///
    /// # Panics
    ///
    /// 内部 `Mutex` が poison 状態の場合に panic する。
    fn is_granted(
        &self,
        org_id: &str,
        service: &str,
        info_type: &str,
    ) -> Result<bool, ConsentError> {
        // フェイルクローズ: 空文字列 org_id は暗黙のデフォルトテナントを
        // 意味しないため、登録状態に関わらず常に拒否する
        // （`OutboxStore::list_for_org` の読み出し側ガードと対称、§7・§8）。
        if org_id.is_empty() {
            return Ok(false);
        }

        let key = (
            org_id.to_string(),
            service.to_string(),
            info_type.to_string(),
        );
        Ok(*self
            .grants
            .lock()
            .expect("InMemoryConsentStore mutex poisoned")
            .get(&key)
            .unwrap_or(&false))
    }

    /// 同意を取り消す（未登録の組に対する呼び出しも含め、常に `false` を
    /// 明示的に書き込む）。取り消し後は [`Self::is_granted`] が `false` を
    /// 返す（フェイルクローズ、§8）。
    ///
    /// 本インメモリ実装は [`crate::outbox::OutboxStore`] への
    /// `consent_revoked` イベント発火を行わない（trait 境界の独立性を保つ
    /// ための最小実装。伝播が必要な利用側サービスは `revoke` 呼び出しの
    /// 前後で `OutboxStore::enqueue` を明示的に呼ぶこと、モジュール doc
    /// 「`OutboxStore` との関係」参照）。
    ///
    /// # Panics
    ///
    /// 内部 `Mutex` が poison 状態の場合に panic する。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_plugin_hub_wiring::consent::{ConsentStore, InMemoryConsentStore};
    ///
    /// let store = InMemoryConsentStore::new();
    /// store.grant("org-a", "crm", "email");
    /// assert!(store.is_granted("org-a", "crm", "email").unwrap());
    ///
    /// store.revoke("org-a", "crm", "email").unwrap();
    /// assert!(!store.is_granted("org-a", "crm", "email").unwrap());
    /// ```
    fn revoke(&self, org_id: &str, service: &str, info_type: &str) -> Result<(), ConsentError> {
        self.grants
            .lock()
            .expect("InMemoryConsentStore mutex poisoned")
            .insert(
                (
                    org_id.to_string(),
                    service.to_string(),
                    info_type.to_string(),
                ),
                false,
            );
        Ok(())
    }
}

/// 同意済みのフィールドだけを残し、残りを除いて入力と同じ型で返す。
///
/// フィールド名を `info_type` として [`ConsentStore::is_granted`] に渡し、`Ok(true)` のものだけを
/// 残す。`Ok(false)` も `Err` も除外する（フェイルクローズ）。`org_id` が空なら `store` に
/// 問い合わせず、空を返す。値は変えない。`Vec` では順序も保つ。
///
/// `Vec<(K, V)>`・`HashMap`・`BTreeMap`・`serde_json::Map` にそのまま使える。
///
/// # 呼び出し側の契約
///
/// - 見るのは最上位のフィールド名だけで、**入れ子の中は調べない**。同意済みのフィールドの値は、
///   中に別の項目があってもそのまま残る。入れ子に別の項目がある場合は、その階層でも呼ぶこと。
/// - フィールド名は同意項目名と完全一致で比べる（大小文字も前後の空白も区別する）。名前が違う
///   場合は、同意項目名へ対応付けてから渡すこと。
/// - `org_id` には [`crate::gate::TenantGate`] を通った後の値を使うこと。要求の本文やクエリの値を
///   そのまま渡さない。
///
/// # Examples
///
/// ```
/// use fandhe_backend_plugin_hub_wiring::consent::{InMemoryConsentStore, filter_fields};
///
/// let store = InMemoryConsentStore::new();
/// store.grant("org-a", "crm", "email");
///
/// let fields = vec![("email", "a@example.com"), ("phone", "000-0000")];
/// let shared = filter_fields(&store, "org-a", "crm", fields);
/// assert_eq!(shared, vec![("email", "a@example.com")]);
///
/// // 同意が 1 件も無いテナントでは、すべて除かれる。
/// let fields = vec![("email", "b@example.com")];
/// assert!(filter_fields(&store, "org-b", "crm", fields).is_empty());
/// ```
pub fn filter_fields<F, K, V>(
    store: &(impl ConsentStore + ?Sized),
    org_id: &str,
    service: &str,
    fields: F,
) -> F
where
    F: IntoIterator<Item = (K, V)> + FromIterator<(K, V)>,
    K: AsRef<str>,
{
    // 空の org_id のガードを `ConsentStore` の実装だけに頼らない。
    if org_id.is_empty() {
        return std::iter::empty().collect();
    }

    fields
        .into_iter()
        // `Ok(true)` 以外（`Err` を含む）はすべて除外する。
        .filter(|(name, _)| matches!(store.is_granted(org_id, service, name.as_ref()), Ok(true)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 何を聞かれても同意済みと答える、契約違反のストア。
    struct AlwaysGranted;

    impl ConsentStore for AlwaysGranted {
        fn is_granted(&self, _: &str, _: &str, _: &str) -> Result<bool, ConsentError> {
            Ok(true)
        }

        fn revoke(&self, _: &str, _: &str, _: &str) -> Result<(), ConsentError> {
            Ok(())
        }
    }

    /// 常に保存先の失敗を返すストア。
    struct AlwaysFails;

    impl ConsentStore for AlwaysFails {
        fn is_granted(&self, _: &str, _: &str, _: &str) -> Result<bool, ConsentError> {
            Err(ConsentError::Storage)
        }

        fn revoke(&self, _: &str, _: &str, _: &str) -> Result<(), ConsentError> {
            Err(ConsentError::Storage)
        }
    }

    /// フィールドごとに Ok(true) / Ok(false) / Err を返すストア。
    struct Mixed;

    impl ConsentStore for Mixed {
        fn is_granted(&self, _: &str, _: &str, info: &str) -> Result<bool, ConsentError> {
            match info {
                "a" => Ok(true),
                "b" => Ok(false),
                _ => Err(ConsentError::Storage),
            }
        }

        fn revoke(&self, _: &str, _: &str, _: &str) -> Result<(), ConsentError> {
            Ok(())
        }
    }

    #[test]
    fn filter_fields_removes_fields_when_store_fails() {
        let fields = vec![("email", 1), ("phone", 2)];
        assert!(filter_fields(&AlwaysFails, "org-a", "crm", fields).is_empty());

        let serde_json::Value::Object(body) = serde_json::json!({ "email": 1 }) else {
            unreachable!("object literal");
        };
        assert!(filter_fields(&AlwaysFails, "org-a", "crm", body).is_empty());
    }

    #[test]
    fn filter_fields_keeps_only_ok_true_when_store_mixes_errors() {
        let fields = vec![("a", 1), ("b", 2), ("c", 3)];
        assert_eq!(
            filter_fields(&Mixed, "org-a", "crm", fields),
            vec![("a", 1)]
        );
    }

    #[test]
    fn consent_error_display_is_fixed_and_has_no_details() {
        let e = ConsentError::Storage;
        assert_eq!(e.to_string(), "同意状態の保存先の操作に失敗しました");
        let dynamic: &dyn std::error::Error = &e;
        assert!(dynamic.source().is_none());
    }

    #[test]
    fn filter_fields_keeps_only_granted_fields_with_values_and_order() {
        let store = InMemoryConsentStore::new();
        for name in ["zip", "email", "address"] {
            store.grant("org-a", "crm", name);
        }
        store.grant("org-a", "crm", "birthday");
        store.revoke("org-a", "crm", "birthday").unwrap();

        // phone は未登録、birthday は取り消し済み。
        let fields = vec![
            ("zip", 1),
            ("phone", 2),
            ("email", 3),
            ("birthday", 4),
            ("address", 5),
        ];
        assert_eq!(
            filter_fields(&store, "org-a", "crm", fields),
            vec![("zip", 1), ("email", 3), ("address", 5)]
        );
    }

    #[test]
    fn filter_fields_removes_everything_for_org_without_consent() {
        let store = InMemoryConsentStore::new();
        let fields = vec![("email", 1), ("phone", 2)];
        assert!(filter_fields(&store, "org-a", "crm", fields).is_empty());
    }

    #[test]
    fn filter_fields_ignores_consent_of_other_org_or_service() {
        let store = InMemoryConsentStore::new();
        store.grant("org-b", "crm", "email");
        store.grant("org-a", "billing", "email");
        assert!(filter_fields(&store, "org-a", "crm", vec![("email", 1)]).is_empty());
    }

    #[test]
    fn filter_fields_removes_everything_for_empty_org_id_even_if_store_grants() {
        let fields = vec![("email", 1), ("phone", 2)];
        // 空でなければ残るストアなので、除外は filter_fields 自身のガードによる。
        assert_eq!(
            filter_fields(&AlwaysGranted, "org-a", "crm", fields.clone()),
            fields
        );
        assert!(filter_fields(&AlwaysGranted, "", "crm", fields).is_empty());
    }

    #[test]
    fn filter_fields_matches_names_exactly() {
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");
        let fields = vec![("Email", 1), ("EMAIL", 2), (" email", 3), ("email ", 4)];
        assert!(filter_fields(&store, "org-a", "crm", fields).is_empty());
    }

    #[test]
    fn filter_fields_accepts_json_map_and_checks_top_level_only() {
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "profile");

        let serde_json::Value::Object(body) = serde_json::json!({
            "profile": { "phone": "000-0000" },
            "phone": "000-0000",
        }) else {
            unreachable!("object literal");
        };
        // 入れ子の phone は残る（doc に書いた契約）。
        assert_eq!(
            serde_json::Value::Object(filter_fields(&store, "org-a", "crm", body)),
            serde_json::json!({ "profile": { "phone": "000-0000" } })
        );
    }

    #[test]
    fn filter_fields_accepts_std_maps_and_dyn_store() {
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");
        let store: &dyn ConsentStore = &store;

        let hash = HashMap::from([("email".to_string(), 1), ("phone".to_string(), 2)]);
        assert_eq!(
            filter_fields(store, "org-a", "crm", hash),
            HashMap::from([("email".to_string(), 1)])
        );
        let btree = std::collections::BTreeMap::from([("email", 1), ("phone", 2)]);
        assert_eq!(
            filter_fields(store, "org-a", "crm", btree),
            std::collections::BTreeMap::from([("email", 1)])
        );
    }

    #[test]
    fn is_granted_default_is_false_for_unregistered_pair() {
        // オプトイン原則: 何も登録していないテナントは常に拒否。
        let store = InMemoryConsentStore::new();
        assert!(!store.is_granted("org-a", "crm", "email").unwrap());
    }

    #[test]
    fn is_granted_is_false_for_empty_org_id() {
        // フェイルクローズ: 空文字列 org_id は明示ガードにより、grant で
        // 登録済みであっても常に false を返す（暗黙のデフォルトテナントに
        // フォールバックしない。OutboxStore::list_for_org の読み出し側
        // ガードと対称）。
        let store = InMemoryConsentStore::new();
        assert!(!store.is_granted("", "svc", "email").unwrap());

        store.grant("", "svc", "email");
        assert!(!store.is_granted("", "svc", "email").unwrap());
    }

    #[test]
    fn is_granted_true_after_grant() {
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");
        assert!(store.is_granted("org-a", "crm", "email").unwrap());
    }

    #[test]
    fn is_granted_does_not_leak_across_org_boundary() {
        // テナント境界強制: org-a に同意付与しても org-b からは越境取得
        // できない（別テナントは常に false）。
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");

        assert!(store.is_granted("org-a", "crm", "email").unwrap());
        assert!(!store.is_granted("org-b", "crm", "email").unwrap());
    }

    #[test]
    fn is_granted_does_not_leak_across_service_or_info_type_boundary() {
        // (org_id, service, info_type) の 3 つ組すべてが一致しないと
        // 同意済みとみなされないことを確認する。
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");

        assert!(!store.is_granted("org-a", "billing", "email").unwrap());
        assert!(!store.is_granted("org-a", "crm", "phone").unwrap());
    }

    #[test]
    fn revoke_after_grant_causes_is_granted_to_return_false() {
        // フェイルクローズ: revoke 後は is_granted が必ず false になる。
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");
        assert!(store.is_granted("org-a", "crm", "email").unwrap());

        store.revoke("org-a", "crm", "email").unwrap();
        assert!(!store.is_granted("org-a", "crm", "email").unwrap());
    }

    #[test]
    fn revoke_on_unregistered_pair_keeps_is_granted_false() {
        // 未登録の組に対する revoke はエラーにならず、is_granted は false
        // のまま（フェイルクローズの既定値と整合）。
        let store = InMemoryConsentStore::new();
        store.revoke("org-a", "crm", "email").unwrap();
        assert!(!store.is_granted("org-a", "crm", "email").unwrap());
    }

    #[test]
    fn revoke_for_one_org_does_not_affect_other_org() {
        // テナント境界強制: org-a の revoke は org-b の同意状態に影響しない。
        let store = InMemoryConsentStore::new();
        store.grant("org-a", "crm", "email");
        store.grant("org-b", "crm", "email");

        store.revoke("org-a", "crm", "email").unwrap();

        assert!(!store.is_granted("org-a", "crm", "email").unwrap());
        assert!(store.is_granted("org-b", "crm", "email").unwrap());
    }
}
