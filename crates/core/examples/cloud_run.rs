//! Cloud Run で動かす最小構成の example（イシュー #967）。
//!
//! `examples/graceful_shutdown.rs` との違いは Cloud Run の実行契約に合わせた
//! 次の 5 点のみ。
//!
//! - 待ち受けポートを環境変数 `PORT` から読む（未設定時は 8080。Cloud Run は常に設定する）。
//!   `1..=65535` の整数として解釈できない値（非 UTF-8・`0` を含む）は起動を失敗させる
//!   （fail-closed、別ポートへ黙って切り替えない。`0` は OS 任せの割り当てになるため拒否）
//! - 全インターフェース（`0.0.0.0`）で待ち受ける
//! - 停止の合図は SIGTERM（Unix。SIGINT も受ける。Windows は Ctrl-C のみ）
//! - 猶予は 8 秒。Cloud Run は SIGTERM の 10 秒後に SIGKILL を送るため、
//!   接続処理に使う猶予（`Server::shutdown_grace_period`）と、猶予超過後の診断通知待ち
//!   （最大 200 ms）・出力完了待ち（`FLUSH_WAIT`、最大 500 ms）の合計を 10 秒未満に
//!   収める（プロセス全体の停止予算。診断待機中に SIGKILL を受けないようにする）
//!
//! - 診断シンクは既定の `StderrDiagnostics` を使わず非ブロッキングのシンクを登録する。
//!   既定シンクは猶予超過時の強制クローズ後に同期 `eprintln!` するため、stderr が
//!   詰まるとプロセス終了が止まり SIGKILL に至りうる。ここでは有界チャネルへ
//!   `try_send`（満杯なら破棄）し、別スレッドが出力する。終了前に出力完了を
//!   `FLUSH_WAIT`（500 ms）を上限に待ち、猶予超過の診断が失われにくいようにする
//!
//! 安全性の注意: `0.0.0.0` での待ち受けは Cloud Run の前段プロキシ（TLS 終端を担う）の
//! 背後で動かす前提である。手元で動かすと同じネットワークの他の機器から到達できるため、
//! ローカル確認は `127.0.0.1` 経由の curl に留め、信頼できないネットワークでは動かさない。
//!
//! 動作確認手順:
//! ```text
//! $ bash <<'SH'
//! cargo build --example cloud_run -p fandhe-backend-core || exit 1
//! log=$(mktemp)
//! PORT=8081 target/debug/examples/cloud_run 2>"$log" &
//! server_pid=$!
//! trap 'kill -KILL %1 2>/dev/null; exec 3>&-; rm -f "$log"' EXIT
//! ok=
//! for _ in $(seq 50); do
//!   kill -0 "$server_pid" 2>/dev/null || break
//!   body=$(curl -sf --max-time 1 http://127.0.0.1:8081/ 2>/dev/null) && case $body in *"cloud_run example"*) ok=1; break;; esac
//!   sleep 0.1
//! done
//! if [ -z "$ok" ]; then
//!   kill -KILL %1 2>/dev/null; wait "$server_pid" 2>/dev/null
//!   echo "起動確認に失敗（子が停止、または応答が example のものではない）"; cat "$log"; exit 1
//! fi
//! exec 3<>/dev/tcp/127.0.0.1/8081 || { echo "保持用の接続に失敗"; exit 1; }
//! printf 'GET / HTTP/1.1\r\nHost: x\r\n' >&3
//! sleep 1
//! now() { t=$(perl -MTime::HiRes=clock_gettime,CLOCK_MONOTONIC -e 'printf "%.3f", clock_gettime(CLOCK_MONOTONIC)' 2>/dev/null) && [ -n "$t" ] && printf '%s' "$t"; }
//! t0=$(now) || { echo "単調時計を取得できない（perl の Time::HiRes が必要）"; exit 1; }
//! kill -TERM %1
//! while kill -0 "$server_pid" 2>/dev/null; do
//!   tn=$(now) || { echo "単調時計を取得できない"; exit 1; }
//!   awk -v a="$t0" -v b="$tn" 'BEGIN { exit !(b - a >= 10) }' && { kill -KILL %1 2>/dev/null; break; }
//!   sleep 0.1
//! done
//! wait "$server_pid"; code=$?
//! el=$(now) || { echo "単調時計を取得できない"; exit 1; }
//! echo "終了コード=$code 経過=$(awk -v a="$t0" -v b="$el" 'BEGIN { printf "%.2f", b - a }')秒"
//! if [ "$code" -eq 0 ] && awk -v a="$t0" -v b="$el" 'BEGIN { exit !(b - a < 10) }' && grep -q '猶予期間' "$log"; then echo 検証成功; else echo 検証失敗; cat "$log"; exit 1; fi
//! SH
//! $ PORT=abc target/debug/examples/cloud_run
//! ```
//!
//! 起動確認の curl は 200 を返す。最後の `PORT=abc` は起動に失敗する。
//! 終了コードは 0 が成功で、137 は SIGTERM から 10 秒以内に止まらず SIGKILL された場合
//! （Cloud Run と同じく SIGTERM の 10 秒後に SIGKILL する）。手順は 1 本のスクリプトで、
//! `bash <<'SH'` から `SH` までを貼り付ける（先頭の `$` はプロンプトなので除く）。
//!
//! - 起動確認は、子プロセスが生存し、かつ応答本文が example 自身のもの
//!   （`cloud_run example`）であることで判定する。固定ポート 8081 を別のサーバーが使って
//!   いると example は bind に失敗して終了するため、起動確認は通らない。
//! - シグナルはシェル自身のジョブ指定（`%1`、最初に起動した子）で送る。bash は終了した子を
//!   回収して PID を解放するため、`kill "$pid"` では PID の再利用で別プロセスへ送りうるが、
//!   ジョブ指定は bash のジョブ表を参照するので別プロセスには届かない。子は必ず最初の
//!   バックグラウンドジョブとして起動する。
//! - 生存判定と終了コードの取得は、起動直後に保存した `server_pid=$!` を使う。`jobs` の出力は
//!   コマンド置換内の非対話 bash（macOS の bash 3.2 を含む）で空になりうるため使わない。
//!   生存判定は `kill -0 "$server_pid"`（bash は終了した子を回収するため、終了後は失敗する）、
//!   終了コードは `wait "$server_pid"` で取る（非対話では `wait %1` が `no such job` で
//!   127 になりうる）。
//! - 時刻取得は毎回終了ステータスと出力を確認し、取得できなければ（`perl` や `Time::HiRes` が
//!   無い等）SIGTERM 送信前なら送らず、以降なら即座に、異常終了する（空の時刻が 0 秒扱いになり
//!   10 秒の打ち切りが働かないのを防ぐ）。
//! - 10 秒の期限は SIGTERM 送信直前に `perl` の `Time::HiRes`（`clock_gettime(CLOCK_MONOTONIC)`、
//!   ミリ秒精度の単調時計。時刻の補正で期限判定が狂わない。`perl` は macOS・主要 Linux に
//!   標準で入っている）で起点を取り、都度の差で判定する。`sleep 0.1` の回数には依存しない。
//!   差が 10 秒に達しても生きていれば子へ SIGKILL する。終了コード 0 でも、終了確認時点の
//!   経過が 10 秒未満でなければ失敗とし、停止予算の超過を成功にしない。
//! - 未完了リクエストの接続は `nc` やパイプラインを使わず、bash 自身の `/dev/tcp`（fd 3）で
//!   保持する。保持用の別プロセスが存在しないため、サーバー異常停止時に残るプロセスはない。
//!   スクリプトを抜けるときは `trap` が、未回収の子（起動確認失敗時など）を `%1` で止め、
//!   fd 3 を閉じ、ログファイルを削除する。
//!
//! SIGTERM の前に未完了のリクエスト（ヘッダ途中）の接続を保持し、猶予超過の強制
//! クローズ経路（約 8 秒後）まで含めて 10 秒以内に終了することを確認する。成功条件は終了
//! コード 0 かつ stderr のログに猶予超過の診断（「猶予期間」）が出ていること（接続できない場合は
//! 手順を中止し、強制クローズ経路を通らず診断が出なければ失敗になる。`/dev/tcp` を持つ bash が必要）。
//! 対話 zsh は行末の `#` をコメントとして扱わないため、手順内にコメントを書かない。

