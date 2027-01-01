#!/usr/bin/env bash
# REQ-1（最小コア、docs/spec/archive/04-requirements.pre-behavior.md）の非性能系受け入れ基準を検証する。
#
# 性能計測（RPS・レイテンシ・RSS・バイナリサイズ・起動時間）は benches/ が担当する。
# 本スクリプトは依存クレート数比・unsafe 根拠・audit/deny・実質コード行数・拡張点・
# プラグイン非依存を検証する。
#
# 実行:
#   ./scripts/accept/core-deps-unsafe-audit.sh            全基準（cargo・geiger を使う。手元で流す）
#   ./scripts/accept/core-deps-unsafe-audit.sh --static   B（grep）・D・E・F だけ（cargo を使わない。ci.yml の unsafe-triage が流す）
# 終了コード: 0 = FAIL なし / 1 = FAIL あり / 2 = 使い方の誤り

set -euo pipefail

STATIC_ONLY=0
case "$#:${1:-}" in
0:) ;;
1:--static) STATIC_ONLY=1 ;;
*)
    echo "使い方: $0 [--static]" >&2
    exit 2
    ;;
esac

# shellcheck source=lib/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/common.sh"

# shellcheck source=../lib/cargo-audit.sh
source "${WORKSPACE_ROOT}/scripts/lib/cargo-audit.sh"
cd "${WORKSPACE_ROOT}"
init_log_dir core-deps-unsafe-audit

echo "=== REQ-1 受け入れ検証（依存数・unsafe・監査） ==="
echo "workspace root: ${WORKSPACE_ROOT}"
echo ""

# 判定用の awk を流す。失敗の理由は AWK_LOG に残し、呼び出し元が FAIL の詳細に出す。
# 実装差を自己テストで確かめられるよう、CORE_AUDIT_AWK で差し替えられる。
AWK_LOG="${RUN_LOG_DIR}/awk.log"
run_awk() {
    "${CORE_AUDIT_AWK:-awk}" "$@" 2>"${AWK_LOG}"
}
awk_error() {
    tr '\n' ' ' <"${AWK_LOG}"
}

CORE_DIRS=("crates/core" "crates/http" "crates/routes")

# ---------------------------------------------------------------------------
# 基準 A: コアの推移的依存クレート数が axum-ref の 50% 以下
# ---------------------------------------------------------------------------
check_dep_count() {
    if [ ! -f "Cargo.lock" ]; then
        cargo generate-lockfile >/dev/null 2>&1
    fi

    # `set -o pipefail` 下では cargo tree 自体の失敗（対象クレート未存在・ビルドエラー等）
    # がパイプライン全体の終了コードに伝播し、`set -e` により代入文の時点でスクリプトが
    # 中断してしまう（下記 core_deps==0 / axum_deps==0 の記録ガードに到達できない）。
    # `|| true` でパイプラインの失敗を吸収し、失敗時は空文字列 → wc -l で 0 として
    # 後続の記録ガードに必ず到達させる（正常系では cargo tree が exit 0 のため無害）。
    local core_deps axum_deps ratio_pct
    core_deps="$(cargo tree -p fandhe-backend-core -e normal --prefix none 2>/dev/null | sed 's/ v[0-9].*$//' | sort -u | wc -l | tr -d ' ' || true)"
    axum_deps="$(cargo tree -p axum-ref -e normal --prefix none 2>/dev/null | sed 's/ v[0-9].*$//' | sort -u | wc -l | tr -d ' ' || true)"

    if [ "${axum_deps}" -eq 0 ]; then
        record_fail "A: 依存クレート数比" "axum-ref の依存数が 0 と算出された（測定不能）"
        return
    fi

    # fandhe-backend-core に対する cargo tree 自体が失敗（クレート未存在・ビルド
    # エラー等）すると core_deps も 0 になり得る。この場合 core_deps<=axum_deps/2 が
    # 常に成立し「50% 以下の基準を満たした」と誤 PASS してしまうため、計測破綻として
    # 明示的に FAIL 扱いする（axum_deps==0 と同様のフェイルクローズ）。
    if [ "${core_deps}" -eq 0 ]; then
        record_fail "A: 依存クレート数比" "core の依存数が 0 と算出された（cargo tree -p fandhe-backend-core 自体が失敗した可能性があり測定不能）"
        return
    fi

    # 整数演算で比率を切り捨て算出（bc 非依存）。
    ratio_pct=$(((core_deps * 100) / axum_deps))

    local detail="core=${core_deps} 種類 / axum-ref=${axum_deps} 種類（比率 ${ratio_pct}%、自クレート含む同一手法での cargo tree -e normal 集計）"
    if [ "${core_deps}" -le $((axum_deps / 2)) ]; then
        record_pass "A: 依存クレート数比 <=50%" "${detail}"
    else
        record_fail "A: 依存クレート数比 <=50%" "${detail}"
    fi
}

