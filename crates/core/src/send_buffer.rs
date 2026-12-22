//! 接続単位で再利用するレスポンス送信バッファ（イシュー #584、#595）。
//!
//! [`crate::server::handle_connection_with_permit`]（接続ループ）が 1
//! コネクションにつき [`SendBuffer`] を 1 つ保持し、応答ごとに
//! [`SendBuffer::serialize_response`] → `AsyncWriteExt::write_all`（戻り値の
//! スライスを書き出す）→ [`SendBuffer::shrink_if_oversized`] の順で使う契約。
//! `fandhe_backend_http::buffer::RecvBuffer`（受信側の接続単位再利用バッファ）
//! と対になる送信側の実装で、keep-alive 接続における応答ごとの `Vec` 新規
//! 確保（従来の `Response::serialize` 呼び出し）を接続の生存期間で 1 回に
//! 減らす。
//!
//! ストリーミング応答は、チャンクに枠を付けるために応答ごとに別の 1 つを使う
//! （[`SendBuffer::frame_chunk`] → 送信 → [`SendBuffer::release_if_oversized`]）。
//!
//! `crates/core` の接続ループ専用の内部実装で、`crates/http`（crates.io
//! 公開クレート `fandhe-backend-http`）の公開 API 面には出さない
//! （イシュー #595 レビュー指摘 P1「接続ループ専用の型を公開 API に追加
//! しない」対応。AGENTS.md「再利用・アセット化観点」の公開 API 面の汚染
//! 防止を参照）。`pub(crate)` に留め、`Vec<u8>` を包む薄いラッパーとして
//! crate 内でのみ使う。

use fandhe_backend_http::chunked::{encode_chunk, encode_terminator};
use fandhe_backend_http::date::HttpDate;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

/// keep-alive 接続でレスポンス送信完了後に保持し続ける容量の上限。
///
/// `fandhe_backend_http::buffer::RecvBuffer` の `MAX_RETAINED_CAPACITY`
/// （64 KiB）と同一値・同一ポリシーを踏襲する（受信側・送信側で縮小基準を
/// 揃え、大 body 応答を送出した接続がその後も無条件に容量を保持し続けて
/// 多数接続時のメモリ滞留要因になるのを防ぐ、`.claude/rules/security.md`
/// リソース枯渇対策）。
const MAX_RETAINED_CAPACITY: usize = 64 * 1024;

/// `request` への `status` の応答で、本文を送ってはならないかを返す（一括・ストリーミング共通の判定）。
///
/// - `HEAD`: ヘッダは `GET` と同じにして本文だけ送らない（RFC 9110 9.3.2）
/// - 204・304: 本文を持てない（RFC 9112 6.3）。1xx は `server::ensure_final` が先に 500 へ変える
/// - 205: 本文を送らない（RFC 9110 15.3.6）。直列化は `Content-Length: 0` を出す
///
/// 送ると、次の応答の先頭と誤読される（レスポンス分割）。
pub(crate) fn omits_body(request: &RequestHead, status: u16) -> bool {
    request.method() == "HEAD" || Response::omits_content(status)
}

/// 接続単位で再利用するレスポンス送信バッファ。
#[derive(Debug, Default)]
pub(crate) struct SendBuffer {
    buf: Vec<u8>,
}

impl SendBuffer {
    /// 空のバッファを作る（初回 [`Self::serialize_response`] 呼び出しまで
    /// heap alloc を行わない）。
    pub(crate) fn new() -> Self {
        Self { buf: Vec::new() }
    }

    /// `response` を `Response::serialize_into` で内部バッファへ直列化し、
    /// 送出可能なワイヤバイト列のスライスを返す。
    ///
    /// `Response::serialize_into` の契約どおり、呼び出し直後に内部バッファは
    /// `clear` されるため、前応答の残留バイトが混入することはない
    /// （レスポンス分割対策、`.claude/rules/security.md`）。
    ///
    /// `request` は応答先の要求。[`omits_body`] が真ならヘッダ部だけを返す。`Content-Length` は落とした
    /// 本文の長さのまま残る。ヘッダ値は CR・LF を含められないため、最初の空行が必ずヘッダ部の終端になる。
    ///
    /// `date` は `Date` ヘッダ値（`None` なら付けない）。呼び出し元は
    /// [`crate::date::current`] の値を渡す。
    pub(crate) fn serialize_response(
        &mut self,
        request: &RequestHead,
        response: &Response,
        keep_alive: bool,
        date: Option<&HttpDate>,
    ) -> &[u8] {
        response.serialize_into_for_version(request.version, keep_alive, date, &mut self.buf);
        if !omits_body(request, response.status) {
            return &self.buf;
        }
        let end = self
            .buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map_or(self.buf.len(), |i| i + 4);
        &self.buf[..end]
    }

