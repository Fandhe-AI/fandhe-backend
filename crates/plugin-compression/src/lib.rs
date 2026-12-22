//! `fandhe-backend-plugin-compression`: レスポンス圧縮（gzip）プラグイン。
//!
//! 拡張点対応: レスポンス後処理型（finalize_response）
//! （閉包根拠は `docs/design/plugin-boundary.md` 5.9 節、CPU コストの判断は同 5.10.7 節）
//!
//! - 配線: コアが `compression` feature 有効時のみ [`plan_compression`] → [`compress_body`] → [`attach_compressed`] を CORS の後に呼ぶ。
//!   本クレートは `fandhe-backend-core` に依存しない（循環回避。依存方向: server → routes → http::*）。
//! - 圧縮判定: (1) config 登録済み (2) ステータス 2xx かつ 204・205 以外で、部分応答（206 または
//!   `Content-Range` 付き）ではない (3) 実効 `Content-Type` が
//!   圧縮対象 (4) body が最小サイズ以上 (5) `Accept-Encoding` が gzip 受理 (6) `Content-Encoding`
//!   未設定、をすべて満たす場合のみ圧縮する。判定不能は無改変で返す（identity は常に安全）。
//! - `Vary`: (3)(4) を満たした時点で、圧縮の成否に関わらず `Vary: Accept-Encoding` を付与する（既存の `Vary` 行・
//!   `Vary: *` は考慮し重複させない）。部分応答には (3) だけで付ける（サイズは見ない）。圧縮結果が元 body 以上の大きさなら（空の場合も）元のレスポンスを返す。
//! - `ETag`: 圧縮した応答でだけ、強い値に `W/` を付けて弱くする。既に弱い値と、圧縮しない応答の値は変えない。
//! - BREACH 類似の情報漏洩リスク: 秘密と攻撃者制御の入力が同一の圧縮応答に混在すると圧縮後サイズから漏れうる。
//!   opt-in で、該当箇所は [`CompressionConfigBuilder::compressible_types`] で除外するか feature を無効化する。
//! - CPU コスト: 巨大 body の gzip は同期 CPU 処理のため [`plan_compression`]・[`compress_body`]・
//!   [`attach_compressed`] に分割公開する。`spawn_blocking` はコア側が呼ぶ（`tokio` に依存しない）。
//! - ストリーミング（[`StreamingGzipEncoder`]）: HTTP/1.1 chunked のみ・opt-in（既定 OFF。既存利用者の
//!   挙動と BREACH リスクを黙って変えないため）。`min_size` は総長不明のため非適用。
//!   チャンクごとに sync flush する（逐次配信を優先し圧縮率は劣る）。エンコーダ失敗時は接続クローズ
//!   （広告済みの gzip から identity へ戻すとストリームが壊れるため）。

use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

/// 既定の圧縮対象 `Content-Type` パターン。
///
/// 末尾が `/` のパターンは type プレフィックス一致（`text/` は
/// `text/plain`・`text/html` 等すべてに一致）、それ以外は type/subtype の
/// 完全一致として扱う（[`CompressionConfig::matches_content_type`] を参照）。
const DEFAULT_COMPRESSIBLE_TYPES: &[&str] = &[
    "text/",
    "application/json",
    "application/javascript",
    "application/xml",
    "application/xhtml+xml",
    "image/svg+xml",
];

/// 既定の最小圧縮対象サイズ（バイト）。これ未満の body は圧縮しない
/// （小さい応答は圧縮のオーバーヘッドが利益を上回りやすいための閾値）。
const DEFAULT_MIN_SIZE: usize = 1024;

/// 既定の `spawn_blocking` オフロード閾値（バイト、イシュー #468）。
///
/// `crates/core` の `finalize_response` シームがこの値以上の body 長の
/// 圧縮を `spawn_blocking` へ切り離す（本クレートはこの値を「呼び出し元が
/// 参照する契約値」として保持するのみで、実際のオフロード判定・実行は
/// 行わない。[`CompressionConfigBuilder::blocking_threshold`] の doc を
/// 参照）。実測根拠は `docs/design/plugin-boundary.md` 5.10.7 節。
const DEFAULT_BLOCKING_THRESHOLD: usize = 64 * 1024;

/// レスポンス圧縮の設定（[`CompressionConfigBuilder`] で構築する）。
///
/// `crates/core` の `Server::compression(config)` に登録した場合のみ
/// コアが実リクエストの応答を圧縮する（`compression`
/// feature の opt-in、他の設定登録型プラグインと同一パターン）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionConfig {
    min_size: usize,
    compressible_types: Vec<String>,
    compress_streaming: bool,
    blocking_threshold: usize,
}

impl CompressionConfig {
    /// [`CompressionConfigBuilder`]（既定値: 閾値 1024 バイト・
    /// `text/*`・`application/json` 等の圧縮対象 `Content-Type` リスト）を
    /// 返す。
    ///
    /// ```
    /// use fandhe_backend_plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder().build();
    /// assert!(config.matches_content_type("application/json"));
    /// assert!(config.matches_content_type("text/html; charset=utf-8"));
    /// assert!(!config.matches_content_type("image/png"));
    /// ```
    #[must_use]
    pub fn builder() -> CompressionConfigBuilder {
        CompressionConfigBuilder::default()
    }

    /// `content_type` が圧縮対象リストに一致するか判定する。
    ///
    /// `;` 以降のパラメータ（`; charset=utf-8` 等）は無視し、type/subtype
    /// 部分のみを大文字小文字無視で比較する。登録パターンが末尾 `/` の
    /// 場合は type プレフィックス一致、それ以外は完全一致。前後から除くのは
    /// SP/HTAB だけ（U+00A0 等で囲んだ値は別の値として扱う）。
    #[must_use]
    pub fn matches_content_type(&self, content_type: &str) -> bool {
        let essence = trim_ows(content_type.split(';').next().unwrap_or("")).to_ascii_lowercase();
        if essence.is_empty() {
            return false;
        }
        self.compressible_types.iter().any(|pattern| {
            if let Some(prefix) = pattern.strip_suffix('/') {
                essence.starts_with(&format!("{prefix}/"))
            } else {
                essence == *pattern
            }
        })
    }

    /// チャンク単位のストリーミング gzip 圧縮（イシュー #461）が有効かを
    /// 返す。既定は `false`（opt-in、[`CompressionConfigBuilder::compress_streaming`]
    /// の doc を参照）。
    #[must_use]
    pub fn compress_streaming(&self) -> bool {
        self.compress_streaming
    }

    /// `spawn_blocking` オフロードのしきい値（バイト、イシュー #468）を
    /// 返す。既定は 64 KiB
    /// （[`CompressionConfigBuilder::blocking_threshold`] の doc を参照）。
    /// この値は `crates/core` の `finalize_response` シームが
    /// [`plan_compression`] の判定結果と body 長を比較する際にのみ参照する
    /// 契約値であり、本クレート自体はオフロードを実行しない。
    #[must_use]
    pub fn blocking_threshold(&self) -> usize {
        self.blocking_threshold
    }
}

/// [`CompressionConfig`] のビルダー。
#[derive(Debug, Clone)]
pub struct CompressionConfigBuilder {
    min_size: usize,
    compressible_types: Vec<String>,
    compress_streaming: bool,
    blocking_threshold: usize,
}

impl Default for CompressionConfigBuilder {
    fn default() -> Self {
        Self {
            min_size: DEFAULT_MIN_SIZE,
            compressible_types: DEFAULT_COMPRESSIBLE_TYPES
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect(),
            // 既定 OFF（opt-in）。crate doc「チャンク単位のストリーミング
            // gzip 圧縮」節の設計判断を参照。
            compress_streaming: false,
            blocking_threshold: DEFAULT_BLOCKING_THRESHOLD,
        }
    }
}

