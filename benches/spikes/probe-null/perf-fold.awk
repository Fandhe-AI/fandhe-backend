# perf script（-F comm,tid,period,ip,sym,srcline --inline）の出力を 1 サンプル 1 行へ畳む。
# 出力: `period<TAB>frame;frame;...`（葉が先頭）。frame は `sym|file:line`（file は basename のみ）。
# 同じ ip の連続行は、先頭が実シンボル（srcline は葉のもの）、以降が葉→外のインライン連鎖。
# 連鎖があるときは実シンボルの srcline を捨てて連鎖の後ろへ置く（連鎖なしなら srcline を残す）。絶対パスは basename 化して出力に残さない。
function add(s, l) {
    gsub(/;/, ",", s)
    if (l != "") { sub(/^.*\//, "", l); s = s "|" l }
    grp = (grp == "" ? s : grp ";" s)
}
function flush_group(   i) {
    if (cnt == 0) return
    for (i = 2; i <= cnt; i++) add(gname[i], gloc[i])
    add(gname[1], cnt == 1 ? gloc[1] : "")
    stack = (stack == "" ? grp : stack ";" grp)
    grp = ""; cnt = 0
}
function flush_sample() {
    flush_group()
    if (period != "" && stack != "") printf "%s\t%s\n", period, stack
    period = ""; stack = ""
}
/^[^ \t]/ {
    flush_sample()
    period = $(NF); if (period !~ /^[0-9]+$/) period = ""
    next
}
/^\t/ {
    line = $0
    sub(/^\t[ ]*/, "", line)
    ip = line; sub(/ .*$/, "", ip)
    sub(/^[0-9a-f]+ /, "", line)
    sub(/ \((\/|\[)[^()]*\)$/, "", line)   # 末尾の DSO 注記を除く
    if (ip != last_ip) flush_group()
    last_ip = ip
    cnt++; gname[cnt] = line; gloc[cnt] = ""
    next
}
/^  [^ ]/ {
    l = $0; sub(/^  /, "", l); sub(/ \(inlined\)$/, "", l)
    if (cnt > 0) gloc[cnt] = l
    next
}
END { flush_sample() }
