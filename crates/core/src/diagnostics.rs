//! ライブラリ内部の実行時診断を差し替え可能にするシンク。[`Diagnostics`] を
//! [`crate::server::Server::diagnostics`] で登録する（設計: `docs/design/diagnostics-sink.md`）。
//!
//! # 契約
//!
//! [`Diagnostics::report`] は同期 API で、accept ループ・rebind の drain タスク・接続タスク
//! （WebSocket の専用タスクを含む。`NonFinalResponseStatus`・`StreamingPayloadMismatch`・
//! `RequestCheckTimedOut`・`RequestCheckPanicked` のみ）上で呼ばれる。
//! 利用者が登録するシンクは、ブロッキング I/O を行わず（必要なら非同期チャネルへ送り、I/O は
//! 別タスクで行う）、panic しない（`panic = "abort"` では [`std::panic::catch_unwind`] で捕捉できない）。
//!
//! ## 既定シンクは上記の非ブロッキング契約の対象外（意図的な例外）
//!
//! [`StderrDiagnostics`] は従来の出力との互換を優先し、同期 `eprintln!` を使う。
//! [`DiagnosticEvent`] は正しい実装では低頻度のエラー・シャットダウン経路でしか起きない。ただし
//! `NonFinalResponseStatus` は、ハンドラ等が誤って 200〜999 以外を返す間、その応答ごとに起きる。
//! `StreamingPayloadMismatch` は、ストリーミングルートの登録を誤っている間、そのルートへの要求ごとに起きる。
//! `RequestCheckTimedOut`・`RequestCheckPanicked` は、検査が故障している間、要求ごとに起きうる。
//!
//! - 前提: stderr が端末・ファイル、または受信側が生きているパイプであること
//! - 影響: stderr が詰まると `AcceptFailed` は accept 再試行、`TcpNodelayFailed` は該当接続が
//!   遅延する。grace 超過 2 種は強制クローズ確定後に通知するため完了は妨げられないが、
//!   通知は届かないことがある（`ShutdownGraceExceeded` は通知を最大 200ms しか待たない）。
//!   `NonFinalResponseStatus`・`StreamingPayloadMismatch`・`RequestCheckTimedOut`・
//!   `RequestCheckPanicked` は接続タスク上で通知するため、該当接続と、同じ worker スレッドの他の接続が遅延する
//! - 緩和策: 許容できなければ有界チャネルへ `try_send` する非ブロッキングシンクを登録する
//!
//! [`DiagnosticEvent`] の [`Display`][fmt::Display] 本文には接頭辞を含めない（付けるのは既定シンクのみ）。

use std::fmt;
use std::io;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

/// ライブラリ内部の実行時診断（accept 失敗・grace 超過強制クローズ等）を
/// 受け取るシンク。
///
/// [`crate::server::Server::diagnostics`] で登録する。未登録時の既定は
/// [`StderrDiagnostics`]（現行の `eprintln!` 出力と完全互換）。
///
/// # 契約（モジュール doc も参照）
///
/// - `report` はブロッキング I/O を行ってはならない（accept ループ・rebind
///   drain タスク・接続タスク上で同期的に呼ばれるため）。**対象は利用者が登録するシンクで、
///   既定シンク [`StderrDiagnostics`] は意図的に対象外**（モジュール doc「既定シンクは上記の
///   非ブロッキング契約の対象外」節を参照）
/// - `report` は panic してはならない（コア側は `catch_unwind` で境界を
///   守るが、フェイルクローズの保証にはしない）
///
/// # Examples
///
/// クロージャで登録し、有界チャネルへ非ブロッキングに転送する。`report` 内で
/// 同期 I/O を直接行う例は上記契約に反するため使わない（実際の I/O は受信側の
/// 別スレッド/タスクへ委ねる）:
/// ```
/// use fandhe_backend_core::{Diagnostics, DiagnosticEvent};
/// use fandhe_backend_core::server::Server;
/// use std::sync::mpsc;
///
/// // 実運用では `_rx` を別スレッド/タスクで受信し、そこで初めて実際の
/// // I/O（ログ出力・`tracing::warn!` への転送等）を行う。
/// let (tx, _rx) = mpsc::sync_channel::<String>(1024);
/// let server = Server::new().diagnostics(move |event: &DiagnosticEvent<'_>| {
///     // `try_send` は満杯時に待機せず即座に失敗を返す（非ブロッキング）。
///     // 診断イベントは低頻度だが、取りこぼしを許容する前提で扱う。
///     let _ = tx.try_send(event.to_string());
/// });
/// let _ = server;
/// ```
///
/// 出力を抑止したい場合は no-op クロージャを登録する:
///
/// ```
/// use fandhe_backend_core::DiagnosticEvent;
/// use fandhe_backend_core::server::Server;
///
/// let server = Server::new().diagnostics(|_event: &DiagnosticEvent<'_>| {});
/// let _ = server;
/// ```
pub trait Diagnostics: Send + Sync + 'static {
    /// 1 件の診断イベントを受け取る。契約はトレイト doc を参照。
    fn report(&self, event: &DiagnosticEvent<'_>);
}

