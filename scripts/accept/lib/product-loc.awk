# 製品コードの行数をファイルごとに数える（空行・`//` の行・試験と fuzz 専用の項目を除く）。
#
# - 使い方: awk -f product-loc.awk pass=1 <files> pass=2 <files>（同じファイルを 2 回渡す）
# - 出力: ファイルごとに「パス<TAB>製品<TAB>試験<TAB>空行とコメント」
# - 前提: rustfmt 整形済み。項目の終わりは字下げと行末の `;` `,` `}` で判定する
# - 除く形: `#[cfg(test)]`・`#[cfg(all(test, …))]`・`#[cfg(fuzzing)]`・`#[cfg(any(test, fuzzing))]`。
#   `mod 名前;` に付いていればファイルごと除く。ほかの形は製品として数える
# - エラー: 項目の終わりを決められなければ終了コード 1

function fail_item() {
    printf "%s:%d: 試験用の項目の終わりを判定できない\n", item_file, item_line > "/dev/stderr"
    failed = 1
    exit 1
}

function indent_of(s) {
    match(s, /^ */)
    return RLENGTH
}

# 行末のコメントは、文字列中の `//` と区別できないため、除く前と後の両方で調べる。
function terminated(s,    t) {
    t = s
    sub(/[ \t]+\/\/.*$/, "", t)
    return s ~ /[;,}][ \t]*$/ || t ~ /[;,}][ \t]*$/
}

# 試験専用の `mod 名前;` が指すファイルとディレクトリを記録する。
function mark_test_module(s,    dir, base, name) {
    if (s !~ /^ *(pub(\([a-z]+\))? +)?mod +[A-Za-z0-9_]+;/) return
    name = s
    sub(/^ *(pub(\([a-z]+\))? +)?mod +/, "", name)
    sub(/;.*$/, "", name)
    dir = FILENAME
    sub(/[^\/]*$/, "", dir)
    base = substr(FILENAME, length(dir) + 1)
    sub(/\.rs$/, "", base)
    if (base != "lib" && base != "main" && base != "mod") dir = dir base "/"
    test_module[dir name] = 1
}

function is_test_file(path,    m) {
    for (m in test_module)
        if (path == m ".rs" || index(path, m "/") == 1) return 1
    return 0
}

FNR == 1 {
    if (state != "") fail_item()
    whole = (pass == 2 && is_test_file(FILENAME))
    if (pass == 2) { files[++nfiles] = FILENAME; product[nfiles] = tests[nfiles] = other[nfiles] = 0 }
}

/^[ \t]*$/ || /^[ \t]*\/\// { if (pass == 2) other[nfiles]++; next }

whole { tests[nfiles]++; next }

state == "" && /^ *#\[cfg\((test|fuzzing|all\(test, .*\)|any\(test, fuzzing\))\)\]$/ {
    state = "attr"
    base_indent = indent_of($0)
    item_file = FILENAME
    item_line = FNR
    if (pass == 2) tests[nfiles]++
    next
}

state == "" { if (pass == 2) product[nfiles]++; next }

{ if (pass == 2) tests[nfiles]++ }

# 1 つの項目に重ねた属性（複数行を含む）を読み飛ばす。
state == "attr" && /^ *#\[/ { if ($0 !~ /\][ \t]*$/) state = "attr_open"; next }
state == "attr_open" { if ($0 ~ /\][ \t]*$/) state = "attr"; next }

indent_of($0) < base_indent { fail_item() }

state == "attr" {
    if (pass == 1) mark_test_module($0)
    if (terminated($0)) { state = ""; next }
    header = ($0 ~ /^ *(pub(\([a-z]+\))? +)?((async|const|unsafe) +)*(fn|impl|struct|enum|trait|mod)[^A-Za-z0-9_]/)
    # 括弧で開く項目と関数などは、同じ字下げの行で終わる。それ以外は最初の区切りで終わりとみなす（多く数える側）。
    state = (header || $0 ~ /[{(<[][ \t]*$/) ? "block" : "expr"
    next
}

# 字下げの無い文字列の続きを終わりと誤らないよう、閉じ括弧かメソッド呼び出しで始まる行に限る。
state == "block" { if (indent_of($0) == base_indent && $0 ~ /^ *[]})>.]/ && terminated($0)) state = ""; next }
state == "expr" { if (terminated($0)) state = "" }

END {
    if (failed) exit 1
    if (state != "") fail_item()
    for (i = 1; i <= nfiles; i++)
        printf "%s\t%d\t%d\t%d\n", files[i], product[i], tests[i], other[i]
}
