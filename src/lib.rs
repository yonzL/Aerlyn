//! aerlyn_wire：aerlyn V4 协议地基。service/client 只依赖本 crate，不依赖 UI/OS。
//!
//! 结构参考：
//! - RustDesk `libs/base/protos/message.proto` 的 `SupportedEncoding/Decoding`；
//! - Airhand `airhand-proto/src/session.rs` 的 `QualitySettings`；
//! - Airhand `airhand-proto/src/media.rs` 的 `VideoHeader`（保留未知 codec）。
//!
//! 本 crate 只做纯逻辑（无 IO、无编码器依赖）；真实 QUIC/TCP 由 `opsdesk-net` 实现。

/// Wire version carried in the handshake (the `4xx` line; `400` since 1.0.0).
pub const PROTO_VERSION: u32 = 400;
/// Primary ALPN.
pub const ALPN: &str = "aerlyn/4";
/// TCP downgrade ALPN.
pub const ALPN_TCP: &str = "aerlyn/4-tcp";

pub mod adaptive;
pub mod audio;
pub mod capabilities;
pub mod caps;
pub mod channel;
pub mod clipboard;
pub mod codec;
pub mod control;
pub mod data;
pub mod error;
pub mod ext;
pub mod fec;
pub mod fragment;
pub mod handshake;
pub mod idempotency;
pub mod input;
pub mod liveness;
pub mod machine;
pub mod media;
pub mod memory;
pub mod message;
pub mod path;
pub mod payload;
pub mod permission;
pub mod plane;
pub mod plane_message;
pub mod privacy;
pub mod quality;
pub mod redundancy;
pub mod session;
pub mod settings;
pub mod tickets;
pub mod timeouts;
pub mod timing;
pub mod transfer;
pub mod transport;
pub mod video_datagram;
pub mod viewer;

