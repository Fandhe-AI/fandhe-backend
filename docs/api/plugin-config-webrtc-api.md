# WebRTC 系プラグイン設定 API リファレンス

[プラグイン設定 API](./plugin-config-api.md)（索引）の分冊。節番号は索引と共通。
全プラグインの早見表・横断の契約・セキュリティ観点は索引にある。

## 2.8 plugin-webrtc-proxy（`webrtc-proxy`）

WebRTC シグナリングの別プロセス切り出し型プロキシ。`POST /rtc/offer`（`OFFER_PATH` 定数）を upstream へ委譲する。攻撃表面をプロセス境界で分離でき、MVP 推奨。

| 項目 | 内容 |
|------|------|
| Config 型 | `ProxyConfig` |
| 構築・builder | `ProxyConfig::new(upstream_addr)` + `with_upstream_path` / `with_connect_timeout` / `with_request_timeout` / `with_max_offer_bytes` / `with_max_answer_bytes` |
| 既定値 | `upstream_path = "/rtc/offer"`、`connect_timeout = 3 秒`、`request_timeout = 5 秒`、`max_offer_bytes = max_answer_bytes = 64 KiB` |

- 注意: `RequestGate` は `webrtc` と同じく upstream への委譲より前に評価される（接続の枠と認証は 2.9 節の「接続の枠と認証ゲート」を参照）
- 注意: offer / answer 双方向にサイズ上限を持つ（upstream 応答の肥大もフェイルクローズで遮断）。`webrtc` feature と同時有効時は `webrtc-proxy` が優先評価される

## 2.9 plugin-webrtc（`webrtc`）

in-process WebRTC（`webrtc-rs` 0.21 系を直接依存）。`POST /rtc/offer` を同一プロセス内で処理する。

| 項目 | 内容 |
|------|------|
| Config 型 | `WebRtcConfig` |
| 構築・builder | `WebRtcConfig::new()` + `with_max_offer_bytes` / `with_max_peer_connections` / `with_signaling_timeout` / `with_udp_bind_addrs` / `with_data_channel_send_buffer_limit` / `with_max_data_channels_per_connection`（getter: `max_offer_bytes` / `max_peer_connections` / `signaling_timeout` / `udp_bind_addrs` / `data_channel_send_buffer_limit` / `max_data_channels_per_connection`） |
| 既定値 | `max_offer_bytes = 64 KiB`、`max_peer_connections = 64`、`signaling_timeout = 10 秒`、`udp_bind_addrs = ["0.0.0.0:0"]`（IPv4 のみ）、`max_data_channels_per_connection = 16`（1 接続あたり）、`data_channel_send_buffer_limit = 1 MiB`（データチャネル 1 本あたり） |
| drain API | `close_active_peers(&config, per_close_timeout)` / `drain_for_shutdown(&config, per_close_timeout)`（`drain` モジュール） |