/// [`Diagnostics::report`] が受け取る診断イベント。
///
/// 基本の 8 種は接続の受け入れ・処理・停止（`crates/core/src/server.rs`・`workers.rs`・
/// `request_check.rs` など）が出す。
/// `unstable-per-core` の 3 種は acceptor（`PerCoreServer::run_until`）が出す。
/// 将来イベントを追加しても breaking change にしないため `#[non_exhaustive]`
/// とする。
///
/// # 機密情報の非混入（`.claude/rules/security.md`）
///
/// 運搬する値は [`io::Error`]・[`Duration`]・応答ステータスの数値・検査の静的な識別名と、`unstable-per-core` の
/// ワーカ ID・ワーカ数とその根拠（`WorkerCount`）に限る。peer address・リクエスト内容・ヘッダ等は含めない
/// （現在も将来も含めない方針）。
#[derive(Debug)]
#[non_exhaustive]
pub enum DiagnosticEvent<'a> {
    /// `listener.accept()` が失敗した（`BoundServer::run_until` の主 accept
    /// ループ）。バックオフ後に再試行する。
    AcceptFailed {
        /// accept が返したエラー。
        error: &'a io::Error,
    },
    /// accept 直後のソケットへの TCP_NODELAY 設定が失敗した
    /// （`configure_accepted_stream`）。フェイルオープンで接続は継続する。
    TcpNodelayFailed {
        /// `configure_stream` が返したエラー。
        error: &'a io::Error,
    },
    /// 最終 graceful shutdown（`BoundServer::run_until`）で in-flight 完了待ちが
    /// `grace` を超過し、残存接続を強制クローズする。
    ShutdownGraceExceeded {
        /// `Server::shutdown_grace_period` で設定された猶予期間。
        grace: Duration,
    },
    /// rebind（`RebindHandle::rebind`）による旧世代接続の drain が `grace` を
    /// 超過し、残存接続を強制クローズする。
    RebindDrainGraceExceeded {
        /// `Server::shutdown_grace_period` で設定された猶予期間。
        grace: Duration,
    },
    /// 最終応答に使えないステータス（200〜999 以外）が返されたため、空の 500 に変えて送る。
    ///
    /// ハンドラ・`Interceptor`・`RequestGate` 等の実装の誤りを示す。変えた応答ごとに 1 件、
    /// 送信の前に通知する。WebSocket の受理判定の拒否応答だけは、送信を終えた後に通知する
    /// （送信に失敗しても通知する）。
    NonFinalResponseStatus {
        /// 変える前のステータス。
        status: u16,
    },
    /// `Router` のストリーミングルートのハンドラが [`crate::StreamingResponse`] 以外の型を返したため、
    /// 応答を空の 500 にする。
    ///
    /// 低水準 API `Router::route_streaming_erased` / `route_param_streaming_erased` へ別の型を
    /// 返すハンドラを登録した誤りを示す（`RouterStreamingExt` で登録したルートでは起きない）。
    /// 該当ルートへの要求ごとに 1 件、接続タスク上で応答の送信前に通知する。path・ヘッダ・返した型は
    /// 運ばない。`Router` を包む独自のハンドラが [`crate::Handler::respond`]
    /// を内側へ委譲しないときは通知されない（応答は同じく 500）。
    StreamingPayloadMismatch,
    /// [`crate::AsyncRequestCheck`] がコアの上限までに終わらなかったため、drop して空の 503 で拒否する。
    ///
    /// 検査自身が返した 503 では起きない。1 回の時間切れにつき 1 件、接続タスク上で応答の送信前に通知する。
    /// 上限の長さ（通常は接続の残り生存期間）は要求ごとに変わるため運ばない。
    RequestCheckTimedOut {
        /// 終わらなかった検査の [`name`][crate::AsyncRequestCheck::name]。
        name: &'static str,
    },
    /// [`crate::AsyncRequestCheck`] が panic したため、要求を通さず、応答なしで接続を閉じる。
    ///
    /// 1 回の panic につき 1 件、接続タスク上で接続を閉じる前に通知する。panic のメッセージは要求の内容を
    /// 含みうるため運ばない。`panic = "abort"` のビルドでは通知されない。
    RequestCheckPanicked {
        /// panic した検査の [`name`][crate::AsyncRequestCheck::name]。
        name: &'static str,
    },
    /// `unstable-per-core` の起動時に決まったワーカ数とその根拠（`PerCoreServer::run_until`）。
    ///
    /// 運搬するのは数値だけで、cgroup のパス・peer 等は含めない。
    #[cfg(feature = "unstable-per-core")]
    PerCoreWorkersResolved {
        /// 決定したワーカ数と根拠。
        count: &'a crate::per_core::WorkerCount,
    },
    /// `unstable-per-core` でワーカが停止した（panic・異常終了）。残りのワーカも止めて
    /// `run_until` は `Err` を返す（fail-fast、再起動・縮退はしない）。
    ///
    /// 運搬するのはワーカ ID だけ。
    #[cfg(feature = "unstable-per-core")]
    PerCoreWorkerStopped {
        /// 停止したワーカの ID（スレッド名 `fandhe-per-core-w{id}` の id）。
        worker: usize,
    },
    /// `unstable-per-core` のワーカのイベントループ遅延が閾値を超えた（超えた時点で 1 回だけ
    /// 通知し、閾値を下回るまで再通知しない）。
    ///
    /// 運搬するのはワーカ ID と時間だけ。
    #[cfg(feature = "unstable-per-core")]
    PerCoreWorkerLoopLag {
        /// 遅延を検知したワーカの ID。
        worker: usize,
        /// 検知時点の遅延（heartbeat の予定からの超過）。
        lag: Duration,
        /// 超過を判定した閾値（`PerCoreConfig::loop_lag_threshold`）。
        threshold: Duration,
    },
}