impl CompressionConfigBuilder {
    /// 圧縮対象とする body の最小サイズ（バイト）を設定する。既定は 1024。
    ///
    /// `min_size` は非公開フィールドのため、[`plan_compression`] の
    /// 挙動（閾値未満の body は `Skip` になる）で間接的に確認する。
    ///
    /// ```
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_http::response::Response;
    /// use fandhe_backend_plugin_compression::{CompressionConfig, CompressionPlan, plan_compression};
    ///
    /// let config = CompressionConfig::builder().min_size(2048).build();
    /// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n";
    /// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
    ///     unreachable!()
    /// };
    /// // 64 バイトの body は閾値 2048 未満のため圧縮されない。
    /// let response = Response::new(200, "x".repeat(64).into_bytes()).with_content_type("text/plain");
    /// let CompressionPlan::Skip(result) = plan_compression(&head, &config, response) else {
    ///     panic!("閾値未満は Skip になる");
    /// };
    /// assert_eq!(result.header("content-encoding"), None);
    /// ```
    #[must_use]
    pub fn min_size(mut self, min_size: usize) -> Self {
        self.min_size = min_size;
        self
    }

    /// 圧縮対象 `Content-Type` パターンのリストを既定値から丸ごと差し替える。
    ///
    /// 各パターンは大文字小文字を無視して比較する。末尾 `/` は type
    /// プレフィックス一致（例: `"text/"`）、それ以外は type/subtype の完全
    /// 一致（例: `"application/json"`）として扱う
    /// （[`CompressionConfig::matches_content_type`] を参照）。
    ///
    /// # BREACH 類似リスクへの注意
    ///
    /// 秘密情報を含みやすいレスポンス（動的トークンを埋め込む HTML 断片
    /// 等）を返す `Content-Type` は、必要な場合を除き対象から外すことを
    /// 推奨する（本モジュール冒頭 doc の「BREACH 類似の情報漏洩リスク」を
    /// 参照）。
    ///
    /// ```
    /// use fandhe_backend_plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder()
    ///     .compressible_types(vec!["application/json".to_string()])
    ///     .build();
    /// assert!(config.matches_content_type("application/json"));
    /// assert!(!config.matches_content_type("text/plain"));
    /// ```
    #[must_use]
    pub fn compressible_types(mut self, types: Vec<String>) -> Self {
        self.compressible_types = types.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        self
    }

    /// 圧縮対象 `Content-Type` パターンを 1 件追加する（既定リストへの追記）。
    ///
    /// ```
    /// use fandhe_backend_plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder()
    ///     .add_compressible_type("application/x-custom+json")
    ///     .build();
    /// assert!(config.matches_content_type("application/x-custom+json"));
    /// // 既定リストも維持される。
    /// assert!(config.matches_content_type("text/plain"));
    /// ```
    #[must_use]
    pub fn add_compressible_type(mut self, content_type: impl Into<String>) -> Self {
        self.compressible_types
            .push(content_type.into().to_ascii_lowercase());
        self
    }

    /// チャンク単位のストリーミング gzip 圧縮（イシュー #461）を有効化する。
    /// 既定は `false`（opt-in）。
    ///
    /// `Handler::handle_streaming`（#319）による chunked ストリーミング応答
    /// にのみ影響し、通常応答（[`plan_compression`]）の挙動は変えない。
    /// `min_size` はストリーミングには適用されない（総 body 長が事前に
    /// 不明なため、crate doc の「採否の設計判断」を参照）。HTTP/1.0 応答
    /// （EOF 終端）には適用されず常に identity のまま返る。
    ///
    /// # BREACH 類似リスクへの注意
    ///
    /// SSE 等で秘密情報と攻撃者制御の入力を同一ストリームに混在させる場合は
    /// 本フラグを有効化しない、または対象エンドポイントを
    /// [`CompressionConfigBuilder::compressible_types`] から除外すること
    /// （モジュール冒頭の「BREACH 類似の情報漏洩リスク」節を参照）。
    ///
    /// ```
    /// use fandhe_backend_plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder().compress_streaming(true).build();
    /// assert!(config.compress_streaming());
    ///
    /// // 既定は無効（opt-in）。
    /// let default_config = CompressionConfig::builder().build();
    /// assert!(!default_config.compress_streaming());
    /// ```
    #[must_use]
    pub fn compress_streaming(mut self, enabled: bool) -> Self {
        self.compress_streaming = enabled;
        self
    }

    /// `spawn_blocking` オフロードのしきい値（バイト）を設定する
    /// （イシュー #468）。既定は 64 KiB
    /// （`docs/design/plugin-boundary.md` 5.10.7 節の実測根拠を参照）。
    ///
    /// `crates/core` の `finalize_response` シームは、[`plan_compression`]
    /// が圧縮確定と判定した body 長がこの値**以上**のとき、実際の gzip
    /// 圧縮（[`compress_body`]）を `tokio::task::spawn_blocking` へ切り離す。
    /// この値未満は従来どおり接続タスク上で同期実行する
    /// （ディスパッチオーバーヘッドが圧縮コストに対して相対的に大きくなる
    /// ため、小さい応答はインラインのほうが有利）。
    ///
    /// `usize::MAX` を指定すると実質的に常時インライン実行になる（現行
    /// 相当の挙動へ後退させたい場合に使う）。`0` を指定すると圧縮確定済み
    /// 応答は常にオフロードされる。[`CompressionConfigBuilder::min_size`]
    /// との大小関係に構築時検証は課さない —— `min_size` 未満の body は
    /// そもそも [`plan_compression`] が「圧縮しない」と判定するため、
    /// `blocking_threshold < min_size` でも不正な状態にはならず、単に
    /// 「圧縮対象になった body は常にオフロードされる」設定として機能する。
    ///
    /// ```
    /// use fandhe_backend_plugin_compression::CompressionConfig;
    ///
    /// let config = CompressionConfig::builder().blocking_threshold(4096).build();
    /// assert_eq!(config.blocking_threshold(), 4096);
    ///
    /// // 既定は 64 KiB。
    /// let default_config = CompressionConfig::builder().build();
    /// assert_eq!(default_config.blocking_threshold(), 64 * 1024);
    /// ```
    #[must_use]
    pub fn blocking_threshold(mut self, blocking_threshold: usize) -> Self {
        self.blocking_threshold = blocking_threshold;
        self
    }

    /// [`CompressionConfig`] を構築する。
    ///
    /// 現時点で構築時検証が必要な不正な組み合わせは存在しないため
    /// infallible（`compressible_types` を空リストへ差し替えた場合も
    /// 「常に圧縮しない設定」として有効な状態であり、エラーではない）。
    #[must_use]
    pub fn build(self) -> CompressionConfig {
        CompressionConfig {
            min_size: self.min_size,
            compressible_types: self.compressible_types,
            compress_streaming: self.compress_streaming,
            blocking_threshold: self.blocking_threshold,
        }
    }
}

