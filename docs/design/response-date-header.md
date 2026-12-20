# 応答への `Date` ヘッダ付与の設計

イシュー #1064（PR #1162）。RFC 9110 6.6.1 は、時計を持つオリジンサーバが 1xx・5xx 以外の
すべての応答に `Date` を付けることを求める（5xx は付与が望ましい）。本書は付与方式の設計判断と、
`scripts/extension-closure-gate.sh` が拡張点の外（E 判定）と分類したファイルの閉包の理由記載
（`docs/design/dependency-graph-contract.md` 4 節）を記録する。

## 1. 設計判断

- **付与範囲**: 2xx〜5xx に付ける。WebSocket の 101 には付けない（それ以外の 1xx は送らない。#1363）。通常応答・ゲート拒否応答・
  chunked / HTTP/1.0 のストリーミング応答のヘッド・コアが直接返す一発エラー応答（400・501・503 等）の
  すべての経路が対象。
- **利用者設定の優先**: ハンドラ・`Interceptor` 等が `Date` を設定済みなら上書きも重複もしない
  （応答にちょうど 1 行）。
- **責務分離**: `crates/http` は時計に触れない純関数（IMF-fixdate の整形と、`Date` を付けた直列化）
  のみを持つ。時刻の取得と、秒単位の thread-local キャッシュ（同一秒内の再整形を避ける）は
  `crates/core` が持つ。これにより http 層の sans-IO 性とテストの決定性を保つ。
- **依存・unsafe**: 新規依存なし。`unsafe` なし。整形は手書き（`write_decimal` と同様の方針）。
- **互換性**: 既存の公開 API（`Response::serialize` 等）は非破壊。`Date` を付ける直列化は
  追加 API として提供する。
- **テスト**: `crates/core/tests/date_header.rs` が全経路で `Date` 行を除いた応答全体を期待値と
  完全一致で検証する（`Date` は書式のみ検証して取り除く）。値の整形は `crates/http/src/date.rs` の
  単体テストが固定値で検証する。

## 2. 拡張点の閉包に関する理由記載

1. **対象コミット/PR**: PR #1162（#1064）、コミット `33e7c643`・`5e1a2c9c`
2. **E ファイルパス**:
   - `crates/core/src/date.rs`
   - `crates/core/src/send_buffer.rs`
   - `crates/http/src/date.rs`
   - `crates/http/src/lib.rs`
   - `crates/http/src/response.rs`
   - `CHANGELOG.md`
   - `benches/microbench/baseline.json`
   - `benches/microbench/src/main.rs`
3. **閉じない理由**: `Date` は全応答に付く HTTP の基本ヘッダである。4 種の拡張点
   （`Middleware` / `UpgradeHandler` / `RequestGate` / `Interceptor`）はいずれも利用者が任意に
   登録する差し込み口であり、フレームワークが RFC 準拠のために必ず付ける共通ヘッダをそこへ載せると、
   登録しない構成で `Date` が欠落する。またコアが直接返す一発エラー応答はどの拡張点も通らない。
   よって付与はコアの直列化経路（`crates/http` の直列化と `crates/core` の送信経路）に置く必要があり、
   `extension-closure-check.sh` の A〜D（プラグインクレート内・コア側許容シーム等）のいずれにも
   収まらず E 判定となる。`benches/microbench/*` は直列化のアロケーション計測のベースライン追随で、
   `benches/*` が D に含まれない既知の運用上のギャップ（`dependency-graph-contract.md` 4.3 節）による。
4. **正当性根拠**: プラグイン実装ロジックの漏出ではなく、コア固有の責務（HTTP/1.1 の応答直列化）の
   変更である。依存方向（`server → routes → http`）は変わらず、`http` は時計に依存しない。
   新規依存・`unsafe` はなく、4 種の拡張点のシグネチャ・評価順序は不変。`CHANGELOG.md` は
   利用者向け変更記録、`microbench` は計測の追随であり、いずれも拡張点契約に影響しない。
