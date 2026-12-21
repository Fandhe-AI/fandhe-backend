//! TASK-8.1（#26）: `try_handle_rtc_offer` の 1 対 1 DataChannel 疎通確認。
//!
//! シグナリングは本クレートが公開する [`try_handle_rtc_offer`] を実際の HTTP 経由
//! （ローカルループバックの最小 TCP サーバ）で呼び出し、DataChannel 確立後のメッセージ
//! 往復（エコー）を検証する。ネットワークはローカルループバックのみで完結させる
//! （`RTCConfiguration` に STUN/TURN サーバを設定しない、
//! `docs/spec/03-poc/webrtc-plugin/core/tests/webrtc_datachannel.rs` PoC-5 実施制約を
//! 踏襲）。
//!
//! サーバ側は `fandhe_backend_http::connection::read_request` → `try_handle_rtc_offer` →
//! `Response::serialize` という最小のリクエスト/レスポンスループのみを組み立てる
//! （コアの接続受理ループ・feature 配線は別途 `crates/core/tests/plugin_boundary_webrtc.rs`
//! が検証する。本テストはハンドラ単体の実疎通に責務を限定する）。

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use std::sync::Arc;

use bytes::BytesMut;
use fandhe_backend_http::buffer::RecvBuffer;
use fandhe_backend_http::connection::read_request;
use fandhe_backend_plugin_webrtc::{WebRtcConfig, try_handle_rtc_offer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelState};
use webrtc::peer_connection::RTCPeerConnectionState;

use common::{TestClient, watch_data_channel};

/// `POST /rtc/offer` のみに応答する最小 HTTP/1.1 サーバをループバックへ立てる。
///
/// 1 接続 1 リクエストのみを処理し、応答後に接続を閉じる（本テストの疎通確認には
/// keep-alive が不要なため、コア接続ループの複雑さを持ち込まない最小実装）。
async fn spawn_server(config: WebRtcConfig) -> SocketAddr {
    // 0.21 は UDP バインドアドレスが必須。ループバックのみで完結させる。
    let config = config.with_udp_bind_addrs(vec!["127.0.0.1:0".to_owned()]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let config = config.clone();
            tokio::spawn(async move {
                let mut buf = RecvBuffer::new();
                let request = match read_request(&mut stream, &mut buf).await {
                    Ok(Some(request)) => request,
                    _ => return,
                };
                let response =
                    match try_handle_rtc_offer(&request.head, &request.body, &config).await {
                        Some(response) => response,
                        None => fandhe_backend_http::response::Response::empty(404),
                    };
                let _ = stream.write_all(&response.serialize(false)).await;
            });
        }
    });
    addr
}

/// `POST /rtc/offer` を送り、`(ステータス行, レスポンスボディ)` を返す。
async fn post_offer(addr: SocketAddr, offer_json: &str) -> (String, String) {
    let (status_line, _headers, body) = post_offer_full(addr, offer_json).await;
    (status_line, body)
}

/// ヘッダ部から名前（大文字小文字非区別）に一致する値を返す。
fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// `POST /rtc/offer` を送り、`(ステータス行, ヘッダ部, レスポンスボディ)` を返す。
/// ヘッダ部はステータス行を除いた生のヘッダ行（`\r\n` 区切り）。
async fn post_offer_full(addr: SocketAddr, offer_json: &str) -> (String, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let raw = format!(
        "POST /rtc/offer HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        offer_json.len(),
        offer_json
    );
    stream.write_all(raw.as_bytes()).await.unwrap();

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .unwrap()
            .unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8(buf).unwrap();
    let mut parts = text.splitn(2, "\r\n\r\n");
    let head = parts.next().unwrap();
    let (status_line, headers) = head.split_once("\r\n").unwrap_or((head, ""));
    let body = parts.next().unwrap_or("").to_string();
    (status_line.to_string(), headers.to_string(), body)
}

