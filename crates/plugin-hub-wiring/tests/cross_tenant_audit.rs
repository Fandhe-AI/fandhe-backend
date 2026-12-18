//! 越境アクセス監査ログ標準整合（TASK-9.6 / #89）の統合テスト。
//!
//! `tests/tenant_gate.rs` と同型の `tokio::io::duplex` + `handle_connection`
//! パターンでコアループを実駆動し、`Server::gate(TenantGate)` による 401/403
//! フェイルクローズを通過した後段で、テナントスコープ付きインメモリストアが
//! `TenantLookupOutcome`（`src/audit.rs`）を用いて「正当な 404」と
//! 「越境 404」を判定し、外部応答（HTTP 404）は完全同一のまま監査ログ
//! （`MemoryAuditSink`）のみで区別できることを検証する
//! （受け入れ条件 1・2、docs/design/outbox-consent-integration.md 9 節）。

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fandhe_backend_core::{Handler, Server, handle_connection};
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use fandhe_backend_plugin_hub_wiring::audit::{
    AuditContext, AuditSink, MemoryAuditSink, TenantLookupOutcome,
};
use fandhe_backend_plugin_hub_wiring::jwt::{
    Algorithm, AllowedAlgorithms, Audiences, Issuer, JwtPolicy, TokenType,
};
use fandhe_backend_plugin_hub_wiring::{Authenticator, TenantGate, TenantGateConfig};
use ring::rand::SystemRandom;
use ring::signature::{self, KeyPair, RsaKeyPair, RsaPublicKeyComponents};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TEST_KID: &str = "test-kid-1";
const TEST_ISS: &str = "https://issuer.example";
const TEST_AUD: &str = "hub-api";

/// 全テスト共通の検証ポリシー（RS256・`at+jwt` のみ許可）。
fn test_policy() -> JwtPolicy {
    JwtPolicy::new(
        Issuer::new(TEST_ISS).unwrap(),
        Audiences::single(TEST_AUD).unwrap(),
        AllowedAlgorithms::only(Algorithm::Rs256),
        TokenType::AccessToken,
    )
}

fn test_keypair() -> RsaKeyPair {
    RsaKeyPair::from_pkcs8(include_bytes!("fixtures/test-rsa-2048.pk8")).expect("valid pkcs8")
}

fn jwks_json_for(keypair: &RsaKeyPair, kid: &str) -> String {
    let components: RsaPublicKeyComponents<Vec<u8>> =
        RsaPublicKeyComponents::from(keypair.public_key());
    let n_b64 = URL_SAFE_NO_PAD.encode(&components.n);
    let e_b64 = URL_SAFE_NO_PAD.encode(&components.e);
    format!(
        r#"{{"keys":[{{"kty":"RSA","kid":"{kid}","n":"{n_b64}","e":"{e_b64}","use":"sig","alg":"RS256"}}]}}"#
    )
}

fn make_token(keypair: &RsaKeyPair, kid: &str, org_id: &str, exp: u64) -> String {
    let header = format!(r#"{{"alg":"RS256","typ":"at+jwt","kid":"{kid}"}}"#);
    let payload =
        format!(r#"{{"iss":"{TEST_ISS}","aud":"{TEST_AUD}","org_id":"{org_id}","exp":{exp}}}"#);
    let header_b64 = URL_SAFE_NO_PAD.encode(header);
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload);
    let signing_input = format!("{header_b64}.{payload_b64}");
    let rng = SystemRandom::new();
    let mut sig = vec![0u8; keypair.public().modulus_len()];
    keypair
        .sign(
            &signature::RSA_PKCS1_SHA256,
            &rng,
            signing_input.as_bytes(),
            &mut sig,
        )
        .expect("signing succeeds");
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig);
    format!("{header_b64}.{payload_b64}.{sig_b64}")
}

/// テナントスコープ付きの単一リソース（`/widgets/1`、所有 `org-a`）を模した
/// インメモリストア。データ層（RLS 相当）が越境行を 0 行として遮断する挙動を
/// `TenantLookupOutcome` で表現する（`docs/design/outbox-consent-integration.md`
/// 6 節の 2 層設計と同型）。
struct TenantScopedStore;

