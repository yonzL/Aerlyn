//! Keep the dependency-free binding contract in sync with the engine.
//!
//! 2.0.0 起这里是**全量遍历**，不是「挑几个」：`aerlyn-contract` 的
//! `FEATURE_BITS` / `VIDEO_BITS` / `FIXED_LENS` 登记表必须与引擎常量逐项相等，
//! 且引擎的 `FeatureCaps::ALL` / `VideoCaps::ALL` 的置位数必须等于登记表条数。
//!
//! 最后这条是新增能力位时唯一的自动绊线：往 `src/caps.rs` 加了位与常量、
//! 却没同步 `aerlyn-contract` 与 `protocol.md` §5.1，计数就会对不上。

use std::collections::BTreeMap;

use aerlyn_contract as c;
use aerlyn_wire::channel::MAX_HANDSHAKE_CONTROL_LEN;
use aerlyn_wire::data::{AudioHeader, ClipAck, CursorPos, CursorState};
use aerlyn_wire::message::FrameAck;
use aerlyn_wire::plane::NetReport;
use aerlyn_wire::{
    FeatureCaps, VideoCaps, MAX_CONTROL_LEN, MAX_FRAME_LEN, MAX_INPUT_EVENTS,
    MAX_PENDING_DATAGRAM_FRAMES, MAX_RECTS, MAX_VIDEO_FRAGMENTS, MEDIA_HEADER_LEN,
    VIDEO_DATAGRAM_HEADER, VIDEO_DATAGRAM_MTU,
};

/// 协议身份常量：2.x 全程不变。
#[test]
fn wire_identity_is_frozen_for_2x() {
    assert_eq!(c::PROTO_VERSION, aerlyn_wire::PROTO_VERSION);
    assert_eq!(c::PROTO_VERSION, 400);
    assert_eq!(c::ALPN, aerlyn_wire::ALPN);
    assert_eq!(c::ALPN_TCP, aerlyn_wire::ALPN_TCP);
}

fn contract_bits(table: &[(&str, u64)]) -> BTreeMap<String, u64> {
    let map: BTreeMap<String, u64> = table.iter().map(|(n, b)| ((*n).to_owned(), *b)).collect();
    assert_eq!(
        map.len(),
        table.len(),
        "登记表有重复的能力位名称（{table:?}）"
    );
    let distinct: BTreeMap<u64, &str> = table.iter().map(|(n, b)| (*b, *n)).collect();
    assert_eq!(
        distinct.len(),
        table.len(),
        "登记表有重复的能力位号（{table:?}）"
    );
    map
}

#[test]
fn video_bits_are_fully_registered() {
    let contract = contract_bits(c::VIDEO_BITS);
    let engine: BTreeMap<String, u64> = [
        ("VIDEO_H264", aerlyn_wire::VIDEO_H264),
        ("VIDEO_H265", aerlyn_wire::VIDEO_H265),
        ("VIDEO_VP8", aerlyn_wire::VIDEO_VP8),
        ("VIDEO_VP9", aerlyn_wire::VIDEO_VP9),
        ("VIDEO_AV1", aerlyn_wire::VIDEO_AV1),
        ("VIDEO_RAW", aerlyn_wire::VIDEO_RAW),
    ]
    .into_iter()
    .map(|(n, b)| (n.to_owned(), b))
    .collect();
    assert_eq!(contract, engine, "aerlyn-contract 的 VIDEO_BITS 与引擎漂移");
    assert_eq!(
        VideoCaps::ALL.bits().count_ones() as usize,
        engine.len(),
        "VideoCaps::ALL 的置位数与登记表条数不等：新增视频位必须同步 aerlyn-contract"
    );
}

#[test]
fn feature_bits_are_fully_registered() {
    let contract = contract_bits(c::FEATURE_BITS);
    let engine: BTreeMap<String, u64> = [
        ("FEATURE_PRIVACY", aerlyn_wire::FEATURE_PRIVACY),
        ("FEATURE_DISPLAY_MODES", aerlyn_wire::FEATURE_DISPLAY_MODES),
        ("FEATURE_TEXT_INPUT", aerlyn_wire::FEATURE_TEXT_INPUT),
        ("FEATURE_PREVIEW", aerlyn_wire::FEATURE_PREVIEW),
        (
            "FEATURE_RESOLUTION_PREF",
            aerlyn_wire::FEATURE_RESOLUTION_PREF,
        ),
        ("FEATURE_FPS15", aerlyn_wire::FEATURE_FPS15),
        ("FEATURE_BANDWIDTH", aerlyn_wire::FEATURE_BANDWIDTH),
        ("FEATURE_FILE_BROWSER", aerlyn_wire::FEATURE_FILE_BROWSER),
        (
            "FEATURE_FILE_CLIPBOARD",
            aerlyn_wire::FEATURE_FILE_CLIPBOARD,
        ),
        (
            "FEATURE_SEMANTIC_CURSOR",
            aerlyn_wire::FEATURE_SEMANTIC_CURSOR,
        ),
        ("FEATURE_IME_INPUT", aerlyn_wire::FEATURE_IME_INPUT),
        ("FEATURE_PEN_INPUT", aerlyn_wire::FEATURE_PEN_INPUT),
        (
            "FEATURE_KEYBOARD_LAYOUT",
            aerlyn_wire::FEATURE_KEYBOARD_LAYOUT,
        ),
        ("FEATURE_CLIP_ORIGIN", aerlyn_wire::FEATURE_CLIP_ORIGIN),
        (
            "FEATURE_REF_INVALIDATION",
            aerlyn_wire::FEATURE_REF_INVALIDATION,
        ),
        ("FEATURE_FEC_TAIL", aerlyn_wire::FEATURE_FEC_TAIL),
        ("FEATURE_FEC_RS", aerlyn_wire::FEATURE_FEC_RS),
        ("FEATURE_DATAGRAM", aerlyn_wire::FEATURE_DATAGRAM),
        ("FEATURE_MTU1100", aerlyn_wire::FEATURE_MTU1100),
        ("FEATURE_SINGLE_STREAM", aerlyn_wire::FEATURE_SINGLE_STREAM),
    ]
    .into_iter()
    .map(|(n, b)| (n.to_owned(), b))
    .collect();
    assert_eq!(
        contract, engine,
        "aerlyn-contract 的 FEATURE_BITS 与引擎漂移"
    );
    assert_eq!(
        FeatureCaps::ALL.bits().count_ones() as usize,
        engine.len(),
        "FeatureCaps::ALL 的置位数与登记表条数不等：新增功能位必须同步 aerlyn-contract"
    );
}