/// ローカル 2 ピア（クライアント側は本テスト内で構築、サーバ側は
/// [`try_handle_rtc_offer`] が応答）で 1 対 1 の DataChannel を確立し、
/// メッセージ往復（エコー）が成立することを確認する（受け入れ条件: `/rtc/offer` で
/// SDP Offer/Answer・データチャネルが疎通すること）。
#[tokio::test]
async fn datachannel_roundtrip_over_local_loopback() {
    let addr = spawn_server(WebRtcConfig::new()).await;

    let client = TestClient::new().await;
    let data_channel = client
        .pc
        .create_data_channel("task-8-1", None)
        .await
        .unwrap();
    let (mut open_rx, mut msg_rx) = watch_data_channel(data_channel.clone());

    let offer_json = client.offer_json().await;

    // シグナリング: 本クレートの `try_handle_rtc_offer` へ実際に HTTP 経由で送る。
    let (status_line, answer_body) =
        tokio::time::timeout(Duration::from_secs(10), post_offer(addr, &offer_json))
            .await
            .unwrap();
    assert!(
        status_line.starts_with("HTTP/1.1 200 OK"),
        "unexpected status: {status_line}, body: {answer_body}"
    );

    client.apply_answer(&answer_body).await;

    tokio::time::timeout(Duration::from_secs(10), open_rx.recv())
        .await
        .expect("data channel did not open in time");

    data_channel.send_text("task-8-1 hello").await.unwrap();

    let echoed = tokio::time::timeout(Duration::from_secs(10), msg_rx.recv())
        .await
        .expect("no echo received in time")
        .expect("channel closed without message");
    assert_eq!(echoed, "task-8-1 hello");

    let _ = client.pc.close().await;
}