    /// 空でない `data` を chunked の 1 チャンクにして返す。
    pub(crate) fn frame_chunk(&mut self, data: &[u8]) -> &[u8] {
        self.buf.clear();
        // 長さの行と改行の分を足す。足りなければ伸ばさずに作り直し、古い中身を写さない。
        let needed = data.len() + 20;
        if self.buf.capacity() < needed {
            self.buf = Vec::with_capacity(needed);
        }
        encode_chunk(data, &mut self.buf);
        &self.buf
    }

    /// 残りの `data`（空なら何も足さない）と終端チャンクを返す。
    pub(crate) fn frame_last_chunk(&mut self, data: &[u8]) -> &[u8] {
        self.buf.clear();
        encode_chunk(data, &mut self.buf);
        encode_terminator(&mut self.buf);
        &self.buf
    }

    /// チャンクの送信完了後に呼び、容量が [`MAX_RETAINED_CAPACITY`] を超えていれば手放す。
    ///
    /// 縮めずに手放すのは、大きなチャンクが続くときに、縮小と拡大の写しを繰り返さないため。
    pub(crate) fn release_if_oversized(&mut self) {
        if self.buf.capacity() > MAX_RETAINED_CAPACITY {
            self.buf = Vec::new();
        }
    }

    /// 応答の送信完了後に呼び、容量が [`MAX_RETAINED_CAPACITY`] を超えていれば
    /// 縮小する。
    pub(crate) fn shrink_if_oversized(&mut self) {
        if self.buf.capacity() <= MAX_RETAINED_CAPACITY {
            return;
        }
        self.buf.clear();
        self.buf.shrink_to(MAX_RETAINED_CAPACITY);
    }

    /// 内部バッファの現在の容量（バイト数）を返す。テスト補助 API。
    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.buf.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    fn request(method: &str) -> RequestHead {
        let raw = format!("{method} / HTTP/1.1\r\nHost: h\r\n\r\n");
        match parse_request_head(raw.as_bytes()).expect("parse should succeed") {
            ParseOutcome::Complete { head, .. } => head,
            ParseOutcome::Incomplete => panic!("expected Complete"),
        }
    }

    #[test]
    fn omits_body_for_head_and_bodyless_statuses_only() {
        for status in [100, 101, 199, 204, 205, 304] {
            assert!(omits_body(&request("GET"), status), "{status}");
        }
        for status in [200, 206, 404, 500] {
            assert!(omits_body(&request("HEAD"), status), "{status}");
            // メソッドは大文字小文字を区別する。
            for method in ["GET", "POST", "OPTIONS", "head"] {
                assert!(!omits_body(&request(method), status), "{method} {status}");
            }
        }
    }

    #[test]
    fn chunk_framing_replaces_previous_content() {
        let mut buf = SendBuffer::new();
        assert_eq!(buf.frame_chunk(&[b'a'; 17]), b"11\r\naaaaaaaaaaaaaaaaa\r\n");
        assert_eq!(buf.frame_chunk(b"bc"), b"2\r\nbc\r\n");
        assert_eq!(buf.frame_last_chunk(b"d"), b"1\r\nd\r\n0\r\n\r\n");
        assert_eq!(buf.frame_last_chunk(b""), b"0\r\n\r\n");
    }

    /// 保持するのは 64 KiB まで。超えない間は同じバッファを使い続ける。
    #[test]
    fn chunk_buffer_is_kept_up_to_the_retained_capacity() {
        let mut buf = SendBuffer::new();
        buf.frame_chunk(&vec![0; MAX_RETAINED_CAPACITY - 20]);
        assert_eq!(buf.capacity(), MAX_RETAINED_CAPACITY);
        buf.release_if_oversized();
        let kept = buf.frame_chunk(b"small").as_ptr();
        buf.release_if_oversized();
        assert_eq!(buf.frame_chunk(b"next").as_ptr(), kept);
        assert_eq!(buf.capacity(), MAX_RETAINED_CAPACITY);

        buf.frame_chunk(&vec![0; MAX_RETAINED_CAPACITY]);
        assert!(buf.capacity() > MAX_RETAINED_CAPACITY);
        buf.release_if_oversized();
        assert_eq!(buf.capacity(), 0);
    }

