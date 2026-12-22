#!/usr/bin/env bash
# 依存方向一方向性の機械検証（docs/spec/archive/04-requirements.pre-behavior.md REQ-1・docs/spec/05-tasks.md TASK-11.1）。
#
# `server → routes → http::*` の一方向依存（循環なし）が workspace の実態と乖離していないことを
# 3 段で検証する:
#   1. `cargo metadata` の workspace 内 path 依存エッジをホワイトリストと照合する
#      （許可外のエッジ・循環を検出したら FAIL）
#   2. `${CRATES_DIR}`（既定 `crates`）直下の各クレートのエントリポイント（`src/lib.rs` 優先、
#      なければ `src/main.rs`）に統一形式の依存方向宣言（`server → routes → http::*`）があることを
#      確認する（doc とコードの乖離検知。クレートは動的列挙するため将来の追加も検出する）
#   3. `crates/core` / `crates/http` / `crates/routes` の `src/**/*.rs` にプラグイン固有シンボル
#      （`[Pp]lugin` を含む識別子）・`Cargo.toml` の `plugin-` 依存がないことを grep で確認する
#      （`scripts/accept/core-deps-unsafe-audit.sh` 基準 F と同一手法）
#
# 判定不能（cargo metadata 失敗・jq 未導入・エントリポイント不在等）はフェイルクローズで FAIL とし、
# 「検証していないのに PASS 扱い」を防ぐ（`.claude/rules/security.md`）。
# 呼び出し元: ci.yml の `unsafe-triage` ジョブ、または `bash scripts/dep-direction-check.sh`。
# セルフテスト: `scripts/tests/run-dep-direction-tests.sh`（`--metadata-file`・`--crates-dir` で
# 実データ取得を差し替え、workspace の実状態に依存せず PASS/FAIL を固定化する）。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${WORKSPACE_ROOT}"
# shellcheck source=lib/log-dir.sh
source "${SCRIPT_DIR}/lib/log-dir.sh"
init_log_dir dep-direction-check

METADATA_FILE=""
CRATES_DIR="crates"
while [ $# -gt 0 ]; do
    case "$1" in
        --metadata-file)
            METADATA_FILE="$2"
            shift 2
            ;;
        --crates-dir)
            CRATES_DIR="$2"
            shift 2
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

HAS_FAIL=0

fail() {
    echo "[FAIL] $1" >&2
    HAS_FAIL=1
}

pass() {
    echo "[PASS] $1"
}

if ! command -v jq >/dev/null 2>&1; then
    fail "1: 依存エッジホワイトリスト照合 — jq が未導入のため判定不能（導入: OS のパッケージマネージャ、例 apt install jq）"
