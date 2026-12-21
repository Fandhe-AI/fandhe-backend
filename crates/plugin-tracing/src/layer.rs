//! サンプリング判定と event 記録本体（TASK-10.1・TASK-10.2 / #57）。
//!
//! [`TracingLayer`] はコア側の `Middleware` アダプタ（`crates/core/src/server.rs`
//! の `TracingMiddleware`、`tracing` feature 限定）から `on_response_with_status`
//! フック内で呼ばれる。`Middleware` の各フックは同期 API のままであり
//! （`crates/core/src/extension.rs`）、trait を跨いでリクエスト毎の状態を運ぶ経路が
//! ないため、判定・記録は `on_response_with_status` の 1 点に集約する（`on_request` 側での
//! 独立判定は同一リクエストの記録が対にならないため採らない。計画書 3.1 節）。

use std::time::Duration;

use fandhe_backend_http::request::RequestHead;

use crate::config::TracingConfig;
use crate::sampler::Sampler;

/// ログに出すパスの表示形。制御文字（C1 と U+0085 を含む）・U+2028・U+2029・双方向の書式文字
/// （U+202A〜U+202E・U+2066〜U+2069）・`\` を `\u{..}` に置き換える。
///
/// `\` も置き換えるので、出力中の `\` は必ずエスケープの始まりになり、元のパスを一意に復元できる。
/// それ以外（日本語などの文字・`%` 表記）は変えない。出力先へ直接書き、文字列を組み立てない。
struct EscapedPath<'a>(&'a str);

impl std::fmt::Display for EscapedPath<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let needs_escape = |c: char| {
            c.is_control()
                || matches!(
                    c,
                    '\\' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        };
        let mut written = 0;
        for (start, matched) in self.0.match_indices(needs_escape) {
            f.write_str(&self.0[written..start])?;
            write!(f, "{}", matched.escape_unicode())?;
            written = start + matched.len();
        }
        f.write_str(&self.0[written..])
    }
}

/// [`TracingConfig`] と [`Sampler`] を束ね、コアの `Middleware` アダプタへ委譲先を
/// 提供する。
///
/// `tracing` クレートのマクロ呼び出し自体は、`tracing-subscriber` に登録された
/// レイヤが `tracing-appender::non_blocking` の writer を使う限り非同期・
/// バッファ済みになる（AGENTS.md「規約: ミドルウェア非同期 I/O 必須化」）。本型
/// 自体は writer の選択に関与せず、[`crate::init::init_tracing`] が初期化した
/// グローバルサブスクライバに記録を委ねるだけであり、`Send + Sync` を満たす
/// （コアが `Box<dyn Middleware>` として複数接続タスク間で共有するための要件）。
#[derive(Debug)]
pub struct TracingLayer {
    sampler: Sampler,
    /// 記録対象から除外するパスの集合（`TracingConfig::exclude_paths` を
    /// そのまま保持、TASK-10.3 / #58）。件数は数件程度を想定するため
    /// `Vec<String>` のまま線形走査で照合する（`record_response` の doc を
    /// 参照）。
    exclude_paths: Vec<String>,
}

impl TracingLayer {
    /// `config.sample_interval` に従うサンプラーと `config.exclude_paths` を
    /// 持つレイヤーを作る。
    #[must_use]
    pub fn new(config: &TracingConfig) -> Self {
        Self {
            sampler: Sampler::new(config.sample_interval),
            exclude_paths: config.exclude_paths.clone(),
        }
    }

