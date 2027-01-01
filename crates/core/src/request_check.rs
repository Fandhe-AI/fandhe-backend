//! 要求を通すかを `await` して決める検査点 [`AsyncRequestCheck`]。
//!
//! 全ての [`RequestGate`][crate::RequestGate] が許可した後、
//! [`UpgradeHandler::matches`][crate::UpgradeHandler::matches] の前に走るため、HTTP の要求と
//! WebSocket のアップグレードの両方に同じ検査が掛かる。共有の DB への問い合わせなど、要求ごとの I/O が
//! 要る認可に使う。ヘッダだけで決まる判定は同期の `RequestGate` に置く。
//! feature は不要で、登録しなければ future を確保しない。
//!
//! # 契約
//!
//! - 判定できないとき（問い合わせの失敗・時間切れ・必要な値の欠落）は拒否を返す（フェイルクローズ）
//! - future の中でブロッキング I/O を行わない（同じワーカーのほかの接続が止まる）
//! - コアの上限への到達と panic は、検査の [`name`][AsyncRequestCheck::name] を付けて [`Diagnostics`] へ報告される
//! - 時間切れ・切断・停止・プリフライト・panic の扱いと理由: `docs/design/async-request-check.md`

use std::future::{Future, poll_fn};
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::{Pin, pin};
use std::task::Poll;

use fandhe_backend_http::preflight::CorsPreflight;
use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;
use tokio::time::{Instant, timeout_at};

use crate::diagnostics::{DiagnosticEvent, Diagnostics, emit};
use crate::extension::{GateContext, GateOutcome, RequestExtensions};

/// [`AsyncRequestCheck::check`] が返す future。検査自身と要求を借りられる。
pub type RequestCheckFuture<'a> = Pin<Box<dyn Future<Output = GateOutcome> + Send + 'a>>;

/// 検査 1 回分の入力。要求のヘッドを読み、ハンドラへ渡す値を足す。
///
/// ヘッド自体は書き換えられず、先に入った値の削除や差し替えもできない。
pub struct RequestCheckContext<'a> {
    head: &'a mut RequestHead,
    gate: GateContext,
}

impl<'a> RequestCheckContext<'a> {
    /// 入力を組み立てる。コアが呼ぶほか、検査の単体テストで使う。
    #[must_use]
    pub fn new(head: &'a mut RequestHead, gate: GateContext) -> Self {
        Self { head, gate }
    }

    /// 要求のヘッド。`head().extensions()` から、同期のゲートと先に走った検査が入れた値を読める。
    #[must_use]
    pub fn head(&self) -> &RequestHead {
        self.head
    }

    /// 接続元のアドレス。`None` の意味は [`GateContext`] と同じで、判定に使うなら拒否する。
    #[must_use]
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.gate.peer_addr()
    }

    /// 後の検査・`Handler`・アップグレード後の処理が読む値を足す。拒否した要求の値は捨てられる。
    ///
    /// # Errors
    ///
    /// 同じ型の値が既にあれば、上書きせず `Err(value)` を返す。呼び出し側は要求を拒否すること。
    pub fn insert<T: Send + Sync + 'static>(&mut self, value: T) -> Result<(), T> {
        self.head.extensions_mut().insert(value)
    }

    /// 認証のゲートが CORS のプリフライトとして免除した要求か。
    ///
    /// `true` の要求は認証されておらず、検証済みの値を持たない。許可しても、届く先は
    /// [`Handler::handle_exempt_preflight`][crate::Handler::handle_exempt_preflight] だけになる。
    #[must_use]
    pub fn is_exempt_preflight(&self) -> bool {
        self.head.extensions().contains::<CorsPreflight>()
    }
}

