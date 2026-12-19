#!/usr/bin/env bash
# adr1-judge.sh・alloc-compare.sh・commit-compare.sh が source する、セッションのプロファイル回収（#1311）。
# 呼び出し元が die_usage を定義し、lib/sha256.sh を source していること。
# collect_profile: サーバ VM でプロファイルを畳み、tar にして手元へ回収する（sha256 を照合。不一致はフェイルクローズ）
collect_profile() {
    local runsh="$1" id="$2" out="$3" c="$4" rem res want got part
    [[ "${c}" =~ ^[a-z0-9-]+$ ]] || die_usage "collect_profile の c は英小文字・数字・ハイフンのみ"
    rem="bench-profile-${c}.tar.gz"
    part="${out}/profile/${c}.tar.gz.part"
    bash "${runsh}" exec "${id}" -- bash benches/baseline-2host.sh profile-fold || echo "警告: profile-fold に失敗した（未取得として扱う）" >&2
    res="$(bash "${runsh}" exec "${id}" -- bash -lc 'rm -f "$HOME/'"${rem}"'"; bash benches/baseline-2host.sh profile-pack --out "$HOME/'"${rem}"'"')" || die_usage "profile-pack が失敗した"
    want="$(grep -o 'sha256=[0-9a-f]\{64\}' <<<"${res}" | tail -1 | cut -d= -f2)"
    [ -n "${want}" ] || die_usage "profile-pack の出力に sha256 が無い"
    rm -f "${part}"
    bash "${runsh}" get "${id}" "${rem}" "${part}"
    got="$(sha256_of "${part}")"
    [ "${got}" = "${want}" ] || { rm -f "${part}"; die_usage "回収したプロファイル tar の sha256 が pack の出力と一致しない（${c}）"; }
    mv "${part}" "${out}/profile/${c}.tar.gz"
}