else
    if [ -n "${METADATA_FILE}" ]; then
        if [ ! -f "${METADATA_FILE}" ]; then
            fail "1: 依存エッジホワイトリスト照合 — --metadata-file が指す ${METADATA_FILE} が存在しません"
            metadata_json=""
        else
            metadata_json="$(cat "${METADATA_FILE}")"
        fi
    else
        metadata_json="$(cargo metadata --no-deps --format-version 1 2>"${RUN_LOG_DIR}/metadata.log" || true)"
        if [ -z "${metadata_json}" ]; then
            fail "1: 依存エッジホワイトリスト照合 — cargo metadata の実行に失敗しました（${RUN_LOG_DIR}/metadata.log 参照）"
        fi
    fi

    if [ -n "${metadata_json}" ]; then
        # kind=null（normal dependencies のみ）に限定する。dev-dependencies（kind=dev）・
        # build-dependencies（kind=build）は実行時依存方向に影響しないため対象外とする
        # （テスト専用依存の混入を許容する設計判断、本スクリプト doc 参照）。
        edges_tsv="$(printf '%s' "${metadata_json}" | jq -r '
            .packages[] | .name as $from |
            .dependencies[] |
            select(.path != null and (.kind == null)) |
            "\($from)\t\(.name)"
        ' 2>"${RUN_LOG_DIR}/jq.log" || true)"

        if [ -z "${edges_tsv}" ] && [ ! -s "${RUN_LOG_DIR}/jq.log" ]; then
            # workspace 内 path 依存が 1 件もない状態は現状ありえない（core が最低でも
            # fandhe-backend-http に依存する）。jq エラーではなく本当に 0 件だった場合も、依存方向
            # グラフを検証できていないため判定不能として FAIL 扱いにする（フェイルクローズ）。
            fail "1: 依存エッジホワイトリスト照合 — path 依存エッジが 0 件でした（測定不能）"
        elif [ -s "${RUN_LOG_DIR}/jq.log" ]; then
            fail "1: 依存エッジホワイトリスト照合 — jq によるエッジ抽出に失敗しました（${RUN_LOG_DIR}/jq.log 参照）"
        else
            # 許可リスト（from パターン:to パターン）。fnmatch 相当の shell パターンで判定する。
            # server → routes → http::* の一方向を基本とし、逆方向（http/routes → 上位層）・
            # コアからのプラグイン依存を原則禁止として機械的に排除する。将来クレートを
            # 追加する際は本リストの明示更新を要求する（ホワイトリスト方式の意図:
            # 未知のエッジはすべて拒否）。
            #
            # 例外: コア → プラグインの optional 依存（webrtc-proxy・webrtc・websocket・tracing・
            # cors・static・graphql・openapi・compression）。REQ-2 は feature 無効時にプラグイン依存を
            # 未解決のまま除外するコンパイル時機構を要求する（`crates/core/Cargo.toml` の
            # `optional = true` + `dep:`）。無効時は依存・コード・`unsafe` をバイナリに含まない
            # （pay-for-what-you-use、.claude/rules/pay-for-what-you-use.md）。
            # 理由: 3 拡張点（Middleware / UpgradeHandler / RequestGate）は dyn 互換のため同期 API に限られる
            # （`crates/core/src/extension.rs`）。非同期処理を要するパスインターセプト型・Upgrade 型や、
            # `Middleware::on_response` がレスポンスを参照できず使えないレスポンス後処理型
            # （cors・compression）は、既存拡張点経由の依存逆転で表現できない。
            # websocket・tracing・cors・static・compression は、プラグインが core に依存しない非循環
            # パターンで、`cargo build -p` が core の全依存を引き込まず単独で完結する。
            # 根拠は docs/design/plugin-boundary.md 6.1 節。各エッジは他プラグインへ一般化せず
            # （`plugin-*` ワイルドカードにしない）、新規プラグインは本リストへの明示追加とレビューを要求する。
            allowed_edge_patterns=(
                "fandhe-backend-core:fandhe-backend-http"
                "fandhe-backend-core:fandhe-backend-routes"
                "fandhe-backend-core:fandhe-backend-plugin-webrtc-proxy"
                "fandhe-backend-core:fandhe-backend-plugin-webrtc"
                "fandhe-backend-core:fandhe-backend-plugin-websocket"
                "fandhe-backend-core:fandhe-backend-plugin-tracing"
                "fandhe-backend-core:fandhe-backend-plugin-cors"
                "fandhe-backend-core:fandhe-backend-plugin-static"
                # TASK-2.4（#21）: REQ-2「少なくとも 2 種のプラグインを feature
                # flag で着脱できる」受け入れ基準の第 2 インスタンス（パス
                # インターセプト型）。根拠は上記の「コア → プラグインの optional 依存」の
                # 例外と同一（3 拡張点はいずれも dyn 互換性のため同期 API 限定であり、
                # パスインターセプト型プラグインの依存を既存拡張点経由の依存逆転
                # で表現できない）。`crates/plugin-graphql` の doc・
                # `docs/design/plugin-loading-tradeoffs.md` を参照。
                "fandhe-backend-core:fandhe-backend-plugin-graphql"
                # TASK-2.1（#256）: `openapi` feature 有効時のみ、`GET` / `HEAD` の
                # `/openapi.json`・`/openapi.yaml` の静的サービング（パスインターセプト型、`plugin::try_intercept`
                # 内の cfg-gated 分岐）で `crates/plugin-openapi` の文書
                # （`OPENAPI_JSON`・`OPENAPI_YAML`・`OpenApiDoc`）へ配線する。
                # プラグイン側はハンドラを持たず文書を渡すのみだが、依存自体は他のパスインターセプト型
                # プラグインと同じ「コア → プラグインの optional 依存」で表現する
                # ため、上記 webrtc-proxy 等の許可根拠と同一のエッジとして明示追加する。
                "fandhe-backend-core:fandhe-backend-plugin-openapi"
                # イシュー #321: `compression` feature 有効時のみ、
                # 「レスポンス後処理型」プラグインの第 2 インスタンスとして
                # `crates/plugin-compression` へ配線する。根拠は上記の例外と
                # 同一（`Middleware::on_response` が使えず新パターンが必要、
                # プラグインクレートは core に依存しない非循環パターン）。
                # `crates/plugin-compression/src/lib.rs` の doc・
                # `docs/design/plugin-boundary.md` 6.1 節を参照。
                "fandhe-backend-core:fandhe-backend-plugin-compression"
                "fandhe-backend-routes:fandhe-backend-http"
                "fandhe-backend-plugin-*:fandhe-backend-http"
                "fandhe-backend-plugin-*:fandhe-backend-routes"
                "fandhe-backend-plugin-*:fandhe-backend-core"
                # イシュー #820（REQ-16 受け入れ基準 5・docs/design/jwt-verify-plugin.md
                # 2.9 節）: hub-wiring が独自の JWT/JWKS 検証実装を捨て、汎用 JWT 検証
                # クレート plugin-jwt へ依存する plugin → plugin の例外。一般化せず
                # (`plugin-*:plugin-*` のワイルドカードは使わない)、新しい plugin 間
                # エッジは本リストへの明示追加とレビューを要求する。plugin-jwt から
                # hub-wiring への逆向きエッジは許可しないため、循環は DFS が検出する。
                "fandhe-backend-plugin-hub-wiring:fandhe-backend-plugin-jwt"
            )

            violating_edges=()
            while IFS=$'\t' read -r from to; do
                [ -z "${from}" ] && continue
                allowed=0
                for pattern in "${allowed_edge_patterns[@]}"; do
                    from_pat="${pattern%%:*}"
                    to_pat="${pattern##*:}"
                    # shellcheck disable=SC2053  # パターンマッチとして意図的に未クォート展開
                    if [[ "${from}" == ${from_pat} && "${to}" == ${to_pat} ]]; then
                        allowed=1
                        break
                    fi
                done
                if [ "${allowed}" -eq 0 ]; then
                    violating_edges+=("${from} -> ${to}")
                fi
            done <<<"${edges_tsv}"

            # 循環依存検出（DFS）。許可リスト自体が有向非巡回グラフを意図した設計だが、
            # 許可リストのパターン記述ミスによる誤許可（例: 双方向パターンの重複登録）を
            # 独立に検知する多層防御として、エッジ抽出結果に対し別途 DFS を回す。
            declare -A adj
            while IFS=$'\t' read -r from to; do
                [ -z "${from}" ] && continue
                adj["${from}"]="${adj[${from}]:-} ${to}"
            done <<<"${edges_tsv}"

            declare -A visiting
            declare -A visited
            cycle_found=0
            dfs_has_cycle() {
                local node="$1"
                visiting["${node}"]=1
                local neighbor
                for neighbor in ${adj[${node}]:-}; do
                    if [ "${visiting[${neighbor}]:-0}" = "1" ]; then
                        return 0
                    fi
                    if [ "${visited[${neighbor}]:-0}" != "1" ]; then
                        if dfs_has_cycle "${neighbor}"; then
                            return 0
                        fi
                    fi
                done
                visiting["${node}"]=0
                visited["${node}"]=1
                return 1
            }
            mapfile -t all_nodes < <(printf '%s\n' "${edges_tsv}" | cut -f1 | sort -u)
            for node in "${all_nodes[@]}"; do
                if [ "${visited[${node}]:-0}" != "1" ]; then
                    if dfs_has_cycle "${node}"; then
                        cycle_found=1
                        break
                    fi
                fi
            done

            if [ "${cycle_found}" -eq 1 ]; then
                fail "1: 依存エッジホワイトリスト照合 — workspace 内クレート間の依存に循環が検出されました"
            elif [ "${#violating_edges[@]}" -gt 0 ]; then
                fail "1: 依存エッジホワイトリスト照合 — 許可リスト外のエッジ: ${violating_edges[*]}"
            else
                pass "1: 依存エッジホワイトリスト照合 — 循環なし・全エッジが許可リストに合致（$(echo "${edges_tsv}" | tr '\n' ';' | sed 's/\t/->/g')）"
            fi
        fi
    fi
