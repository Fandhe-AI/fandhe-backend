# per-core-spike（S1 腕 (a)）

OS スレッドごとに `current_thread` ランタイムと `SO_REUSEPORT` リスナーを持ち、accept も
接続処理もスレッド内で完結させる実行モデルのスパイク（イシュー #1098、性能改善計画 v4 の S1）。
standalone workspace・`publish = false` で、公開クレートの依存グラフ・`cargo package` に現れない。
腕 (b)（#1099）は `--arm b` とモジュールを足す。共通モジュール（handler / stats / limits / cli）と
出力形式は変えない。

## 使い方

```text
cargo build --release --locked --manifest-path benches/spikes/per-core/Cargo.toml
BIND_ADDR=127.0.0.1:3003 benches/spikes/per-core/target/release/per-core-spike --arm a --workers 4
per-core-spike --print-config        # 設定ダンプのみ出して終了
```

| 引数 | 意味 |
|------|------|
| `--arm a\|baseline` | a: 本スパイク。baseline: tokio multi-thread + 現行 `Server::bind().run()`（同一バイナリ・同一ハンドラ） |
| `--workers N` | 1..=1024。既定は `available_parallelism` |
| `--pin` | ワーカ i を CPU i へ固定（Linux のみ有効。macOS では `pinned:false` になる） |
| `--conn-limit shared\|per-worker` | 接続上限 10,000 を全ワーカ共有（既定）かワーカ別 `ceil(10000/N)` にするか。per-worker は比較専用で、ダンプの `max_connections` が golden と一致しないため Go 判定の根拠に使わない。baseline との組み合わせは起動時エラー |
| `--count-requests on\|off` | ワーカ別の処理件数カウント。off で core-bench と同条件になる |
| `--bind ADDR` / `BIND_ADDR` | 既定 `127.0.0.1:3003`（ループバック）。ポート 0 は 1 本目の実ポートへ残りを揃える |
| `--stats-interval-secs S` / `--stats-file PATH` | 周期出力 / ファイルへの原子的書き出し |

SIGTERM / SIGINT で最終統計を stdout（と `--stats-file`）へ出して終了する。graceful drain はしない。
ハンドラは `crates/core/examples/core-bench.rs` と同一の 4 エンドポイント（複製。変更時は両方を直す）。

## 出力

- 設定ダンプ: 起動時（腕 a は起動成功後）に stdout へ JSON 1 行（`{"kind":"config",...}`）。各値に出所 `source` を付ける。
  `http-const` は `fandhe_backend_http` の公開定数、`spike` はスパイクが強制する値、
  `mirrored` は core 内部の既定値の写し。`Server::limits()`（#1087）が base に無いため `mirrored` を
  使い、テスト（`limits::tests::mirrored_values_match_core_server_rs`）が `crates/core/src/server.rs` の
  定義と照合する（#1087 のマージ後に `Server` から読む方式へ切り替える。この照合は
  server.rs の定数であり golden ではない）。上限系の設定メソッドは呼ばず既定値を使う。
- 統計: `{"kind":"stats",...}`。`per_worker`（accepted / active / peak_active / requests など）、
  `total`、`skew`（最大 / 平均。平均 0 は null）。baseline は単一系列で `per_worker` は 1 要素。baseline は接続系カウンタ（accepted / active / peak_active / nodelay_errors / accept_errors）を計測しないため null（0 ではなく未計測）で、`total.accepted` と `skew.accepted_max_over_mean` も null。`requests` のみ数える。
  `benches/schema/bench-result-v1.schema.json` にワーカ別の欄は無く、写像は #1100 で行う。

## 現行経路との既知の差分

`handle_connection_with_peer_addr` を使うため、`run_until` 内部の経路と次の点が違う。

- permit を受け取らない。接続上限はスパイク側のセマフォで強制する。順序は accept → permit（現行は permit → accept）。待機中のワーカが共有枠を占有して接続先の偏りで上限未満でも受けられなくなるのを避けるためで、上限到達時は 1 ワーカにつき最大 1 本が accept 済みで待機する。
- 接続ごとに shutdown フラグの `Arc<AtomicBool>` を 1 個確保する。
- WS 世代キャンセル・診断シンク・graceful shutdown・rebind・`SessionDrain` を持たない（L3 本実装 #1126 の範囲）。
- 接続タスクは detached spawn（`JoinSet` で回収しない）。

## 既知の限界・注意

- Linux を正とする。macOS の `SO_REUSEPORT` は TCP を振り分けないため、分布の検査は Linux でのみ行う。
  非 unix では `--arm a` は起動に失敗する。
- `per-worker` で 1 ワーカが上限に達すると、他に空きがあっても、そのワーカへ振り分けられた新規接続は
  backlog で待たされる（偏りの問題そのもので、#1100 の計測対象）。
- `SO_REUSEPORT` は同一 UID の別プロセスが同じポートへ bind して接続を横取りできる。専用 UID で動かし、
  計測専用で外部へ公開しない。
- workspace のバージョンが上がると `--locked` が失敗する。
  `cargo update -p fandhe-backend-core --manifest-path benches/spikes/per-core/Cargo.toml` で lock を更新する。