/// `max_peer_connections(1)` で 1 件目の Answer を適用した直後に（ICE/DTLS の確立は待たずに）クライアント側
/// `RTCPeerConnection::close()` を呼び、サーバ側のクローズ検知（ハンドラの `Closed`/`Failed`）で枠が解放されて
/// 2 件目のシグナリングが `503` を返さず成功することを確認する（正常利用の蓄積で恒久的に 503 化しない）。
///
/// サーバ側の検知は ICE/DTLS 経由で非同期なうえ、クライアントの `close()` が届かないと ICE failed タイムアウト
/// （30 秒級）へ倒れ、負荷のある runner ではさらに遅れる。そのためポーリング予算は回数ではなく
/// `SLOT_RELEASE_BUDGET`（120 秒）の経過時間で判定する。残余のばらつきは `.config/nextest.toml` の
/// `profile.ci` がこのテストに限定した retry で吸収し、枠解放漏れの決定的な検知は
/// `handler::tests::close_handler_releases_slot_when_state_becomes_closed` が担う。
#[tokio::test]
async fn peer_connection_slot_is_released_after_close_allowing_reuse() {
    /// 2 件目のシグナリングが 200 を返す（= 枠解放が検知される）までのポーリング予算。
    /// ICE failed タイムアウト検知（30 秒級）への倒れ込みを見込んだ余裕を含む。
    const SLOT_RELEASE_BUDGET: Duration = Duration::from_secs(120);

    let addr = spawn_server(WebRtcConfig::new().with_max_peer_connections(1)).await;

    // 1 件目: Answer を適用したら接続の確立を待たずにクローズする（サーバは相手消失を
    // ICE checking のまま `Failed`（約 29.5 秒）で検知して枠を解放する）。データチャネルを
    // 1 つ持たせないと SDP に m-line が含まれず `set_remote_description` が失敗するため、
    // `datachannel_roundtrip_over_local_loopback` と同様にチャネルを作成する。
    let first_client = TestClient::new().await;
    let _first_dc = first_client
        .pc
        .create_data_channel("slot-release-1", None)
        .await
        .unwrap();
    let offer_json = first_client.offer_json().await;

    let (status_line, answer_body) =
        tokio::time::timeout(Duration::from_secs(10), post_offer(addr, &offer_json))
            .await
            .unwrap();
    assert!(
        status_line.starts_with("HTTP/1.1 200 OK"),
        "1 件目のシグナリングに失敗: {status_line}, body: {answer_body}"
    );
    first_client.apply_answer(&answer_body).await;
    first_client.pc.close().await.unwrap();

    // クローズ通知（サーバ側 RTCPeerConnectionState の Closed/Failed への遷移）が
    // 届くまで、ICE/DTLS の非同期検知の猶予を持たせつつポーリングする。
    let poll_start = tokio::time::Instant::now();
    let (second_status, second_body) = loop {
        let second_client = TestClient::new().await;
        let _second_dc = second_client
            .pc
            .create_data_channel("slot-release-2", None)
            .await
            .unwrap();
        let offer_json = second_client.offer_json().await;

        let (status_line, body) =
            tokio::time::timeout(Duration::from_secs(10), post_offer(addr, &offer_json))
                .await
                .unwrap();
        let _ = second_client.pc.close().await;

        let succeeded = status_line.starts_with("HTTP/1.1 200 OK");
        let budget_exceeded = poll_start.elapsed() >= SLOT_RELEASE_BUDGET;
        if succeeded || budget_exceeded {
            break (status_line, body);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };

    assert!(
        second_status.starts_with("HTTP/1.1 200 OK"),
        "1 件目クローズ後も枠が解放されず 2 件目が拒否された: {second_status}, body: {second_body}"
    );
}

/// 不正な Offer（JSON パース不能）を実際に HTTP 経由で送ると 400 が返ることを確認する
/// （受け入れ条件の裏付け: 入力検証がプラグイン層で機能していること）。
#[tokio::test]
async fn invalid_offer_over_http_returns_400() {
    let addr = spawn_server(WebRtcConfig::new()).await;

    let (status_line, body) =
        tokio::time::timeout(Duration::from_secs(5), post_offer(addr, "not json"))
            .await
            .unwrap();
    assert!(status_line.starts_with("HTTP/1.1 400"), "{status_line}");
    assert_eq!(body, r#"{"error":"invalid_offer_json"}"#);
}

// ---------------------------------------------------------------------------
// 送信バッファ上限超過時のバックプレッシャ（イシュー #875）
// ---------------------------------------------------------------------------

/// バックプレッシャ検証で送るメッセージ数。1 通 1 KiB で合計約 8 MiB となり、相手の SCTP
/// 受信窓・イベントキューに収まらない量にする（内部定数には依存せず「十分に大きい」だけを
/// 前提にする）。
const BP_MESSAGES: u64 = 8192;
/// 1 通のサイズ。先頭 8 バイトにビッグエンディアンの連番を入れ、残りは埋め草。
const BP_MESSAGE_SIZE: usize = 1024;
/// サーバ側 `echo_loop` を詰まらせるための送信バッファ上限。
const BP_SEND_LIMIT: usize = 64 * 1024;

/// ローカル 2 ピアでデータチャネルを確立し、`OnOpen` を消費した状態で返す。
///
/// `watch_data_channel` は別タスクで `poll` を回し続けて受信を止められないため使わない。
/// 本検証ではクライアントが `poll` を止めること自体が前提（相手が読まない状況を作る）なので、
/// 呼び出し側が `dc.poll()` を直接駆動する。
async fn establish(config: WebRtcConfig) -> (TestClient, Arc<dyn DataChannel>) {
    let addr = spawn_server(config).await;
    let client = TestClient::new().await;
    let dc = client
        .pc
        .create_data_channel("backpressure", None)
        .await
        .unwrap();
    let offer_json = client.offer_json().await;
    let (status_line, headers, answer_body) =
        tokio::time::timeout(Duration::from_secs(10), post_offer_full(addr, &offer_json))
            .await
            .unwrap();
    assert!(
        status_line.starts_with("HTTP/1.1 200 OK"),
        "unexpected status: {status_line}, body: {answer_body}"
    );
    let content_type = header_value(&headers, "content-type")
        .unwrap_or_else(|| panic!("Content-Type ヘッダがない: {headers}"));
    assert!(
        content_type.starts_with("application/json"),
        "unexpected Content-Type: {content_type}"
    );
    let content_length = header_value(&headers, "content-length")
        .unwrap_or_else(|| panic!("Content-Length ヘッダがない: {headers}"));
    assert_eq!(
        content_length,
        answer_body.len().to_string(),
        "Content-Length が実ボディ長と一致しない"
    );
    client.apply_answer(&answer_body).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = dc.poll().await {
            if matches!(event, DataChannelEvent::OnOpen) {
                return;
            }
        }
        panic!("data channel closed before open");
    })
    .await
    .expect("data channel did not open in time");
    (client, dc)
}