impl fmt::Display for DiagnosticEvent<'_> {
    /// 現行 `eprintln!` 引数から接頭辞（`fandhe_backend_core::server: `）を
    /// 除いた本文をそのまま出力する。既定シンク [`StderrDiagnostics`] のみが
    /// この接頭辞を付け足す（モジュール doc を参照）。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiagnosticEvent::AcceptFailed { error } => {
                write!(f, "accept に失敗しました: {error}")
            }
            DiagnosticEvent::TcpNodelayFailed { error } => {
                write!(
                    f,
                    "TCP_NODELAY の設定に失敗しました（接続は継続します）: {error}"
                )
            }
            DiagnosticEvent::ShutdownGraceExceeded { grace } => {
                write!(
                    f,
                    "graceful shutdown の猶予期間（{grace:?}）を超過したため残存接続を強制クローズします"
                )
            }
            DiagnosticEvent::RebindDrainGraceExceeded { grace } => {
                write!(
                    f,
                    "rebind による旧世代接続の drain が猶予期間（{grace:?}）を超過したため強制クローズします"
                )
            }
            DiagnosticEvent::NonFinalResponseStatus { status } => {
                write!(
                    f,
                    "最終応答に使えないステータス {status} が返されたため 500 に変えました"
                )
            }
            DiagnosticEvent::StreamingPayloadMismatch => {
                write!(
                    f,
                    "ストリーミングルートのハンドラが StreamingResponse 以外の型を返したため 500 を返します"
                )
            }
            DiagnosticEvent::RequestCheckTimedOut { name } => {
                write!(
                    f,
                    "検査 {name} が上限までに終わらなかったため 503 で拒否します"
                )
            }
            DiagnosticEvent::RequestCheckPanicked { name } => {
                write!(f, "検査 {name} が panic したため応答せずに接続を閉じます")
            }
            #[cfg(feature = "unstable-per-core")]
            DiagnosticEvent::PerCoreWorkersResolved { count } => write!(f, "{count}"),
            #[cfg(feature = "unstable-per-core")]
            DiagnosticEvent::PerCoreWorkerStopped { worker } => {
                write!(
                    f,
                    "per-core ワーカ {worker} が停止したため全ワーカを停止します"
                )
            }
            #[cfg(feature = "unstable-per-core")]
            DiagnosticEvent::PerCoreWorkerLoopLag {
                worker,
                lag,
                threshold,
            } => {
                write!(
                    f,
                    "per-core ワーカ {worker} のイベントループ遅延 {lag:?} が閾値 {threshold:?} を超えました"
                )
            }
        }
    }
}

