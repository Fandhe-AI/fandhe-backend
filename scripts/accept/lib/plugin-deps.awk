# Cargo.toml の依存の表（dev・build・target 別・`[dependencies.名前]` を含む）から、プラグインを指す行を出す。
#
# - 使い方: awk -f plugin-deps.awk Cargo.toml
# - 出力: 「行番号: 内容」。改名（`package = "…"`）と `path` も行の中身で見つかる
# - コメントは見ない。文字列の中の `#` はコメントとみなさない

function strip_comment(s,    i, ch, quote) {
    quote = ""
    for (i = 1; i <= length(s); i++) {
        ch = substr(s, i, 1)
        if (quote != "") {
            if (ch == "\\" && quote == "\"") i++
            else if (ch == quote) quote = ""
        } else if (ch == "\"" || ch == "'") quote = ch
        else if (ch == "#") return substr(s, 1, i - 1)
    }
    return s
}

{ line = strip_comment($0) }

line ~ /^[ \t]*\[/ { in_deps = (line ~ /dependencies/) }

in_deps && line ~ /plugin/ { print FNR ": " line }