fi

# ---------------------------------------------------------------------------
# 2: エントリポイント（lib.rs／main.rs）依存方向宣言の存在検査
#
# `${CRATES_DIR}` 直下の各ディレクトリ（1 階層のみ。crates/http/fuzz のようなネスト
# クレートは対象外＝ workspace Cargo.toml の exclude と整合）をクレートとみなし、
# `src/lib.rs` を優先、無ければ `src/main.rs` をエントリポイントとして解決する。
# 両方欠落・宣言欠落はいずれも FAIL（フェイルクローズ）。将来クレートを追加した際も
# 本ループが自動的に対象へ含めるため、宣言の付け忘れが CI で機械検出される。
# ---------------------------------------------------------------------------
DECLARATION="server → routes → http::*"
declaration_missing=()
crate_count=0

if [ ! -d "${CRATES_DIR}" ]; then
    fail "2: エントリポイント依存方向宣言 — ${CRATES_DIR} が存在しません（判定不能）"
else
    for crate_dir in "${CRATES_DIR}"/*/; do
        [ -d "${crate_dir}" ] || continue
        crate_name="$(basename "${crate_dir}")"
        crate_count=$((crate_count + 1))

        if [ -f "${crate_dir}src/lib.rs" ]; then
            entrypoint="${crate_dir}src/lib.rs"
        elif [ -f "${crate_dir}src/main.rs" ]; then
            entrypoint="${crate_dir}src/main.rs"
        else
            declaration_missing+=("${crate_name}（src/lib.rs・src/main.rs のいずれも不在）")
            continue
        fi

        if ! grep -qF "${DECLARATION}" "${entrypoint}"; then
            declaration_missing+=("${entrypoint}")
        fi
    done

    if [ "${crate_count}" -eq 0 ]; then
        fail "2: エントリポイント依存方向宣言 — ${CRATES_DIR} 直下にクレートが 1 件も見つかりませんでした（判定不能）"
    elif [ ${#declaration_missing[@]} -eq 0 ]; then
        pass "2: エントリポイント依存方向宣言 — ${CRATES_DIR} 直下 ${crate_count} クレート全てのエントリポイントに統一形式の宣言あり"
    else
        fail "2: エントリポイント依存方向宣言 — 欠落: ${declaration_missing[*]}"
    fi
fi

# ---------------------------------------------------------------------------
# 3: core・routes・http のプラグイン固有シンボル非依存検査
#    （scripts/accept/core-deps-unsafe-audit.sh 基準 F と同一手法。fandhe-backend-plugin-* 自体は
#    「plugin」を正当に含むため検査対象にしない。依存方向はチェック 1 のホワイトリストが担保する）
#
#    例外: チェック 1 のホワイトリストで許可したコア → プラグインのエッジに対応する、コア側の
#    配線実装だけを許可する（docs/design/plugin-boundary.md 6.1 節）。拡張点に載らない
#    非同期アップグレード中継（webrtc-proxy・webrtc・websocket）は crates/core/src/plugin.rs へ
#    隔離してある。許可するのは次に限る:
#    - crates/core/src/plugin.rs・crates/core/src/lib.rs の `mod plugin;` 宣言
#    - crates/core/src/server.rs の各プラグイン用ビルダー/フィールド
#    - crates/core/Cargo.toml の許可済みプラグイン依存
#    許可済みエッジ以外の plugin- 依存・プラグイン固有シンボルは通常どおり FAIL する。
# ---------------------------------------------------------------------------
webrtc_proxy_exception_file="crates/core/src/plugin.rs"
# 例外シンボルパターンは、許可済みプラグイン（webrtc-proxy・webrtc・websocket・graphql・tracing・
# openapi・cors・compression・static）の識別子に限る（一般化しない）。対応先:
# - crates/core/src/plugin.rs: Upgrade シーム・パスインターセプト分岐・レスポンス後処理型シーム
#   `finalize_response`（cors の後に compression を逐次適用）と、ストリーミング応答の
#   `finalize_streaming_head`（cors）・`prepare_streaming_compression`（compression）
# - crates/core/src/server.rs: 各プラグインの `<name>`・`<name>_config` 系ビルダー/フィールド
#   （`static_files`/`static_files_config`・`compression_config` 等）
# - `TracingMiddleware`（server.rs、`tracing` feature 限定）は `crate::plugin::` シームを使わず、
#   汎用 `Middleware` 拡張点（`middlewares: Vec<Box<dyn Middleware>>`）へ登録する薄いアダプタ。
#   plugin.rs への追加は不要。
webrtc_proxy_exception_symbol_pattern='fandhe_backend_plugin_webrtc_proxy|fandhe_backend_plugin_webrtc\b|webrtc_proxy|webrtc_config|fandhe_backend_plugin_websocket|websocket|fandhe_backend_plugin_graphql|fandhe_backend_plugin_tracing|TracingMiddleware|fandhe_backend_plugin_openapi|openapi|fandhe_backend_plugin_cors|fandhe_backend_plugin_compression|compression_config|fandhe_backend_plugin_static|static_files|crate::plugin::|pub\(crate\) mod plugin;'

plugin_hits_all=""
for dir in crates/core crates/http crates/routes; do
    if [ -d "${dir}/src" ]; then
        # 日本語 doc comment 中の「プラグイン」誤検出を避けるため // 行コメントは除外し、
        # 識別子パターン（Plugin/plugin を含む識別子）のみを検査する。除外パターンは
        # grep -rn の "file:line:content" 形式を踏まえ "file:line:" プレフィックス込みで書く。
        hits="$(grep -rn --include='*.rs' -E '[A-Za-z_]*[Pp]lugin' "${dir}/src" | grep -v -E '^[^:]*:[0-9]+:[[:space:]]*//' || true)"
        if [ "${dir}" = "crates/core" ] && [ -n "${hits}" ]; then
            # webrtc-proxy 専用モジュール全体、および lib.rs/server.rs の
            # webrtc_proxy 関連シンボルのみを例外として除外する（上記コメント参照）。
            hits="$(printf '%s\n' "${hits}" | grep -v -E "^${webrtc_proxy_exception_file}:" | grep -v -E "${webrtc_proxy_exception_symbol_pattern}" || true)"
        fi
        if [ -n "${hits}" ]; then
            plugin_hits_all="${plugin_hits_all}${hits}