/// リクエストの `Accept-Encoding` が gzip を受理するか判定する。
///
/// `RequestHead::headers()` で同名ヘッダ全件を走査し、`,` 区切りの各
/// コーディングトークンを `;q=` パラメータとともに解釈する。
///
/// - `gzip` / `x-gzip`（大文字小文字無視）に明示的なエントリがあれば、
///   その `q` 値（省略時 1.0）で受理／拒絶を決める
/// - 明示エントリがなければ `*` エントリの `q` 値にフォールバックする
/// - どちらも存在しなければ「受理しない」（フェイルセーフ）
/// - `q=0` / `q=0.0` 等ゼロの場合は明示的な拒絶として扱う
/// - `q` 値が数値としてパースできない、または `0.0`〜`1.0` の範囲外の場合は
///   そのトークン自体を無視する（解釈不能は「受理しない」側に効く）
/// - パラメータに SP/HTAB 以外の非 ASCII・制御文字があればそのトークンを無視する
/// - コーディング・パラメータ・`q` 値の前後から除くのは SP/HTAB だけ
/// - 解釈できないトークン（非 ASCII・制御文字を含む coding / パラメータ、数値でない `q`）が
///   1 つでもあれば `*` へのフォールバックはしない（拒否を受理へ反転させない）
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_plugin_compression::accepts_gzip;
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip, deflate\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// assert!(accepts_gzip(&head));
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip;q=0\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// assert!(!accepts_gzip(&head));
///
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// assert!(!accepts_gzip(&head));
/// ```
#[must_use]
pub fn accepts_gzip(head: &RequestHead) -> bool {
    let mut gzip_q: Option<f32> = None;
    let mut star_q: Option<f32> = None;
    // 解釈不能なトークンがあったか（あれば `*` へのフォールバックを止める）
    let mut uninterpretable = false;

    for (name, value) in head.headers() {
        if !name.eq_ignore_ascii_case("accept-encoding") {
            continue;
        }
        for token in value.split(',') {
            let mut parts = token.split(';');
            let coding = trim_ows(parts.next().unwrap_or(""));
            if coding.is_empty() {
                continue;
            }
            // SP/HTAB 以外の非 ASCII・制御文字を含む coding は gzip と一致しない
            // （`gzip<U+00A0>;q=0, *` の拒否を `*` で受理へ反転させない）
            if !coding.chars().all(|c| matches!(c, '\x21'..='\x7e')) {
                uninterpretable = true;
                continue;
            }
            let mut q: f32 = 1.0;
            let mut valid = true;
            for param in parts {
                let param = trim_ows(param);
                // SP/HTAB 以外の非 ASCII・制御文字は解釈不能（q=0 の拒否を受理へ反転させない）
                if !param
                    .chars()
                    .all(|c| matches!(c, ' ' | '\t' | '\x21'..='\x7e'))
                {
                    valid = false;
                    continue;
                }
                let Some(raw) = param
                    .strip_prefix("q=")
                    .or_else(|| param.strip_prefix("Q="))
                else {
                    continue;
                };
                match trim_ows(raw).parse::<f32>() {
                    Ok(v) if (0.0..=1.0).contains(&v) => q = v,
                    _ => valid = false,
                }
            }
            if !valid {
                // 解釈不能な q 値は「受理しない」側へ倒すため、この
                // トークンからの明示的な許可情報を採用しない（無視）。
                // 拒否が `*` で受理へ反転しないよう、フォールバックも止める。
                uninterpretable = true;
                continue;
            }
            if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
                gzip_q = Some(q);
            } else if coding == "*" {
                star_q = Some(q);
            }
        }
    }

    match gzip_q {
        Some(q) => q > 0.0,
        None => !uninterpretable && star_q.is_some_and(|q| q > 0.0),
    }
}

/// `Response::with_header` の `Err` を「当該ヘッダを付与しない」側へ倒す
/// ヘルパ（`crates/plugin-cors` の同名ヘルパと同一パターン）。
/// `with_header` は失敗時に `self` を返さない契約のため、呼び出し前に
/// `Response` を複製し、失敗時はその複製（変更前の状態）を返す。
/// body は複製の前に取り出し、コピーしない。
fn try_add_header(mut response: Response, name: &str, value: impl Into<String>) -> Response {
    let body = std::mem::take(&mut response.body);
    let fallback = response.clone();
    let mut response = response.with_header(name, value).unwrap_or(fallback);
    response.body = body;
    response
}

/// gzip に置き換える応答の `ETag` を弱くする（RFC 9110 8.8.1。圧縮の前後で本文のバイト列が変わるため）。
/// `W/` で始まる値はそのまま残す。`Content-Encoding: gzip` を付ける経路だけが呼ぶ。
fn weaken_etag(mut response: Response) -> Response {
    for etag in response.take_headers("etag") {
        let etag = if etag.starts_with("W/") {
            etag
        } else {
            format!("W/{etag}")
        };
        response = try_add_header(response, "ETag", etag);
    }
    response
}

/// 部分応答（`206`、または `Content-Range` 付き）か。範囲は圧縮前の表現の位置を指すため、
/// 本文を圧縮すると範囲と食い違う（RFC 9110 14.4）。
fn is_partial(response: &Response) -> bool {
    response.status == 206 || response.header("content-range").is_some()
}

/// `Response::with_vary` の `Err` を「`Vary` を付与しない」側へ倒すヘルパ
/// （イシュー #830）。
///
/// `with_vary` は全 `Vary` 行・`Vary: *`・大文字小文字の違いを考慮して
/// 重複付与を避ける（`crates/http` の公開補助）。失敗時に `self` を返さない
/// 契約のため `try_add_header` と同様に複製へ倒す。`Err` は不正なトークン時
/// のみで、定数 `"Accept-Encoding"` では起きない。
fn try_add_vary(mut response: Response, field_name: &str) -> Response {
    let body = std::mem::take(&mut response.body);
    let fallback = response.clone();
    let mut response = response.with_vary(field_name).unwrap_or(fallback);
    response.body = body;
    response
}

/// gzip コンテナ形式で `data` を圧縮する（イシュー #468 で公開化）。
///
/// 純粋な CPU 処理のみで I/O を行わない。`crates/core` の
/// `finalize_response` シームが body 長 [`CompressionConfigBuilder::
/// blocking_threshold`] 以上のとき `tokio::task::spawn_blocking` クロージャ
/// から本関数を呼ぶ想定（本クレート自体は `tokio` に依存しないため
/// オフロードの実行はしない、crate doc「CPU コストの扱い」節を参照）。
/// しきい値未満はコアが接続タスク上で直接呼ぶ。
///
/// メモリ上の `Vec<u8>` への書き込みのみで I/O エラー要因（ディスク・
/// ネットワーク）が存在しないため、`write_all`/`finish` の失敗は実質的に
/// 起こり得ない。それでも `.unwrap()` は避け、失敗時は空の圧縮結果を返して
/// 呼び出し元（[`attach_compressed`]）の「圧縮結果が元 body 以上なら
/// 無圧縮のまま返す」フェイルセーフ経路に委ねる
/// （ライブラリコードでの panic 回避、`.claude/rules/coding-rust.md`）。
#[must_use]
pub fn compress_body(data: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    let mut encoder = GzEncoder::new(Vec::with_capacity(data.len() / 2), Compression::default());
    if encoder.write_all(data).is_err() {
        return Vec::new();
    }
    encoder.finish().unwrap_or_default()
}

/// [`plan_compression`] の判定結果（イシュー #468 で導入）。
///
/// 判定部分（条件 2〜6・`Vary` 付与）と圧縮本体（[`compress_body`]）を
/// 切り離すための中間表現。`Skip` は圧縮を行わず
/// 最終形として確定した `Response`（呼び出し元はそのまま返してよい）、
/// `Compress` は圧縮条件が確定した未圧縮 `Response`（呼び出し元が
/// [`compress_body`] → [`attach_compressed`] で body を差し替える）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompressionPlan {
    /// 圧縮しない（条件不足、または二重圧縮防止）。`Response` は最終形。
    Skip(Response),
    /// 圧縮条件（条件 2〜6）が確定した。body は未圧縮のまま。
    Compress(Response),
}