    #[test]
    fn send_buffer_new_has_zero_capacity() {
        let buf = SendBuffer::new();
        assert_eq!(buf.capacity(), 0);
    }

    #[test]
    fn send_buffer_serialize_response_matches_response_serialize() {
        let mut send_buf = SendBuffer::new();
        let res = Response::new(200, b"payload".to_vec());
        let wire = send_buf
            .serialize_response(&request("GET"), &res, true, None)
            .to_vec();
        assert_eq!(wire, res.serialize(true));
    }

    #[test]
    fn send_buffer_serialize_response_inserts_the_given_date() {
        let mut send_buf = SendBuffer::new();
        let res = Response::new(200, b"payload".to_vec());
        let date = HttpDate::from_unix_secs(784_111_777);
        let wire = send_buf
            .serialize_response(&request("GET"), &res, true, Some(&date))
            .to_vec();
        assert_eq!(
            String::from_utf8(wire).unwrap(),
            "HTTP/1.1 200 OK\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\n\
             Content-Length: 7\r\n\r\npayload"
        );
    }

    #[test]
    fn serialize_response_to_head_for_204_has_no_content_length() {
        let mut send_buf = SendBuffer::new();
        for body in [&b""[..], b"leak\r\n\r\n"] {
            let res = Response::new(204, body.to_vec());
            assert_eq!(
                send_buf.serialize_response(&request("HEAD"), &res, true, None),
                b"HTTP/1.1 204 No Content\r\n\r\n"
            );
            assert_eq!(
                send_buf.serialize_response(&request("HEAD"), &res, false, None),
                b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
            );
        }
    }

    #[test]
    fn serialize_response_to_head_keeps_headers_and_drops_body() {
        let mut send_buf = SendBuffer::new();
        let res = Response::new(200, b"a\r\n\r\nb".to_vec());
        let wire = send_buf.serialize_response(&request("HEAD"), &res, false, None);
        assert_eq!(
            wire,
            b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n"
        );
        let wire = send_buf.serialize_response(&request("HEAD"), &Response::empty(404), true, None);
        assert!(wire.ends_with(b"Content-Length: 0\r\n\r\n"));
    }

    #[test]
    fn send_buffer_reuses_capacity_across_two_responses_without_stale_bytes() {
        let mut send_buf = SendBuffer::new();
        let first = Response::new(200, b"first response".to_vec());
        let second = Response::empty(404);

        let first_wire = send_buf
            .serialize_response(&request("GET"), &first, true, None)
            .to_vec();
        assert_eq!(first_wire, first.serialize(true));
        let cap_after_first = send_buf.capacity();
        assert!(cap_after_first > 0);

        let second_wire = send_buf
            .serialize_response(&request("GET"), &second, true, None)
            .to_vec();
        // 2 回目の直列化が 1 回目のバイト列を混入させない（clear 契約が
        // SendBuffer 経由でも効いていることを end-to-end で確認）。
        assert_eq!(second_wire, second.serialize(true));
        // 2 回目は 1 回目より小さい応答のため、`Vec::clear` + `reserve` は
        // 再確保を起こさず容量を維持する（バッファが実際に再利用されている
        // ことの確認）。
        assert_eq!(send_buf.capacity(), cap_after_first);
    }

    #[test]
    fn send_buffer_shrink_if_oversized_shrinks_large_capacity() {
        let mut send_buf = SendBuffer::new();
        let big_body = vec![0xabu8; MAX_RETAINED_CAPACITY * 2];
        let res = Response::new(200, big_body);
        send_buf.serialize_response(&request("GET"), &res, true, None);
        assert!(send_buf.capacity() > MAX_RETAINED_CAPACITY);

        send_buf.shrink_if_oversized();
        assert!(send_buf.capacity() <= MAX_RETAINED_CAPACITY);
    }

    #[test]
    fn send_buffer_shrink_if_oversized_keeps_capacity_at_or_below_threshold_untouched() {
        let mut send_buf = SendBuffer::new();
        let res = Response::new(200, b"small".to_vec());
        send_buf.serialize_response(&request("GET"), &res, true, None);
        let cap_before = send_buf.capacity();
        assert!(cap_before <= MAX_RETAINED_CAPACITY);

        send_buf.shrink_if_oversized();
        assert_eq!(send_buf.capacity(), cap_before);
    }
}