#[test]
fn fixed_lengths_are_fully_registered() {
    let engine: BTreeMap<String, usize> = [
        ("FRAME_HEADER_LEN", aerlyn_wire::channel::FRAME_HEADER_LEN),
        ("MAX_CONTROL_LEN", MAX_CONTROL_LEN),
        ("MAX_HANDSHAKE_CONTROL_LEN", MAX_HANDSHAKE_CONTROL_LEN),
        ("MAX_FRAME_LEN", MAX_FRAME_LEN),
        ("MEDIA_HEADER_LEN", MEDIA_HEADER_LEN),
        ("STREAM_HELLO_LEN", aerlyn_wire::plane::StreamHello::LEN),
        ("STREAM_END_LEN", aerlyn_wire::plane::StreamEnd::LEN),
        (
            "FILE_CHUNK_HEADER_LEN",
            aerlyn_wire::FileChunkHeader { offset: 0 }.encode().len(),
        ),
        ("FILE_ACK_LEN", aerlyn_wire::FileAck::LEN),
        ("FILE_END_LEN", aerlyn_wire::FileEnd::LEN),
        (
            "FILE_CHUNK_ZSTD_LEN",
            aerlyn_wire::plane::FileChunkZstd::LEN,
        ),
        (
            "FILE_RESUME_HINT_LEN",
            aerlyn_wire::plane::FileResumeHint::LEN,
        ),
        (
            "CURSOR_SHAPE_HEADER_LEN",
            aerlyn_wire::plane::CursorShapeHeader::LEN,
        ),
        ("CURSOR_RESET_LEN", aerlyn_wire::plane::CursorReset::LEN),
        ("CURSOR_POS_LEN", CursorPos::LEN),
        ("CURSOR_STATE_LEN", CursorState::LEN),
        ("AUDIO_FMT_LEN", aerlyn_wire::plane::AudioFmt::LEN),
        ("AUDIO_HEADER_LEN", AudioHeader::LEN),
        ("FRAME_ACK_LEN", FrameAck::LEN),
        ("NET_REPORT_LEN", NetReport::LEN),
        ("SLICE_NACK_LEN", aerlyn_wire::plane::SliceNack::LEN),
        ("CLIP_DATA_HEADER_LEN", 10),
        ("CLIP_ACK_LEN", ClipAck::new(0, 0, 0).encode().len()),
        ("VIDEO_DATAGRAM_HEADER_LEN", VIDEO_DATAGRAM_HEADER),
        ("VIDEO_DATAGRAM_MTU", VIDEO_DATAGRAM_MTU),
    ]
    .into_iter()
    .map(|(n, v)| (n.to_owned(), v))
    .collect();

    let contract: BTreeMap<String, usize> = c::FIXED_LENS
        .iter()
        .map(|(n, v)| ((*n).to_owned(), *v))
        .collect();
    assert_eq!(contract.len(), c::FIXED_LENS.len(), "FIXED_LENS 有重复名称");
    assert_eq!(contract, engine, "aerlyn-contract 的 FIXED_LENS 与引擎漂移");
}

/// 上限常量不在长度登记表里，单独锁住：它们决定内存上界，改动必须有意识。
#[test]
fn upper_bounds_match_engine() {
    assert_eq!(c::MAX_RECTS, MAX_RECTS);
    assert_eq!(c::MAX_INPUT_EVENTS, MAX_INPUT_EVENTS);
    assert_eq!(c::MAX_VIDEO_FRAGMENTS, MAX_VIDEO_FRAGMENTS);
    assert_eq!(c::MAX_PENDING_DATAGRAM_FRAMES, MAX_PENDING_DATAGRAM_FRAMES);
    assert_eq!(
        c::MAX_CLIP_TOTAL_BYTES,
        aerlyn_wire::control::MAX_CLIP_TOTAL_BYTES
    );
}

#[test]
fn control_plane_bounds_match_engine() {
    assert_eq!(c::PRIVACY_REASON_MAX, aerlyn_wire::MAX_PRIVACY_REASON);
    assert_eq!(c::PREVIEW_MAX_FPS, aerlyn_wire::PREVIEW_MAX_FPS);
    assert_eq!(c::PREVIEW_MAX_KBPS, aerlyn_wire::PREVIEW_MAX_KBPS);
    assert_eq!(c::PREVIEW_MAX_DIM, aerlyn_wire::PREVIEW_MAX_DIM);
    assert_eq!(c::PREVIEW_QUALITY_MAX, aerlyn_wire::PREVIEW_QUALITY_MAX);
    assert_eq!(
        c::CURSOR_SEMANTIC_MAX,
        aerlyn_wire::data::cursor_semantic::NO_DROP
    );
}