/// レスポンス後処理型シーム（`crate::plugin::finalize_response`）から呼ばれる
/// 圧縮要否の判定本体。
///
/// `head`（受理済みリクエスト）・`config`（登録済み設定）・確定済み
/// `response` を受け取り、モジュール冒頭 doc の圧縮判定（条件 2〜6。
/// 条件 1 の「登録済みか」は呼び出し元がこの関数を呼ぶかどうかで判定
/// 済みという契約）と `Vary` 付与を行う。CPU コストの高い圧縮本体
/// （[`compress_body`]）は含まないため、この関数自体は軽量（同期・
/// 非ブロッキング）で呼び出し元（`crates/core`）が spawn_blocking 要否を
/// 判定する前に必ず同期実行してよい。
///
/// # Examples
///
/// 判定 → 圧縮 → 反映の 3 段で圧縮する（`spawn_blocking` へ切り離すなら 2 段目だけを移す）:
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_http::response::Response;
/// use fandhe_backend_plugin_compression::{
///     CompressionConfig, CompressionPlan, attach_compressed, compress_body, plan_compression,
/// };
///
/// let config = CompressionConfig::builder().min_size(1).build();
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let body = "x".repeat(64);
/// let response = Response::new(200, body.clone().into_bytes()).with_content_type("text/plain");
/// let compressed = match plan_compression(&head, &config, response) {
///     CompressionPlan::Skip(response) => response,
///     CompressionPlan::Compress(response) => {
///         let gzip = compress_body(&response.body);
///         attach_compressed(response, gzip)
///     }
/// };
/// assert_eq!(compressed.header("content-encoding"), Some("gzip"));
/// assert_eq!(compressed.header("vary"), Some("Accept-Encoding"));
/// assert!(compressed.body.len() < body.len());
///
/// // 解凍結果は元の body と一致する（応答同一性）。
/// use std::io::Read;
/// let mut decoder = flate2::read::GzDecoder::new(compressed.body.as_slice());
/// let mut decoded = String::new();
/// decoder.read_to_string(&mut decoded).unwrap();
/// assert_eq!(decoded, body);
/// ```
#[must_use]
pub fn plan_compression(
    head: &RequestHead,
    config: &CompressionConfig,
    response: Response,
) -> CompressionPlan {
    // 条件 2: 2xx かつ本文を送る応答（204・205 以外）。
    if Response::omits_content(response.status) || !(200..300).contains(&response.status) {
        return CompressionPlan::Skip(response);
    }

    // 条件 3・4: Content-Type 一致 + 閾値以上のサイズ。
    let content_type_ok = response
        .header("content-type")
        .is_some_and(|ct| config.matches_content_type(ct));
    // 部分応答の本文の長さは全体の長さではないため、サイズでは判定しない。
    let partial = is_partial(&response);
    let size_ok = partial || response.body.len() >= config.min_size;
    if !(content_type_ok && size_ok) {
        return CompressionPlan::Skip(response);
    }

    // 表現が Accept-Encoding に依存して変わりうる時点で Vary を付与する
    // （圧縮の成否に関わらず、共有キャッシュでの変異混同防止）。既存の
    // Vary（全行）に Accept-Encoding か `*` がある場合のみ足さない
    // （CORS 由来の `Vary: Origin` 等とは別行で共存、`Response::with_vary`、
    // イシュー #461・#830）。
    let response = try_add_vary(response, "Accept-Encoding");

    // 部分応答は圧縮しない。`Vary` は、全体を返す 200 に付くものを省けないため付けておく
    // （RFC 9110 15.3.7）。
    if partial {
        return CompressionPlan::Skip(response);
    }

    // 条件 6: 二重圧縮防止。
    if response.header("content-encoding").is_some() {
        return CompressionPlan::Skip(response);
    }

    // 条件 5: Accept-Encoding が gzip を受理。
    if !accepts_gzip(head) {
        return CompressionPlan::Skip(response);
    }

    CompressionPlan::Compress(response)
}

/// [`plan_compression`] が `Compress` と判定した `response` へ、
/// [`compress_body`] の圧縮結果 `compressed` を反映する。
///
/// 圧縮結果が空（圧縮失敗）または元 body 以上の場合は、`Content-Encoding`
/// を付与せず `response` を無改変のまま返す（フェイルセーフ）。`Content-Encoding: gzip` の付与は
/// この関数（圧縮成功が確定した経路）のみで行うため、「gzip を広告して
/// identity body を送る」不整合は構造上起こらない。圧縮した応答の強い `ETag` は弱い `ETag` に変える。
#[must_use]
pub fn attach_compressed(response: Response, compressed: Vec<u8>) -> Response {
    if compressed.is_empty() || compressed.len() >= response.body.len() {
        return response;
    }
    let mut response = weaken_etag(try_add_header(response, "Content-Encoding", "gzip"));
    response.body = compressed;
    response
}

/// チャンク単位のストリーミング gzip 圧縮エンコーダ（イシュー #461）。
///
/// `flate2::write::GzEncoder<Vec<u8>>` を内包し、[`encode_chunk`][Self::encode_chunk]
/// 呼び出しごとに `write_all` + sync flush（`Write::flush` が Z_SYNC_FLUSH
/// 相当を行う、flate2 の `zio::Writer::flush` 実装を参照）した圧縮済み
/// バイト列を即時取り出す。body 全体を保持しないため、
/// `Handler::handle_streaming` の bounded mpsc バックプレッシャ・応答完全性
/// 契約（`crate::streaming` モジュール doc）と両立できる
/// （モジュール冒頭の「ストリーミング」項を参照）。
///
/// コンストラクタは非公開で、[`begin_streaming_compression`] が返す
/// （`crates/core` では `crate::plugin::prepare_streaming_compression` が呼ぶ）。
pub struct StreamingGzipEncoder {
    encoder: flate2::write::GzEncoder<Vec<u8>>,
}

impl StreamingGzipEncoder {
    fn new() -> Self {
        Self {
            encoder: flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()),
        }
    }

    /// `data` を圧縮し、この呼び出し時点までにデコード可能な圧縮済み
    /// バイト列を返す（sync flush、チャンクごとに約 5 バイトの
    /// オーバーヘッド。モジュール冒頭の「チャンクごと sync flush」節を
    /// 参照）。空 `data` は無出力（`Ok(Vec::new())`）で `write_header` すら
    /// 呼ばない。
    ///
    /// メモリ上の `Vec<u8>` への書き込みのみで I/O エラー要因（ディスク・
    /// ネットワーク）が存在しないため失敗は実質起こり得ないが、`Result` を
    /// 呼び出し元（コア側 `write_streaming_response`）へそのまま伝播し、
    /// 万一失敗した場合は接続クローズ（fail-closed）で処理する契約
    /// （モジュール冒頭「エンコーダ失敗時は接続クローズ」節を参照）。
    pub fn encode_chunk(&mut self, data: &[u8]) -> std::io::Result<Vec<u8>> {
        use std::io::Write;

        if data.is_empty() {
            return Ok(Vec::new());
        }
        self.encoder.write_all(data)?;
        self.encoder.flush()?;
        Ok(std::mem::take(self.encoder.get_mut()))
    }

    /// 残余データ + gzip trailer（CRC32・展開後の長さ）を取り出し、
    /// エンコーダを終端する。
    pub fn finish(self) -> std::io::Result<Vec<u8>> {
        self.encoder.finish()
    }
}