/// 連番付きメッセージ `0..BP_MESSAGES` を全て積む（クライアント側の送信上限は無制限で、
/// `send` は待たない）。
async fn send_numbered(dc: &Arc<dyn DataChannel>) {
    tokio::time::timeout(Duration::from_secs(30), async {
        for i in 0..BP_MESSAGES {
            let mut buf = BytesMut::zeroed(BP_MESSAGE_SIZE);
            buf[..8].copy_from_slice(&i.to_be_bytes());
            dc.send(buf).await.unwrap();
        }
    })
    .await
    .expect("sending queued messages timed out");
}

/// `outstanding_bytes` を 200 ms 間隔で採取し、直近 2 秒（10 サンプル）の変動が 16 KiB 以内に
/// なる（= 進行が止まった）まで待って、その最小値を返す。
async fn wait_outstanding_stable(dc: &Arc<dyn DataChannel>) -> usize {
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut samples: Vec<usize> = Vec::new();
        loop {
            samples.push(dc.outstanding_bytes().await.unwrap());
            if samples.len() >= 10 {
                let recent = &samples[samples.len() - 10..];
                let (min, max) = (*recent.iter().min().unwrap(), *recent.iter().max().unwrap());
                if max - min <= 16 * 1024 {
                    return min;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("outstanding_bytes did not stabilise in time")
}

/// 上限 `BP_SEND_LIMIT` のサーバへ、クライアントが受信しないまま大量送信すると、サーバの
/// エコーが止まる一方で接続・データチャネルは切れず、受信を再開すると欠落・重複・順序入れ
/// 替えなく全件のエコーが戻ることを確認する（`echo_loop` のバックプレッシャ契約）。
///
/// 「エコーが止まった」ことは、クライアント側の `outstanding_bytes`（SCTP が未解放の送信
/// バイト数）が総送信量の半分以上で安定することで観測する。SCTP の窓サイズ等の内部定数には
/// 依存しない比率判定にしている。
#[tokio::test]
async fn send_buffer_limit_applies_backpressure_without_disconnecting() {
    let (client, dc) =
        establish(WebRtcConfig::new().with_data_channel_send_buffer_limit(BP_SEND_LIMIT)).await;

    send_numbered(&dc).await;

    let total = BP_MESSAGES as usize * BP_MESSAGE_SIZE;
    let stalled = wait_outstanding_stable(&dc).await;
    assert!(
        stalled >= 1024 * 1024,
        "エコーが詰まっていない: outstanding={stalled}, total={total}"
    );

    // 詰まったまま複数の再送タイマ周期をまたいでも、接続は生きたまま進行しない。
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(client.state(), RTCPeerConnectionState::Connected);
        assert_eq!(dc.ready_state().await.unwrap(), RTCDataChannelState::Open);
        let now = dc.outstanding_bytes().await.unwrap();
        assert!(
            now + 16 * 1024 >= stalled,
            "詰まっている間に outstanding が減った: {now} < {stalled}"
        );
    }

    // 受信を再開すると、全件が連番どおりに戻る。
    tokio::time::timeout(Duration::from_secs(90), async {
        let mut expected = 0u64;
        while expected < BP_MESSAGES {
            match dc.poll().await {
                Some(DataChannelEvent::OnMessage(msg)) => {
                    assert!(!msg.is_string, "バイナリはバイナリのまま返る");
                    assert_eq!(msg.data.len(), BP_MESSAGE_SIZE);
                    let seq = u64::from_be_bytes(msg.data[..8].try_into().unwrap());
                    assert_eq!(seq, expected, "欠落・重複・順序入れ替えを検出");
                    expected += 1;
                }
                Some(DataChannelEvent::OnClose) | None => {
                    panic!("data channel closed after {expected} echoes")
                }
                Some(_) => {}
            }
        }
    })
    .await
    .expect("echo did not resume in time");

    tokio::time::timeout(Duration::from_secs(10), async {
        while dc.outstanding_bytes().await.unwrap() > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("outstanding_bytes did not drain after resume");
    assert_eq!(client.state(), RTCPeerConnectionState::Connected);

    let _ = client.pc.close().await;
}

/// 対照実験: 送信バッファ上限を 0（無制限）にすると、同じ量をクライアントが受信しないまま
/// 送っても、サーバが全件を読み切るためクライアントの `outstanding_bytes` が 0 まで減る。
/// 主テストの詰まりが受信側の都合ではなく送信バッファ上限によるものだと示す。
#[tokio::test]
async fn unbounded_send_buffer_lets_client_outstanding_drain_without_reading() {
    let (client, dc) = establish(WebRtcConfig::new().with_data_channel_send_buffer_limit(0)).await;

    send_numbered(&dc).await;

    tokio::time::timeout(Duration::from_secs(30), async {
        while dc.outstanding_bytes().await.unwrap() > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("outstanding_bytes did not drain with unbounded server buffer");

    let _ = client.pc.close().await;
}

// ---- 1 接続あたりのデータチャネル数上限（イシュー #877） ----

/// 追加のデータチャネルを作り、`OnOpen` まで待つ。サーバ側が即 close する場合でも
/// 先に `OnOpen` が届きうるため、`OnClose` が先に来たら `None` を返す。
async fn open_extra(client: &TestClient, label: &str) -> Option<Arc<dyn DataChannel>> {
    let dc = client.pc.create_data_channel(label, None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = dc.poll().await {
            match event {
                DataChannelEvent::OnOpen => return Some(dc.clone()),
                DataChannelEvent::OnClose => return None,
                _ => {}
            }
        }
        None
    })
    .await
    .expect("extra data channel neither opened nor closed in time")
}

/// テキストを送り、エコーが返るかを返す（タイムアウトまたは close なら `false`）。
async fn echoes(dc: &Arc<dyn DataChannel>, text: &str, wait: Duration) -> bool {
    if dc.send_text(text).await.is_err() {
        return false;
    }
    tokio::time::timeout(wait, async {
        while let Some(event) = dc.poll().await {
            match event {
                DataChannelEvent::OnMessage(msg) => {
                    return msg.is_string && msg.data[..] == *text.as_bytes();
                }
                DataChannelEvent::OnClose => return false,
                _ => {}
            }
        }
        false
    })
    .await
    .unwrap_or(false)
}

const ECHO_WAIT: Duration = Duration::from_secs(10);

/// 上限 2: 3 本目は閉じられるが、接続と既存 2 本のエコーは維持される。
#[tokio::test]
async fn data_channel_limit_closes_excess_channels_but_keeps_connection() {
    let (client, dc1) =
        establish(WebRtcConfig::new().with_max_data_channels_per_connection(2)).await;
    let dc2 = open_extra(&client, "second")
        .await
        .expect("2 本目は受理される");
    assert!(echoes(&dc2, "second", ECHO_WAIT).await);

    // 3 本目: サーバ側が即 close する（OnOpen が先に届いても、最終的に OnClose になる）。
    let dc3 = client.pc.create_data_channel("third", None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = dc3.poll().await {
            if matches!(event, DataChannelEvent::OnClose) {
                return;
            }
        }
    })
    .await
    .expect("excess channel was not closed in time");

    assert!(echoes(&dc1, "first", ECHO_WAIT).await, "既存チャネルは継続");
    assert!(
        echoes(&dc2, "second-again", ECHO_WAIT).await,
        "既存チャネルは継続"
    );
    assert_eq!(
        client.state(),
        RTCPeerConnectionState::Connected,
        "接続は切らない"
    );
    let _ = client.pc.close().await;
}

/// 受け取った種類（テキスト／バイナリ）のまま返る。
#[tokio::test]
async fn echo_preserves_message_kind() {
    let (client, dc) = establish(WebRtcConfig::new()).await;
    let text = |t: &str| (true, t.as_bytes().to_vec());
    let cases = [
        text("hello-text"),
        (false, b"\x00\x01binary".to_vec()),
        text(""),
        (false, Vec::new()),
    ];
    for (is_string, body) in cases {
        if is_string {
            dc.send_text(std::str::from_utf8(&body).unwrap())
                .await
                .unwrap();
        } else {
            dc.send(BytesMut::from(&body[..])).await.unwrap();
        }
        let msg = tokio::time::timeout(ECHO_WAIT, async {
            while let Some(event) = dc.poll().await {
                if let DataChannelEvent::OnMessage(msg) = event {
                    return Some(msg);
                }
            }
            None
        })
        .await
        .expect("エコーが時間内に返らない")
        .expect("チャネルが閉じた");
        assert_eq!(msg.is_string, is_string, "種類が保たれる");
        assert_eq!(msg.data[..], body[..], "中身が一致する");
    }
    let _ = client.pc.close().await;
}

/// 上限 1: 閉じたチャネルの枠は空き、新しいチャネルを受理できる。
#[tokio::test]
async fn closing_a_channel_frees_a_slot_for_a_new_one() {
    let (client, dc1) =
        establish(WebRtcConfig::new().with_max_data_channels_per_connection(1)).await;
    dc1.close().await.unwrap();
    // サーバ側の枠解放は非同期。受理されるまで有界にリトライする。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut n = 0;
    loop {
        n += 1;
        if let Some(dc) = open_extra(&client, &format!("again-{n}")).await
            && echoes(&dc, "reopened", ECHO_WAIT).await
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "枠が解放されず新規チャネルが受理されない"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = client.pc.close().await;
}

/// `0` は無制限: 3 本とも受理されエコーする。
#[tokio::test]
async fn zero_means_unlimited_data_channels() {
    let (client, dc1) =
        establish(WebRtcConfig::new().with_max_data_channels_per_connection(0)).await;
    let dc2 = open_extra(&client, "b").await.expect("受理される");
    let dc3 = open_extra(&client, "c").await.expect("受理される");
    assert!(echoes(&dc1, "1", ECHO_WAIT).await);
    assert!(echoes(&dc2, "2", ECHO_WAIT).await);
    assert!(echoes(&dc3, "3", ECHO_WAIT).await);
    let _ = client.pc.close().await;
}

/// 拒否されるチャネルを続けて開閉する回数（イシュー #887）。長時間の RSS 計測は
/// `benches/webrtc-dc-churn.sh` が担い、本テストは CI で常時回せる軽量な回帰確認に限る。
const CHURN_CYCLES: usize = 100;

/// 上限 1 のまま、拒否されるチャネルを `CHURN_CYCLES` 回連続で開閉しても、既存チャネルの
/// エコーと接続が維持され、許可枠（permit）が漏れず後続の受理が成立することを確認する。
/// 内部状態の残留（メモリ）の有界性は本テストの対象外で、`benches/webrtc-dc-churn.sh` と
/// `benches/reports/issue887-webrtc-dc-churn.md` を参照。
#[tokio::test]
async fn rejected_channel_churn_keeps_connection_and_does_not_leak_permits() {
    let (client, dc1) =
        establish(WebRtcConfig::new().with_max_data_channels_per_connection(1)).await;

    for n in 0..CHURN_CYCLES {
        let dc = client
            .pc
            .create_data_channel(&format!("churn-{n}"), None)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(event) = dc.poll().await {
                if matches!(event, DataChannelEvent::OnClose) {
                    return;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("excess channel {n} was not closed in time"));
    }

    assert!(
        echoes(&dc1, "still-alive", ECHO_WAIT).await,
        "既存チャネルは継続"
    );
    assert_eq!(client.state(), RTCPeerConnectionState::Connected);

    // 枠が漏れていなければ、1 本目を閉じた後に新しいチャネルが受理される。
    dc1.close().await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut n = 0;
    loop {
        n += 1;
        if let Some(dc) = open_extra(&client, &format!("after-churn-{n}")).await
            && echoes(&dc, "reopened", ECHO_WAIT).await
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "拒否を繰り返した後に枠が漏れ、新規チャネルが受理されない"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = client.pc.close().await;
}