use std::io::{self, Write};
use std::net::SocketAddr;
use std::time::Duration;

use fandhe_backend_core::Server;
use fandhe_backend_core::diagnostics::{DiagnosticEvent, Diagnostics};
use fandhe_backend_http::response::Response;
use fandhe_backend_routes::Router;

/// Cloud Run が SIGTERM から SIGKILL までに与える猶予は 10 秒。それを超えない
/// よう 8 秒とする（仕様変更への追随はこの定数と doc の 1 箇所で行う）。
const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);

/// `PORT` 未設定時にローカル実行で使う待ち受けポート。
const DEFAULT_PORT: u16 = 8080;

/// 診断キューの容量。猶予超過の診断は高々数件（accept 失敗等の連発に備えて
/// 余裕を持たせた 64）で、満杯時は破棄するため stderr 詰まり時もメモリは有界。
const DIAG_QUEUE_CAPACITY: usize = 64;

/// 終了前に診断の出力完了を待つ上限。SIGKILL（SIGTERM の 10 秒後）に対し
/// `SHUTDOWN_GRACE` + 診断通知待ち（最大 200 ms）+ この値が収まる長さにする。stderr が詰まっても超過しない。
const FLUSH_WAIT: Duration = Duration::from_millis(500);

/// 診断スレッドへ送るメッセージ。
enum Msg {
    /// 出力する 1 行。
    Line(String),
    /// これより前の行の出力完了を通知してほしい合図。
    Flush(std::sync::mpsc::SyncSender<()>),
}

