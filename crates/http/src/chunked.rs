//! chunked transfer-coding のデコーダ（RFC 9112 §7.1、sans-IO）。
//!
//! [`crate::body::body_length`] が `BodyLength::Chunked` と判定したリクエストの body を、
//! 呼び出し元の `read_body_chunked` がインクリメンタルに読み進める純粋な状態機械。
//! 入力不足は `Incomplete` を返し、呼び出し元が追い読みして同じデコーダへ再入力する。
//!
//! # DoS 耐性
//!
//! 構文は CRLF 厳格（bare LF 拒否）・hex 桁は ASCII のみで、リクエストスマグリングを避ける。
//! 次の上限はバッファ確保前に検査し、fail-closed で拒否する（`.claude/rules/security.md`）:
//!
//! - 復号後総量: [`crate::body::MAX_BODY_BYTES`]（サイズ宣言の加算時点で判定する）
//! - チャンク数: 既定は [`MAX_CHUNK_COUNT`]（終端のチャンクは数えない）。[`ChunkedDecoder::max_chunk_count`] で変えられる
//! - chunk-size 行長（拡張含む）: [`MAX_CHUNK_LINE_BYTES`]（拡張は制御文字がないことだけを見て読み捨てる）
//! - trailer: 非空は受理しない（最終チャンク直後の即 CRLF のみ）

use std::io::Write as _;

use crate::body::MAX_BODY_BYTES;
use crate::request::is_forbidden_ctl;

/// `data` を 1 チャンクとして `<hex-size>\r\n<data>\r\n` の形で `out` へ追記する。
///
/// [`ChunkedDecoder`] と対になる sans-IO の純関数（状態なし）。呼び出し元は
/// `crates/core/src/send_buffer.rs`（書き出しループが使う枠付けのバッファ）。
///
/// # 空チャンクの扱い
///
/// chunk-size `0` は終端（last-chunk）専用の予約値（RFC 9112 §7.1）。空 `data` で
/// `0\r\n\r\n` を出すとストリーミング途中で応答を誤終端させるため、**空データは何も
/// 出力しない**契約とし、終端は [`encode_terminator`] の明示呼び出しだけに限る
/// （`.claude/rules/security.md` のレスポンス完全性・フェイルクローズ方針）。
///
/// ```
/// use fandhe_backend_http::chunked::encode_chunk;
///
/// let mut out = Vec::new();
/// encode_chunk(b"Wiki", &mut out);
/// assert_eq!(out, b"4\r\nWiki\r\n");
///
/// // 空データは無出力（誤終端防止）。
/// let mut out = Vec::new();
/// encode_chunk(b"", &mut out);
/// assert!(out.is_empty());
/// ```
pub fn encode_chunk(data: &[u8], out: &mut Vec<u8>) {
    if data.is_empty() {
        return;
    }
    // `Vec<u8>` への書き込みは失敗しない。
    let _ = write!(out, "{:x}\r\n", data.len());
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
}

/// chunked body の終端（last-chunk + 空 trailer + 空行）を `out` へ追記する。
///
/// `0\r\n\r\n` を出力する。[`ChunkedDecoder`] が「空 trailer のみ受理」する
/// 方針（モジュール冒頭 doc）と対称的に、trailer フィールドは一切出力
/// しない（送出側は trailer を持たない）。
///
/// ```
/// use fandhe_backend_http::chunked::encode_terminator;
///
/// let mut out = Vec::new();
/// encode_terminator(&mut out);
/// assert_eq!(out, b"0\r\n\r\n");
/// ```
pub fn encode_terminator(out: &mut Vec<u8>) {
    out.extend_from_slice(b"0\r\n\r\n");
}

/// 1 リクエストで許容するチャンク数の既定の上限（終端のチャンクは数えない）。
///
/// 本文の上限を変えても変わらない。上げるときは [`ChunkedDecoder::max_chunk_count`] で明示する。
pub const MAX_CHUNK_COUNT: u64 = 16_384;

/// chunk-size 行（chunk 拡張込み）として許容する最大バイト数。
///
/// 行末（CRLF）に到達しないまま累積バイト数がこの値を超えた場合は
/// [`ChunkedError::ChunkLineTooLong`] を返し、無限バッファ成長を防ぐ。
pub const MAX_CHUNK_LINE_BYTES: usize = 256;