impl TenantScopedStore {
    /// `org-a` が所有する唯一のリソース `/widgets/1` を、呼び出し元
    /// `caller_org_id` の視点で解決する。
    fn lookup(&self, path: &str, caller_org_id: &str) -> TenantLookupOutcome<&'static str> {
        const OWNER_ORG_ID: &str = "org-a";
        const RESOURCE_PATH: &str = "/widgets/1";

        if path != RESOURCE_PATH {
            return TenantLookupOutcome::NotFound;
        }
        if caller_org_id == OWNER_ORG_ID {
            TenantLookupOutcome::Found("widget-payload")
        } else {
            TenantLookupOutcome::CrossTenantAttempt
        }
    }
}

/// `RequestGate`（`TenantGate`、401/403）を通過したリクエストのみが到達する
/// ハンドラ。ここで `org_id` を再抽出し（`GateOutcome` は許可/拒否のみを運ぶ
/// 契約のため、`crate::gate::TenantGate` の doc 参照）、`TenantScopedStore` へ
/// 委ねてテナントスコープ判定・監査記録・404/200 応答の組み立てを行う。
struct TenantAwareHandler {
    authenticator: Authenticator,
    store: TenantScopedStore,
    sink: Arc<MemoryAuditSink>,
}

const NOT_FOUND_BODY: &[u8] = b"not found";

impl Handler for TenantAwareHandler {
    fn handle(&self, head: &RequestHead, _body: &[u8]) -> fandhe_backend_routes::HandlerFuture {
        // `TenantGate` を通過済み（`Authorization: Bearer <valid JWT>`）である
        // 前提だが、`org_id` はゲート層から渡されないため、ゲートと共有した
        // `Authenticator` で取り出す。ゲートの検証でキャッシュが温まっているので、
        // 署名検証は再実行されない。トークン抽出（RFC 6750 準拠、スキーム名の
        // 大文字小文字非区別・トークン前の複数 SP 許容）も `Authenticator` が
        // `TenantGate` と同一の実装で行うため、ゲートが許可した非正規ヘッダで
        // パース不一致になり panic することはない。
        let claims = self
            .authenticator
            .authenticate(head)
            .expect("gate already validated the token");
        let org_id = claims.org_id();

        let ctx = AuditContext::new(
            org_id.to_owned(),
            head.method(),
            head.target(),
            "tenant-aware-handler",
        );
        let target = head.target();
        let path = target.split_once('?').map_or(target, |(path, _query)| path);

        let response = match self.store.lookup(path, org_id).resolve(
            self.sink.as_ref() as &dyn AuditSink,
            &ctx,
            0,
        ) {
            Some(payload) => Response::new(200, payload.as_bytes().to_vec()),
            None => Response::new(404, NOT_FOUND_BODY.to_vec()),
        };
        Box::pin(std::future::ready(response))
    }
}