/// 要求を通すかを `await` して決める拡張点。[`Server::async_check`][crate::Server::async_check] で登録する。
///
/// - 前提: 全ての `RequestGate` が許可した要求にだけ呼ばれる。登録順に 1 つずつ走り、最初の拒否で止まる
/// - 時間: コアの上限（通常は接続の残り生存期間）は長い。問い合わせには実装側で短い時間切れを付ける。
///   コアの上限に達したら 503 で拒否し、[`DiagnosticEvent::RequestCheckTimedOut`] を報告する
/// - 取り消し: 相手が切断しても走り続けるが、停止の猶予の超過などでは途中で drop される
/// - panic: 要求を通さず、応答なしで接続を閉じ、[`DiagnosticEvent::RequestCheckPanicked`] を報告する
///
/// # Examples
///
/// 取り消し済みのトークンを共有の保管先へ問い合わせ、許した操作の一覧をハンドラへ渡す。
///
/// ```
/// use fandhe_backend_core::{
///     AsyncRequestCheck, GateContext, GateOutcome, RequestCheckContext, RequestCheckFuture,
/// };
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use std::time::Duration;
///
/// /// 同期のゲートが検証して入れた値。
/// struct TokenId(String);
/// /// 検査がハンドラへ渡す値。
/// struct AllowedActions(Vec<String>);
///
/// /// 共有の保管先への問い合わせ（実際は DB のクライアント）。取り消し済みなら `None`。
/// async fn lookup(token: &str) -> std::io::Result<Option<Vec<String>>> {
///     Ok((token != "revoked").then(|| vec!["read".to_string()]))
/// }
///
/// struct RevocationCheck;
///
/// impl AsyncRequestCheck for RevocationCheck {
///     fn name(&self) -> &'static str {
///         "revocation"
///     }
///
///     fn check<'a>(&'a self, mut ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a> {
///         Box::pin(async move {
///             // 免除されたプリフライトは検証済みの値を持たない。ここで分けないと CORS が通らない。
///             if ctx.is_exempt_preflight() {
///                 return GateOutcome::Allow;
///             }
///             let Some(token) = ctx.head().extensions().get::<TokenId>() else {
///                 return GateOutcome::reject(401, Vec::new());
///             };
///             let found = tokio::time::timeout(Duration::from_secs(2), lookup(&token.0)).await;
///             match found {
///                 Ok(Ok(Some(actions))) => match ctx.insert(AllowedActions(actions)) {
///                     Ok(()) => GateOutcome::Allow,
///                     Err(_) => GateOutcome::reject(500, Vec::new()),
///                 },
///                 Ok(Ok(None)) => GateOutcome::reject(401, Vec::new()),
///                 // 問い合わせの失敗・時間切れ: 判定できないので通さない。
///                 Ok(Err(_)) | Err(_) => GateOutcome::reject(503, Vec::new()),
///             }
///         })
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let raw = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { mut head, .. } = parse_request_head(raw).unwrap() else { unreachable!() };
/// head.extensions_mut().insert(TokenId("t1".to_string())).ok().unwrap();
/// let ctx = RequestCheckContext::new(&mut head, GateContext::new(None));
/// assert_eq!(RevocationCheck.check(ctx).await, GateOutcome::Allow);
/// assert_eq!(head.extensions().get::<AllowedActions>().unwrap().0, ["read"]);
/// # }
/// ```
pub trait AsyncRequestCheck: Send + Sync {
    /// 診断・ログ表示用の静的識別名。要求の内容を含めない。時間切れと panic の報告にも載る。
    fn name(&self) -> &'static str;

    /// 要求を許可するか拒否するかを決める。拒否の応答の扱いは [`GateOutcome::Reject`] と同じ。
    fn check<'a>(&'a self, ctx: RequestCheckContext<'a>) -> RequestCheckFuture<'a>;
}

/// 登録順に検査を走らせ、最初の拒否の応答を返す。全て許可なら `None`。
///
/// - `deadline`: 検査全体の期限。達したら走っている検査を drop し、503 で拒否して `keep_alive` を偽にする
/// - panic したら、報告してから元の payload で巻き戻しを再開する（許可へは合流しない）
/// - 時間切れと panic は、走っていた検査の名前で `diagnostics` へ 1 件報告する
/// - 期限は、接続で使い回すタイマーと `before_timer` ではなく `timeout_at` で待つ。利用者の検査は tokio の協調予算を
///   使い切り続けうる。その間は素の `Sleep` が鳴らず、予算切れを扱う `timeout_at` だけが打ち切れる
/// - 拒否したら `head` の値を空に戻す（拒否した要求の値は、応答後の観測フックにも見せない）
pub(crate) async fn first_rejection(
    checks: &[Box<dyn AsyncRequestCheck>],
    head: &mut RequestHead,
    gate: GateContext,
    deadline: Instant,
    keep_alive: &mut bool,
    diagnostics: &dyn Diagnostics,
) -> Option<Response> {
    let mut current = 0;
    let outcome = {
        let running = async {
            for (index, check) in checks.iter().enumerate() {
                current = index;
                let ctx = RequestCheckContext::new(&mut *head, gate);
                if let GateOutcome::Reject { response } = check.check(ctx).await {
                    return Some(response);
                }
            }
            None
        };
        // 期限で drop する検査の `Drop` の panic も捕まえるため、`timeout_at` ごと 1 つの future にする。
        let mut running = pin!(async { timeout_at(deadline, running).await });
        // `AssertUnwindSafe`: 捕まえた後は `current` しか読まず、必ず巻き戻しを再開するため、
        // 途中で止まった状態を通常の処理から見ることはない。
        poll_fn(
            |cx| match catch_unwind(AssertUnwindSafe(|| running.as_mut().poll(cx))) {
                Ok(poll) => poll.map(Ok),
                Err(payload) => Poll::Ready(Err(payload)),
            },
        )
        .await
    };
    let response = match outcome {
        Ok(Ok(outcome)) => outcome?,
        Ok(Err(_)) => {
            let name = checks[current].name();
            emit(diagnostics, DiagnosticEvent::RequestCheckTimedOut { name });
            *keep_alive = false;
            Response::empty(503)
        }
        Err(payload) => {
            let name = checks[current].name();
            emit(diagnostics, DiagnosticEvent::RequestCheckPanicked { name });
            resume_unwind(payload)
        }
    };
    *head.extensions_mut() = RequestExtensions::new();
    Some(response)
}
