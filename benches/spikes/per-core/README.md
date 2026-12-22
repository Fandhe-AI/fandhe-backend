# per-core-spike（S1 腕 (a)・腕 (b)）

OS スレッドごとに `current_thread` ランタイムと `SO_REUSEPORT` リスナーを持ち、accept も
接続処理もスレッド内で完結させる実行モデルのスパイク（イシュー #1098、性能改善計画 v4 の S1）。
standalone workspace・`publish = false` で、公開クレートの依存グラフ・`cargo package` に現れない。
腕 (b)（#1099）は `--arm b` で、acceptor 1 か所で accept しワーカへ配る構成を足した。
共通モジュール（handler / stats / limits / cli）と腕 (a) の出力形式は変えていない。

## 使い方

```text
cargo build --release --locked --manifest-path benches/spikes/per-core/Cargo.toml
BIND_ADDR=127.0.0.1:3003 benches/spikes/per-core/target/release/per-core-spike --arm a --workers 4
per-core-spike --print-config        # 設定ダンプのみ出して終了
```

| 引数 | 意味 |
|------|------|
| `--arm a\|b\|baseline` | a: `SO_REUSEPORT` 腕。b: 1 か所で accept して配る腕（下記）。baseline: tokio multi-thread + 現行 `Server::bind().run()`（同一バイナリ・同一ハンドラ） |
| `--workers N` | 1..=1024。既定は `available_parallelism` |
| `--pin` | ワーカ i を CPU i へ固定（Linux のみ有効。macOS では `pinned:false` になる。`--arm baseline` とは併用不可で CLI が拒否する） |
| `--conn-limit shared\|per-worker` | 接続上限 10,000 を全ワーカ共有（既定）かワーカ別 `ceil(10000/N)` にするか。per-worker は比較専用で、ダンプの `max_connections` が golden と一致しないため Go 判定の根拠に使わない。baseline・腕 b との組み合わせは起動時エラー |
| `--dispatch least-conn\|round-robin` | 腕 b のみ。既定 least-conn（active 最小のワーカへ。同値は巡回）。他腕との併用は起動時エラー |
| `--worker-rt current-thread\|local` | 腕 b のみ。既定 current-thread（腕 a と同じ）。local は `LocalRuntime` + `spawn_local`（#589 の `LocalSet` 案相当の比較用） |
| `--count-requests on\|off` | ワーカ別の処理件数カウント。off で core-bench と同条件になる |
| `--ac13` | AC13 用の追加エンドポイント（`/slow`・`/compress`・`/ws`）と、#1238 の計測補助（`/wid`: 応答したスレッド名、`/baff`: `spawn_blocking` スレッドの許可 CPU 一覧、`/spawn`・`/spawn4`: ハンドラ内の `tokio::spawn` を 1 本・4 本）を有効にする |
| `--max-connections N` | 同時接続の総上限（1..=1,000,000）。既定は 10,000（#1238 の c=16384 の計測用。指定時は golden と一致しない） |
| `--blocking-threads N` | 各ランタイムの `spawn_blocking` プールのスレッド数上限（1..=4096）。既定は tokio の 512（#1238 の圧縮 p99 の切り分け用） |
| `--bind ADDR` / `BIND_ADDR` | 既定 `127.0.0.1:3003`（ループバック）。ポート 0 は 1 本目の実ポートへ残りを揃える |
| `--stats-interval-secs S` / `--stats-file PATH` | 周期出力 / ファイルへの原子的書き出し |

SIGTERM / SIGINT で最終統計を stdout（と `--stats-file`）へ出して終了する。graceful drain はしない。
ハンドラは `crates/core/examples/core-bench.rs` と同一の 4 エンドポイント（複製。変更時は両方を直す）。

## 出力