"
        fi
    else
        fail "3: プラグイン非依存（core/routes/http） — ${dir}/src が存在しません（検証対象なし。crates/routes 新設 PR 内で検出された場合は構成漏れ）"
    fi
    if [ -f "${dir}/Cargo.toml" ]; then
        # doc comment（`#` 行）中の「plugin-」誤検出を避け、実際の依存宣言行のみを対象にする
        # （.rs 側のコメント除外と同一方針）。
        cargo_toml_hits="$(grep -n 'plugin-' "${dir}/Cargo.toml" | grep -v -E '^[0-9]+:[[:space:]]*#' || true)"
        if [ "${dir}" = "crates/core" ] && [ -n "${cargo_toml_hits}" ]; then
            # `fandhe-backend-plugin-webrtc-proxy =` の依存宣言・`dep:fandhe-backend-plugin-webrtc-proxy` の
            # feature 宣言、`fandhe-backend-plugin-webrtc =` の依存宣言・`dep:fandhe-backend-plugin-webrtc` の
            # feature 宣言（`fandhe-backend-plugin-webrtc` は `fandhe-backend-plugin-webrtc-proxy` の前方一致
            # 部分文字列でもあるため 1 パターンでまとめて除外できる）、
            # `fandhe-backend-plugin-websocket =` の依存宣言・`dep:fandhe-backend-plugin-websocket` の
            # feature 宣言、`fandhe-backend-plugin-graphql =` の依存宣言・
            # `dep:fandhe-backend-plugin-graphql` の feature 宣言、および `fandhe-backend-plugin-tracing =`
            # の依存宣言・`dep:fandhe-backend-plugin-tracing` の feature 宣言（TASK-10.1、#56）
            # を許可する。TASK-2.1（#256）: `fandhe-backend-plugin-openapi =` の依存宣言・
            # `dep:fandhe-backend-plugin-openapi` の feature 宣言も同様に許可する。
            # イシュー #305: `fandhe-backend-plugin-cors =` の依存宣言・
            # `dep:fandhe-backend-plugin-cors` の feature 宣言も同様に許可する。
            # イシュー #321: `fandhe-backend-plugin-compression =` の依存宣言・
            # `dep:fandhe-backend-plugin-compression` の feature 宣言も同様に許可する。
            # イシュー #318: `fandhe-backend-plugin-static =` の依存宣言・
            # `dep:fandhe-backend-plugin-static` の feature 宣言も同様に許可する。
            cargo_toml_hits="$(printf '%s\n' "${cargo_toml_hits}" | grep -v -E 'fandhe-backend-plugin-webrtc(-proxy)?|fandhe-backend-plugin-websocket|fandhe-backend-plugin-graphql|fandhe-backend-plugin-tracing|fandhe-backend-plugin-openapi|fandhe-backend-plugin-cors|fandhe-backend-plugin-compression|fandhe-backend-plugin-static' || true)"
        fi
        if [ -n "${cargo_toml_hits}" ]; then
            plugin_hits_all="${plugin_hits_all}${dir}/Cargo.toml に plugin- 依存あり: ${cargo_toml_hits}
"
        fi
    fi
done

if [ -z "${plugin_hits_all}" ]; then
    pass "3: プラグイン非依存（core/routes/http） — crates/core・crates/http・crates/routes にプラグイン固有シンボル・依存を検出せず"
else
    fail "3: プラグイン非依存（core/routes/http） — 検出: ${plugin_hits_all}"
fi

echo ""
if [ "${HAS_FAIL}" -eq 1 ]; then
    echo "=== 依存方向一方向性検証: FAIL ==="
    exit 1
else
    echo "=== 依存方向一方向性検証: PASS ==="
    exit 0
fi