/// 既定の診断シンク。現行の `eprintln!` 出力と完全互換（文言・接頭辞・
/// 出力先が一致する）。
///
/// [`crate::server::Server::diagnostics`] を一度も呼ばない場合、`Server` は
/// 本シンクを使う。
///
/// **`report` は同期 `eprintln!` を実行し、[`Diagnostics`] trait の
/// 「ブロッキング I/O を行わない」契約の対象外**（モジュール doc「既定
/// シンクは上記の非ブロッキング契約の対象外」節に前提・影響・緩和策を記載）。
/// stderr の詰まりが許容できない環境では、独自シンク（有界チャネル +
/// 別タスクでの書き込み等）を [`crate::server::Server::diagnostics`] で
/// 登録すること。
///
/// # Examples
///
/// ```
/// use fandhe_backend_core::StderrDiagnostics;
/// use fandhe_backend_core::server::Server;
///
/// let server = Server::new().diagnostics(StderrDiagnostics);
/// let _ = server;
/// ```
#[derive(Debug, Default, Clone, Copy)]
pub struct StderrDiagnostics;

impl StderrDiagnostics {
    /// 実際に stderr へ書き出す行を組み立てる（接頭辞付き）。単体テストで
    /// 現行文言との一致を検証しやすいよう整形処理のみを切り出している。
    fn format_line(event: &DiagnosticEvent<'_>) -> String {
        format!("fandhe_backend_core::server: {event}")
    }
}

impl Diagnostics for StderrDiagnostics {
    fn report(&self, event: &DiagnosticEvent<'_>) {
        eprintln!("{}", Self::format_line(event));
    }
}

