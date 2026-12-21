//! `Host` の値の構文検査（RFC 9112 3.2、RFC 3986 3.2.2・3.2.3）。[`crate::request`] が使う。

/// `value` が `uri-host [ ":" port ]` の形なら `true`。1 回の走査で済み、メモリを確保しない。
///
/// - 空の値・空のポート: 文法どおり受け付ける。ポートは数字であることだけを見て、範囲は見ない
/// - `[` `]`: 中身が IPv6 アドレス（ゾーン ID なし）か IPvFuture のときだけ受け付ける
/// - 名前: アンダースコアも使える。非 ASCII は受け付けない
pub(crate) fn is_valid_host(value: &[u8]) -> bool {
    let rest = if let Some(literal) = value.strip_prefix(b"[") {
        match literal.iter().position(|&b| b == b']') {
            Some(end) if is_ip_literal(&literal[..end]) => &literal[end + 1..],
            _ => return false,
        }
    } else {
        skip_reg_name(value)
    };
    match rest {
        [] => true,
        [b':', port @ ..] => port.iter().all(u8::is_ascii_digit),
        _ => false,
    }
}

/// 先頭の `reg-name = *( unreserved / pct-encoded / sub-delims )` を除いた残りを返す
/// （IPv4 アドレスも `reg-name` の形に含まれる）。
fn skip_reg_name(value: &[u8]) -> &[u8] {
    let mut rest = value;
    loop {
        rest = match rest {
            [b, tail @ ..] if is_name_char(*b) => tail,
            [b'%', hi, lo, tail @ ..] if hi.is_ascii_hexdigit() && lo.is_ascii_hexdigit() => tail,
            _ => return rest,
        };
    }
}

/// `[` と `]` の間（`IPv6address / IPvFuture`）。
fn is_ip_literal(inner: &[u8]) -> bool {
    if let [b'v' | b'V', future @ ..] = inner {
        let Some(dot) = future.iter().position(|&b| b == b'.') else {
            return false;
        };
        let (version, address) = (&future[..dot], &future[dot + 1..]);
        return !version.is_empty()
            && version.iter().all(u8::is_ascii_hexdigit)
            && !address.is_empty()
            && address.iter().all(|&b| b == b':' || is_name_char(b));
    }
    std::str::from_utf8(inner).is_ok_and(|s| s.parse::<std::net::Ipv6Addr>().is_ok())
}

/// `unreserved / sub-delims` の表（const 評価）。英数字と次の記号。
static NAME_CHAR_TABLE: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = (i as u8).is_ascii_alphanumeric();
        i += 1;
    }
    let symbols = b"-._~!$&'()*+,;=";
    let mut j = 0;
    while j < symbols.len() {
        table[symbols[j] as usize] = true;
        j += 1;
    }
    table
};

fn is_name_char(b: u8) -> bool {
    NAME_CHAR_TABLE[b as usize]
}

#[cfg(test)]
mod tests {
    use super::is_name_char;

    /// 表は RFC 3986 の `unreserved / sub-delims` と、256 通りすべてで一致する。
    #[test]
    fn name_char_table_is_unreserved_and_sub_delims() {
        for b in 0..=u8::MAX {
            let expected = b.is_ascii_alphanumeric()
                || matches!(b, b'-' | b'.' | b'_' | b'~')
                || matches!(
                    b,
                    b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'='
                );
            assert_eq!(is_name_char(b), expected, "{b:#04x}");
        }
    }
}
