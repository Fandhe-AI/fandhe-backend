#!/usr/bin/env python3
"""比較ベンチ実装の `[profile.bench-compare]` 一致検査（イシュー #1080）。

使い方: python3 -I build-profile-check.py <リポジトリルート>
成功時は正規化済み設定を JSON で標準出力に書き exit 0。
不一致・上書き経路・未登録 workspace は理由を標準エラーへ出し exit 1。
前提不備（tomllib 不在・manifest 不在）は exit 2。環境変数は名前だけを表示し値は出さない。
"""
import json
import os
import re
import sys

try:
    import tomllib
except ImportError:
    print("エラー: Python 3.11 以上（tomllib）が必要です", file=sys.stderr)
    sys.exit(2)

PROFILE = "bench-compare"
# 比較対象の manifest（ルート相対）。比較実装を足したらここへ登録し同じブロックを書く。
COMPARE = ["Cargo.toml", "benches/refs/Cargo.toml"]
# 比較実装ではない standalone workspace（理由付き）。
EXCLUDED = {
    "benches/microbench/Cargo.toml": "alloc 計数用で比較実装ではない",
    "benches/spikes/per-core/Cargo.toml": "accept モデルのスパイクで比較実装ではない",
    "benches/spikes/handoff-check/Cargo.toml": "スパイクの検証用で比較実装ではない",
    "benches/spikes/probe-null/Cargo.toml": "上限プローブ用で比較実装ではない",
    "benches/spikes/skew-client/Cargo.toml": "偏りの計測用クライアントで比較実装ではない",
    "benches/reject/Cargo.toml": "M5 拒否経路の単独ハーネスで他実装との比較実装ではない",
    "benches/linger-probe/Cargo.toml": "閉じる前の探り読みの有効・無効を測る単独プローブで他実装との比較実装ではない",
}
EXPECTED = {
    "inherits": "release",
    "opt-level": "3",
    "lto": "fat",
    "codegen-units": 1,
    "panic": "unwind",
    "debug": False,
    "debug-assertions": False,
    "overflow-checks": False,
    "incremental": False,
    "strip": "debuginfo",
}
ENV_PATTERNS = [
    r"CARGO_PROFILE_BENCH_COMPARE_.*",
    r"CARGO_PROFILE_RELEASE_.*",
    r"RUSTFLAGS",
    r"CARGO_ENCODED_RUSTFLAGS",
    r"CARGO_BUILD_RUSTFLAGS",
    r"CARGO_BUILD_TARGET",
    r"RUSTC",
    r"CARGO_BUILD_RUSTC",
    r"CARGO_TARGET_.*_RUSTFLAGS",
]

errors = []


def err(msg):
    errors.append(msg)


def norm(key, val):
    if key == "lto":
        if val is True or val == "fat":
            return "fat"
        return val
    if key == "opt-level":
        return str(val)
    return val


def load(path):
    try:
        with open(path, "rb") as f:
            return tomllib.load(f)
    except FileNotFoundError:
        print(f"エラー: {path} が見つかりません", file=sys.stderr)
        sys.exit(2)
    except tomllib.TOMLDecodeError:
        err(f"{path} の TOML 解析に失敗しました")
        return {}


def check_manifest(root, rel):
    profiles = load(os.path.join(root, rel)).get("profile", {})
    # 継承元 release の個別上書きは bench-compare にも効くため拒否する。
    rel_prof = profiles.get("release", {})
    for sub in ("package", "build-override"):
        if isinstance(rel_prof, dict) and sub in rel_prof:
            err(f"{rel}: profile.release.{sub} は継承元の個別上書きになるため許可されていません")
    prof = profiles.get(PROFILE)
    if prof is None:
        err(f"{rel}: [profile.{PROFILE}] がありません")
        return None
    out = {}
    for key, want in EXPECTED.items():
        if key not in prof:
            err(f"{rel}: profile.{PROFILE}.{key} が未指定です")
            continue
        got = norm(key, prof[key])
        if got != want or type(got) is not type(want):
            err(f"{rel}: profile.{PROFILE}.{key} が期待値と異なります（期待 {want!r}、実際 {got!r}）")
        out[key] = got
    for key, val in prof.items():
        if key not in EXPECTED:
            err(f"{rel}: profile.{PROFILE}.{key} は許可されていません（package / build-override 等の個別上書きを含む）")
    return out