/// 診断を有界チャネルへ `try_send` し、別スレッドで stderr へ出す非ブロッキングシンク。
///
/// `report` は待たない（満杯・受信側不在なら破棄）ため、stderr が詰まっても
/// 強制クローズ後のプロセス終了を妨げない。出力スレッドは main 終了で破棄されるため、main が終了前に `flush_diagnostics` で有界に待つ。
struct NonBlockingDiagnostics {
    tx: std::sync::mpsc::SyncSender<Msg>,
}

impl NonBlockingDiagnostics {
    fn spawn() -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Msg>(DIAG_QUEUE_CAPACITY);
        std::thread::spawn(move || {
            for msg in rx {
                match msg {
                    Msg::Line(line) => {
                        // 書き込み失敗（stderr 閉鎖等）で panic させず、その行だけ破棄する
                        let _ = writeln!(std::io::stderr(), "{line}");
                    }
                    Msg::Flush(ack) => {
                        let _ = ack.try_send(());
                    }
                }
            }
        });
        Self { tx }
    }

    /// 送信側のハンドルを複製する（終了前の flush 用）。
    fn handle(&self) -> std::sync::mpsc::SyncSender<Msg> {
        self.tx.clone()
    }
}

/// 診断スレッドが先行する行を出し終えるのを `FLUSH_WAIT` を上限に待つ。
/// キュー満杯・スレッド不在・stderr 詰まりのいずれでも上限で諦めて戻る。
fn flush_diagnostics(tx: &std::sync::mpsc::SyncSender<Msg>) {
    let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
    if tx.try_send(Msg::Flush(ack_tx)).is_ok() {
        let _ = ack_rx.recv_timeout(FLUSH_WAIT);
    }
}

impl Diagnostics for NonBlockingDiagnostics {
    fn report(&self, event: &DiagnosticEvent<'_>) {
        let _ = self.tx.try_send(Msg::Line(event.to_string()));
    }
}

/// `PORT` 環境変数の値から待ち受けアドレス（`0.0.0.0:<port>`）を作る。
///
/// 未設定（`NotPresent`）なら既定ポート。非 UTF-8・空文字・非数字・`0`・範囲外は
/// すべて `InvalidInput` で拒否する（`0` は OS が別の空きポートを割り当てるため不可）。
fn listen_addr(port_env: Result<String, std::env::VarError>) -> io::Result<SocketAddr> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "PORT は 1〜65535 の整数（UTF-8）で指定してください",
        )
    };
    let port = match port_env {
        Err(std::env::VarError::NotPresent) => DEFAULT_PORT,
        Err(std::env::VarError::NotUnicode(_)) => return Err(invalid()),
        Ok(raw) => match raw.parse::<u16>() {
            Ok(0) | Err(_) => return Err(invalid()),
            Ok(p) => p,
        },
    };
    Ok(SocketAddr::from(([0, 0, 0, 0], port)))
}

/// 停止シグナルを待つ Future を返す。登録失敗は `io::Error` で返す。
///
/// 登録は待ち受け開始（`bind`）より前に済ませる。起動済みと見なした相手からの
/// SIGTERM が既定動作でプロセスを即死させる競合を避けるため。
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        // ここで同期ログを出すと stdout 詰まりで drain 開始が遅れうるため、即完了する
        tokio::select! {
            _ = term.recv() => {},
            _ = int.recv() => {},
        }
    })
}

/// Windows には SIGTERM がないため Ctrl-C のみに縮退する。
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl std::future::Future<Output = ()>> {
    let mut ctrl_c = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        ctrl_c.recv().await;
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let addr = listen_addr(std::env::var("PORT"))?;
    let shutdown = shutdown_signal()?;

    let router = Router::new().route("GET", "/", |_head, _body| {
        Response::new(200, b"fandhe-backend: cloud_run example\n".to_vec())
    });
    let sink = NonBlockingDiagnostics::spawn();
    let flush_tx = sink.handle();
    let server = Server::new()
        .handler(router)
        .shutdown_grace_period(SHUTDOWN_GRACE)
        .diagnostics(sink);
    let bound = server.bind(addr).await?;

    // 標準出力が滞留すると同期 println! が停止処理とプロセス終了を塞ぎ、
    // Cloud Run の SIGKILL まで待たされうるため、ログは出さない。
    let result = bound.run_until(shutdown).await;
    // 猶予超過の診断は try_send までしか待たれないため、出力完了を有界で待つ
    flush_diagnostics(&flush_tx);
    result
}