    /// レスポンス送出後にコアの `Middleware::on_response_with_status` から呼ばれる記録エントリポイント。
    ///
    /// `status` にはクライアントへ実際に送出したステータスコードを渡す。値は検証せず、
    /// 数値フィールドとしてそのまま記録する。
    ///
    /// 応答時の 1 イベントに集約し、span は作らない（subscriber コールバック数を減らすため）。
    /// サンプリング対象外（[`Sampler::should_sample`] が `false`）なら即座に返り、`tracing`
    /// マクロ呼び出し自体を避けて有効化コストをサンプリング間隔に応じて按分する。
    ///
    /// 記録するのは method・path・status・elapsed_ms の 4 フィールドだけで、ヘッダ値・ボディ・
    /// クエリ文字列は一切記録しない（`.claude/rules/security.md` のログインジェクション・PII 観点）。
    /// method は RFC 9110 の tchar だけ、path は ASCII の制御文字を含まないことをパーサが検証済み。
    /// path に残りうる C1 制御文字（U+0085 を含む）・U+2028・U+2029・双方向の書式文字
    /// （U+202A〜U+202E・U+2066〜U+2069）・`\` は、記録時に `\u{85}` の形へエスケープする。
    /// 該当する文字がないパスはそのまま出力し、メモリ確保も増えない。
    ///
    /// `RequestHead::target` はクエリ文字列（`?` 以降。例: `/login?token=SECRET`）を含みうる。
    /// トークン・API キー等の機密情報が乗ることが多いため、`path` として記録する前に `?` 以降を
    /// 必ず除去する。
    ///
    /// 判定順序: ① クエリ文字列除去 → ② `exclude_paths` 完全一致照合 → ③ [`Sampler::should_sample`]。
    /// 除外照合をサンプラーより前に置くのは、高頻度パス（ヘルスチェック等）で `AtomicU64` の
    /// `fetch_add` を発生させずコストを文字列比較のみに抑え、サンプリング周期の消費による他パスの
    /// 記録密度の歪みを防ぐため。クエリ除去を照合より前に置くのは、`/health?probe=1` も除外対象に
    /// するため（[`TracingConfig::exclude_paths`] の契約）。照合にはエスケープ前のパスを使う。
    ///
    /// # Examples
    ///
    /// ```
    /// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    /// use fandhe_backend_plugin_tracing::{TracingConfig, TracingLayer};
    /// use std::time::Duration;
    ///
    /// let layer = TracingLayer::new(&TracingConfig::default());
    /// let ParseOutcome::Complete { head, .. } =
    ///     parse_request_head(b"GET /items HTTP/1.1\r\nHost: h\r\n\r\n").unwrap()
    /// else {
    ///     panic!("expected complete head");
    /// };
    /// layer.record_response(&head, 200, Duration::from_millis(3));
    /// ```
    pub fn record_response(&self, head: &RequestHead, status: u16, elapsed: Duration) {
        // クエリ文字列（機密情報を含みうる）を除いた path 部分のみを以降で使う。
        let target = head.target();
        let path = target.split_once('?').map_or(target, |(path, _query)| path);

        // 除外対象パスはサンプラーのカウンタを消費する前に即座に return する
        // （本メソッドの doc「判定順序」を参照）。
        if self.exclude_paths.iter().any(|excluded| excluded == path) {
            return;
        }

        if !self.sampler.should_sample() {
            return;
        }

        tracing::info!(
            method = %head.method(),
            path = %EscapedPath(path),
            status,
            elapsed_ms = elapsed.as_secs_f64() * 1000.0,
            "request completed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    use std::num::NonZeroU64;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tracing::subscriber::{self, Subscriber};
    use tracing_subscriber::Registry;
    use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

    fn sample_head() -> RequestHead {
        let buf = b"GET /health HTTP/1.1\r\nHost: example.com\r\n\r\n";
        match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    /// イベント発生回数だけを数えるテスト用レイヤー。
    struct CountingLayer(Arc<AtomicUsize>);

    impl<S: Subscriber> Layer<S> for CountingLayer {
        fn on_event(&self, _event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// サンプリング採択件数どおりに `tracing` イベントが記録されることを
    /// （実際のサブスクライバ経由で）検証する。`init_tracing` の非同期 writer は
    /// 使わず、テスト用の同期カウンタレイヤーで代替する（グローバル状態を汚さない
    /// ため `tracing::subscriber::with_default` でスコープを限定する）。
    #[test]
    fn record_response_emits_events_only_when_sampled() {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

        let config = TracingConfig::new(NonZeroU64::new(3).unwrap());
        let layer = TracingLayer::new(&config);
        let head = sample_head();

        subscriber::with_default(subscriber, || {
            for _ in 0..9 {
                layer.record_response(&head, 200, Duration::from_millis(1));
            }
        });

        // interval = 3 → 9 回中 3 回採択、1 採択あたりイベントちょうど 1 件
        // （TASK-10.2 / #57 で応答時 1 イベントへ統合、span は生成しない）。
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }

    /// `record_response` が発行するイベントの `path` フィールドの文字列表現を
    /// 収集するテスト用レイヤー（TASK-10.2 / #57 で span 廃止に伴い、
    /// `on_new_span` ベースから `on_event` + `Visit` ベースへ書き換え）。
    struct PathCapturingLayer(Arc<std::sync::Mutex<Vec<String>>>);

    struct PathVisitor<'a>(&'a mut Vec<String>);

    impl tracing::field::Visit for PathVisitor<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "path" {
                self.0.push(format!("{value:?}"));
            }
        }
    }

    impl<S: Subscriber> Layer<S> for PathCapturingLayer {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut paths = self.0.lock().unwrap();
            event.record(&mut PathVisitor(&mut paths));
        }
    }

    /// span 生成回数だけを数えるテスト用レイヤー（`on_new_span` フック）。
    /// TASK-10.2 / #57 で `record_response` から `info_span!` を除去した契約を
    /// 検証する（span が 1 件も生成されないことの回帰テスト）。
    struct SpanCountingLayer(Arc<AtomicUsize>);

    impl<S: Subscriber> Layer<S> for SpanCountingLayer {
        fn on_new_span(
            &self,
            _attrs: &tracing::span::Attributes<'_>,
            _id: &tracing::span::Id,
            _ctx: Context<'_, S>,
        ) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 採択 1 件あたり span は生成されずイベントちょうど 1 件のみ記録されること
    /// を検証する（TASK-10.2 / #57 の受け入れ条件: 応答時 1 イベントへの統合）。
    #[test]
    fn record_response_emits_no_span_and_exactly_one_event_per_sample() {
        let event_count = Arc::new(AtomicUsize::new(0));
        let span_count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default()
            .with(CountingLayer(Arc::clone(&event_count)))
            .with(SpanCountingLayer(Arc::clone(&span_count)));

        let config = TracingConfig::new(NonZeroU64::new(1).unwrap());
        let layer = TracingLayer::new(&config);
        let head = sample_head();

        subscriber::with_default(subscriber, || {
            layer.record_response(&head, 200, Duration::from_millis(1));
        });

        assert_eq!(event_count.load(Ordering::Relaxed), 1);
        assert_eq!(span_count.load(Ordering::Relaxed), 0);
    }

    /// 回帰テスト: クエリ文字列（機密情報を含みうる）が
    /// `path` フィールドに記録されないことを検証する。`?` 以降が確実に除去され、
    /// `lib.rs` / 本ファイルの「クエリ文字列は一切記録しない」契約が実コードで
    /// 担保されていることを保証する。
    #[test]
    fn record_response_strips_query_string_from_path() {
        let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = Registry::default().with(PathCapturingLayer(Arc::clone(&paths)));

        let config = TracingConfig::new(NonZeroU64::new(1).unwrap());
        let layer = TracingLayer::new(&config);

        let buf = b"GET /login?token=SECRET123&user=alice HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let head = match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected outcome: {other:?}"),
        };
        assert_eq!(head.target(), "/login?token=SECRET123&user=alice");

        subscriber::with_default(subscriber, || {
            layer.record_response(&head, 200, Duration::from_millis(1));
        });

        let recorded = paths.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0], "/login");
        assert!(!recorded[0].contains("token"));
        assert!(!recorded[0].contains("SECRET123"));
    }

    /// イベントのフィールドを「名前 → 型付きの値」で全件集めるテスト用レイヤー。
    /// 未知のフィールドも拾うため、フィールドが増えた場合も検出できる。
    struct FieldCapturingLayer(Arc<std::sync::Mutex<Vec<Fields>>>);

    type Fields = std::collections::BTreeMap<&'static str, FieldValue>;

    #[derive(Debug, PartialEq)]
    enum FieldValue {
        U64(u64),
        F64(f64),
        /// 上記以外（`%` / `?` 指定・文字列等）。
        Other(String),
    }

    struct FieldVisitor(Fields);

    impl tracing::field::Visit for FieldVisitor {
        fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
            self.0.insert(field.name(), FieldValue::U64(value));
        }

        fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
            self.0.insert(field.name(), FieldValue::F64(value));
        }

        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0
                .insert(field.name(), FieldValue::Other(format!("{value:?}")));
        }
    }

    impl<S: Subscriber> Layer<S> for FieldCapturingLayer {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut visitor = FieldVisitor(Fields::new());
            event.record(&mut visitor);
            self.0.lock().unwrap().push(visitor.0);
        }
    }

    /// フィールドの集合が method・path・status・elapsed_ms ちょうどで、status が
    /// 文字列ではなく数値として記録されることを検証する。ヘッダ・クエリを含む
    /// リクエストを使い、それらが別フィールドとしても現れないことを兼ねて確かめる。
    #[test]
    fn record_response_emits_exactly_method_path_status_elapsed() {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = Registry::default().with(FieldCapturingLayer(Arc::clone(&events)));

        let layer = TracingLayer::new(&TracingConfig::new(NonZeroU64::new(1).unwrap()));
        let head = head_for_target("/items?token=SECRET123");

        subscriber::with_default(subscriber, || {
            layer.record_response(&head, 404, Duration::from_millis(2));
        });

        // `message` はフィールドではなくイベントの固定文言（tracing が同じ経路で渡す）。
        let expected = Fields::from([
            ("message", FieldValue::Other("request completed".into())),
            ("method", FieldValue::Other("GET".into())),
            ("path", FieldValue::Other("/items".into())),
            ("status", FieldValue::U64(404)),
            ("elapsed_ms", FieldValue::F64(2.0)),
        ]);
        assert_eq!(*events.lock().unwrap(), vec![expected]);
    }

    fn head_for_target(target: &str) -> RequestHead {
        let buf = format!("GET {target} HTTP/1.1\r\nHost: example.com\r\n\r\n");
        match parse_request_head(buf.as_bytes()).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    /// TASK-10.3（#58）: `exclude_paths` に完全一致するパスは、`interval = 1`
    /// （全件採択の設定）であっても span/event を一切記録しないことを検証する。
    #[test]
    fn record_response_skips_excluded_path() {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

        let config = TracingConfig::new(NonZeroU64::new(1).unwrap()).exclude_path("/health");
        let layer = TracingLayer::new(&config);
        let head = head_for_target("/health");

        subscriber::with_default(subscriber, || {
            for _ in 0..5 {
                layer.record_response(&head, 200, Duration::from_millis(1));
            }
        });

        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    /// クエリ文字列付き（`/health?probe=1`）でも、クエリ除去後のパスで完全一致
    /// すれば除外されることを検証する（除外照合はクエリ除去後に行う契約）。
    #[test]
    fn record_response_skips_excluded_path_with_query_string() {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

        let config = TracingConfig::new(NonZeroU64::new(1).unwrap()).exclude_path("/health");
        let layer = TracingLayer::new(&config);
        let head = head_for_target("/health?probe=1");

        subscriber::with_default(subscriber, || {
            layer.record_response(&head, 200, Duration::from_millis(1));
        });

        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    /// TASK-10.3（#58）: 除外パスへのリクエストはサンプラーのカウンタを消費
    /// しないため、非除外パスのサンプリング採択周期が乱れないことを検証する。
    /// interval = 2 で「除外・非除外」を交互に 10 回流すと、除外照合が
    /// カウンタより前にあるため非除外側（5 回）は 2 回に 1 回、すなわち
    /// 2 回採択される（除外側が消費していれば周期がずれて別の結果になる）。
    #[test]
    fn record_response_excluded_path_does_not_consume_sampler_counter() {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

        let config = TracingConfig::new(NonZeroU64::new(2).unwrap()).exclude_path("/health");
        let layer = TracingLayer::new(&config);
        let excluded_head = head_for_target("/health");
        let tracked_head = head_for_target("/");

        subscriber::with_default(subscriber, || {
            for _ in 0..5 {
                layer.record_response(&excluded_head, 200, Duration::from_millis(1));
                layer.record_response(&tracked_head, 200, Duration::from_millis(1));
            }
        });

        // "/" 呼び出しは Sampler のカウンタで n = 0,1,2,3,4 の順に進み、
        // `n % 2 == 0` を満たす n = 0,2,4 の 3 回が採択される
        // （`Sampler::should_sample` の doc を参照）。1 採択あたり応答時 1 イベント
        // （TASK-10.2 / #57 で span+2 イベントから統合）で合計 3。除外側
        // （"/health"）がカウンタを消費していれば "/" のカウンタ進行が変わり、
        // この値は一致しない。
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }

    /// 既定（`exclude_paths` 空）では従来どおり全パスがサンプリング対象になる
    /// ことを検証する（TASK-10.1 の既存挙動に対する後方互換の回帰テスト）。
    #[test]
    fn record_response_with_empty_exclude_list_samples_normally() {
        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = Registry::default().with(CountingLayer(Arc::clone(&count)));

        let config = TracingConfig::new(NonZeroU64::new(1).unwrap());
        assert!(config.exclude_paths.is_empty());
        let layer = TracingLayer::new(&config);
        let head = head_for_target("/health");

        subscriber::with_default(subscriber, || {
            layer.record_response(&head, 200, Duration::from_millis(1));
        });

        // exclude_paths が空なので、`/health` であっても通常どおり記録される
        // （応答時 1 イベント、TASK-10.2 / #57 で span+2 イベントから統合）。
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    fn recorded_path(target: &str) -> String {
        let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = Registry::default().with(PathCapturingLayer(Arc::clone(&paths)));
        let layer = TracingLayer::new(&TracingConfig::new(NonZeroU64::new(1).unwrap()));
        subscriber::with_default(subscriber, || {
            layer.record_response(&head_for_target(target), 200, Duration::from_millis(1));
        });
        let mut recorded = paths.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        recorded.remove(0)
    }

    #[test]
    fn record_response_escapes_special_chars_in_path() {
        for c in [
            '\u{80}', '\u{85}', '\u{9b}', '\u{9f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202b}',
            '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
            '\\',
        ] {
            let escaped = c.escape_unicode().to_string();
            assert_eq!(
                recorded_path(&format!("/項目{c}{c}b?q=1")),
                format!("/項目{escaped}{escaped}b")
            );
        }
        assert_eq!(recorded_path("/a\\b"), "/a\\u{5c}b");
    }

    #[test]
    fn record_response_escaped_path_is_unambiguous() {
        let literal = recorded_path("/a\\u{85}");
        let real = recorded_path("/a\u{85}");
        assert_eq!(literal, "/a\\u{5c}u{85}");
        assert_eq!(real, "/a\\u{85}");
        assert_ne!(literal, real);
    }

    #[test]
    fn record_response_keeps_other_chars_in_path() {
        for path in [
            "/",
            "/items/1",
            "/abcXYZ0189",
            "/商品/一覧",
            "/caf\u{e9}/\u{1f600}",
            "/%C2%85/%E2%80%AE",
            // エスケープの範囲のすぐ外側。
            "/\u{a0}\u{2027}\u{202f}\u{2065}\u{206a}[]",
        ] {
            assert_eq!(recorded_path(path), path);
        }
    }
}
