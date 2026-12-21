//! `Router::route_param`（TASK-176、#176）の統合テスト。
//!
//! `crates/routes/src/lib.rs` 内の unit テストがパース・照合の単体挙動を、
//! 本ファイルは `Router` 経由の end-to-end 挙動（後方互換・優先順位・
//! フェイルクローズ）を検証する。

use fandhe_backend_http::request::{ParseOutcome, RequestHead, parse_request_head};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;

fn head(method: &str, target: &str) -> RequestHead {
    let request_line = format!("{method} {target} HTTP/1.1\r\nHost: h\r\n\r\n");
    match parse_request_head(request_line.as_bytes()).expect("parse should succeed") {
        ParseOutcome::Complete { head, .. } => head,
        ParseOutcome::Incomplete => panic!("expected Complete"),
    }
}

#[tokio::test]
async fn param_route_binds_single_segment() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, params, _b| {
            let name = params.get("name").unwrap_or("world");
            Response::new(200, format!("hello, {name}").into_bytes())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/hello/alice"), &[]).await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"hello, alice".to_vec());
}

#[tokio::test]
async fn param_route_binds_multiple_segments() {
    let router = Router::new()
        .route_param("GET", "/users/{id}/posts/{post_id}", |_h, params, _b| {
            let id = params.get("id").unwrap_or("?");
            let post_id = params.get("post_id").unwrap_or("?");
            Response::new(200, format!("{id}:{post_id}").into_bytes())
        })
        .unwrap();

    let res = router
        .dispatch(&head("GET", "/users/7/posts/99"), &[])
        .await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"7:99".to_vec());
}

#[tokio::test]
async fn static_route_takes_priority_over_param_route() {
    // 静的ルート（完全一致）が常にパラメータルートより優先される
    // （後方互換・モジュール doc「マッチング方針」節）。
    let router = Router::new()
        .route("GET", "/hello/alice", |_h, _b| {
            Response::new(200, b"static".to_vec())
        })
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/hello/alice"), &[]).await;
    assert_eq!(res.body, b"static".to_vec());

    // 静的一致しない別の名前はパラメータルートへフォールスルーする。
    let res2 = router.dispatch(&head("GET", "/hello/bob"), &[]).await;
    assert_eq!(res2.body, b"param".to_vec());
}

#[tokio::test]
async fn param_routes_are_matched_in_registration_order() {
    let router = Router::new()
        .route_param("GET", "/a/{x}", |_h, _params, _b| {
            Response::new(200, b"first".to_vec())
        })
        .unwrap()
        .route_param("GET", "/{y}/b", |_h, _params, _b| {
            Response::new(200, b"second".to_vec())
        })
        .unwrap();

    // "/a/b" は両パターンの segment 形状に一致し得るが、登録順で最初に
    // マッチした "/a/{x}" が採用される。
    let res = router.dispatch(&head("GET", "/a/b"), &[]).await;
    assert_eq!(res.body, b"first".to_vec());
}

#[tokio::test]
async fn segment_count_mismatch_does_not_match() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    assert_eq!(
        router
            .dispatch(&head("GET", "/hello/a/b"), &[])
            .await
            .status,
        404
    );
    assert_eq!(
        router.dispatch(&head("GET", "/hello"), &[]).await.status,
        404
    );
}

#[tokio::test]
async fn empty_segment_does_not_match() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    assert_eq!(
        router.dispatch(&head("GET", "/hello//"), &[]).await.status,
        404
    );
}

#[tokio::test]
async fn dot_and_dotdot_segments_are_rejected_for_path_traversal_defense() {
    let router = Router::new()
        .route_param("GET", "/files/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    assert_eq!(
        router.dispatch(&head("GET", "/files/."), &[]).await.status,
        404
    );
    assert_eq!(
        router.dispatch(&head("GET", "/files/.."), &[]).await.status,
        404
    );
}

#[tokio::test]
async fn method_mismatch_on_param_route_returns_405() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    assert_eq!(
        router
            .dispatch(&head("POST", "/hello/alice"), &[])
            .await
            .status,
        405
    );
}

#[tokio::test]
async fn method_mismatch_on_param_route_includes_allow_header() {
    // main 側で追加された 405 の Allow ヘッダ方針（TASK-177、#177）を
    // パラメータルートにマージする際、param_route の method が Allow 候補に
    // 正しく集約されることの回帰テスト（TASK-176 と TASK-177 のマージ地点）。
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("POST", "/hello/alice"), &[]).await;
    assert_eq!(res.status, 405);
    let text = String::from_utf8(res.serialize(false)).unwrap();
    assert!(text.contains("Allow: GET, HEAD\r\n"));
}