/// ストリーミング応答（`crate::plugin::prepare_streaming_compression`）から呼ばれる、
/// 圧縮確定判定 + ヘッド改変本体。
///
/// 次をすべて満たす場合のみ `Content-Encoding: gzip` を付与し `Some(StreamingGzipEncoder)` を返す:
///
/// - (a) `config.compress_streaming()` が有効（既定 `false`、opt-in）
/// - (b) ステータスが 2xx かつ本文を送る応答（[`Response::omits_content`] が偽。204・205 を除く）で、
///   部分応答（206 または `Content-Range` 付き）ではない
/// - (c) 実効 `Content-Type` が圧縮対象リストに一致
/// - (d) `Content-Encoding` が未設定（二重圧縮防止）
/// - (e) [`accepts_gzip`] が `true`
///
/// (a)〜(c) が成立した時点で圧縮成否に関わらず `Vary: Accept-Encoding` を付与し（部分応答にも付ける）、
/// 圧縮するときは強い `ETag` を弱くする（[`plan_compression`] と同一規則）。`min_size` は総 body 長が未知のため適用しない。
///
/// # 呼び出し契約（HTTP/1.1 chunked 経路専用）
///
/// 呼び出し元はヘッド直列化（`Response::serialize_chunked_head`）の**前**に本関数を呼び、
/// `Content-Encoding` 決定後の `Response` を直列化に使う。HTTP/1.0（EOF 終端）経路では
/// 呼び出さない（呼び出し元が feature 有効時でも HTTP/1.0 分岐へ配線しないことで担保する）。
///
/// ```
/// use fandhe_backend_http::request::{parse_request_head, ParseOutcome};
/// use fandhe_backend_http::response::Response;
/// use fandhe_backend_plugin_compression::{begin_streaming_compression, CompressionConfig};
///
/// let config = CompressionConfig::builder().compress_streaming(true).build();
/// let buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let response = Response::empty(200).with_content_type("text/event-stream");
/// let (response, encoder) = begin_streaming_compression(&head, &config, response);
/// assert_eq!(response.header("content-encoding"), Some("gzip"));
/// assert!(encoder.is_some());
/// ```
#[must_use]
pub fn begin_streaming_compression(
    head: &RequestHead,
    config: &CompressionConfig,
    response: Response,
) -> (Response, Option<StreamingGzipEncoder>) {
    // 条件 (a): opt-in。
    if !config.compress_streaming {
        return (response, None);
    }

    // 条件 (b): 2xx かつ本文を送る応答。
    if !(200..300).contains(&response.status) || Response::omits_content(response.status) {
        return (response, None);
    }

    // 条件 (c): Content-Type 一致。
    let content_type_ok = response
        .header("content-type")
        .is_some_and(|ct| config.matches_content_type(ct));
    if !content_type_ok {
        return (response, None);
    }

    // 表現が Accept-Encoding に依存して変わりうる時点で Vary を付与する
    // （`plan_compression` と同一規則、圧縮の成否に関わらず付与）。CORS
    // （`finalize_streaming_head`）が先に `Vary: Origin` を確定していても
    // `Response::with_vary` が別トークンとして共存させる（イシュー
    // #461・#830）。
    let response = try_add_vary(response, "Accept-Encoding");

    // 部分応答は圧縮しない（`plan_compression` と同一規則）。
    if is_partial(&response) {
        return (response, None);
    }

    // 条件 (d): 二重圧縮防止。
    if response.header("content-encoding").is_some() {
        return (response, None);
    }

    // 条件 (e): Accept-Encoding が gzip を受理。
    if !accepts_gzip(head) {
        return (response, None);
    }

    let response = weaken_etag(try_add_header(response, "Content-Encoding", "gzip"));
    (response, Some(StreamingGzipEncoder::new()))
}