/// [`ChunkedDecoder::decode`] が返しうるエラー。
#[derive(Debug, PartialEq, Eq)]
pub enum ChunkedError {
    /// chunk-size 行が hex 数字のみで構成される非空文字列でない
    /// （chunk 拡張部分を除く）、`u64` の範囲を超える、または chunk 拡張にタブ以外の
    /// 制御文字（単独の CR を含む）がある。
    InvalidChunkSize,
    /// chunk-size 行（拡張含む）が [`MAX_CHUNK_LINE_BYTES`] を超えた。
    ChunkLineTooLong,
    /// チャンク数が上限（[`MAX_CHUNK_COUNT`] を参照）を超えた。
    TooManyChunks,
    /// 復号後の body 総量が [`crate::body::MAX_BODY_BYTES`] を超えた
    /// （個別チャンクサイズがこの上限を単独で超える場合も含む）。
    BodyTooLarge,
    /// 非空の trailer フィールドを受理しない（安全側デフォルト）。
    TrailerUnsupported,
    /// 行終端が `\r\n` でない（bare LF 等）。
    InvalidLineTerminator,
}

impl std::fmt::Display for ChunkedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = match self {
            ChunkedError::InvalidChunkSize => "invalid chunk size",
            ChunkedError::ChunkLineTooLong => "chunk size line exceeds MAX_CHUNK_LINE_BYTES",
            ChunkedError::TooManyChunks => "chunk count exceeds the limit",
            ChunkedError::BodyTooLarge => "decoded chunked body exceeds MAX_BODY_BYTES",
            ChunkedError::TrailerUnsupported => "non-empty chunked trailer is not supported",
            ChunkedError::InvalidLineTerminator => "chunked line terminator must be CRLF",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for ChunkedError {}

/// [`ChunkedDecoder::decode`] の呼び出し 1 回分の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum DecodeOutcome {
    /// 終端（`0` チャンクサイズ + 空 trailer + CRLF）まで到達した。
    Complete {
        /// 今回の `decode` 呼び出しの入力（`input` 引数）から消費したバイト数。
        /// 呼び出し元はこの値だけ読み取りバッファを前進させる。
        consumed: usize,
    },
    /// 入力が不足しており、追い読みが必要。
    Incomplete {
        /// 今回の `decode` 呼び出しの入力から消費（デコード完了）した分の
        /// バイト数。呼び出し元は追い読みしたバイト列を含む次の未読領域
        /// 全体を、同じデコーダへ再度渡す契約（内部状態は保持される）。
        consumed: usize,
    },
}

/// chunk-size 行 → chunk-data → 次チャンク（または trailer）と遷移する内部状態。
#[derive(Debug, Clone, Copy)]
enum State {
    /// chunk-size 行（`<hex>[;ext...]CRLF`）を読み取り中。
    ChunkSizeLine,
    /// chunk-data を `remaining` バイト読み取り中。
    ChunkData { remaining: u64 },
    /// chunk-data 直後の CRLF を読み取り中。
    ChunkDataCrlf,
    /// 最終チャンク（size 0）直後の trailer 行を読み取り中。
    ///
    /// 本実装は非空 trailer を受理しないため、この状態では「空行（即
    /// CRLF）」以外はすべて [`ChunkedError::TrailerUnsupported`] とする。
    TrailerLine,
    /// 終端まで到達済み。以降の `decode` 呼び出しは常に `Complete` を返す。
    Done,
}

/// chunked transfer-coding のインクリメンタルデコーダ（sans-IO）。
///
/// `read_body_chunked` から、ソケットから読み取った
/// バイト列を繰り返し [`Self::decode`] へ渡される契約。`decode` は
/// [`DecodeOutcome::Incomplete`] を返した場合、呼び出し元が追い読みして
/// 再入力するまで内部状態（chunk-size 行の途中バイト列・残りチャンク長・
/// 総復号量・チャンク数）を保持する。
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::chunked::{ChunkedDecoder, DecodeOutcome};
///
/// let mut decoder = ChunkedDecoder::new();
/// let mut out = Vec::new();
/// let input = b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
/// let outcome = decoder.decode(input, &mut out).unwrap();
/// assert_eq!(outcome, DecodeOutcome::Complete { consumed: input.len() });
/// assert_eq!(out, b"Wikipedia");
/// ```
#[derive(Debug)]
pub struct ChunkedDecoder {
    state: State,
    /// 行ベースの状態（`ChunkSizeLine` / `ChunkDataCrlf` / `TrailerLine`）で
    /// `decode` の呼び出しを跨いで蓄積する行バッファ。1 行を解釈するごとに空にし、確保は使い回す。
    line_buf: Vec<u8>,
    /// これまでに復号した body の総バイト数（[`Self::max_body_bytes`] 有界化用）。
    total_decoded: u64,
    /// これまでに読んだチャンク数（終端を除く）。
    chunk_count: u64,
    /// チャンク数の上限。既定は [`MAX_CHUNK_COUNT`]、[`Self::max_chunk_count`] で上書き可。
    max_chunks: u64,
    /// 復号後総量の上限。既定は [`MAX_BODY_BYTES`]、
    /// [`Self::with_max_body_bytes`] で上書き可（`Server::max_body_bytes`、
    /// イシュー #311）。
    max_body_bytes: u64,
}