def has_override(cfg):
    if "profile" in cfg:
        return "profile"
    build = cfg.get("build", {})
    if isinstance(build, dict) and "rustflags" in build:
        return "build.rustflags"
    if isinstance(build, dict) and "rustc" in build:
        return "build.rustc"
    if isinstance(build, dict) and "target" in build:
        return "build.target"
    if isinstance(build, dict) and build.get("incremental") not in (None, False):
        return "build.incremental"
    target = cfg.get("target", {})
    if isinstance(target, dict):
        for tname, tval in target.items():
            if isinstance(tval, dict) and "rustflags" in tval:
                return f"target.{tname}.rustflags"
    return None


def check_cargo_config(dirs):
    seen = set()
    cands = []
    for d in dirs:
        cur = os.path.abspath(d)
        while True:
            cands.append(os.path.join(cur, ".cargo"))
            parent = os.path.dirname(cur)
            if parent == cur:
                break
            cur = parent
    home = os.environ.get("CARGO_HOME") or os.path.join(os.path.expanduser("~"), ".cargo")
    cands.append(home)
    for base in cands:
        for name in ("config.toml", "config"):
            p = os.path.join(base, name)
            if p in seen or not os.path.isfile(p):
                continue
            seen.add(p)
            try:
                with open(p, "rb") as f:
                    cfg = tomllib.load(f)
            except (tomllib.TOMLDecodeError, OSError):
                err("cargo config の解析に失敗しました（上書き有無を確認できないため拒否）")
                continue
            what = has_override(cfg)
            if what:
                err(f"cargo config に最適化条件を変える設定 [{what}] があります（ファイル名: {name}）")


def check_env():
    # CARGO_INCREMENTAL は profile の incremental=false を上書きする。固定条件と同じ 0 だけ許す。
    if os.environ.get("CARGO_INCREMENTAL", "0") != "0":
        err("環境変数 CARGO_INCREMENTAL が 0 以外です（profile の incremental=false を上書きするため拒否）")
    # CARGO_BUILD_INCREMENTAL は build.incremental と同じ。config 側と揃え false（または未設定）だけ許す。
    if os.environ.get("CARGO_BUILD_INCREMENTAL", "false") != "false":
        err("環境変数 CARGO_BUILD_INCREMENTAL が false 以外です（profile の incremental=false を上書きするため拒否）")
    for name in os.environ:
        if any(re.fullmatch(p, name) for p in ENV_PATTERNS):
            err(f"環境変数 {name} が設定されています（ビルド設定を上書きするため拒否）")


def find_workspaces(root):
    found = []
    top = os.path.join(root, "benches")
    for dp, dns, fns in os.walk(top):
        dns[:] = [d for d in dns if d not in ("target", ".git", "node_modules")]
        if "Cargo.toml" in fns:
            rel = os.path.relpath(os.path.join(dp, "Cargo.toml"), root)
            if "workspace" in load(os.path.join(root, rel)):
                found.append(rel)
    return found


def main():
    root = os.path.abspath(sys.argv[1])
    per = {}
    for rel in COMPARE:
        s = check_manifest(root, rel)
        if s is not None:
            per[rel] = s
    for rel in find_workspaces(root):
        if rel not in COMPARE and rel not in EXCLUDED:
            err(f"{rel}: 未登録の workspace です（比較対象なら COMPARE へ、対象外なら EXCLUDED へ理由付きで登録）")
    check_env()
    check_cargo_config([os.path.join(root, os.path.dirname(r)) for r in COMPARE])
    if errors:
        for e in errors:
            print(f"不一致: {e}", file=sys.stderr)
        sys.exit(1)
    print(json.dumps({"profile": PROFILE, "settings": EXPECTED, "manifests": COMPARE,
                      "excluded": EXCLUDED}, ensure_ascii=False))


main()