pub use adaptive::{
    arbitrate as arbitrate_video_advice, ContentAdvice, ContentController, ContentPolicy,
    ContentSample,
};
pub use audio::{
    AudioPacket, AudioRed, JitterBuffer, JitterStats, AUDIO_FRAME_MS, AUDIO_RATE,
    DEFAULT_TARGET_MS, MAX_JITTER_PACKETS, MAX_PTS_SKEW_US, MAX_RED_PACKETS, MAX_RED_PAYLOAD,
    MAX_SEQ_JUMP, MAX_TARGET_MS, MIN_TARGET_MS,
};
pub use capabilities::{CodecAbility, PreferCodec, SupportedDecoding, SupportedEncoding};
pub use caps::{
    bit_for, caps_for_tcp, from_bits as video_caps_from_bits, required_transport,
    transport_requirements_met, FeatureCaps, VideoCaps, FEATURE_BANDWIDTH, FEATURE_CLIP_ORIGIN,
    FEATURE_DATAGRAM, FEATURE_DISPLAY_MODES, FEATURE_FEC_RS, FEATURE_FEC_TAIL,
    FEATURE_FILE_BROWSER, FEATURE_FILE_CLIPBOARD, FEATURE_FPS15, FEATURE_IME_INPUT,
    FEATURE_KEYBOARD_LAYOUT, FEATURE_MTU1100, FEATURE_PEN_INPUT, FEATURE_PREVIEW, FEATURE_PRIVACY,
    FEATURE_REF_INVALIDATION, FEATURE_RESOLUTION_PREF, FEATURE_SEMANTIC_CURSOR,
    FEATURE_SINGLE_STREAM, FEATURE_TEXT_INPUT, TRANSPORT_FEATURES, VIDEO_AV1, VIDEO_H264,
    VIDEO_H265, VIDEO_RAW, VIDEO_VP8, VIDEO_VP9,
};
pub use channel::{
    Frame, CH_AUDIO, CH_CLIPBOARD, CH_CONTROL, CH_CURSOR, CH_FEEDBACK, CH_FILE, CH_INPUT, CH_VIDEO,
    MAX_CONTROL_LEN, MAX_FRAME_LEN,
};
pub use clipboard::{ClipBudget, CLIP_SESSION_BUDGET, MAX_CLIP_IN_FLIGHT};
pub use codec::{
    bit_depth, cap_flags, chroma, select_codec, Codec, CodecCap, SelectError, SelectedCodec,
    VideoConstraints,
};
pub use control::*;
pub use data::{
    AudioHeader, ClipAck, ClipDataHeader, CursorPos, CursorState, FileAck, FileChunkHeader,
    InputBatch, InputError, InputEvent, MAX_INPUT_EVENTS, MAX_INPUT_TEXT,
};
pub use error::{stage, stage_for_phase, ErrorClass, ErrorCode, ErrorInfo};
pub use ext::{ExtError, Extension, Extensions, MAX_EXTENSIONS, MAX_EXT_BYTES};
pub use fec::{FecError, FecRs, GF_POLY, MAX_RS_DATA, MAX_RS_PARITY};
pub use fragment::{
    fragment_video, FragmentError, ReassembledFrame, SliceRecovery, VideoReassembler,
    FRAGMENT_BYTES, MAX_FRAGMENTED_FRAME_BYTES, MAX_FRAGMENTS, SLICE_RECOVERY_MS,
};
pub use handshake::{
    client_handshake, client_resume, server_handshake, server_resume, server_resume_with_request,
    server_resume_with_validator, transcript, ClientConfig, HandshakeError, ServerConfig, Session,
    Signer, Verifier,
};
pub use idempotency::{
    Admit, IdempotencyTable, DEFAULT_IDEMPOTENCY_CAPACITY, DEFAULT_IDEMPOTENCY_WINDOW_MS,
};
pub use input::{merge as merge_input, phase as input_phase, InputQueue, PushResult};
pub use liveness::{
    InboundPingLimiter, LivenessMonitor, Probe, DEFAULT_LIVENESS_WINDOW_MS,
    DEFAULT_MAX_INBOUND_PINGS_PER_SEC, DEFAULT_MAX_MISSED,
};
pub use machine::{
    FileTask, MachineError, ResumeSnapshot, SessionMachine, Side, VideoSession, MAX_FILE_TASKS,
};
pub use media::{
    frame_flags, validate_extradata, ConfigError, FrameError, FrameHeader, MediaError, MediaHeader,
    Rect, FRAME_HEADER_LEN, MAX_RECTS, MEDIA_HEADER_LEN,
};
pub use memory::{pair, MemoryConnection};
pub use message::{
    AdjustReason, Auth, Bye, Challenge, CodecConfig, ControlMessage, DecodeError, FrameAck, Hello,
    MessageError, VideoAdjusted, VideoConfig, VideoReady, Welcome,
};
pub use payload::{
    AudioFrame, ClipData, CursorShape, FileChunk, FileChunkZstdPayload, FileErrorPayload,
    PayloadError, MAX_AUDIO_FRAME, MAX_CLIP_CHUNK, MAX_CURSOR_BYTES, MAX_CURSOR_DIM,
    MAX_FILE_CHUNK, MAX_FILE_ERROR_DETAIL,
};
pub use permission::{
    bits as permission_bits, ActionQueue, AuditEvent, AuditLog, PendingAction, PermissionError,
    PermissionSet, PermissionState, RateLimitPolicy, RateLimiter, RejectedAction, SessionRole,
    MAX_AUDIT_EVENTS,
};
pub use plane::FrameTail;
pub use plane::*;
pub use plane_message::{PlaneMessage, PlaneMessageError};
pub use privacy::PrivacyTracker;
pub use quality::QualityMode;
pub use redundancy::{parity_for as parity_for_loss, RedundancyController, RedundancyPolicy};
pub use session::{Role, SessionState};
pub use settings::{QualitySettings, VideoPriority};
pub use tickets::{TicketError, TicketStore};
pub use timeouts::{
    Deadline, TimeoutPhase, TimeoutPolicy, AUTH_WELCOME_TIMEOUT_MS, CHALLENGE_AUTH_TIMEOUT_MS,
    CHANNEL_HELLO_TIMEOUT_MS, CONNECT_TIMEOUT_MS, CONTROL_REQUEST_TIMEOUT_MS,
    HELLO_CHALLENGE_TIMEOUT_MS, TLS_TIMEOUT_MS, TOKEN_TTL_MS,
};
pub use timing::{ClockBaseline, RttEstimator};
pub use transfer::{
    validate_file_accept, validate_file_offer, ClipRecvBuffer, ClipRecvWindow, ClipSendCursor,
    ClipSendWindow, ClipWindowConfig, FileBitmap, FileRecvBuffer, FileRecvWindow, FileSendCursor,
    FileSendWindow, FileSparseRecvWindow, FileSparseSendWindow, FileWindowConfig, TransferError,
    DEFAULT_CLIP_BLOCK, DEFAULT_CLIP_CREDIT, DEFAULT_FILE_BLOCK, DEFAULT_FILE_CREDIT,
    MAX_CLIP_BYTES, MAX_FILE_BITMAP_BYTES, MAX_FILE_BLOCK, MAX_FILE_BLOCKS, MAX_FILE_BYTES,
    MAX_FILE_CREDIT, MIN_FILE_BLOCK, MIN_FILE_CREDIT,
};
pub use transport::MessageIo;
pub use video_datagram::{
    fragment_video as fragment_video_datagram, fragment_video_fec as fragment_video_fec_datagram,
    fragment_video_fec_policy, FecPolicy, VideoDatagram, VideoDatagramError, VideoDatagramFrame,
    VideoDatagramHeader, VideoDatagramReassembler, MAX_PARITY_SHARDS_PER_FRAME,
    MAX_PENDING_DATAGRAM_FRAMES, MAX_RS_PARITY_PER_GROUP, MAX_VIDEO_FRAGMENTS,
    VIDEO_DATAGRAM_HEADER, VIDEO_DATAGRAM_KEY, VIDEO_DATAGRAM_MTU,
    VIDEO_DATAGRAM_PARITY_INDEX_SHIFT, VIDEO_DATAGRAM_PAYLOAD, VIDEO_DATAGRAM_RS_PARITY,
};
pub use viewer::{
    allocate as allocate_viewer_budget, preview_size, BudgetAllocation, BudgetPolicy,
    PreviewSizeStabilizer, ViewerDemand, ViewerShare, MAX_VISIBLE_VIEWERS,
    PREVIEW_DEFAULT_MAX_EDGE, PREVIEW_STABLE_MS,
};
