//! 応答の `Date` ヘッダ値（RFC 9110 6.6.1）の供給。
//!
//! `crates/http` は sans-IO で時計に触れないため、現在時刻の取得とキャッシュはここが担う。
//! ワーカスレッドごとの thread-local に「秒」と「整形済みの 29 バイト」を持ち、応答ごとに
//! `SystemTime::now()` の秒を比べて、変わったときだけ整形し直す（Mutex・Atomic・バックグラウンド
//! タスクを使わず、ヒープ確保もしない）。

use std::cell::Cell;
use std::time::{SystemTime, UNIX_EPOCH};

use fandhe_backend_http::date::HttpDate;

thread_local! {
    static CACHE: Cell<Option<(u64, HttpDate)>> = const { Cell::new(None) };
}

/// 現在時刻の `Date` 値を返す。秒が前回から変わっていなければキャッシュを再利用する。
///
/// 2xx・3xx・4xx は必須（MUST）、5xx は任意だが経路を分けず、コアが送る応答すべてに付ける。
/// システム時計が UNIX エポックより前を指す場合は 0 秒として扱う。
pub(crate) fn current() -> HttpDate {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    CACHE.with(|cache| lookup(cache, secs).0)
}

/// `secs` に対応する値を返す。第 2 要素はキャッシュを整形し直したか。
fn lookup(cache: &Cell<Option<(u64, HttpDate)>>, secs: u64) -> (HttpDate, bool) {
    if let Some((cached_secs, date)) = cache.get()
        && cached_secs == secs
    {
        return (date, false);
    }
    let date = HttpDate::from_unix_secs(secs);
    cache.set(Some((secs, date)));
    (date, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reformats_only_when_the_second_changes() {
        let cache = Cell::new(None);
        let (first, refreshed) = lookup(&cache, 784_111_777);
        assert!(refreshed);
        assert_eq!(first.as_str(), "Sun, 06 Nov 1994 08:49:37 GMT");

        let (same, refreshed) = lookup(&cache, 784_111_777);
        assert!(!refreshed);
        assert_eq!(same, first);

        let (next, refreshed) = lookup(&cache, 784_111_778);
        assert!(refreshed);
        assert_eq!(next.as_str(), "Sun, 06 Nov 1994 08:49:38 GMT");
    }

    #[test]
    fn current_returns_well_formed_date() {
        let date = current();
        assert_eq!(date.as_bytes().len(), 29);
        assert!(date.as_str().ends_with(" GMT"));
    }
}