- 設定ダンプ: 起動時（腕 a は起動成功後）に stdout へ JSON 1 行（`{"kind":"config",...}`）。各値に出所 `source` を付ける。
  - `server-limits`: 起動する腕が使う `Server`（`handler::server_for`）の `Server::limits()` から読んだ値。
    設定で変えた値も出る
  - `http-const`: `Server::limits()` に無い、`fandhe_backend_http` の公開定数
  - `spike`: スパイクが自分で持つ値。接続上限と listen backlog は、腕 a・b では `spike`、`Server` に任せる
    baseline では `server-limits`。core に対応する既定値があるものは、同じ値かをテスト
    （`limits::tests::spike_values_match_core_defaults`）で確かめる

  上限系の設定メソッドは、baseline の `--max-connections` のほかは呼ばず、既定値を使う。

  次の値は記録に出るが、このスパイクでは適用されない:
  - `shutdown_grace_period_ms`: 腕 a・b は適用しない（停止の処理が `Server` を通らない）。baseline も、
    シグナルで `Server` を止めずにプロセスを終えるため使わない
  - `max_cookie_*`・`max_form_*`・`max_query_*`: Cookie・フォーム・クエリの解析を呼ぶハンドラが無い
- 統計: `{"kind":"stats",...}`。`per_worker`（accepted / active / peak_active / requests など）、
  `total`、`skew`（最大 / 平均。平均 0 は null）。baseline は単一系列で `per_worker` は 1 要素。baseline は接続系カウンタ（accepted / active / peak_active / nodelay_errors / accept_errors）を計測しないため null（0 ではなく未計測）で、`total.accepted` と `skew.accepted_max_over_mean` も null。`requests` のみ数える。
  `benches/schema/bench-result-v1.schema.json` にワーカ別の欄は無く、写像は #1100 で行う。

## 腕 (b) の構成

- acceptor 専用 OS スレッド（`current_thread`、固定しない）が listener 1 本（`SO_REUSEPORT` なし）で accept する。
  `set_nodelay` の後に `into_std` で reactor から外し、ワーカごとの有界 `tokio::sync::mpsc`
  （容量 1024）へ `std::net::TcpStream` を `try_reserve` + `send` で 1 hop 渡す。
- ワーカは N 本の OS スレッド。受信したらワーカのランタイム内で `from_std` し、腕 (a) と同じ
  `handle_connection_with_peer_addr` で処理する（`--pin` はワーカ i を CPU i へ）。
- 接続上限 10,000 は acceptor 側の共有セマフォで強制する（permit → accept の順）。permit と active の
  ガードは接続と一緒に移動し、満杯・`from_std` 失敗・終了のどの経路でも drop で戻る。
  満杯のワーカは飛ばし、全ワーカが満杯なら待たずに接続を閉じる（`dispatch_rejected`）。
- `accepted` / `active` / `peak_active` は acceptor が配布時点で数えた割当数で、least-conn の判定にも使う。
  `requests` はワーカが数える。

### 受け渡し行

stats 行の直後に `{"kind":"handoff","arm":"b",...}` を出す（`--stats-file` には 2 行を書く）。
`acceptor`（accepted / accept_errors / detach_errors / dispatch_rejected）と、ワーカ別の
`count` / `ns_sum` / `ns_max` / `errors` / `buckets`（`[下限 ns, 件数]`、log2、非 0 のみ）。
計測区間は accept が戻った直後から、ワーカでの `from_std` 成功直後まで（`set_nodelay`・`into_std`・
チャネル待ち・ワーカの起床・reactor 登録を含む 1 hop の費用）。接続 1 本あたり `Instant::now()` 2 回で
常時有効。結果 JSON スキーマへの写像は #1100 で行う。腕 (a)・baseline の出力は変えていない。

### 腕 (a) との差

- スレッド数は N + 1（acceptor は固定しない）。設定ダンプに `spike.acceptor_pinned = false`。
- `--conn-limit per-worker` は腕 b で受け付けない（総上限は acceptor が握る構成で、腕 (a) の偏り観察用の
  設定が意味を持たないため）。
- ワーカのランタイムは既定で腕 (a) と同じ。`--worker-rt local` だけ異なり、`spike.worker_runtime` に出る。
- 腕 (a) と同じく graceful drain・rebind・WS 世代キャンセル・`SessionDrain` を持たない。

## 現行経路との既知の差分

`handle_connection_with_peer_addr` を使うため、`run_until` 内部の経路と次の点が違う。

- permit を受け取らない。接続上限はスパイク側のセマフォで強制する。腕 (b) は permit → accept の順、腕 (a) は共有枠をアイドルなワーカが占有しないよう accept → permit の順（上限中はワーカごとに accept 済み 1 接続が待つ）。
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