# ---------------------------------------------------------------------------
# 基準 B: 自コード unsafe 0 件、または各箇所に // SAFETY: 根拠 100% 記述
# ---------------------------------------------------------------------------
# grep の判定結果。check_unsafe_geiger が突き合わせに使う。
unsafe_lines_all=""
missing_safety=0

check_unsafe() {
    local dir
    for dir in "${CORE_DIRS[@]}"; do
        if [ -d "${dir}/src" ]; then
            # grep は該当 0 件で終了コード 1 を返すため `|| true` で set -e を回避する。
            # 0 件（PASS ケース）が本チェックの主経路であるため必須のガード。
            # `// SAFETY: ... unsafe ...` のような行コメント中の "unsafe" 字句を実コード
            # 上の unsafe 使用と誤認しないよう、grep -rn の "file:line:content" 形式を踏まえ
            # 行頭が `//` の行コメントを除外する（基準 F のプラグイン非依存チェックと同一手法）。
            local hits
            hits="$(grep -rn --include='*.rs' -E '\bunsafe\b' "${dir}/src" | grep -v -E '^[^:]*:[0-9]+:[[:space:]]*//' || true)"
            if [ -n "${hits}" ]; then
                unsafe_lines_all="${unsafe_lines_all}${hits}
"
            fi
        fi
    done

    if [ -z "${unsafe_lines_all}" ]; then
        record_pass "B: unsafe 0件/根拠明記" "対象コアクレート（${CORE_DIRS[*]}）の src/ に unsafe 0 件"
    else
        # unsafe が見つかった箇所ごとに直前の非空行へ // SAFETY: があるか検査する。
        # 空行を挟んで SAFETY コメントを書いた場合の false FAIL を避けるため、
        # 直前行から遡って最初に現れる非空行のみを見る（ブロックコメント
        # `/* ... */` 中の記述までは検査しない grep ベースの限界は残る。README に明記）。
        local file line
        while IFS=: read -r file line _rest; do
            local prev_line=$((line - 1))
            local found_safety=0
            while [ "${prev_line}" -ge 1 ]; do
                local prev_content
                prev_content="$(sed -n "${prev_line}p" "${file}" 2>/dev/null || true)"
                if [ -z "$(echo "${prev_content}" | tr -d '[:space:]')" ]; then
                    prev_line=$((prev_line - 1))
                    continue
                fi
                if echo "${prev_content}" | grep -q '// SAFETY:'; then
                    found_safety=1
                fi
                break
            done
            if [ "${found_safety}" -eq 0 ]; then
                missing_safety=1
                echo "  根拠欠落候補: ${file}:${line}" >&2
            fi
        done <<<"${unsafe_lines_all}"

        if [ "${missing_safety}" -eq 0 ]; then
            record_pass "B: unsafe 0件/根拠明記" "unsafe 使用箇所すべてに直前行の // SAFETY: コメントあり"
        else
            record_fail "B: unsafe 0件/根拠明記" "// SAFETY: 根拠を欠く unsafe 箇所あり（標準エラー出力参照）"
        fi
    fi

    # workspace lint による実質 deny 体制の確認（参考記録、grep 検証の補強）。
    if grep -q 'unsafe_code = "warn"' Cargo.toml 2>/dev/null; then
        record_warn "B補足: workspace lint" "ルート Cargo.toml で unsafe_code=\"warn\" を設定済み。CI の clippy -D warnings と組み合わせ実質 deny として機能（.claude/rules/security.md）"
    fi
}

