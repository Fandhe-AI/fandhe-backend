# コアループの関数の範囲にある feature 分岐（`cfg` の `feature = "…"`）を探す。
#
# - 使い方: awk -v fns="run handle_connection" -f core-loop-cfg.awk server.rs
# - 出力: 見つけた関数ごとに「FN<TAB>名前」、分岐ごとに「HIT<TAB>行番号: 内容」
# - 前提: rustfmt 整形済み。関数の範囲は、開始行から同じ字下げの `}` まで
# - 関数の直前の属性も範囲に含める。`//` の行は見ない
# - エラー: 関数の終わりが見つからなければ終了コード 1

BEGIN {
    n = split(fns, list, " ")
    for (i = 1; i <= n; i++) target[list[i]] = 1
}

/^[ \t]*$/ || /^[ \t]*\/\// { next }

{ has_feature = ($0 ~ /feature *= *"/) }

in_fn {
    if (has_feature) print "HIT\t" FNR ": " $0
    match($0, /^ */)
    if (RLENGTH == indent && $0 ~ /^ *}[ \t]*$/) in_fn = 0
    next
}

# 属性は次の項目にまとめて付くため、項目の行に着くまで覚えておく。
in_attr || /^ *#\[/ {
    if (has_feature) pending = pending "HIT\t" FNR ": " $0 "\n"
    in_attr = ($0 !~ /\][ \t]*$/)
    next
}

/^ *(pub(\([a-z]+\))? +)?async +fn +[A-Za-z0-9_]+ *[(<]/ {
    name = $0
    sub(/^.*async +fn +/, "", name)
    sub(/[^A-Za-z0-9_].*$/, "", name)
    if (name in target) {
        print "FN\t" name
        printf "%s", pending
        if (has_feature) print "HIT\t" FNR ": " $0
        match($0, /^ */)
        indent = RLENGTH
        in_fn = 1
    }
}

{ pending = "" }

END {
    if (in_fn) {
        print name ": 関数の終わりが見つからない" > "/dev/stderr"
        exit 1
    }
}
