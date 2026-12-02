//! Stable, binding-friendly constants for Aerlyn Wire.
//!
//! This crate intentionally has no dependencies, no state machine and no
//! transport. Swift/Kotlin/JS bindings can consume these values without
//! pulling in the Rust protocol engine.
//!
//! 2.0.0 起这里是**全量登记**：能力位与固定长度都进 [`FEATURE_BITS`] /
//! [`VIDEO_BITS`] / [`FIXED_LENS`]，`tests/contract_sync.rs` 逐项与引擎比对。
//! 新增能力位必须三处同步：`docs/architecture/protocol.md` §5.1、`src/caps.rs`、
//! 本文件（含登记表），否则 `contract_sync` 失败。

pub const PROTO_VERSION: u32 = 400;
pub const ALPN: &str = "aerlyn/4";
pub const ALPN_TCP: &str = "aerlyn/4-tcp";

// ---- 分帧与通道 ----
pub const FRAME_HEADER_LEN: usize = 9;
pub const MAX_CONTROL_LEN: usize = 1 << 20;
pub const MAX_HANDSHAKE_CONTROL_LEN: usize = 128 << 10;
pub const MAX_FRAME_LEN: usize = 16 << 20;

// ---- 固定头长度 ----
pub const MEDIA_HEADER_LEN: usize = 36;
pub const MAX_RECTS: usize = 27;
pub const STREAM_HELLO_LEN: usize = 14;
pub const STREAM_END_LEN: usize = 1;
pub const FILE_CHUNK_HEADER_LEN: usize = 8;
pub const FILE_ACK_LEN: usize = 10;
pub const FILE_END_LEN: usize = 32;
pub const FILE_CHUNK_ZSTD_LEN: usize = 12;
pub const FILE_RESUME_HINT_LEN: usize = 12;
pub const CURSOR_SHAPE_HEADER_LEN: usize = 15;
pub const CURSOR_RESET_LEN: usize = 2;
pub const CURSOR_POS_LEN: usize = 15;
pub const CURSOR_STATE_LEN: usize = 22;
pub const AUDIO_FMT_LEN: usize = 7;
pub const AUDIO_HEADER_LEN: usize = 12;
pub const FRAME_ACK_LEN: usize = 20;
pub const NET_REPORT_LEN: usize = 18;
pub const SLICE_NACK_LEN: usize = 12;
pub const CLIP_DATA_HEADER_LEN: usize = 10;
pub const CLIP_ACK_LEN: usize = 10;
pub const VIDEO_DATAGRAM_HEADER_LEN: usize = 20;
pub const VIDEO_DATAGRAM_MTU: usize = 1100;

// ---- 上限 ----
pub const MAX_INPUT_EVENTS: usize = 16;
pub const MAX_VIDEO_FRAGMENTS: u16 = 1024;
pub const MAX_PENDING_DATAGRAM_FRAMES: usize = 8;

// ---- 控制面约束 ----
pub const PRIVACY_REASON_MAX: usize = 256;
pub const PREVIEW_MAX_FPS: u16 = 240;
pub const PREVIEW_MAX_KBPS: u32 = 1_000_000;
pub const PREVIEW_MAX_DIM: u16 = 8192;
pub const PREVIEW_QUALITY_MAX: u8 = 3;
pub const MAX_CLIP_TOTAL_BYTES: u64 = 64 << 20;

/// Highest built-in semantic cursor value (0..=28).
pub const CURSOR_SEMANTIC_MAX: u16 = 28;

// ---- 视频能力位 ----
pub const VIDEO_H264: u64 = 1 << 12;
pub const VIDEO_H265: u64 = 1 << 13;
pub const VIDEO_VP8: u64 = 1 << 14;
pub const VIDEO_VP9: u64 = 1 << 15;
pub const VIDEO_AV1: u64 = 1 << 16;
pub const VIDEO_RAW: u64 = 1 << 34;

// ---- 功能能力位 ----
pub const FEATURE_PRIVACY: u64 = 1 << 40;
pub const FEATURE_DISPLAY_MODES: u64 = 1 << 41;
pub const FEATURE_TEXT_INPUT: u64 = 1 << 42;
pub const FEATURE_PREVIEW: u64 = 1 << 43;
pub const FEATURE_RESOLUTION_PREF: u64 = 1 << 44;
pub const FEATURE_FPS15: u64 = 1 << 45;
pub const FEATURE_BANDWIDTH: u64 = 1 << 46;
pub const FEATURE_FILE_BROWSER: u64 = 1 << 47;
pub const FEATURE_FILE_CLIPBOARD: u64 = 1 << 48;
/// Feature bit for `CURSOR_STATE`.
pub const FEATURE_SEMANTIC_CURSOR: u64 = 1 << 49;
/// IME composition events (2.2.0).
pub const FEATURE_IME_INPUT: u64 = 1 << 53;
/// Pen input events (2.2.0).
pub const FEATURE_PEN_INPUT: u64 = 1 << 54;
/// `KeyboardLayout` declaration (2.2.0).
pub const FEATURE_KEYBOARD_LAYOUT: u64 = 1 << 55;
/// `ClipOffer.origin` loop suppression (2.2.0).
pub const FEATURE_CLIP_ORIGIN: u64 = 1 << 56;
/// `RequestReference` reference invalidation ranges (2.3.0).
pub const FEATURE_REF_INVALIDATION: u64 = 1 << 57;
/// `FRAME_TAIL` tail self-description (2.4.0).
pub const FEATURE_FEC_TAIL: u64 = 1 << 58;
/// Reed-Solomon erasure parity (2.4.0).
pub const FEATURE_FEC_RS: u64 = 1 << 59;
/// QUIC DATAGRAM planes (2.5.0).
pub const FEATURE_DATAGRAM: u64 = 1 << 50;
/// 1100 B DATAGRAM MTU (2.5.0).
pub const FEATURE_MTU1100: u64 = 1 << 51;
/// Single-stream transport (2.5.0).
pub const FEATURE_SINGLE_STREAM: u64 = 1 << 52;