async fn roundtrip(server: &Server, request: &[u8]) -> String {
    let (mut client, server_stream) = tokio::io::duplex(32 * 1024);
    client.write_all(request).await.unwrap();
    client.shutdown().await.unwrap();

    handle_connection(server, server_stream).await;

    let mut out = Vec::new();
    client.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

fn server_with(keypair: &RsaKeyPair, sink: Arc<MemoryAuditSink>) -> Server {
    let config =
        TenantGateConfig::from_jwks_json(&jwks_json_for(keypair, TEST_KID), test_policy()).unwrap();
    // `config` を `TenantGate::new` で消費する前にハンドラ側の認証器を取り出す。
    let handler = TenantAwareHandler {
        authenticator: config.authenticator(),
        store: TenantScopedStore,
        sink,
    };
    Server::new().gate(TenantGate::new(config)).handler(handler)
}

/// 正規化後の `Date` の値（IMF-fixdate と同じ 29 バイトの固定値）。
const FIXED_DATE: &str = "Thu, 01 Jan 1970 00:00:00 GMT";

/// 応答ヘッド部の `Date` の値だけを [`FIXED_DATE`] に置き換えた応答全体を返す。
///
/// - 前提: ヘッド部に `Date: ` の行がちょうど 1 つあり、値が IMF-fixdate の形
/// - 戻り値: ヘッダ名・並び・他のヘッダ・本文はバイトのまま残した文字列
/// - エラー: ヘッド終端が無い、`Date` が 0 個または 2 個以上、値の形が違う
fn normalize_date_value(response: &str) -> Result<String, String> {
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("ヘッド終端が無い: {response:?}"))?;
    let mut lines = Vec::new();
    let mut dates = 0;
    for line in head.split("\r\n") {
        let is_date = line
            .split_once(':')
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case("date"));
        if !is_date {
            lines.push(line.to_string());
            continue;
        }
        dates += 1;
        let value = line
            .strip_prefix("Date: ")
            .ok_or_else(|| format!("Date 行の形が違う: {line:?}"))?;
        if !is_imf_fixdate(value) {
            return Err(format!("IMF-fixdate ではない: {value:?}"));
        }
        lines.push(format!("Date: {FIXED_DATE}"));
    }
    if dates != 1 {
        return Err(format!("Date は 1 つのはずが {dates} 個: {response:?}"));
    }
    Ok(format!("{}\r\n\r\n{body}", lines.join("\r\n")))
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` の形（RFC 9110 5.6.7 の IMF-fixdate）かを位置で確かめる。
fn is_imf_fixdate(value: &str) -> bool {
    // 非 ASCII で文字境界をまたいでも panic しないよう、バイト列で比べる。
    const DAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
    const MONTHS: [&[u8]; 12] = [
        b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov",
        b"Dec",
    ];
    let b = value.as_bytes();
    let digits = |range: std::ops::Range<usize>| b[range].iter().all(u8::is_ascii_digit);
    b.len() == 29
        && DAYS.contains(&&b[0..3])
        && &b[3..5] == b", "
        && digits(5..7)
        && b[7] == b' '
        && MONTHS.contains(&&b[8..11])
        && b[11] == b' '
        && digits(12..16)
        && b[16] == b' '
        && digits(17..19)
        && b[19] == b':'
        && digits(20..22)
        && b[22] == b':'
        && digits(23..25)
        && &b[25..] == b" GMT"
}

fn request_for(token: &str, path: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    )
}

#[tokio::test]
async fn cross_tenant_attempt_yields_404_and_is_recorded_in_audit_log() {
    let keypair = test_keypair();
    let sink = Arc::new(MemoryAuditSink::new());
    let server = server_with(&keypair, sink.clone());

    // org-b の valid JWT で org-a 所有の `/widgets/1` へアクセス（越境試行）。
    let token = make_token(&keypair, TEST_KID, "org-b", 9_999_999_999);
    let response = roundtrip(&server, request_for(&token, "/widgets/1").as_bytes()).await;

    assert!(response.starts_with("HTTP/1.1 404"), "response: {response}");
    assert_eq!(
        sink.len(),
        1,
        "越境試行は cross_tenant_attempt として 1 件記録されるはず"
    );
    let events = sink.events();
    assert!(events[0].to_json().contains("cross_tenant_attempt"));
}

#[tokio::test]
async fn legitimate_not_found_yields_byte_identical_404_and_records_nothing() {
    let keypair = test_keypair();
    let sink = Arc::new(MemoryAuditSink::new());
    let server = server_with(&keypair, sink.clone());

    // org-a 自身の valid JWT で存在しないリソースへアクセス（正当な 404）。
    let token = make_token(&keypair, TEST_KID, "org-a", 9_999_999_999);
    let response = roundtrip(&server, request_for(&token, "/widgets/999").as_bytes()).await;

    assert!(response.starts_with("HTTP/1.1 404"), "response: {response}");
    assert_eq!(sink.len(), 0, "正当な 404 は監査記録されないはず");
}

#[tokio::test]
async fn cross_tenant_404_and_legitimate_404_are_byte_identical_responses() {
    // 受け入れ条件 1 の直接検証: 「越境 404」と「正当な 404」の外部応答が
    // バイト同一であり、監査ログの記録有無のみが両者を区別することを示す。
    let keypair = test_keypair();

    let cross_tenant_sink = Arc::new(MemoryAuditSink::new());
    let cross_tenant_server = server_with(&keypair, cross_tenant_sink.clone());
    let cross_tenant_token = make_token(&keypair, TEST_KID, "org-b", 9_999_999_999);
    let cross_tenant_response = roundtrip(
        &cross_tenant_server,
        request_for(&cross_tenant_token, "/widgets/1").as_bytes(),
    )
    .await;

    let legitimate_sink = Arc::new(MemoryAuditSink::new());
    let legitimate_server = server_with(&keypair, legitimate_sink.clone());
    let legitimate_token = make_token(&keypair, TEST_KID, "org-a", 9_999_999_999);
    let legitimate_response = roundtrip(
        &legitimate_server,
        request_for(&legitimate_token, "/widgets/999").as_bytes(),
    )
    .await;

    // 2 回の要求が秒の境目をまたぐと `Date` の値だけが変わるため、値を固定してから比べる。
    let cross_tenant_normalized =
        normalize_date_value(&cross_tenant_response).expect("越境 404 の Date");
    let legitimate_normalized =
        normalize_date_value(&legitimate_response).expect("正当な 404 の Date");
    assert_eq!(
        cross_tenant_normalized, legitimate_normalized,
        "外部応答は越境 404 と正当な 404 で（Date の値を除き）完全同一のはず"
    );
    assert_eq!(cross_tenant_sink.len(), 1);
    assert_eq!(legitimate_sink.len(), 0);
}

#[tokio::test]
async fn audit_event_json_never_contains_token_or_bearer_content() {
    // 受け入れ条件 2: 監査ログに機密（トークン・Authorization ヘッダ値）を
    // 含めないことを E2E レイヤでも固定する（.claude/rules/security.md）。
    let keypair = test_keypair();
    let sink = Arc::new(MemoryAuditSink::new());
    let server = server_with(&keypair, sink.clone());

    let token = make_token(&keypair, TEST_KID, "org-b", 9_999_999_999);
    let _ = roundtrip(&server, request_for(&token, "/widgets/1").as_bytes()).await;

    assert_eq!(sink.len(), 1);
    let json = sink.events()[0].to_json();
    assert!(!json.contains(&token));
    assert!(!json.contains("Bearer"));
    assert!(!json.contains("Authorization"));
}

#[tokio::test]
async fn non_canonical_bearer_scheme_still_reaches_handler_and_is_audited() {
    // `TenantGate` は RFC 6750 準拠（スキーム名の大文字小文字を区別せず、
    // トークン前に複数 SP を許容）でゲートを通過させる。ハンドラ側の抽出が
    // これと不整合（固定長プレフィックス限定）だと、ゲートを通過した本ケースで
    // ハンドラが panic し 404/監査ログ挙動を検証できなくなる。ここではゲート通過後もハンドラが
    // 同一 RFC 6750 準拠パーサでトークンを抽出し、越境試行が正しく監査記録
    // されることを固定する。
    let keypair = test_keypair();
    let sink = Arc::new(MemoryAuditSink::new());
    let server = server_with(&keypair, sink.clone());

    let token = make_token(&keypair, TEST_KID, "org-b", 9_999_999_999);
    let request = format!(
        "GET /widgets/1 HTTP/1.1\r\nHost: x\r\nAuthorization: bEaReR   {token}\r\nConnection: close\r\n\r\n"
    );
    let response = roundtrip(&server, request.as_bytes()).await;

    assert!(response.starts_with("HTTP/1.1 404"), "response: {response}");
    assert_eq!(
        sink.len(),
        1,
        "非正規（大文字小文字混在・複数スペース）でもゲート通過後は正しく監査記録されるはず"
    );
}

#[tokio::test]
async fn gate_still_rejects_before_handler_for_missing_token() {
    // TenantGate（401）は本タスクで変更していないことの回帰確認。
    let keypair = test_keypair();
    let sink = Arc::new(MemoryAuditSink::new());
    let server = server_with(&keypair, sink.clone());

    let request = b"GET /widgets/1 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    let response = roundtrip(&server, request).await;

    assert!(response.starts_with("HTTP/1.1 401"), "response: {response}");
    assert_eq!(
        sink.len(),
        0,
        "認証失敗は cross_tenant_attempt ではないため記録されない"
    );
}

// --- normalize_date_value の単体テスト ---

/// 実際の 404 応答と同じ形の応答を組み立てる。
fn sample_404(date: &str) -> String {
    format!(
        "HTTP/1.1 404 Not Found\r\nDate: {date}\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
    )
}

#[test]
fn normalize_makes_responses_across_a_second_boundary_equal() {
    let before = sample_404("Fri, 18 Dec 2026 10:30:29 GMT");
    let after = sample_404("Fri, 18 Dec 2026 10:30:30 GMT");
    assert_ne!(before, after);
    assert_eq!(
        normalize_date_value(&before).unwrap(),
        normalize_date_value(&after).unwrap()
    );
}

#[test]
fn normalize_keeps_header_order_name_and_body() {
    let n = normalize_date_value(&sample_404("Fri, 18 Dec 2026 10:30:29 GMT")).unwrap();
    assert_eq!(
        n,
        format!(
            "HTTP/1.1 404 Not Found\r\nDate: {FIXED_DATE}\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
        )
    );
}

#[test]
fn normalize_still_detects_differences_other_than_date() {
    let base = "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found";
    let variants = [
        // ステータス行
        "HTTP/1.1 403 Forbidden\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
        // 他のヘッダの値
        "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT\r\nContent-Length: 9\r\nConnection: keep-alive\r\n\r\nnot found",
        // ヘッダの追加
        "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT\r\nContent-Length: 9\r\nX-Tenant: org-a\r\nConnection: close\r\n\r\nnot found",
        // ヘッダの並び
        "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT\r\nConnection: close\r\n\r\nnot found",
        // 本文
        "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNOT FOUND",
    ];
    let base = normalize_date_value(base).unwrap();
    for variant in variants {
        let n = normalize_date_value(variant).unwrap();
        assert_ne!(n, base, "差が消えた: {variant:?}");
    }
}

#[test]
fn normalize_leaves_date_like_text_in_body_untouched() {
    let a = "HTTP/1.1 200 OK\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\n\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT";
    let b = "HTTP/1.1 200 OK\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\n\r\nDate: Fri, 18 Dec 2026 10:30:30 GMT";
    assert_ne!(
        normalize_date_value(a).unwrap(),
        normalize_date_value(b).unwrap()
    );
}

#[test]
fn normalize_rejects_missing_or_duplicated_date() {
    let missing =
        "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found";
    let duplicated = "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\nContent-Length: 9\r\n\r\nnot found";
    let no_head_end = "HTTP/1.1 404 Not Found\r\nDate: Fri, 18 Dec 2026 10:30:29 GMT\r\n";
    for response in [missing, duplicated, no_head_end] {
        assert!(
            normalize_date_value(response).is_err(),
            "失敗するはず: {response:?}"
        );
    }
}

#[test]
fn normalize_rejects_malformed_date_values() {
    for value in [
        "Fri, 18 Dec 2026 10:30:29 UTC",
        "Fri, 18 Dec 2026 10:30:29",
        "Friday, 18-Dec-26 10:30:29 GMT",
        "Fri Dec 18 10:30:29 2026",
        "Fri, 1A Dec 2026 10:30:29 GMT",
        "Fri, 18 Dec 2026 10:3x:29 GMT",
        "Fri, 18 Dez 2026 10:30:29 GMT",
        "Fry, 18 Dec 2026 10:30:29 GMT",
        "",
    ] {
        assert!(
            normalize_date_value(&sample_404(value)).is_err(),
            "失敗するはず: {value:?}"
        );
    }
    // ヘッダ名が `Date` と大小違い・区切りが `: ` でない行も、名前の差を隠さないよう受け付けない。
    for line in [
        "date: Fri, 18 Dec 2026 10:30:29 GMT",
        "Date:Fri, 18 Dec 2026 10:30:29 GMT",
        "Date: Fri, 18 Dec 2026 10:30:29 GMT ",
        "Date: Fri, 18 Dec 2026 10:30:29 GMT\u{00e9}",
    ] {
        let response = format!("HTTP/1.1 404 Not Found\r\n{line}\r\n\r\n");
        assert!(
            normalize_date_value(&response).is_err(),
            "失敗するはず: {line:?}"
        );
    }
}