#[tokio::test]
async fn method_mismatch_allow_header_combines_static_and_param_routes() {
    // 静的ルートとパラメータルートが同じ target 形状に対して別 method を
    // 登録している場合、405 の Allow ヘッダは両方の method をソート済み・
    // 重複排除済みで含む必要がある。
    let router = Router::new()
        .route("PUT", "/hello/alice", |_h, _b| {
            Response::new(200, b"static".to_vec())
        })
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("DELETE", "/hello/alice"), &[]).await;
    assert_eq!(res.status, 405);
    let text = String::from_utf8(res.serialize(false)).unwrap();
    assert!(text.contains("Allow: GET, HEAD, PUT\r\n"));
}

#[tokio::test]
async fn unmatched_shape_returns_404() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    assert_eq!(
        router
            .dispatch(&head("GET", "/other/path"), &[])
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn percent_encoded_value_is_passed_through_without_decoding() {
    // 非デコード契約（モジュール doc「マッチング方針」節）。呼び出し側で
    // デコード・再検証する責務であることを end-to-end で固定化する。
    let router = Router::new()
        .route_param("GET", "/files/{name}", |_h, params, _b| {
            Response::new(200, params.get("name").unwrap_or("").as_bytes().to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/files/%2e%2e"), &[]).await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"%2e%2e".to_vec());
}

#[tokio::test]
async fn registering_pattern_with_bad_syntax_returns_error_not_panic() {
    let err = Router::new().route_param("GET", "hello/{name}", |_h, _params, _b| {
        Response::empty(200)
    });
    assert!(err.is_err());
}

// 連続スラッシュ・末尾スラッシュによる空セグメントを含むパターンは登録時に拒否する。
// 受理すると同じ空セグメントが要求され、通常のパス（`/hello/alice` 等）が 404 になるため。

#[tokio::test]
async fn registering_pattern_with_consecutive_slash_returns_error_not_panic() {
    let err = Router::new().route_param("GET", "/hello//{name}", |_h, _params, _b| {
        Response::empty(200)
    });
    assert!(err.is_err());
}

#[tokio::test]
async fn registering_pattern_with_trailing_slash_returns_error_not_panic() {
    let err = Router::new().route_param("GET", "/hello/{name}/", |_h, _params, _b| {
        Response::empty(200)
    });
    assert!(err.is_err());
}

#[tokio::test]
async fn normal_path_still_matches_after_rejecting_empty_segment_patterns() {
    // 空セグメントを含むパターンの登録が拒否された後も、正規のパターン登録・
    // 通常パスへのマッチングが影響を受けないことを確認する。
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, params, _b| {
            let name = params.get("name").unwrap_or("world");
            Response::new(200, format!("hello, {name}").into_bytes())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/hello/alice"), &[]).await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"hello, alice".to_vec());
}

// --- 既存の完全一致ルートとの後方互換テスト ---

#[tokio::test]
async fn existing_exact_match_routes_are_unaffected_by_param_routes() {
    let router = Router::new()
        .route("GET", "/", |_h, _b| Response::new(200, b"root".to_vec()))
        .route_param("GET", "/hello/{name}", |_h, _params, _b| {
            Response::new(200, b"param".to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/"), &[]).await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"root".to_vec());
}

/// debug ビルドの `route()` は `{` を含む path を警告するだけで panic せず、リテラルとして登録する。
#[cfg(debug_assertions)]
#[tokio::test]
async fn route_with_braces_warns_but_registers_literally_in_debug_builds() {
    let router = Router::new().route("GET", "/literal/{not-a-param}", |_h, _b| {
        Response::new(200, b"literal".to_vec())
    });
    let res = router
        .dispatch(&head("GET", "/literal/{not-a-param}"), &[])
        .await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"literal".to_vec());
    assert_eq!(res.header("content-type"), None);
    let wire = String::from_utf8(res.serialize(true)).unwrap();
    assert!(wire.contains("Content-Length: 7\r\n"), "{wire}");
}

/// release ビルドは検査せず、従来どおり完全一致のリテラルとして登録する
/// （`dispatch` がリテラル扱いする意味は `lib.rs` の単体テストで debug でも固定している）。
#[cfg(not(debug_assertions))]
#[tokio::test]
async fn literal_braces_in_route_target_remain_exact_match_only_in_release() {
    let router = Router::new().route("GET", "/literal/{not-a-param}", |_h, _b| {
        Response::new(200, b"literal".to_vec())
    });

    let res = router
        .dispatch(&head("GET", "/literal/{not-a-param}"), &[])
        .await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"literal".to_vec());
    assert_eq!(res.header("content-type"), None);
    let wire = String::from_utf8(res.serialize(true)).unwrap();
    assert!(wire.contains("Content-Length: 7\r\n"), "{wire}");

    let miss = router.dispatch(&head("GET", "/literal/actual"), &[]).await;
    assert_eq!(miss.status, 404);
    assert!(miss.body.is_empty());
    assert_eq!(miss.header("content-type"), None);
    let miss_wire = String::from_utf8(miss.serialize(true)).unwrap();
    assert!(miss_wire.contains("Content-Length: 0\r\n"), "{miss_wire}");
}

#[tokio::test]
async fn non_origin_form_target_does_not_match_param_route() {
    // `target` が origin-form（先頭 `/`）でない場合、
    // セグメント数の偶然の一致だけでパラメータルートに一致してはならない
    // （fail-closed・無正規化契約、`pattern` モジュール doc 参照）。
    let router = Router::new()
        .route_param("GET", "/{name}", |_h, params, _b| {
            Response::new(200, params.get("name").unwrap_or("?").as_bytes().to_vec())
        })
        .unwrap();

    // asterisk-form（OPTIONS * 相当）。1 セグメント相当に見えるが origin-form ではない。
    let asterisk = router.dispatch(&head("GET", "*"), &[]).await;
    assert_eq!(asterisk.status, 404);

    // 先頭 `/` を欠く不正な request-target。`/{name}` と偶然セグメント数が一致するが
    // origin-form ではないため一致してはならない。
    let no_leading_slash = router.dispatch(&head("GET", "hello"), &[]).await;
    assert_eq!(no_leading_slash.status, 404);
}

#[tokio::test]
async fn non_origin_form_target_does_not_match_multi_segment_param_route() {
    let router = Router::new()
        .route_param("GET", "/hello/{name}", |_h, params, _b| {
            Response::new(200, params.get("name").unwrap_or("?").as_bytes().to_vec())
        })
        .unwrap();

    // 先頭 `/` を欠くが `split('/')` すると偶然 2 セグメントになる不正 target。
    let no_leading_slash = router.dispatch(&head("GET", "hello/alice"), &[]).await;
    assert_eq!(no_leading_slash.status, 404);

    // 正規の origin-form は引き続き一致する（回帰確認）。
    let ok = router.dispatch(&head("GET", "/hello/alice"), &[]).await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.body, b"alice".to_vec());
}

// 以下 2 件は `fandhe_backend_http::percent`（イシュー #307）の受け入れ条件 3
// 「ルーティング照合へ影響しないことをテストで担保（照合前デコードを行わない）」
// を `Router` 経由の end-to-end で実証する。

#[tokio::test]
async fn percent_encoded_slash_does_not_bypass_static_segment_boundary() {
    // `%2F` は `/` の percent-encoding だが、照合はデコード前の生文字列で行われる
    // （OWASP A01 正規化バイパス防止、REQ-1）ため、静的ルート `/items/a/b` には
    // 一致せず、`{name}` 単一セグメントパラメータルートにも一致しない
    // （セグメント数が生文字列基準で 1 のまま増えない）。
    let router = Router::new()
        .route("GET", "/items/a/b", |_h, _b| {
            Response::new(200, b"static-matched".to_vec())
        })
        .route_param("GET", "/items/{name}", |_h, params, _b| {
            // 一致した場合、生（エンコード済み）のまま渡ることも併せて確認する。
            Response::new(200, params.get("name").unwrap_or("?").as_bytes().to_vec())
        })
        .unwrap();

    let res = router.dispatch(&head("GET", "/items/a%2Fb"), &[]).await;
    assert_eq!(res.status, 200);
    // 静的ルートには一致せず、`{name}` が生のエンコード済み文字列を捕捉する。
    assert_eq!(res.body, b"a%2Fb".to_vec());
}

#[tokio::test]
async fn handler_opt_in_decodes_captured_param_after_routing_match() {
    // ルーティング照合は非デコードのまま行われ、ハンドラが明示的に
    // `fandhe_backend_http::percent::decode_str` を呼んで初めて日本語値へ
    // 復元される（opt-in 契約、受け入れ条件 4 の実利用パターン）。
    let router = Router::new()
        .route_param("GET", "/titles/{title}", |_h, params, _b| {
            let raw = params.get("title").unwrap_or("");
            match fandhe_backend_http::percent::decode_str(raw) {
                Ok(decoded) => Response::new(200, decoded.into_bytes()),
                Err(_) => Response::new(400, b"invalid percent-encoding".to_vec()),
            }
        })
        .unwrap();

    // 日本語タイトル「日本語」を percent-encoding した経路パラメータ。
    let res = router
        .dispatch(&head("GET", "/titles/%E6%97%A5%E6%9C%AC%E8%AA%9E"), &[])
        .await;
    assert_eq!(res.status, 200);
    assert_eq!(res.body, "日本語".as_bytes().to_vec());

    // 不正シーケンスはハンドラ内で opt-in デコードした際にエラーとして検出できる
    // （ルーティング自体は生文字列のまま一致するため 404 にはならない）。
    let bad = router.dispatch(&head("GET", "/titles/%ZZ"), &[]).await;
    assert_eq!(bad.status, 400);
}