// クロージャをそのまま `Diagnostics` として登録できるようにする便利 impl。
// `Server::new().diagnostics(|_event: &DiagnosticEvent<'_>| {})` で出力を
// 抑止できる（利用者は独自 struct を書かずに済む）。引数の型注釈は必須
// （`|_| {}` のみでは HRTB が絡み型推論に失敗しコンパイルが通らない）。
impl<F> Diagnostics for F
where
    F: Fn(&DiagnosticEvent<'_>) + Send + Sync + 'static,
{
    fn report(&self, event: &DiagnosticEvent<'_>) {
        self(event);
    }
}

/// `sink.report(event)` を panic 境界の内側で呼ぶ非公開ヘルパ。
///
/// 利用者が登録した [`Diagnostics`] 実装が panic しても、accept ループ
/// （`BoundServer::run_until`）や rebind の背景 drain タスク
/// （`spawn_generation_drain`）へ伝播させない（`.claude/rules/coding-rust.md`
/// 「panic はライブラリ境界を越えさせない」）。`panic = "abort"` ビルドでは
/// `catch_unwind` が捕捉できないため、この保護は `unwind` パニック戦略限定の
/// 多層防御であり、[`Diagnostics::report`] の「panic しない」契約を代替
/// しない。
pub(crate) fn emit(sink: &dyn Diagnostics, event: DiagnosticEvent<'_>) {
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| sink.report(&event)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn accept_failed_display_matches_legacy_wording() {
        let err = io::Error::other("boom");
        let event = DiagnosticEvent::AcceptFailed { error: &err };
        assert_eq!(event.to_string(), "accept に失敗しました: boom");
    }

    #[test]
    fn tcp_nodelay_failed_display_matches_legacy_wording() {
        let err = io::Error::other("nodelay boom");
        let event = DiagnosticEvent::TcpNodelayFailed { error: &err };
        assert_eq!(
            event.to_string(),
            "TCP_NODELAY の設定に失敗しました（接続は継続します）: nodelay boom"
        );
    }

    #[test]
    fn shutdown_grace_exceeded_display_matches_legacy_wording() {
        let event = DiagnosticEvent::ShutdownGraceExceeded {
            grace: Duration::from_millis(100),
        };
        assert_eq!(
            event.to_string(),
            "graceful shutdown の猶予期間（100ms）を超過したため残存接続を強制クローズします"
        );
    }

    #[test]
    fn rebind_drain_grace_exceeded_display_matches_legacy_wording() {
        let event = DiagnosticEvent::RebindDrainGraceExceeded {
            grace: Duration::from_millis(250),
        };
        assert_eq!(
            event.to_string(),
            "rebind による旧世代接続の drain が猶予期間（250ms）を超過したため強制クローズします"
        );
    }

    #[test]
    fn non_final_response_status_display_carries_only_the_status() {
        let event = DiagnosticEvent::NonFinalResponseStatus { status: 101 };
        assert_eq!(
            event.to_string(),
            "最終応答に使えないステータス 101 が返されたため 500 に変えました"
        );
    }

    #[test]
    fn streaming_payload_mismatch_display_carries_no_request_data() {
        let event = DiagnosticEvent::StreamingPayloadMismatch;
        assert_eq!(
            event.to_string(),
            "ストリーミングルートのハンドラが StreamingResponse 以外の型を返したため 500 を返します"
        );
        assert_eq!(
            StderrDiagnostics::format_line(&event),
            "fandhe_backend_core::server: ストリーミングルートのハンドラが StreamingResponse 以外の型を返したため 500 を返します"
        );
    }

    /// `..` を使わない分解で、運ぶ値が `&'static str` の識別名だけであることも型で確かめる。
    #[test]
    fn request_check_events_carry_only_the_static_name() {
        fn name_of(event: &DiagnosticEvent<'_>) -> Option<&'static str> {
            match event {
                DiagnosticEvent::RequestCheckTimedOut { name }
                | DiagnosticEvent::RequestCheckPanicked { name } => Some(*name),
                _ => None,
            }
        }
        let timed_out = DiagnosticEvent::RequestCheckTimedOut { name: "revocation" };
        assert_eq!(name_of(&timed_out), Some("revocation"));
        assert_eq!(
            timed_out.to_string(),
            "検査 revocation が上限までに終わらなかったため 503 で拒否します"
        );
        let panicked = DiagnosticEvent::RequestCheckPanicked { name: "revocation" };
        assert_eq!(name_of(&panicked), Some("revocation"));
        assert_eq!(
            panicked.to_string(),
            "検査 revocation が panic したため応答せずに接続を閉じます"
        );
    }

    #[cfg(feature = "unstable-per-core")]
    #[test]
    fn per_core_worker_events_display_carry_only_numbers() {
        let stopped = DiagnosticEvent::PerCoreWorkerStopped { worker: 3 };
        assert_eq!(
            stopped.to_string(),
            "per-core ワーカ 3 が停止したため全ワーカを停止します"
        );
        let lag = DiagnosticEvent::PerCoreWorkerLoopLag {
            worker: 1,
            lag: Duration::from_millis(400),
            threshold: Duration::from_millis(100),
        };
        assert_eq!(
            lag.to_string(),
            "per-core ワーカ 1 のイベントループ遅延 400ms が閾値 100ms を超えました"
        );
        assert!(
            StderrDiagnostics::format_line(&stopped).starts_with("fandhe_backend_core::server: ")
        );
    }

    #[test]
    fn stderr_diagnostics_format_line_has_fixed_prefix() {
        let event = DiagnosticEvent::ShutdownGraceExceeded {
            grace: Duration::from_secs(1),
        };
        assert_eq!(
            StderrDiagnostics::format_line(&event),
            "fandhe_backend_core::server: graceful shutdown の猶予期間（1s）を超過したため残存接続を強制クローズします"
        );
    }

    #[test]
    fn closure_sink_receives_events() {
        let received: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let received_for_closure = Arc::clone(&received);
        let sink: Box<dyn Diagnostics> = Box::new(move |event: &DiagnosticEvent<'_>| {
            received_for_closure.lock().unwrap().push(event.to_string());
        });

        let err = io::Error::other("x");
        emit(&*sink, DiagnosticEvent::AcceptFailed { error: &err });

        assert_eq!(received.lock().unwrap().len(), 1);
        assert_eq!(received.lock().unwrap()[0], "accept に失敗しました: x");
    }

    #[test]
    fn emit_does_not_propagate_panicking_sink() {
        struct PanicSink;
        impl Diagnostics for PanicSink {
            fn report(&self, _event: &DiagnosticEvent<'_>) {
                panic!("sink panicked");
            }
        }

        let err = io::Error::other("y");
        // panic がここまで伝播しなければ成功（`catch_unwind` が境界を守っている）。
        emit(&PanicSink, DiagnosticEvent::AcceptFailed { error: &err });
    }
}
