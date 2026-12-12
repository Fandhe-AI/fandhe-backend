//! `Date` ヘッダ値（IMF-fixdate、RFC 9110 5.6.7）の整形。
//!
//! 本モジュールは sans-IO の純関数だけを持ち、時計には触れない。現在時刻の取得と
//! キャッシュは呼び出し側（`crates/core`）の責務で、直列化には
//! [`Response::serialize_into_with_date`](crate::response::Response::serialize_into_with_date)
//! 等へ [`HttpDate`] を渡す。固定長 29 バイトのスタック値のためヒープ確保は発生しない。

use core::fmt;

/// IMF-fixdate（例: `Sun, 06 Nov 1994 08:49:37 GMT`）で整形済みの `Date` ヘッダ値。
///
/// 長さは常に 29 バイトの ASCII。ヘッダ値は本型の整形関数からのみ作られるため、
/// 任意文字列（CR/LF 等）が入り込む経路は存在しない。
///
/// ```
/// use fandhe_backend_http::date::HttpDate;
///
/// let date = HttpDate::from_unix_secs(784_111_777);
/// assert_eq!(date.as_str(), "Sun, 06 Nov 1994 08:49:37 GMT");
/// assert_eq!(date.as_bytes().len(), 29);
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HttpDate([u8; 29]);

/// 整形可能な最大の UNIX 秒（9999-12-31T23:59:59Z）。年を 4 桁に収めるための上限。
const MAX_SECS: u64 = 253_402_300_799;

const DAYS: [&[u8; 3]; 7] = [b"Sun", b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat"];
const MONTHS: [&[u8; 3]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

impl HttpDate {
    /// UNIX 秒（UTC）から IMF-fixdate を作る純関数。
    ///
    /// 9999-12-31T23:59:59Z を超える値は同時刻へ丸める（年が 4 桁を超えないための
    /// フェイルセーフ。実時計では到達しない）。グレゴリオ暦（うるう年の 4・100・400 年規則）
    /// で換算する。
    ///
    /// ```
    /// use fandhe_backend_http::date::HttpDate;
    ///
    /// assert_eq!(HttpDate::from_unix_secs(0).as_str(), "Thu, 01 Jan 1970 00:00:00 GMT");
    /// // 2000 年は 400 年規則でうるう年。
    /// assert_eq!(HttpDate::from_unix_secs(951_782_400).as_str(), "Tue, 29 Feb 2000 00:00:00 GMT");
    /// ```
    #[must_use]
    pub fn from_unix_secs(secs: u64) -> Self {
        let secs = secs.min(MAX_SECS);
        let days = secs / 86_400;
        let rem = secs % 86_400;
        // 1970-01-01 は木曜（Sun=0 起点で 4）。
        let weekday = ((days + 4) % 7) as usize;

        // Howard Hinnant の civil_from_days（0000-03-01 起点へずらして換算）。
        let z = days + 719_468;
        let era = z / 146_097;
        let doe = z % 146_097;
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + u64::from(month <= 2);

        let (hour, min, sec) = (rem / 3_600, rem % 3_600 / 60, rem % 60);
        let mut b = *b"Sun, 00 Jan 0000 00:00:00 GMT";
        b[..3].copy_from_slice(DAYS[weekday]);
        put2(&mut b[5..7], day);
        b[8..11].copy_from_slice(MONTHS[(month - 1) as usize]);
        put2(&mut b[12..14], year / 100);
        put2(&mut b[14..16], year % 100);
        put2(&mut b[17..19], hour);
        put2(&mut b[20..22], min);
        put2(&mut b[23..25], sec);
        Self(b)
    }

    /// 整形済みの 29 バイト（ASCII）を返す。
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 29] {
        &self.0
    }

    /// 整形済みの値を `&str` で返す。
    #[must_use]
    pub fn as_str(&self) -> &str {
        // 全バイトが ASCII であることは構築経路が保証する。万一でも空文字列で閉じる。
        core::str::from_utf8(&self.0).unwrap_or("")
    }
}

/// 0..=99 を 2 桁の ASCII で書く。
fn put2(dst: &mut [u8], n: u64) {
    dst[0] = b'0' + (n / 10 % 10) as u8;
    dst[1] = b'0' + (n % 10) as u8;
}

impl fmt::Debug for HttpDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HttpDate").field(&self.as_str()).finish()
    }
}

impl fmt::Display for HttpDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(secs: u64) -> String {
        HttpDate::from_unix_secs(secs).as_str().to_owned()
    }

    #[test]
    fn epoch_and_rfc_example() {
        assert_eq!(fmt(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(fmt(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
    }

    #[test]
    fn leap_day_and_century_rules() {
        // 2024-02-29（4 年規則）
        assert_eq!(fmt(1_709_164_800), "Thu, 29 Feb 2024 00:00:00 GMT");
        // 2000 年（400 年規則: うるう年）
        assert_eq!(fmt(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
        assert_eq!(fmt(951_868_800), "Wed, 01 Mar 2000 00:00:00 GMT");
        // 2100 年（100 年規則: 平年）。2100-02-28 の翌日は 03-01。
        assert_eq!(fmt(4_107_456_000), "Sun, 28 Feb 2100 00:00:00 GMT");
        assert_eq!(fmt(4_107_542_400), "Mon, 01 Mar 2100 00:00:00 GMT");
    }

    #[test]
    fn second_month_and_year_boundaries() {
        assert_eq!(fmt(86_399), "Thu, 01 Jan 1970 23:59:59 GMT");
        assert_eq!(fmt(86_400), "Fri, 02 Jan 1970 00:00:00 GMT");
        // 月末 → 月初
        assert_eq!(fmt(1_706_745_599), "Wed, 31 Jan 2024 23:59:59 GMT");
        assert_eq!(fmt(1_706_745_600), "Thu, 01 Feb 2024 00:00:00 GMT");
        // 年末 → 年始
        assert_eq!(fmt(1_735_689_599), "Tue, 31 Dec 2024 23:59:59 GMT");
        assert_eq!(fmt(1_735_689_600), "Wed, 01 Jan 2025 00:00:00 GMT");
    }

    #[test]
    fn clamps_to_year_9999() {
        assert_eq!(fmt(MAX_SECS), "Fri, 31 Dec 9999 23:59:59 GMT");
        assert_eq!(fmt(u64::MAX), fmt(MAX_SECS));
    }

    #[test]
    fn always_29_ascii_bytes() {
        for secs in [0, 1, 951_782_400, 1_800_000_000, MAX_SECS] {
            let d = HttpDate::from_unix_secs(secs);
            assert!(d.as_bytes().iter().all(u8::is_ascii));
            assert_eq!(d.to_string().len(), 29);
        }
    }
}