# cargo geiger による独立ツール二重検証。先に check_unsafe を呼ぶこと。
check_unsafe_geiger() {
    # cargo-geiger 0.13.0 は仮想マニフェスト（workspace ルート）越しの `-p` 選択に
    # 対応しないため、`--manifest-path crates/core/Cargo.toml` で実パッケージを起点にする
    # （workspace 内の推移的依存 core → routes → http も解決できる。
    # scripts/pay-for-what-you-use-check.sh と同じ呼び出し方）。また相対パスの
    # `--manifest-path` は「is not an absolute path」で失敗する cargo-geiger 固有の制約が
    # あるため、`${WORKSPACE_ROOT}` を前置した絶対パスを渡す。
    if check_tool cargo-geiger "cargo install --locked cargo-geiger@0.13.0"; then
        if ! check_tool jq "jq の導入（例: apt install jq）"; then
            record_skip "B補足: cargo geiger（二重検証）" "jq 未導入のため geiger JSON 出力を解析できず二重検証を実行できない（導入: jq）"
        else
            # 専用 CARGO_TARGET_DIR で共有 target/ のビルドキャッシュ破損・並列実行中の
            # 他 issue worktree のビルド成果物との競合を避ける
            # （pay-for-what-you-use-check.sh の release ビルド隔離と同じ方針）。
            local geiger_target_dir="${WORKSPACE_ROOT}/target/accept-geiger"
            local geiger_log="${RUN_LOG_DIR}/geiger.log"
            local geiger_json="" geiger_attempt geiger_max_attempts=3

            # イシュー #212（cargo-geiger の非決定的 panic、
            # docs/design/cargo-geiger-flakiness.md）を踏まえた簡易リトライ。
            # stderr は握り潰さず一時ログへ残し、全試行失敗時のみ WARN の詳細に含める。
            for geiger_attempt in $(seq 1 "${geiger_max_attempts}"); do
                geiger_json="$(CARGO_TARGET_DIR="${geiger_target_dir}" cargo geiger \
                    --manifest-path "${WORKSPACE_ROOT}/crates/core/Cargo.toml" --no-default-features \
                    --output-format Json -q 2>"${geiger_log}" || true)"
                if [ -n "${geiger_json}" ]; then
                    break
                fi
                sleep "$((geiger_attempt * 2))"
            done

            if [ -z "${geiger_json}" ]; then
                # geiger 実行失敗は基準 B 本体（grep + workspace lint）を主判定として
                # 持つため FAIL にはせず WARN とする。ただし従来と異なり原因を握り潰さず
                # stderr 要約を詳細へ残す（今回の WARN 長期放置の再発防止）。
                record_warn "B補足: cargo geiger（二重検証）" "cargo geiger の実行に${geiger_max_attempts}回失敗しました（#212 の既知 flaky panic 等）。stderr 末尾: $(tail -5 "${geiger_log}" 2>/dev/null | tr '\n' ' ')"
            else
                # 判定不能を PASS に倒さないため、出力に無いクレートがあれば FAIL にする。
                local geiger_crates=("fandhe-backend-core" "fandhe-backend-http" "fandhe-backend-routes")

                local missing_crates="" unsafe_total=0 crate unsafe_count
                for crate in "${geiger_crates[@]}"; do
                    if ! printf '%s' "${geiger_json}" | jq -e --arg name "${crate}" \
                        '.packages[] | select(.package.id.name == $name)' >/dev/null 2>&1; then
                        missing_crates="${missing_crates}${crate} "
                        continue
                    fi
                    # used（実コードで使用された unsafe）の 5 分類（functions/exprs/
                    # item_impls/item_traits/methods）を合算する。未知フィールドは
                    # `// 0` で欠落扱いにせず判定不能をゼロ加算に丸める（フェイル
                    # クローズより過検出を避ける目的だが、対象クレート自体の欠落は
                    # 上の missing_crates で別途 FAIL 扱いにする）。
                    unsafe_count="$(printf '%s' "${geiger_json}" | jq --arg name "${crate}" \
                        '[.packages[] | select(.package.id.name == $name) | .unsafety.used |
                          (.functions.unsafe_ // 0), (.exprs.unsafe_ // 0),
                          (.item_impls.unsafe_ // 0), (.item_traits.unsafe_ // 0),
                          (.methods.unsafe_ // 0)] | add' 2>/dev/null || echo '')"
                    if [ -z "${unsafe_count}" ]; then
                        missing_crates="${missing_crates}${crate}(解析失敗) "
                        continue
                    fi
                    unsafe_total=$((unsafe_total + unsafe_count))
                done

                if [ -n "${missing_crates}" ]; then
                    record_fail "B補足: cargo geiger（二重検証）" "geiger 出力から対象クレートの unsafe 計測を取得できませんでした（判定不能）: ${missing_crates}"
                elif [ "${unsafe_total}" -eq 0 ]; then
                    record_pass "B補足: cargo geiger（二重検証）" "対象コアクレート（${geiger_crates[*]}）の used unsafe（functions/exprs/item_impls/item_traits/methods 合算）が全て 0"
                elif [ -n "${unsafe_lines_all}" ] && [ "${missing_safety}" -eq 0 ]; then
                    # 基準 B は「unsafe 0 件」または「全箇所に // SAFETY: 根拠明記」の
                    # いずれかで合格する（grep ベース判定の missing_safety フラグ）。
                    # geiger が unsafe を検出しても、grep 側が既に「全箇所根拠あり」で
                    # PASS なら同じ実態を別ツールが確認しただけで、矛盾ではない。
                    record_pass "B補足: cargo geiger（二重検証）" "対象コアクレートの used unsafe 合計が ${unsafe_total} 件検出されたが、grep ベースの基準 B 本体で全箇所に // SAFETY: 根拠明記済みと確認済み（矛盾なし）"
                else
                    # grep ベースの基準 B 本体（unsafe 0 件 or 全箇所根拠あり）と geiger の
                    # 判定が矛盾する状態（フェイルクローズ、.claude/rules/security.md）。
                    # grep 側で unsafe 0 件と判定したのに geiger が非 0 を検出した場合、
                    # または grep 側で根拠欠落（missing_safety=1、基準 B 本体は既に FAIL）
                    # の場合にここへ到達する。
                    record_fail "B補足: cargo geiger（二重検証）" "対象コアクレートの used unsafe 合計が ${unsafe_total} 件（0 件ではない）。grep ベースの基準 B 本体と矛盾する、または根拠欠落の unsafe が含まれるため要調査"
                fi
            fi

            rm -f "${geiger_log}"
        fi
    else
        record_skip "B補足: cargo geiger（二重検証）" "cargo-geiger 未導入のため二重検証をスキップ（導入: cargo install --locked cargo-geiger@0.13.0）"
    fi
}

# ---------------------------------------------------------------------------
# 基準 C: cargo audit 既知脆弱性 0 件・cargo deny check ライセンス/出所違反 0 件
# ---------------------------------------------------------------------------
check_audit_and_deny() {
    if [ ! -f "Cargo.lock" ]; then
        cargo generate-lockfile >/dev/null 2>&1
    fi

    if check_tool cargo-audit "cargo install cargo-audit"; then
        local audit_out audit_status
        set +e
        audit_out="$(run_cargo_audit 2>&1)"
        audit_status=$?
        set -e
        if [ "${audit_status}" -eq 0 ]; then
            record_pass "C: cargo audit 既知脆弱性 0件" "$(echo "${audit_out}" | tail -3 | tr '\n' ' ')"
        else
            # cargo audit は workspace 全体（axum-ref 等の参照実装含む）に対して
            # 実行され、発生元クレートを区別せず終了コード非 0 なら常に FAIL とする
            # （フェイルクローズ）。axum-ref 由来か crates/core・crates/http 由来かは
            # 下記の出力（advisory 詳細）から判別できるようレポートへそのまま記録する。
            record_fail "C: cargo audit 既知脆弱性 0件" "検出あり。出力: $(echo "${audit_out}" | tail -10 | tr '\n' ' ')"
        fi
    else
        record_skip "C: cargo audit 既知脆弱性 0件" "cargo-audit 未導入（導入: cargo install cargo-audit）。受け入れ判定には実行必須のため要再実行"
    fi

    if [ -f "deny.toml" ]; then
        if check_tool cargo-deny "cargo install cargo-deny"; then
            local deny_out deny_status
            set +e
            deny_out="$(cargo deny check 2>&1)"
            deny_status=$?
            set -e
            if [ "${deny_status}" -eq 0 ]; then
                record_pass "C: cargo deny check" "deny.toml による全項目チェックで違反 0 件"
            else
                record_fail "C: cargo deny check" "違反あり: $(echo "${deny_out}" | tail -10 | tr '\n' ' ')"
            fi
        else
            record_skip "C: cargo deny check" "cargo-deny 未導入（導入: cargo install cargo-deny）"
        fi
    else
        # deny.toml 整備は TASK-15.1（#16）のスコープ。既定設定で advisories/bans/sources
        # のみ実行し、licenses チェックは #16 待ちとして WARN に留める（out-of-scope-tracking）。
        if check_tool cargo-deny "cargo install cargo-deny"; then
            local deny_out deny_status
            set +e
            deny_out="$(cargo deny check advisories bans sources 2>&1)"
            deny_status=$?
            set -e
            if [ "${deny_status}" -eq 0 ]; then
                record_warn "C: cargo deny check（既定設定）" "deny.toml 未整備のため既定設定で advisories/bans/sources のみ実行し違反 0 件。licenses は #16（TASK-15.1）待ち"
            else
                record_fail "C: cargo deny check（既定設定）" "advisories/bans/sources で違反あり: $(echo "${deny_out}" | tail -10 | tr '\n' ' ')"
            fi
        else
            record_skip "C: cargo deny check" "cargo-deny 未導入（導入: cargo install cargo-deny）。deny.toml も未整備（#16 待ち）"
        fi
    fi
}

# ---------------------------------------------------------------------------
# 基準 D: コア実質コード行数 5,000 行以内、または超過の理由の記録がある（CORE-4・QA-10）
# ---------------------------------------------------------------------------
LOC_TARGET=5000
LOC_RECORD="docs/acceptance/req1-deps-unsafe-audit.md"

check_loc() {
    local label="D: コア実質コード行数" dir
    for dir in "${CORE_DIRS[@]}"; do
        if [ ! -d "${dir}/src" ]; then
            record_fail "${label}" "${dir}/src が無く計測不能"
            return
        fi
    done

    local files=() file
    while IFS= read -r file; do
        files+=("${file}")
    done < <(find "${CORE_DIRS[@]/%//src}" -name '*.rs' -type f | LC_ALL=C sort)

    local counts
    if ! counts="$(run_awk -f scripts/accept/lib/product-loc.awk pass=1 "${files[@]}" pass=2 "${files[@]}")"; then
        record_fail "${label}" "awk が失敗し計測不能: $(awk_error)"
        return
    fi

    local total=0 product per_crate="" crate_total path
    for dir in "${CORE_DIRS[@]}"; do
        crate_total=0
        while IFS=$'\t' read -r path product _; do
            case "${path}" in "${dir}/"*) crate_total=$((crate_total + product)) ;; esac
        done <<<"${counts}"
        if [ "${crate_total}" -eq 0 ]; then
            record_fail "${label}" "${dir} の製品コードが 0 行と算出され計測不能"
            return
        fi
        per_crate="${per_crate}${per_crate:+・}${dir#crates/} ${crate_total}"
        total=$((total + crate_total))
    done

    local detail="製品コード ${total} 行（${per_crate}。空行・// の行・試験と fuzz 専用の項目を除く）"
    if [ "${STATIC_ONLY}" -eq 0 ] && check_tool tokei ""; then
        detail="${detail} / tokei 参考値（試験を含む）: $(tokei "${CORE_DIRS[@]}" --output json 2>/dev/null | grep -o '"code":[0-9]*' | head -1 || echo 'N/A')"
    fi

    if [ "${total}" -le "${LOC_TARGET}" ]; then
        record_pass "${label}" "${detail}。目安 ${LOC_TARGET} 行以内"
        return
    fi

    # 上限は、超過の理由と同じ文書に 1 行だけ書く。読めなければ記録なしとみなす。
    local limit
    limit="$(sed -n 's/^core-loc-limit: //p' "${LOC_RECORD}" 2>/dev/null || true)"
    if ! [[ "${limit}" =~ ^[1-9][0-9]{0,6}$ ]]; then
        record_fail "${label}" "${detail}。目安 ${LOC_TARGET} 行を超えるが、${LOC_RECORD} に上限の記録（core-loc-limit: <行数>）が 1 行だけある状態ではない"
    elif [ "${total}" -le "${limit}" ]; then
        record_pass "${label}" "${detail}。目安 ${LOC_TARGET} 行を超えるが、理由と上限 ${limit} 行を ${LOC_RECORD} に記録済み"
    else
        record_fail "${label}" "${detail}。記録した上限 ${limit} 行を超えた。行数を減らすか、${LOC_RECORD} の理由と上限を見直す"
    fi
}

# ---------------------------------------------------------------------------
# 基準 E: 3 種拡張点が trait 定義され、コアループ本体が feature 有無で分岐しない
# ---------------------------------------------------------------------------
check_extension_points() {
    local missing=""
    local trait_name
    for trait_name in Middleware UpgradeHandler RequestGate; do
        if ! grep -rq --include='*.rs' -E "^[[:space:]]*(pub[[:space:]]+)?trait[[:space:]]+${trait_name}\b" crates/core/src 2>/dev/null; then
            missing="${missing} ${trait_name}"
        fi
    done

    if [ -z "${missing}" ]; then
        record_pass "E: 3拡張点 trait 定義" "Middleware / UpgradeHandler / RequestGate すべて crates/core/src に定義あり"
    else
        record_fail "E: 3拡張点 trait 定義" "未定義:${missing}"
    fi

    # `server.rs` には設計が許す cfg 分岐（`Server` の設定欄・ビルダー）もあるため、コアループの
    # 関数だけを見る（docs/design/plugin-boundary.md 3 節）。`run`・`run_until` の本体は `run_loop_with`。
    local label="E: コアループの feature 非分岐"
    local loop_file="crates/core/src/server.rs"
    local loop_fns="run run_until run_loop_with handle_connection handle_connection_with_peer_addr handle_connection_with_permit before_timer read_next_request without_write_cap for_error body_timeout write_streaming_response"
    if [ ! -f "${loop_file}" ]; then
        record_fail "${label}" "${loop_file} が無く計測不能"
        return
    fi

    local found
    if ! found="$(run_awk -v fns="${loop_fns}" -f scripts/accept/lib/core-loop-cfg.awk "${loop_file}")"; then
        record_fail "${label}" "awk が失敗し計測不能: $(awk_error)"
        return
    fi

    # 同名の別の関数を本体と取り違えないよう、ちょうど 1 つずつ見つかることを求める。
    local fn not_unique=""
    for fn in ${loop_fns}; do
        if [ "$(grep -cxF "FN"$'\t'"${fn}" <<<"${found}" || true)" -ne 1 ]; then
            not_unique="${not_unique} ${fn}"
        fi
    done

    local hits
    hits="$(sed -n $'s/^HIT\t//p' <<<"${found}")"
    if [ -n "${not_unique}" ]; then
        record_fail "${label}" "${loop_file} でちょうど 1 つ見つかるはずの関数が無いか重複し、計測不能:${not_unique}"
    elif [ -n "${hits}" ]; then
        record_fail "${label}" "${loop_file} のコアループの関数に feature 分岐がある:
${hits}"
    else
        record_pass "${label}" "${loop_file} の ${loop_fns// /・} に feature 分岐なし"
    fi
}

# ---------------------------------------------------------------------------
# 基準 F: routes・http/ がプラグイン固有シンボルへ依存しない
# ---------------------------------------------------------------------------
check_plugin_independence() {
    local label="F: プラグイン非依存（http/routes）"
    local dir hits hits_all=""
    for dir in crates/http crates/routes; do
        if [ ! -d "${dir}/src" ] || [ ! -f "${dir}/Cargo.toml" ]; then
            record_fail "${label}" "${dir} の src/ か Cargo.toml が無く計測不能"
            return
        fi
        # コメント中の言及を除くため、`file:line:` の後が `//` で始まる行を落とす。
        hits="$(grep -rn --include='*.rs' -E '[A-Za-z_]*[Pp]lugin' "${dir}/src" | grep -v -E '^[^:]*:[0-9]+:[[:space:]]*//' || true)"
        hits_all="${hits_all}${hits}${hits:+
}"
        if ! hits="$(run_awk -f scripts/accept/lib/plugin-deps.awk "${dir}/Cargo.toml")"; then
            record_fail "${label}" "awk が失敗し計測不能: $(awk_error)"
            return
        fi
        if [ -n "${hits}" ]; then
            hits_all="${hits_all}${dir}/Cargo.toml の依存の表:
${hits}
"
        fi
    done

    if [ -z "${hits_all}" ]; then
        record_pass "${label}" "ソースと依存の表にプラグイン固有のシンボル・依存なし"
    else
        record_fail "${label}" "検出:
${hits_all}"
    fi
}

if [ "${STATIC_ONLY}" -eq 1 ]; then
    check_unsafe
    check_loc
    check_extension_points
    check_plugin_independence
else
    check_dep_count
    check_unsafe
    check_unsafe_geiger
    check_audit_and_deny
    check_loc
    check_extension_points
    check_plugin_independence
fi

print_summary
exit "$(summary_exit_code)"