/// 前後の SP/HTAB だけを除く（RFC 9110 5.6.3 の OWS）。
///
/// `str::trim()` は Unicode の空白や CR/LF/VT/FF も除くため使わない。
fn trim_ows(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || c == '\t')
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};

    fn head_from(buf: &[u8]) -> RequestHead {
        match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected parse outcome: {other:?}"),
        }
    }

    /// 判定 → 圧縮 → 反映の 3 段を続けて行う（コアのしきい値未満の経路と同じ並び）。
    fn run_pipeline(
        head: &RequestHead,
        config: &CompressionConfig,
        response: Response,
    ) -> Response {
        match plan_compression(head, config, response) {
            CompressionPlan::Skip(response) => response,
            CompressionPlan::Compress(response) => {
                let compressed = compress_body(&response.body);
                attach_compressed(response, compressed)
            }
        }
    }

    /// 直列化済みレスポンスからヘッド部分（`\r\n\r\n` より前）だけを文字列
    /// として切り出す。gzip 圧縮済み body は UTF-8 として解釈できないため、
    /// ヘッダのみ検証したいテストで使う。
    fn head_text(raw: &[u8]) -> String {
        let sep = b"\r\n\r\n";
        let pos = raw
            .windows(sep.len())
            .position(|w| w == sep)
            .expect("レスポンスに空行区切りがない");
        String::from_utf8(raw[..pos].to_vec()).unwrap()
    }

    #[test]
    fn matches_content_type_ignores_params() {
        let config = CompressionConfig::builder().build();
        assert!(config.matches_content_type("application/json; charset=utf-8"));
        assert!(config.matches_content_type("TEXT/HTML"));
        assert!(!config.matches_content_type("image/png"));
        assert!(!config.matches_content_type(""));
    }

    #[test]
    fn accepts_gzip_multiple_headers_combine() {
        let head = head_from(
            b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: deflate\r\nAccept-Encoding: gzip\r\n\r\n",
        );
        assert!(accepts_gzip(&head));
    }

    #[test]
    fn accepts_gzip_wildcard_fallback() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: *\r\n\r\n");
        assert!(accepts_gzip(&head));

        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: *;q=0\r\n\r\n");
        assert!(!accepts_gzip(&head));
    }

    #[test]
    fn accepts_gzip_explicit_zero_overrides_wildcard() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: *, gzip;q=0\r\n\r\n");
        assert!(!accepts_gzip(&head));
    }

    #[test]
    fn accepts_gzip_invalid_q_value_ignored() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip;q=bogus\r\n\r\n");
        assert!(!accepts_gzip(&head));
    }

    #[test]
    fn accepts_gzip_case_insensitive_x_gzip() {
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: X-GZIP\r\n\r\n");
        assert!(accepts_gzip(&head));
    }

    #[test]
    fn pipeline_skips_below_threshold() {
        let config = CompressionConfig::builder().min_size(1024).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::new(200, b"small".to_vec()).with_content_type("text/plain");
        let result = run_pipeline(&head, &config, response.clone());
        assert_eq!(result, response);
    }

    #[test]
    fn pipeline_skips_non_matching_content_type() {
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "x".repeat(64);
        let response = Response::new(200, body.into_bytes()).with_content_type("image/png");
        let result = run_pipeline(&head, &config, response.clone());
        assert_eq!(result, response);
        assert_eq!(result.header("vary"), None);
    }

    #[test]
    fn pipeline_skips_without_accept_encoding() {
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let body = "x".repeat(64);
        let response =
            Response::new(200, body.clone().into_bytes()).with_content_type("text/plain");
        let result = run_pipeline(&head, &config, response);
        assert_eq!(result.body, body.into_bytes());
        assert_eq!(result.header("content-encoding"), None);
        // Content-Type 一致・閾値超過は満たすため Vary は付与される。
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
    }

    #[test]
    fn pipeline_skips_already_encoded() {
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "x".repeat(64);
        let response = Response::new(200, body.into_bytes())
            .with_content_type("text/plain")
            .with_header("Content-Encoding", "br")
            .unwrap();
        let result = run_pipeline(&head, &config, response.clone());
        // 二重圧縮防止（条件 6）で body・Content-Encoding は無改変。ただし
        // 条件 3・4 は満たすため Vary はこの経路でも付与される
        // （モジュール冒頭 doc の「圧縮の成否に関わらず付与」を参照）。
        assert_eq!(result.body, response.body);
        assert_eq!(result.header("content-encoding"), Some("br"));
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
    }

    #[test]
    fn pipeline_skips_non_2xx_204_and_205() {
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "x".repeat(64);

        let response =
            Response::new(404, body.clone().into_bytes()).with_content_type("text/plain");
        let result = run_pipeline(&head, &config, response.clone());
        assert_eq!(result, response);

        for status in [204, 205] {
            let response =
                Response::new(status, body.clone().into_bytes()).with_content_type("text/plain");
            let result = run_pipeline(&head, &config, response.clone());
            assert_eq!(result, response);
        }
    }

    #[test]
    fn pipeline_falls_back_when_compressed_is_larger() {
        // 極小 body（圧縮しても gzip ヘッダ分だけ大きくなる）は圧縮しない。
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::new(200, b"a".to_vec()).with_content_type("text/plain");
        let result = run_pipeline(&head, &config, response.clone());
        assert_eq!(result.body, response.body);
        assert_eq!(result.header("content-encoding"), None);
    }

    #[test]
    fn pipeline_roundtrip_matches_original_body() {
        use std::io::Read;

        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "The quick brown fox jumps over the lazy dog. ".repeat(50);
        let response =
            Response::new(200, body.clone().into_bytes()).with_content_type("application/json");
        let result = run_pipeline(&head, &config, response);
        assert_eq!(result.header("content-encoding"), Some("gzip"));

        let mut decoder = flate2::read::GzDecoder::new(result.body.as_slice());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, body);
    }

    #[test]
    fn blocking_threshold_default_is_64kib() {
        let config = CompressionConfig::builder().build();
        assert_eq!(config.blocking_threshold(), 64 * 1024);
    }

    #[test]
    fn blocking_threshold_is_configurable() {
        let config = CompressionConfig::builder().blocking_threshold(1).build();
        assert_eq!(config.blocking_threshold(), 1);
    }

    #[test]
    fn plan_compression_then_compress_body_then_attach_yields_gzip_response() {
        // コアの経路（3 関数の個別呼び出し）で、各段の結果と最終応答を確認する。
        use std::io::Read;

        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "The quick brown fox jumps over the lazy dog. ".repeat(50);
        let response =
            Response::new(200, body.clone().into_bytes()).with_content_type("application/json");

        let plan = plan_compression(&head, &config, response);
        let CompressionPlan::Compress(planned_response) = plan else {
            panic!("expected CompressionPlan::Compress");
        };
        // 判定の段では body は未圧縮のまま、Content-Encoding も付かない。
        assert_eq!(planned_response.body, body.as_bytes());
        assert_eq!(planned_response.header("content-encoding"), None);

        let compressed = compress_body(&planned_response.body);
        let result = attach_compressed(planned_response, compressed.clone());

        assert_eq!(result.status, 200);
        assert_eq!(result.header("content-type"), Some("application/json"));
        assert_eq!(result.header("content-encoding"), Some("gzip"));
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
        assert_eq!(result.body, compressed);

        let mut decoded = String::new();
        flate2::read::GzDecoder::new(result.body.as_slice())
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(decoded, body);
    }

    #[test]
    fn plan_compression_skip_variant_returns_response_unchanged() {
        // しきい値未満の body は Skip 判定になり、そのまま返される
        // （呼び出し元は圧縮本体を呼ばずに済む＝オフロード判定不要）。
        let config = CompressionConfig::builder().min_size(1024).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::new(200, b"small".to_vec()).with_content_type("text/plain");

        let plan = plan_compression(&head, &config, response.clone());
        let CompressionPlan::Skip(result) = plan else {
            panic!("expected CompressionPlan::Skip");
        };
        assert_eq!(result, response);
    }

    #[test]
    fn pipeline_preserves_pre_existing_vary_and_adds_accept_encoding() {
        // 回帰テスト: CORS 等が `finalize_response` で先に `Vary: Origin` を確定済みでも、
        // 圧縮側は `Accept-Encoding` を別 Vary 行として追加し、既存の `Origin` を失わないこと
        // （`Response::with_vary` の doc を参照）。
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "x".repeat(64);
        let response = Response::new(200, body.into_bytes())
            .with_content_type("text/plain")
            .with_header("Vary", "Origin")
            .unwrap();
        let result = run_pipeline(&head, &config, response);

        assert_eq!(result.header("content-encoding"), Some("gzip"));
        // `header()` は挿入順で最初の一致のみを返すため、既存の
        // `Vary: Origin` が保持されていることをここで確認する。
        assert_eq!(result.header("vary"), Some("Origin"));
        // gzip 圧縮済み body は UTF-8 として解釈できないため、ヘッド部分
        // （`\r\n\r\n` より前）のみ切り出して検証する。
        let text = head_text(&result.serialize(true));
        assert!(text.contains("Vary: Origin\r\n"), "text: {text}");
        assert!(text.contains("Vary: Accept-Encoding\r\n"), "text: {text}");
    }

    #[test]
    fn pipeline_does_not_duplicate_vary_when_already_present() {
        let config = CompressionConfig::builder().min_size(1).build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let body = "x".repeat(64);
        let response = Response::new(200, body.into_bytes())
            .with_content_type("text/plain")
            .with_header("Vary", "Accept-Encoding")
            .unwrap();
        let result = run_pipeline(&head, &config, response);

        let text = head_text(&result.serialize(true));
        assert_eq!(text.matches("Vary:").count(), 1, "text: {text}");
    }

    #[test]
    fn begin_streaming_compression_preserves_pre_existing_vary_and_adds_accept_encoding() {
        // 回帰テスト（ストリーミング経路側）: 既存の `Vary` を保持する。
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::empty(200)
            .with_content_type("text/event-stream")
            .with_header("Vary", "Origin")
            .unwrap();
        let (response, encoder) = begin_streaming_compression(&head, &config, response);

        assert!(encoder.is_some());
        assert_eq!(response.header("content-encoding"), Some("gzip"));
        assert_eq!(response.header("vary"), Some("Origin"));
        let text = String::from_utf8(response.serialize_streaming_head_http10()).unwrap();
        assert!(text.contains("Vary: Origin\r\n"), "text: {text}");
        assert!(text.contains("Vary: Accept-Encoding\r\n"), "text: {text}");
    }

    /// ヘッド文字列の全 `Vary` 行から小文字化済みトークン列を集める。
    /// `Response::header` は先頭行しか返さないため重複判定にはこちらを使う。
    fn vary_tokens(head_text: &str) -> Vec<String> {
        head_text
            .lines()
            .filter_map(|l| {
                let (name, value) = l.split_once(':')?;
                name.eq_ignore_ascii_case("vary").then_some(value)
            })
            .flat_map(|v| v.split(',').map(|t| t.trim().to_ascii_lowercase()))
            .collect()
    }

    fn gzip_head() -> RequestHead {
        head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n")
    }

    fn text_response() -> Response {
        Response::new(200, "x".repeat(64).into_bytes()).with_content_type("text/plain")
    }

    /// 圧縮済み通常応答の契約（200・Content-Type 保持・Content-Encoding: gzip・
    /// Content-Length が圧縮後 body 長・解凍すると元 body に一致）を確認する。
    fn assert_gzip_intact(raw: &[u8]) {
        use std::io::Read;

        let text = head_text(raw);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.contains("Content-Type: text/plain\r\n"), "{text}");
        assert!(text.contains("Content-Encoding: gzip\r\n"), "{text}");
        let body = &raw[text.len() + 4..];
        assert!(
            text.lines()
                .any(|l| l == format!("Content-Length: {}", body.len())),
            "{text}"
        );
        let mut decoded = String::new();
        flate2::read::GzDecoder::new(body)
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(decoded, "x".repeat(64));
    }

    #[test]
    fn pipeline_keeps_vary_cookie_and_adds_accept_encoding_once() {
        // イシュー #830: 既存 `Vary: Cookie` と共存し、各トークンは 1 回だけ。
        let config = CompressionConfig::builder().min_size(1).build();
        let response = text_response().with_header("Vary", "Cookie").unwrap();
        let result = run_pipeline(&gzip_head(), &config, response);
        let raw = result.serialize(true);
        assert_gzip_intact(&raw);
        let tokens = vary_tokens(&head_text(&raw));
        assert_eq!(tokens.iter().filter(|t| *t == "cookie").count(), 1);
        assert_eq!(tokens.iter().filter(|t| *t == "accept-encoding").count(), 1);
    }

    #[test]
    fn pipeline_detects_accept_encoding_in_later_vary_line() {
        // 回帰テスト: 後ろの `Vary` 行にある `Accept-Encoding` も検出し、重複付与しない。
        let config = CompressionConfig::builder().min_size(1).build();
        let response = text_response()
            .with_header("Vary", "Cookie")
            .unwrap()
            .with_header("vary", "accept-encoding")
            .unwrap();
        let result = run_pipeline(&gzip_head(), &config, response);
        let raw = result.serialize(true);
        assert_gzip_intact(&raw);
        let text = head_text(&raw);
        assert_eq!(
            text.to_ascii_lowercase().matches("vary:").count(),
            2,
            "{text}"
        );
        let tokens = vary_tokens(&text);
        assert_eq!(tokens.iter().filter(|t| *t == "accept-encoding").count(), 1);
    }

    #[test]
    fn pipeline_does_not_add_vary_when_star_present() {
        // 回帰テスト: `Vary: *` があるときは `Accept-Encoding` を足さない。
        let config = CompressionConfig::builder().min_size(1).build();
        let response = text_response().with_header("Vary", "*").unwrap();
        let result = run_pipeline(&gzip_head(), &config, response);
        let raw = result.serialize(true);
        assert_gzip_intact(&raw);
        let text = head_text(&raw);
        assert_eq!(text.matches("Vary:").count(), 1, "{text}");
        assert!(!text.contains("Vary: Accept-Encoding"), "{text}");
    }

    #[test]
    fn begin_streaming_compression_keeps_vary_cookie_and_adds_accept_encoding_once() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let response = Response::empty(200)
            .with_content_type("text/event-stream")
            .with_header("Vary", "Cookie")
            .unwrap();
        let (response, encoder) = begin_streaming_compression(&gzip_head(), &config, response);
        assert!(encoder.is_some());
        let text = String::from_utf8(response.serialize_streaming_head_http10()).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(
            text.contains("Content-Type: text/event-stream\r\n"),
            "{text}"
        );
        assert!(text.contains("Content-Encoding: gzip\r\n"), "{text}");
        let tokens = vary_tokens(&text);
        assert_eq!(tokens.iter().filter(|t| *t == "cookie").count(), 1);
        assert_eq!(tokens.iter().filter(|t| *t == "accept-encoding").count(), 1);
    }

    #[test]
    fn streaming_gzip_encoder_roundtrip_multi_chunk() {
        use std::io::Read;

        let mut encoder = StreamingGzipEncoder::new();
        let chunks = ["hello, ", "streaming ", "gzip ", "world"];
        let mut framed = Vec::new();
        for chunk in chunks {
            framed.extend(encoder.encode_chunk(chunk.as_bytes()).unwrap());
        }
        framed.extend(encoder.finish().unwrap());

        let mut decoder = flate2::read::GzDecoder::new(framed.as_slice());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, chunks.concat());
    }

    #[test]
    fn streaming_gzip_encoder_each_chunk_output_independently_decodable() {
        // sync flush（Z_SYNC_FLUSH 相当）の検証: 各 encode_chunk 呼び出しまでの
        // 累積出力（trailer 未送出）を都度 decode すると、そこまでに書き込んだ
        // 平文全体が復元できる（途中経過のバイト列が deflate の flush point で
        // 完結しており、次チャンクを待たずに decode 可能）。
        use std::io::Read;

        let mut encoder = StreamingGzipEncoder::new();
        let mut accumulated_compressed = Vec::new();
        let mut accumulated_plain = String::new();
        for chunk in ["first-chunk-", "second-chunk"] {
            accumulated_compressed.extend(encoder.encode_chunk(chunk.as_bytes()).unwrap());
            accumulated_plain.push_str(chunk);

            let mut decoder = flate2::read::GzDecoder::new(accumulated_compressed.as_slice());
            let mut decoded = String::new();
            // trailer（CRC32・長さ）未送出のため `read_to_string` は
            // `UnexpectedEof` になりうるが、エラー到達までに読めたバイト列は
            // ここまでに書き込んだ平文全体と一致するはずである。
            let _ = decoder.read_to_string(&mut decoded);
            assert_eq!(decoded, accumulated_plain);
        }
    }

    #[test]
    fn streaming_gzip_encoder_empty_chunk_produces_no_output() {
        let mut encoder = StreamingGzipEncoder::new();
        assert_eq!(encoder.encode_chunk(b"").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn streaming_gzip_encoder_finish_without_chunks_is_valid_empty_gzip() {
        use std::io::Read;

        let encoder = StreamingGzipEncoder::new();
        let framed = encoder.finish().unwrap();
        let mut decoder = flate2::read::GzDecoder::new(framed.as_slice());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, "");
    }

    #[test]
    fn begin_streaming_compression_disabled_by_default() {
        let config = CompressionConfig::builder().build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::empty(200).with_content_type("text/event-stream");
        let (result, encoder) = begin_streaming_compression(&head, &config, response.clone());
        assert_eq!(result, response);
        assert!(encoder.is_none());
    }

    #[test]
    fn begin_streaming_compression_enabled_adds_headers_and_encoder() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::empty(200).with_content_type("text/event-stream");
        let (result, encoder) = begin_streaming_compression(&head, &config, response);
        assert_eq!(result.header("content-encoding"), Some("gzip"));
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
        assert!(encoder.is_some());
    }

    #[test]
    fn begin_streaming_compression_skips_without_accept_encoding() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = Response::empty(200).with_content_type("text/event-stream");
        let (result, encoder) = begin_streaming_compression(&head, &config, response);
        assert_eq!(result.header("content-encoding"), None);
        // Content-Type 一致は満たすため Vary は付与される。
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
        assert!(encoder.is_none());
    }

    #[test]
    fn begin_streaming_compression_skips_non_matching_content_type() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::empty(200).with_content_type("image/png");
        let (result, encoder) = begin_streaming_compression(&head, &config, response);
        assert_eq!(result.header("content-encoding"), None);
        assert_eq!(result.header("vary"), None);
        assert!(encoder.is_none());
    }

    #[test]
    fn begin_streaming_compression_skips_statuses_without_content() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        for status in [204, 205, 304] {
            let response = Response::empty(status).with_content_type("text/event-stream");
            let (result, encoder) = begin_streaming_compression(&head, &config, response.clone());
            assert_eq!(result, response, "{status}");
            assert!(encoder.is_none(), "{status}");
        }
    }

    #[test]
    fn begin_streaming_compression_skips_already_encoded() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: gzip\r\n\r\n");
        let response = Response::empty(200)
            .with_content_type("text/event-stream")
            .with_header("Content-Encoding", "br")
            .unwrap();
        let (result, encoder) = begin_streaming_compression(&head, &config, response.clone());
        assert_eq!(result.header("content-encoding"), Some("br"));
        assert_eq!(result.header("vary"), Some("Accept-Encoding"));
        assert!(encoder.is_none());
    }

    /// 最小サイズ 1 の設定で必ず圧縮対象になる大きさの応答。
    fn plain_response(status: u16) -> Response {
        Response::new(status, "x".repeat(256).into_bytes()).with_content_type("text/plain")
    }

    /// `name` の値を全行集める（重複の検出用）。
    fn header_lines(res: &Response, name: &str) -> Vec<String> {
        head_text(&res.serialize(false))
            .lines()
            .filter_map(|l| l.split_once(": "))
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.to_string())
            .collect()
    }

    #[test]
    fn pipeline_leaves_partial_responses_uncompressed_but_declares_vary() {
        let config = CompressionConfig::builder().min_size(1).build();
        let ranged = |status| {
            plain_response(status)
                .with_header("Content-Range", "bytes 0-255/1000")
                .unwrap()
                .with_header("ETag", "\"v1\"")
                .unwrap()
        };
        for response in [plain_response(206), ranged(206), ranged(200)] {
            let result = run_pipeline(&gzip_head(), &config, response.clone());
            assert_eq!(result.body, response.body);
            assert_eq!(result.header("content-encoding"), None);
            assert_eq!(result.header("etag"), response.header("etag"));
            assert_eq!(header_lines(&result, "vary"), ["Accept-Encoding"]);
        }
    }

    #[test]
    fn partial_response_declares_vary_even_below_min_size() {
        let config = CompressionConfig::builder().build();
        let result = run_pipeline(&gzip_head(), &config, plain_response(206));
        assert_eq!(header_lines(&result, "vary"), ["Accept-Encoding"]);
        assert_eq!(result.header("content-encoding"), None);
    }

    #[test]
    fn streaming_leaves_partial_responses_uncompressed_but_declares_vary() {
        let config = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let base = |status| Response::empty(status).with_content_type("text/plain");
        let ranged = |status| {
            base(status)
                .with_header("Content-Range", "bytes 0-255/1000")
                .unwrap()
                .with_header("ETag", "\"v1\"")
                .unwrap()
        };
        for response in [base(206), ranged(206), ranged(200)] {
            let etag = response.header("etag").map(str::to_string);
            let (result, encoder) = begin_streaming_compression(&gzip_head(), &config, response);
            assert!(encoder.is_none());
            assert_eq!(result.header("content-encoding"), None);
            assert_eq!(result.header("etag"), etag.as_deref());
            assert_eq!(header_lines(&result, "vary"), ["Accept-Encoding"]);
        }
    }

    #[test]
    fn compressed_response_has_weak_etag() {
        let bulk = CompressionConfig::builder().min_size(1).build();
        let streaming = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        for (given, want) in [("\"v1\"", "W/\"v1\""), ("W/\"v1\"", "W/\"v1\"")] {
            let response = plain_response(200).with_header("etag", given).unwrap();

            let result = run_pipeline(&gzip_head(), &bulk, response.clone());
            assert_eq!(result.header("content-encoding"), Some("gzip"));
            assert_eq!(header_lines(&result, "etag"), [want]);

            let (result, encoder) = begin_streaming_compression(&gzip_head(), &streaming, response);
            assert!(encoder.is_some());
            assert_eq!(header_lines(&result, "etag"), [want]);
        }
    }

    #[test]
    fn uncompressed_response_keeps_strong_etag() {
        let bulk = CompressionConfig::builder().min_size(1).build();
        let streaming = CompressionConfig::builder()
            .compress_streaming(true)
            .build();
        let identity_head = head_from(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = plain_response(200).with_header("ETag", "\"v1\"").unwrap();

        // gzip を受理しない要求。
        let result = run_pipeline(&identity_head, &bulk, response.clone());
        assert_eq!(header_lines(&result, "etag"), ["\"v1\""]);
        let (result, encoder) =
            begin_streaming_compression(&identity_head, &streaming, response.clone());
        assert!(encoder.is_none());
        assert_eq!(header_lines(&result, "etag"), ["\"v1\""]);

        // 圧縮しても小さくならない、または圧縮結果が空のとき。
        for compressed in [Vec::new(), vec![0; 256]] {
            assert_eq!(attach_compressed(response.clone(), compressed), response);
        }
    }

    // ヘッダ追加で本文を複製せず、同じ確保のまま戻すこと（イシュー #1433）。
    #[test]
    fn try_add_header_and_vary_keep_body_allocation() {
        let res = Response::new(200, vec![7u8; 64 * 1024]);
        let (ptr, len) = (res.body.as_ptr(), res.body.len());
        let out = try_add_header(res, "X-Test", "1");
        let out = try_add_vary(out, "Accept-Encoding");
        assert_eq!(out.body.as_ptr(), ptr);
        assert_eq!(out.body.len(), len);
        assert_eq!(out.header("x-test"), Some("1"));
        assert!(out.header("vary").is_some());
    }

    // 追加に失敗したら元の応答をそのまま返すこと。
    #[test]
    fn try_add_header_and_vary_failure_return_original() {
        let res = Response::new(200, vec![7u8; 64 * 1024])
            .with_header("X-Pre", "1")
            .unwrap();
        let expected = res.clone();
        let ptr = res.body.as_ptr();
        let out = try_add_header(res, "X-Bad", "v\r\nX-Evil: 1");
        assert_eq!(out, expected);
        assert_eq!(out.body.as_ptr(), ptr);
        let out = try_add_vary(out, "A, B");
        assert_eq!(out, expected);
        assert_eq!(out.body.as_ptr(), ptr);
    }

    fn gzip_accepted(accept_encoding: &[u8]) -> bool {
        let mut buf = b"GET / HTTP/1.1\r\nHost: h\r\nAccept-Encoding: ".to_vec();
        buf.extend_from_slice(accept_encoding);
        buf.extend_from_slice(b"\r\n\r\n");
        accepts_gzip(&head_from(&buf))
    }

    #[test]
    fn matches_content_type_trims_only_sp_and_htab() {
        let config = CompressionConfig::builder().build();
        assert!(config.matches_content_type("\ttext/html ; charset=utf-8"));
        assert!(!config.matches_content_type("\u{00A0}text/html"));
        assert!(!config.matches_content_type("application/json\u{3000}; charset=utf-8"));
    }

    #[test]
    fn accepts_gzip_trims_only_sp_and_htab() {
        // coding: U+3000 / U+00A0 で囲んだ値は gzip と認めない
        assert!(gzip_accepted(b"deflate,\t gzip"));
        assert!(!gzip_accepted(b"deflate,\xE3\x80\x80gzip"));
        assert!(!gzip_accepted(b"deflate,\xC2\xA0gzip"));
        // パラメータ: U+00A0 付きは解釈不能でトークンごと無視（q=0 を受理へ反転させない）
        assert!(!gzip_accepted(b"gzip;\tq=0"));
        assert!(!gzip_accepted(b"gzip;\xC2\xA0q=0"));
        // q 値: 末尾の U+00A0 は数値として解釈できずトークンごと無視
        assert!(gzip_accepted(b"gzip;q=1\t, br"));
        assert!(!gzip_accepted(b"gzip;q=1\xC2\xA0"));
        // 解釈不能なトークンがあれば `*` で受理へ反転させない
        assert!(!gzip_accepted(b"gzip;\xC2\xA0q=0, *"));
        assert!(!gzip_accepted(b"gzip;q=0\xC2\xA0, *"));
        assert!(!gzip_accepted(b"gzip\xC2\xA0;q=0, *"));
        assert!(gzip_accepted(b"*"));
    }
}
