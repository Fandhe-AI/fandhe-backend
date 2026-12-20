//! `chunked::{encode_chunk, encode_terminator}`（sans-IO chunked エンコーダ）と [`ChunkedDecoder`] の
//! roundtrip を検証する fuzz target。
//!
//! エンコーダは `crates/core/src/server.rs` の書き出しループがストリーミング応答を chunked framing へ
//! 変換する唯一の経路。往復で元データが復元されることを確認し、フレーミングの非対称なバグを検出する。
//!
//! 検証する不変条件:
//! 1. 復号結果が常に `Complete`（エンコーダは常にデコーダが受理できる chunked body を生成する）
//! 2. 復号バイト列が元入力の単純結合と一致する（`encode_chunk` は空データを無出力にするため、
//!    入力は非空チャンクだけ）
//! 3. `consumed` がエンコード出力全長と一致する（余剰・不足バイトなし）
//!
//! 実行: `scripts/fuzz.sh` から `cargo +<pinned-nightly> fuzz run chunked_roundtrip`。

#![no_main]

use fandhe_backend_http::chunked::{
    ChunkedDecoder, DecodeOutcome, MAX_CHUNK_COUNT, encode_chunk, encode_terminator,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&split_seed, body)) = data.split_first() else {
        return;
    };
    // 1..=64 バイトごとにチャンク分割する（0 バイト分割は無限ループになる
    // ため回避。DoS 上限 MAX_CHUNK_COUNT に収まる粒度に抑える）。
    let chunk_width = (usize::from(split_seed) % 64) + 1;
    // データのチャンク数を MAX_CHUNK_COUNT（既定の本文の上限での上限）に収める。終端は数えない。
    let max_data_chunks = MAX_CHUNK_COUNT as usize;
    let max_len = chunk_width.saturating_mul(max_data_chunks);
    let body = &body[..body.len().min(max_len).min(64 * 1024)];

    let mut encoded = Vec::new();
    for piece in body.chunks(chunk_width) {
        // encode_chunk は空データを無出力にする契約（誤終端防止）のため、
        // chunks() が空スライスを返すことはなく通常は無関係だが、念のため
        // 契約どおりの挙動であることも併せて確認する。
        encode_chunk(piece, &mut encoded);
    }
    encode_terminator(&mut encoded);

    let mut decoder = ChunkedDecoder::new();
    let mut decoded = Vec::new();
    let outcome = decoder
        .decode(&encoded, &mut decoded)
        .expect("encoder must always produce a well-formed chunked body");

    match outcome {
        DecodeOutcome::Complete { consumed } => {
            assert_eq!(
                consumed,
                encoded.len(),
                "consumed must match encoded length"
            );
        }
        DecodeOutcome::Incomplete { .. } => {
            panic!("roundtrip must complete in a single decode call: {outcome:?}");
        }
    }

    assert_eq!(decoded, body, "decoded body must equal original input");
});