impl Default for ChunkedDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ChunkedDecoder {
    /// 新規デコーダを作る（`ChunkSizeLine` 状態から開始、上限は既定の
    /// [`MAX_BODY_BYTES`]）。
    pub fn new() -> Self {
        Self::with_max_body_bytes(MAX_BODY_BYTES)
    }

    /// 復号後総量の上限を `max_body_bytes` にした新規デコーダを作る。
    ///
    /// `Server::max_body_bytes`（イシュー #311）で上限を上書きした場合に、
    /// `read_body_chunked`（`crates/http/src/connection.rs`）がこのコンストラクタ
    /// 経由でデコーダを生成する。`max_body_bytes == 0` は「chunk-data を一切
    /// 含まないチャンク列」のみを受理する（`0\r\n\r\n` は受理、それ以外の
    /// chunk-size 宣言は即座に [`ChunkedError::BodyTooLarge`]）。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::chunked::{ChunkedDecoder, DecodeOutcome};
    ///
    /// let mut decoder = ChunkedDecoder::with_max_body_bytes(4);
    /// let mut out = Vec::new();
    /// let outcome = decoder.decode(b"4\r\nWiki\r\n0\r\n\r\n", &mut out).unwrap();
    /// assert_eq!(outcome, DecodeOutcome::Complete { consumed: 14 });
    /// assert_eq!(out, b"Wiki");
    /// ```
    pub fn with_max_body_bytes(max_body_bytes: u64) -> Self {
        Self {
            state: State::ChunkSizeLine,
            line_buf: Vec::new(),
            total_decoded: 0,
            chunk_count: 0,
            max_chunks: MAX_CHUNK_COUNT,
            max_body_bytes,
        }
    }

    /// チャンク数の上限を `max_chunk_count` にする（既定は [`MAX_CHUNK_COUNT`]、終端のチャンクは数えない）。
    ///
    /// 値はそのまま使う。`0` は chunk-data を含まないチャンク列（`0\r\n\r\n`）だけを受理する。
    /// 上げても本文 1 バイトあたりの処理量は増えない（`docs/design/chunked-limits.md`）。
    ///
    /// ```
    /// use fandhe_backend_http::chunked::{ChunkedDecoder, ChunkedError};
    ///
    /// let mut out = Vec::new();
    /// let mut decoder = ChunkedDecoder::new().max_chunk_count(1);
    /// let err = decoder.decode(b"1\r\nA\r\n1\r\nB\r\n0\r\n\r\n", &mut out).unwrap_err();
    /// assert_eq!(err, ChunkedError::TooManyChunks);
    /// ```
    #[must_use]
    pub fn max_chunk_count(mut self, max_chunk_count: u64) -> Self {
        self.max_chunks = max_chunk_count;
        self
    }