/// 视频能力位登记表：`(名称, 位)`。
pub const VIDEO_BITS: &[(&str, u64)] = &[
    ("VIDEO_H264", VIDEO_H264),
    ("VIDEO_H265", VIDEO_H265),
    ("VIDEO_VP8", VIDEO_VP8),
    ("VIDEO_VP9", VIDEO_VP9),
    ("VIDEO_AV1", VIDEO_AV1),
    ("VIDEO_RAW", VIDEO_RAW),
];

/// 功能能力位登记表：`(名称, 位)`。**不得复用位号、不得删除条目。**
pub const FEATURE_BITS: &[(&str, u64)] = &[
    ("FEATURE_PRIVACY", FEATURE_PRIVACY),
    ("FEATURE_DISPLAY_MODES", FEATURE_DISPLAY_MODES),
    ("FEATURE_TEXT_INPUT", FEATURE_TEXT_INPUT),
    ("FEATURE_PREVIEW", FEATURE_PREVIEW),
    ("FEATURE_RESOLUTION_PREF", FEATURE_RESOLUTION_PREF),
    ("FEATURE_FPS15", FEATURE_FPS15),
    ("FEATURE_BANDWIDTH", FEATURE_BANDWIDTH),
    ("FEATURE_FILE_BROWSER", FEATURE_FILE_BROWSER),
    ("FEATURE_FILE_CLIPBOARD", FEATURE_FILE_CLIPBOARD),
    ("FEATURE_SEMANTIC_CURSOR", FEATURE_SEMANTIC_CURSOR),
    ("FEATURE_IME_INPUT", FEATURE_IME_INPUT),
    ("FEATURE_PEN_INPUT", FEATURE_PEN_INPUT),
    ("FEATURE_KEYBOARD_LAYOUT", FEATURE_KEYBOARD_LAYOUT),
    ("FEATURE_CLIP_ORIGIN", FEATURE_CLIP_ORIGIN),
    ("FEATURE_REF_INVALIDATION", FEATURE_REF_INVALIDATION),
    ("FEATURE_FEC_TAIL", FEATURE_FEC_TAIL),
    ("FEATURE_FEC_RS", FEATURE_FEC_RS),
    ("FEATURE_DATAGRAM", FEATURE_DATAGRAM),
    ("FEATURE_MTU1100", FEATURE_MTU1100),
    ("FEATURE_SINGLE_STREAM", FEATURE_SINGLE_STREAM),
];

/// 固定长度登记表：`(名称, 字节数)`。
pub const FIXED_LENS: &[(&str, usize)] = &[
    ("FRAME_HEADER_LEN", FRAME_HEADER_LEN),
    ("MAX_CONTROL_LEN", MAX_CONTROL_LEN),
    ("MAX_HANDSHAKE_CONTROL_LEN", MAX_HANDSHAKE_CONTROL_LEN),
    ("MAX_FRAME_LEN", MAX_FRAME_LEN),
    ("MEDIA_HEADER_LEN", MEDIA_HEADER_LEN),
    ("STREAM_HELLO_LEN", STREAM_HELLO_LEN),
    ("STREAM_END_LEN", STREAM_END_LEN),
    ("FILE_CHUNK_HEADER_LEN", FILE_CHUNK_HEADER_LEN),
    ("FILE_ACK_LEN", FILE_ACK_LEN),
    ("FILE_END_LEN", FILE_END_LEN),
    ("FILE_CHUNK_ZSTD_LEN", FILE_CHUNK_ZSTD_LEN),
    ("FILE_RESUME_HINT_LEN", FILE_RESUME_HINT_LEN),
    ("CURSOR_SHAPE_HEADER_LEN", CURSOR_SHAPE_HEADER_LEN),
    ("CURSOR_RESET_LEN", CURSOR_RESET_LEN),
    ("CURSOR_POS_LEN", CURSOR_POS_LEN),
    ("CURSOR_STATE_LEN", CURSOR_STATE_LEN),
    ("AUDIO_FMT_LEN", AUDIO_FMT_LEN),
    ("AUDIO_HEADER_LEN", AUDIO_HEADER_LEN),
    ("FRAME_ACK_LEN", FRAME_ACK_LEN),
    ("NET_REPORT_LEN", NET_REPORT_LEN),
    ("SLICE_NACK_LEN", SLICE_NACK_LEN),
    ("CLIP_DATA_HEADER_LEN", CLIP_DATA_HEADER_LEN),
    ("CLIP_ACK_LEN", CLIP_ACK_LEN),
    ("VIDEO_DATAGRAM_HEADER_LEN", VIDEO_DATAGRAM_HEADER_LEN),
    ("VIDEO_DATAGRAM_MTU", VIDEO_DATAGRAM_MTU),
];