- 注意（接続の枠と認証ゲート）: `POST /rtc/offer` は `RequestGate`、`UpgradeHandler` の後で処理される。ゲートが拒否すれば、枠の予約も `PeerConnection` の生成も起きない。枠は `max_peer_connections`（既定 64）で、満杯なら 503 `{"error":"peer_connection_limit_reached"}`、シグナリングの期限切れは 504 `{"error":"signaling_timeout"}`
  - 枠が戻るのは、`Closed` / `Failed` を検知したとき、期限切れ（504）、drain のとき、枠の予約後にシグナリングが失敗したとき（エラー応答）。`Disconnected` では戻らない。answer を受け取ったが接続しないピアは ICE が失敗と判定するまで、接続したピアは閉じるまで枠を持ち続ける
  - 認証しないと、匿名の要求だけで枠を使い切られ、全員が 503 になる。認証しても、1 人の利用者が枠を使い切ることは防げない（フレームワークに利用者ごとの上限はない）。利用者ごとの数は自作の `RequestGate` で数える
  - `JwtGate` / `TenantGate` にパスで絞る API はなく、全パスにかかる。`/rtc/offer` だけに認証をかけるには、`head.method() == "POST" && head.target() == "/rtc/offer"` と完全一致のときだけ内側のゲートの `check` に委ねる自作の `RequestGate` で包む（接頭辞一致にしない）。作り方は [拡張点ガイド](../guide/extension-points.md#requestgate-を自作する)
- 注意: データチャネルの動作はエコー固定で、アプリ独自の処理を登録する口はない
- 注意: `webrtc-rs` の依存ツリーが大きく攻撃表面が広いため、クレート境界で完全分離されている。まず `plugin-webrtc-proxy` の採用を検討すること
- 注意（UDP バインド）: ICE が使う UDP ソケットのバインドアドレスは `with_udp_bind_addrs` で指定する
  （webrtc 0.21 で必須化）。既定は `["0.0.0.0:0"]` で **IPv4 のみ**。0.17 系の既定は IPv4 と IPv6 の
  両方の候補を集めていたため、**0.21 系では既定が IPv4 のみに狭まる**。従来の挙動に戻すには
  `with_udp_bind_addrs(vec!["0.0.0.0:0".into(), "[::]:0".into()])` を明示する（バインドできなかった
  アドレスは webrtc 側でスキップされ、1 つでもバインドできれば接続は生成できる。IPv6 の無い環境での
  挙動を全環境では確認していないため、既定値には IPv6 を含めない保守的な選択とした）。
  ワイルドカードは「その系統の全 interface（ループバック・link-local 除く）」で、
  interface ごとに 1 ソケットがバインドされる。公開サービスでは待ち受ける interface を絞るために具体的な
  アドレスを渡すことを推奨する
- 注意（送信バッファ上限）: `with_data_channel_send_buffer_limit` はデータチャネル **1 本あたり** の送信
  バッファ上限（バイト）で、既定は 1 MiB。webrtc の既定（無制限）では遅い相手に対して送信が積み上がり
  メモリを使い続けるため、**既定が従来の無制限から 1 MiB に変わった**。N 本のチャネルを持つ接続は最大
  N × 上限を保持しうる（N は下の `with_max_data_channels_per_connection` で制限する）。さらに `max_peer_connections`（既定 64）個の接続分が掛かる。上限に達すると
  `DataChannel::send` が空きを待つバックプレッシャで、エラーも切断も起きない（待機中は受信も止まり、
  相手の送信も抑えられる）。単一メッセージが上限より大きくても、バッファが空なら送信される。
  `0` は無制限で、従来の挙動に戻せるが遅い相手によるメモリ枯渇のリスクを再び負う。他の `with_*` と同様に
  ビルダー内では値を検証しない
- 注意（データチャネル数上限）: `with_max_data_channels_per_connection` は 1 接続で**同時に開いている**
  データチャネル数の上限で、既定は 16（**従来の無制限からの挙動変更**）。上限を超えて相手が開いたチャネルは
  すぐ close し、接続と既存チャネルは維持する。閉じたチャネルの枠は空き、後から開き直せる。送信バッファ設定値の積は
  `max_peer_connections × max_data_channels_per_connection × data_channel_send_buffer_limit`（既定で
  64 × 16 × 1 MiB = 1 GiB）が目安で、上限超過の単一メッセージやその他のバッファは含まず、メモリ使用量の厳密な最大値ではない。`0` は無制限で、従来の挙動に戻せるがこの上限を失う。webrtc 0.21 時点では
  ストリーム数を設定する公開 API がないため、プラグイン側で計数して close している
- 注意（空リスト・ホスト名は拒否）: 他の `with_*` と同様に `WebRtcConfig` はビルダー内で値を検証しない
  （構築時 `Result` を返す型ではない）。各要素は `SocketAddr`（`ip:port`、IPv6 は `[ip]:port`）として
  解釈できなければならず、**ホスト名（`localhost:0` 等）は受け付けない**（webrtc 側で解決させると
  ブロッキングの名前解決がドライバ上で走るため）。空のリスト、または解釈できない要素が 1 つでも
  ある設定は既定値へ戻らず、`POST /rtc/offer` が枠の予約も `PeerConnection` の生成も行わずに
  `500`（`{"error":"peer_connection_init_failed"}`）で拒否する（枠も消費しない。フェイルクローズ）
- 注意: `close_active_peers` / `drain_for_shutdown` はいずれも `WebRtcConfig::registry`
  上のアクティブな `PeerConnection` を 1 接続あたり `per_close_timeout` の有界
  タイムアウトで並行に明示 close する（待ちの上限を超えても `close()` は中断せず完了まで続ける）。`drain_for_shutdown` のみ
  `WebRtcConfig::begin_terminal_drain` で以降の新規登録を拒否するフェイルクローズ
  判定を伴う（`close_active_peers` は rebind 用途を想定し新規登録は拒否しない）。
  コアの `SessionDrain`（`webrtc` feature ゲート、独立シーム）が最終 graceful
  shutdown・rebind の両経路から自動でこれらを呼ぶため、通常は利用側が直接呼ぶ
  必要はない（[`docs/design/ws-cancellation-propagation.md`](https://github.com/Fandhe-AI/fandhe-backend/blob/main/docs/design/ws-cancellation-propagation.md)
  10 節を参照）