    /// `input` の先頭から可能な限りデコードし、復号済みバイト列を `out` へ
    /// 追記する。
    ///
    /// 呼び出し元は [`DecodeOutcome::Incomplete`] を受け取った場合、`input`
    /// から `consumed` 分を読み取り済みとしてバッファを前進させたうえで
    /// 追い読みし、拡張された未読領域全体を次回の `decode` 呼び出しの
    /// `input` として渡す（`read_body_chunked` の契約）。
    pub fn decode(
        &mut self,
        input: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<DecodeOutcome, ChunkedError> {
        let mut pos = 0usize;
        loop {
            match self.state {
                State::Done => return Ok(DecodeOutcome::Complete { consumed: pos }),
                State::ChunkData { remaining } => {
                    let available = input.len() - pos;
                    if available == 0 {
                        return Ok(DecodeOutcome::Incomplete { consumed: pos });
                    }
                    let take = std::cmp::min(available as u64, remaining) as usize;
                    out.extend_from_slice(&input[pos..pos + take]);
                    self.total_decoded += take as u64;
                    pos += take;
                    self.state = match remaining - take as u64 {
                        0 => State::ChunkDataCrlf,
                        remaining => State::ChunkData { remaining },
                    };
                }
                State::ChunkSizeLine | State::ChunkDataCrlf | State::TrailerLine => {
                    if !self.read_line(input, &mut pos)? {
                        return Ok(DecodeOutcome::Incomplete { consumed: pos });
                    }
                    // 解釈に失敗しても、読み終えた行は残さない。
                    let next = self.next_state();
                    self.line_buf.clear();
                    self.state = next?;
                }
            }
        }
    }

    /// 読み終えた 1 行（`line_buf`、CRLF を除く）を今の状態に応じて解釈し、次の状態を返す。
    ///
    /// 行を読む状態（`ChunkSizeLine` / `ChunkDataCrlf` / `TrailerLine`）でだけ呼ぶ。
    fn next_state(&mut self) -> Result<State, ChunkedError> {
        match self.state {
            State::ChunkSizeLine => {
                let size = parse_chunk_size(&self.line_buf)?;
                if size == 0 {
                    return Ok(State::TrailerLine);
                }
                self.chunk_count += 1;
                if self.chunk_count > self.max_chunks {
                    return Err(ChunkedError::TooManyChunks);
                }
                // chunk-size 行を読む時点の `total_decoded` は、ここで検査を通ったチャンク長の
                // 和に等しく、常に `max_body_bytes` 以下になる。この前提が崩れても上限を素通りさせず
                // 拒否するため、残りは 0 で止まる引き算で求める（fail-closed）。
                if size > self.max_body_bytes.saturating_sub(self.total_decoded) {
                    return Err(ChunkedError::BodyTooLarge);
                }
                Ok(State::ChunkData { remaining: size })
            }
            State::ChunkDataCrlf if self.line_buf.is_empty() => Ok(State::ChunkSizeLine),
            State::ChunkDataCrlf => Err(ChunkedError::InvalidLineTerminator),
            State::TrailerLine if self.line_buf.is_empty() => Ok(State::Done),
            State::TrailerLine => Err(ChunkedError::TrailerUnsupported),
            // `ChunkData` と `Done` では `decode` が行を読まないので、ここには来ない。来ても復号を
            // 進めないよう、状態を変えずに返す（panic は使わない）。状態を足したときに書き漏らさないよう、
            // `_` でまとめずに列挙する。
            state @ (State::ChunkData { .. } | State::Done) => Ok(state),
        }
    }

    /// `input[*pos..]` を CRLF まで `line_buf` へ読み足し、行が揃えば CRLF を除いて `true` を返す。
    ///
    /// CRLF の前に `input` が尽きたら `false` を返し、読んだ分は `line_buf` に残す
    /// （行が複数回の `decode` に分かれて届いても続きから読むため）。bare LF（直前が `\r`
    /// でない `\n`）は [`ChunkedError::InvalidLineTerminator`] として拒否する。
    fn read_line(&mut self, input: &[u8], pos: &mut usize) -> Result<bool, ChunkedError> {
        while *pos < input.len() {
            let byte = input[*pos];
            *pos += 1;
            if byte == b'\n' {
                if self.line_buf.last() != Some(&b'\r') {
                    return Err(ChunkedError::InvalidLineTerminator);
                }
                self.line_buf.pop();
                return Ok(true);
            }
            self.line_buf.push(byte);
            if self.line_buf.len() > MAX_CHUNK_LINE_BYTES {
                return Err(ChunkedError::ChunkLineTooLong);
            }
        }
        Ok(false)
    }
}

/// chunk-size 行から chunk 拡張（`;` 以降）を除いた hex 部分を `u64` として解析する。
///
/// hex 部分は ASCII hex digit のみで構成される非空文字列であることを要求し、
/// それ以外（空文字列・非 hex 文字・`u64` オーバーフロー）はすべて
/// [`ChunkedError::InvalidChunkSize`] として拒否する。chunk 拡張は、タブ以外の制御文字が
/// あれば同じく拒否し、内容は解釈せず読み捨てる（行長の上限は [`ChunkedDecoder::read_line`]
/// が担う）。
fn parse_chunk_size(line: &[u8]) -> Result<u64, ChunkedError> {
    let size_part = match line.iter().position(|&b| b == b';') {
        Some(idx) => {
            if line[idx..].iter().any(|&b| is_forbidden_ctl(b, true)) {
                return Err(ChunkedError::InvalidChunkSize);
            }
            &line[..idx]
        }
        None => line,
    };
    if size_part.is_empty() || !size_part.iter().all(u8::is_ascii_hexdigit) {
        return Err(ChunkedError::InvalidChunkSize);
    }
    let s = std::str::from_utf8(size_part).map_err(|_| ChunkedError::InvalidChunkSize)?;
    u64::from_str_radix(s, 16).map_err(|_| ChunkedError::InvalidChunkSize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(input: &[u8]) -> Result<(DecodeOutcome, Vec<u8>), ChunkedError> {
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        let outcome = decoder.decode(input, &mut out)?;
        Ok((outcome, out))
    }

    #[test]
    fn single_chunk_is_decoded() {
        let (outcome, out) = decode_all(b"4\r\nWiki\r\n0\r\n\r\n").unwrap();
        assert_eq!(
            outcome,
            DecodeOutcome::Complete {
                consumed: b"4\r\nWiki\r\n0\r\n\r\n".len()
            }
        );
        assert_eq!(out, b"Wiki");
    }

    #[test]
    fn multiple_chunks_are_concatenated() {
        let (outcome, out) = decode_all(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n").unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(out, b"Wikipedia");
    }

    #[test]
    fn empty_body_is_decoded() {
        let (outcome, out) = decode_all(b"0\r\n\r\n").unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert!(out.is_empty());
    }

    #[test]
    fn chunk_extension_is_ignored() {
        let (outcome, out) = decode_all(b"4;ext=1\r\nWiki\r\n0\r\n\r\n").unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(out, b"Wiki");
    }

    #[test]
    fn uppercase_hex_size_is_accepted() {
        let (outcome, out) = decode_all(b"A\r\n0123456789\r\n0\r\n\r\n").unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(out, b"0123456789");
    }

    #[test]
    fn incomplete_input_returns_incomplete_and_can_be_resumed() {
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();

        let outcome = decoder.decode(b"4\r\nWi", &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Incomplete { .. }));
        assert_eq!(out, b"Wi");

        // 呼び出し元は「消費済みの続き」ではなく、追い読みしたバイト列を
        // 含む新しい未読領域全体を渡す契約（RecvBuffer の consume 契約に
        // 合わせる）。ここでは残りの body + 終端を渡して再開できることを
        // 固定する。
        let outcome = decoder.decode(b"ki\r\n0\r\n\r\n", &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(out, b"Wiki");
    }

    #[test]
    fn split_across_many_single_byte_calls() {
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        let input = b"4\r\nWiki\r\n0\r\n\r\n";
        let mut complete = false;
        for &byte in input {
            let outcome = decoder.decode(&[byte], &mut out).unwrap();
            if matches!(outcome, DecodeOutcome::Complete { .. }) {
                complete = true;
            }
        }
        assert!(complete);
        assert_eq!(out, b"Wiki");
    }

    #[test]
    fn invalid_hex_chunk_size_is_rejected() {
        let err = decode_all(b"XYZ\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidChunkSize);
    }

    #[test]
    fn empty_chunk_size_is_rejected() {
        let err = decode_all(b"\r\nabcd\r\n0\r\n\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidChunkSize);
    }

    #[test]
    fn overflowing_chunk_size_is_rejected() {
        let err = decode_all(b"FFFFFFFFFFFFFFFFF\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidChunkSize);
    }

    #[test]
    fn bare_lf_in_chunk_size_line_is_rejected() {
        let err = decode_all(b"4\nWiki\r\n0\r\n\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidLineTerminator);
    }

    #[test]
    fn bare_lf_after_chunk_data_is_rejected() {
        let err = decode_all(b"4\r\nWiki\n0\r\n\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidLineTerminator);
    }

    #[test]
    fn missing_chunk_data_crlf_is_rejected() {
        let err = decode_all(b"4\r\nWikiXX0\r\n\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::InvalidLineTerminator);
    }

    #[test]
    fn non_empty_trailer_is_rejected() {
        let err = decode_all(b"0\r\nX-Trailer: value\r\n\r\n").unwrap_err();
        assert_eq!(err, ChunkedError::TrailerUnsupported);
    }

    #[test]
    fn chunk_size_line_too_long_is_rejected() {
        let mut input = vec![b'1'; MAX_CHUNK_LINE_BYTES + 1];
        input.extend_from_slice(b"\r\n");
        let err = decode_all(&input).unwrap_err();
        assert_eq!(err, ChunkedError::ChunkLineTooLong);
    }

    #[test]
    fn single_chunk_exceeding_max_body_bytes_is_rejected() {
        let value = format!("{:X}\r\n", MAX_BODY_BYTES + 1);
        let err = decode_all(value.as_bytes()).unwrap_err();
        assert_eq!(err, ChunkedError::BodyTooLarge);
    }

    #[test]
    fn chunk_at_exact_max_body_bytes_is_accepted() {
        // サイズ宣言のみを検証し、実際の巨大データは送らない（テスト時間・
        // メモリの節約。デコーダは chunk-size 検証時点で判定するため、
        // 宣言だけで上限一致が受理されることを固定できる）。
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        let header = format!("{MAX_BODY_BYTES:X}\r\n");
        let outcome = decoder.decode(header.as_bytes(), &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Incomplete { .. }));
    }

    #[test]
    fn total_decoded_across_chunks_exceeding_max_body_bytes_is_rejected() {
        let half = MAX_BODY_BYTES / 2;
        let input = format!("{half:X}\r\n");
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        // 1 チャンク目のサイズ宣言のみ流し、chunk-data 本体は送らない
        // （メモリ節約）。2 チャンク目で合計が上限を超えることを検証する。
        let outcome = decoder.decode(input.as_bytes(), &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Incomplete { .. }));

        // 1 チャンク目分のダミーデータと CRLF、2 チャンク目のサイズ宣言を渡す。
        let mut rest = vec![0u8; half as usize];
        rest.extend_from_slice(b"\r\n");
        rest.extend_from_slice(format!("{:X}\r\n", MAX_BODY_BYTES - half + 2).as_bytes());
        let err = decoder.decode(&rest, &mut out).unwrap_err();
        assert_eq!(err, ChunkedError::BodyTooLarge);
    }

    /// 2 個目以降のチャンクも、復号済みの分を引いた残りちょうどまで受理し、1 超えたら拒否する。
    #[test]
    fn later_chunk_is_limited_by_the_remaining_body_bytes() {
        for (second, want) in [
            ("3\r\nabc\r\n0\r\n\r\n", Ok(4)),
            ("4\r\nabcd\r\n0\r\n\r\n", Err(ChunkedError::BodyTooLarge)),
            ("ffffffffffffffff\r\n", Err(ChunkedError::BodyTooLarge)),
        ] {
            let raw = format!("1\r\nA\r\n{second}");
            let decoder = ChunkedDecoder::with_max_body_bytes(4);
            assert_eq!(decode_with(decoder, raw.as_bytes()), want, "{second}");
        }
        // 上限が `u64::MAX` でも、和が `u64` を超える宣言は拒否する。
        let decoder = ChunkedDecoder::with_max_body_bytes(u64::MAX);
        assert_eq!(
            decode_with(decoder, b"1\r\nA\r\nffffffffffffffff\r\n"),
            Err(ChunkedError::BodyTooLarge)
        );
    }

    /// 復号済みの合計が上限を超えた状態になっても、続くチャンクを受理しない（fail-closed）。
    #[test]
    fn chunk_is_rejected_when_total_exceeds_the_limit() {
        let mut decoder = ChunkedDecoder::with_max_body_bytes(4);
        decoder.total_decoded = 5;
        let mut out = Vec::new();
        assert_eq!(
            decoder.decode(b"1\r\nA\r\n", &mut out),
            Err(ChunkedError::BodyTooLarge)
        );
        assert!(out.is_empty());
    }

    /// chunk-size 行は CR を含めて上限ちょうどまで受理する。続く行にも同じ上限が掛かる。
    #[test]
    fn chunk_size_line_at_exact_limit_is_accepted() {
        let line = |len: usize| format!("1;{}\r\nA\r\n", "x".repeat(len - 3));
        let max = line(MAX_CHUNK_LINE_BYTES);
        let raw = format!("{max}{max}0\r\n\r\n");
        assert_eq!(decode_with(ChunkedDecoder::new(), raw.as_bytes()), Ok(2));

        let raw = format!("{max}{}0\r\n\r\n", line(MAX_CHUNK_LINE_BYTES + 1));
        assert_eq!(
            decode_with(ChunkedDecoder::new(), raw.as_bytes()),
            Err(ChunkedError::ChunkLineTooLong)
        );
    }

    #[test]
    fn too_many_chunks_is_rejected() {
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        let one_byte_chunk = b"1\r\nA\r\n";
        let mut result = Ok(DecodeOutcome::Incomplete { consumed: 0 });
        for _ in 0..=MAX_CHUNK_COUNT {
            result = decoder.decode(one_byte_chunk, &mut out);
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result.unwrap_err(), ChunkedError::TooManyChunks);
    }

    #[test]
    fn decode_after_done_is_idempotent_complete() {
        let mut decoder = ChunkedDecoder::new();
        let mut out = Vec::new();
        decoder.decode(b"0\r\n\r\n", &mut out).unwrap();
        let outcome = decoder.decode(b"garbage", &mut out).unwrap();
        assert_eq!(outcome, DecodeOutcome::Complete { consumed: 0 });
    }

    #[test]
    fn chunked_error_display_messages_are_stable() {
        // Display 文言の固定（PoC-9 教訓、body.rs body_error_display_messages_are_stable
        // と同一方針）。上位（RequestError::Chunked 経由）でそのまま連結される。
        assert_eq!(
            ChunkedError::InvalidChunkSize.to_string(),
            "invalid chunk size"
        );
        assert_eq!(
            ChunkedError::ChunkLineTooLong.to_string(),
            "chunk size line exceeds MAX_CHUNK_LINE_BYTES"
        );
        assert_eq!(
            ChunkedError::TooManyChunks.to_string(),
            "chunk count exceeds the limit"
        );
        assert_eq!(
            ChunkedError::BodyTooLarge.to_string(),
            "decoded chunked body exceeds MAX_BODY_BYTES"
        );
        assert_eq!(
            ChunkedError::TrailerUnsupported.to_string(),
            "non-empty chunked trailer is not supported"
        );
        assert_eq!(
            ChunkedError::InvalidLineTerminator.to_string(),
            "chunked line terminator must be CRLF"
        );
    }

    #[test]
    fn chunked_error_implements_std_error() {
        fn assert_error<E: std::error::Error>() {}
        assert_error::<ChunkedError>();
    }

    #[test]
    fn with_max_body_bytes_custom_limit_accepts_at_boundary() {
        let mut decoder = ChunkedDecoder::with_max_body_bytes(4);
        let mut out = Vec::new();
        let outcome = decoder.decode(b"4\r\nWiki\r\n0\r\n\r\n", &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(out, b"Wiki");
    }

    #[test]
    fn with_max_body_bytes_custom_limit_rejects_over_boundary() {
        let mut decoder = ChunkedDecoder::with_max_body_bytes(4);
        let mut out = Vec::new();
        let err = decoder
            .decode(b"5\r\nWikip\r\n0\r\n\r\n", &mut out)
            .unwrap_err();
        assert_eq!(err, ChunkedError::BodyTooLarge);
    }

    #[test]
    fn with_max_body_bytes_zero_rejects_any_chunk_data() {
        let mut decoder = ChunkedDecoder::with_max_body_bytes(0);
        let mut out = Vec::new();
        let err = decoder
            .decode(b"1\r\nA\r\n0\r\n\r\n", &mut out)
            .unwrap_err();
        assert_eq!(err, ChunkedError::BodyTooLarge);
    }

    #[test]
    fn with_max_body_bytes_zero_accepts_empty_body() {
        let mut decoder = ChunkedDecoder::with_max_body_bytes(0);
        let mut out = Vec::new();
        let outcome = decoder.decode(b"0\r\n\r\n", &mut out).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert!(out.is_empty());
    }

    #[test]
    fn new_uses_default_max_body_bytes() {
        // ChunkedDecoder::new() が MAX_BODY_BYTES を既定値として使う wrapper
        // であることの固定（body.rs body_length_with_limit_matches_default_wrapper
        // と同一方針）。
        let value = format!("{:X}\r\n", MAX_BODY_BYTES + 1);
        let err = decode_all(value.as_bytes()).unwrap_err();
        assert_eq!(err, ChunkedError::BodyTooLarge);
    }

    // --- encode_chunk / encode_terminator（イシュー #319） ---

    #[test]
    fn encode_chunk_writes_hex_size_and_data() {
        let mut out = Vec::new();
        encode_chunk(b"hello", &mut out);
        assert_eq!(out, b"5\r\nhello\r\n");
    }

    #[test]
    fn encode_chunk_uses_lowercase_hex_for_large_sizes() {
        // 0x100 = 256 バイト。デコーダは大文字・小文字いずれの hex も
        // 受理するが（is_ascii_hexdigit）、出力は決定的に小文字へ揃える。
        let data = vec![b'x'; 0x100];
        let mut out = Vec::new();
        encode_chunk(&data, &mut out);
        assert!(out.starts_with(b"100\r\n"));
    }

    #[test]
    fn encode_chunk_empty_data_is_noop() {
        let mut out = Vec::new();
        encode_chunk(b"", &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn encode_terminator_writes_last_chunk() {
        let mut out = Vec::new();
        encode_terminator(&mut out);
        assert_eq!(out, b"0\r\n\r\n");
    }

    #[test]
    fn encode_then_decode_roundtrip_single_chunk() {
        let mut out = Vec::new();
        encode_chunk(b"Wikipedia", &mut out);
        encode_terminator(&mut out);
        let mut decoded = Vec::new();
        let outcome = decode_all_into(&out, &mut decoded).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(decoded, b"Wikipedia");
    }

    #[test]
    fn encode_then_decode_roundtrip_multiple_chunks() {
        let mut out = Vec::new();
        encode_chunk(b"foo", &mut out);
        encode_chunk(b"bar", &mut out);
        encode_chunk(b"baz", &mut out);
        encode_terminator(&mut out);
        let mut decoded = Vec::new();
        let outcome = decode_all_into(&out, &mut decoded).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert_eq!(decoded, b"foobarbaz");
    }

    #[test]
    fn encode_then_decode_roundtrip_empty_body() {
        // データチャンクを 1 つも送らず終端のみの場合（空ストリーミング応答）。
        let mut out = Vec::new();
        encode_terminator(&mut out);
        let mut decoded = Vec::new();
        let outcome = decode_all_into(&out, &mut decoded).unwrap();
        assert!(matches!(outcome, DecodeOutcome::Complete { .. }));
        assert!(decoded.is_empty());
    }

    /// テスト専用ヘルパー: `ChunkedDecoder::new()` で `input` 全体を一度に
    /// 復号する（`decode_all` は非公開でエラー型固定のため、成功系
    /// roundtrip 検証用に別名で用意する）。
    fn decode_all_into(input: &[u8], out: &mut Vec<u8>) -> Result<DecodeOutcome, ChunkedError> {
        let mut decoder = ChunkedDecoder::new();
        decoder.decode(input, out)
    }

    fn one_byte_chunks(count: u64) -> Vec<u8> {
        let mut raw = b"1\r\nA\r\n".repeat(usize::try_from(count).unwrap());
        encode_terminator(&mut raw);
        raw
    }

    fn decode_with(mut decoder: ChunkedDecoder, raw: &[u8]) -> Result<usize, ChunkedError> {
        let mut out = Vec::new();
        let outcome = decoder.decode(raw, &mut out)?;
        assert_eq!(
            outcome,
            DecodeOutcome::Complete {
                consumed: raw.len()
            }
        );
        Ok(out.len())
    }

    fn assert_chunk_limit(make: impl Fn() -> ChunkedDecoder, limit: u64, label: &str) {
        assert_eq!(
            decode_with(make(), &one_byte_chunks(limit)),
            Ok(usize::try_from(limit).unwrap()),
            "{label}"
        );
        assert_eq!(
            decode_with(make(), &one_byte_chunks(limit + 1)),
            Err(ChunkedError::TooManyChunks),
            "{label}"
        );
    }

    /// 既定では 16,385 個目のチャンクで拒否する。終端のチャンクは数えない。
    #[test]
    fn default_chunk_count_limit_rejects_the_16385th_chunk() {
        assert_eq!(MAX_CHUNK_COUNT, 16_384);
        assert_chunk_limit(ChunkedDecoder::new, MAX_CHUNK_COUNT, "new");
    }

    /// 本文の上限を上げても、チャンク数の上限は変わらない。
    #[test]
    fn raising_max_body_bytes_keeps_the_chunk_count_limit() {
        for max_body_bytes in [MAX_BODY_BYTES * 2, MAX_BODY_BYTES * 64, u64::MAX] {
            let make = || ChunkedDecoder::with_max_body_bytes(max_body_bytes);
            assert_chunk_limit(make, MAX_CHUNK_COUNT, &max_body_bytes.to_string());
        }
    }

    /// 設定で上げれば受け取れ、下げればそこで拒否する。`0` は空の本文だけを受理する。
    #[test]
    fn max_chunk_count_sets_the_limit() {
        for limit in [0, 1, MAX_CHUNK_COUNT + 1, MAX_CHUNK_COUNT * 2] {
            let make =
                || ChunkedDecoder::with_max_body_bytes(MAX_BODY_BYTES * 2).max_chunk_count(limit);
            assert_chunk_limit(make, limit, &limit.to_string());
        }
    }

    /// チャンク拡張は、データのチャンクでも終端でも、タブ以外の制御文字を含められない。
    #[test]
    fn control_characters_in_chunk_extension_are_rejected() {
        for byte in (0u8..=255).filter(|&b| b != b'\n') {
            let allowed = byte == b'\t' || !(byte < 0x20 || byte == 0x7f);
            for (before, after) in [("4;a=", "b\r\nWiki\r\n0\r\n\r\n"), ("0;a", "\r\n\r\n")] {
                let raw = [before.as_bytes(), &[byte], after.as_bytes()].concat();
                let got = decode_all(&raw).map(|_| ());
                let want = if allowed {
                    Ok(())
                } else {
                    Err(ChunkedError::InvalidChunkSize)
                };
                assert_eq!(got, want, "{byte:#x} {before}");
                // 1 バイトずつ渡しても同じ。
                let mut decoder = ChunkedDecoder::new();
                let mut out = Vec::new();
                let split = raw
                    .iter()
                    .try_for_each(|&b| decoder.decode(&[b], &mut out).map(|_| ()));
                assert_eq!(split, want, "{byte:#x} {before}");
            }
        }
    }
}
