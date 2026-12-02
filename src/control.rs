//! V3/V4 control 面完整消息集（JSON，ch0）。
//!
//! 这里只定义线上形状与字段范围，不包含会话策略。未知 type 由
//! [`crate::message::ControlMessage`] 保留原始 JSON，不能因为解码失败断连。

use serde::{Deserialize, Serialize};

use crate::error::{ErrorClass, ErrorInfo};
use crate::ext::Extension;

fn yes() -> bool {
    true
}

/// 通用成功答复，`req_id` 原样带回。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OkReply {
    pub req_id: u32,
}

/// 通用错误答复；字段与 V3 `Error` 平铺一致。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorReply {
    pub req_id: u32,
    pub code: u16,
    pub class: u8,
    #[serde(default)]
    pub need: u64,
    #[serde(default)]
    pub retry_after_ms: u32,
    /// 错误发生在哪一段（`stage::*`，2.5.0）；`0` = 未声明。
    #[serde(default)]
    pub stage: u8,
}

impl ErrorReply {
    pub fn from_info(req_id: u32, info: &ErrorInfo) -> Self {
        Self {
            req_id,
            code: info.code,
            class: info.class,
            need: info.need,
            retry_after_ms: info.retry_after_ms,
            stage: info.stage,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoStop {
    pub display: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestKeyframe {
    pub display: u8,
    #[serde(default)]
    pub reason: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DisplayInfo {
    pub id: u8,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default = "default_scale")]
    pub scale: u16,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub name: String,
    /// Stable identity across index/geometry changes; 0 means unknown.
    #[serde(default)]
    pub display_key: u64,
}

fn default_scale() -> u16 {
    100
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct DisplayList {
    pub displays: Vec<DisplayInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct DisplayChanged {
    pub displays: Vec<DisplayInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct InputConfig {
    pub req_id: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "yes")]
    pub keyboard: bool,
    #[serde(default = "yes")]
    pub mouse: bool,
    #[serde(default = "yes")]
    pub touch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct InputState {
    #[serde(default)]
    pub mods: u16,
    #[serde(default)]
    pub pressed_keys: Vec<u16>,
    #[serde(default)]
    pub release_all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct InputStatus {
    pub seq: u32,
    pub code: u8,
    pub injected: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileOffer {
    pub task_id: u32,
    pub dir: String,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Vec<u8>,
    #[serde(default = "default_block_size")]
    pub block_size: u32,
    /// 发送方希望接收方广告的未确认块窗口；接收方必须采纳，否则自适应窗口
    /// 会在第一条 ack 后被固定窗口覆盖。
    #[serde(default = "default_file_credit")]
    pub credit: u16,
    #[serde(default)]
    pub block_sha_root: Vec<u8>,
    #[serde(default)]
    pub mtime_ms: u64,
    #[serde(default = "default_conflict")]
    pub conflict: u8,
    #[serde(default)]
    pub compress: bool,
    #[serde(default)]
    pub resume: bool,
    /// 扩展块，内容为 `Extensions::encode` 的 TLV 字节；未知 tag 由接收端跳过并计数。
    #[serde(default)]
    pub extensions: Vec<u8>,
}

fn default_block_size() -> u32 {
    1 << 20
}
fn default_file_credit() -> u16 {
    crate::transfer::DEFAULT_FILE_CREDIT
}
fn default_conflict() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileAccept {
    pub task_id: u32,
    #[serde(default)]
    pub resume_offset: u64,
    #[serde(default)]
    pub received_bitmap: Vec<u8>,
    #[serde(default)]
    pub block_sha256: Vec<Vec<u8>>,
    #[serde(default)]
    pub final_name: Option<String>,
    #[serde(default)]
    pub error: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<Extension>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    pub task_id: u32,
    pub size: u64,
    #[serde(default)]
    pub sha256: Vec<u8>,
    #[serde(default)]
    pub mtime_ms: u64,
    #[serde(default = "default_block_size")]
    pub block_size: u32,
    #[serde(default)]
    pub block_sha256: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: u64,
    #[serde(default)]
    pub attrs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileListing {
    pub task_id: u32,
    pub entries: Vec<FileEntry>,
    #[serde(default)]
    pub next_offset: u32,
    #[serde(default)]
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDone {
    pub task_id: u32,
    pub ok: bool,
    pub size: u64,
    #[serde(default)]
    pub error_code: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileErrorInfo {
    pub task_id: u32,
    pub code: u16,
    #[serde(default)]
    pub detail: String,
}

/// 客户端请求下载一个已存在文件；`offset` 为续传起点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileGet {
    pub task_id: u32,
    pub dir: String,
    pub name: String,
    #[serde(default)]
    pub offset: u64,
}

pub const DEFAULT_FILE_LIST_LIMIT: u32 = 500;
pub const MAX_FILE_LIST_LIMIT: u32 = 2_000;

/// 分页列出目录。`task_id` 由请求方生成，服务端在 `FileListing` 中原样回显。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileList {
    pub task_id: u32,
    pub dir: String,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "default_file_list_limit")]
    pub limit: u32,
    #[serde(default)]
    pub show_hidden: bool,
}

fn default_file_list_limit() -> u32 {
    DEFAULT_FILE_LIST_LIMIT
}

impl FileList {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.limit == 0 || self.limit > MAX_FILE_LIST_LIMIT {
            return Err("FileList.limit must be 1..=2000");
        }
        Ok(())
    }
}

/// 取消一个尚未完成的文件任务；服务端回 `Ok{req_id=task_id}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileCancel {
    pub task_id: u32,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipPull {}

/// 剪贴板格式值域。值在线路上仍是 `u16`；未知值保留给未来扩展，
/// 但核心五种格式在此固定，避免各端各自猜。
pub mod clip_format {
    pub const TEXT: u16 = 0;
    pub const RTF: u16 = 1;
    pub const HTML: u16 = 2;
    pub const PNG: u16 = 3;
    pub const DIB: u16 = 4;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipFormat {
    Text,
    Rtf,
    Html,
    Png,
    Dib,
    Unknown(u16),
}

impl ClipFormat {
    pub fn from_u16(value: u16) -> Self {
        match value {
            clip_format::TEXT => Self::Text,
            clip_format::RTF => Self::Rtf,
            clip_format::HTML => Self::Html,
            clip_format::PNG => Self::Png,
            clip_format::DIB => Self::Dib,
            other => Self::Unknown(other),
        }
    }

    pub fn as_u16(self) -> u16 {
        match self {
            Self::Text => clip_format::TEXT,
            Self::Rtf => clip_format::RTF,
            Self::Html => clip_format::HTML,
            Self::Png => clip_format::PNG,
            Self::Dib => clip_format::DIB,
            Self::Unknown(v) => v,
        }
    }

    pub fn is_known(self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

/// 单个剪贴板条目的上限（协议块窗口）。
pub const MAX_CLIP_TOTAL_BYTES: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipItem {
    pub format: u16,
    pub size: u32,
    #[serde(default)]
    pub sha256_prefix: Vec<u8>,
}

impl ClipItem {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !ClipFormat::from_u16(self.format).is_known() {
            return Err("unknown clipboard format");
        }
        if self.size == 0 || u64::from(self.size) > u64::from(crate::transfer::MAX_CLIP_BYTES) {
            return Err("clipboard item size must be 1..=16 MiB");
        }
        Ok(())
    }
}

/// 剪贴板条目的来源（`ClipOffer.origin`，2.2.0），用于抑制写入回环。
pub mod clip_origin {
    /// 未知来源（1.x 对端不带该字段时的缺省）。
    pub const UNKNOWN: u8 = 0;
    /// 本端用户主动复制产生。
    pub const LOCAL: u8 = 1;
    /// 由对端注入产生（不要再回送给对端）。
    pub const PEER: u8 = 2;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct ClipOffer {
    pub seq: u32,
    /// 1 = client，2 = host。
    pub owner: u8,
    pub items: Vec<ClipItem>,
    /// 来源标记（`clip_origin::*`，2.2.0）；`0` 表示未声明。
    #[serde(default)]
    pub origin: u8,
}

impl ClipOffer {
    pub fn total_bytes(&self) -> u64 {
        self.items.iter().map(|item| u64::from(item.size)).sum()
    }

    /// 是否应把这份内容继续同步回去：来源是 `PEER` 的内容不回送，
    /// 否则两端会互相回环。来源未知时按 1.x 行为（回送），
    /// 但只在双方都声明了 `FEATURE_CLIP_ORIGIN` 时才该判断。
    pub fn should_echo_back(&self) -> bool {
        self.origin != clip_origin::PEER
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.items.is_empty() {
            return Err("clipboard offer has no items");
        }
        if self.origin > clip_origin::PEER {
            return Err("unknown clipboard origin");
        }
        if self.total_bytes() > MAX_CLIP_TOTAL_BYTES {
            return Err("clipboard aggregate exceeds 64 MiB");
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct ClipAccept {
    pub seq: u32,
    pub formats: Vec<u16>,
    pub credit: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipDone {
    pub seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStart {
    pub codec: u8,
    pub rate: u32,
    pub ch: u8,
    pub frame_ms: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStop {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct HostStats {
    pub max_fps: u16,
    pub actual_fps: u16,
    pub accepted_max_kbps: u32,
    #[serde(default)]
    pub capture_ms: u16,
    #[serde(default)]
    pub encode_ms: u16,
    #[serde(default)]
    pub drop_frames: u32,
    pub codec: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct Ping {
    pub seq: u32,
    pub ts_ms: u64,
    /// 2.5.0：单调 nonce，`Pong` 必须原样回显；缺省 `0` 表示未启用。
    #[serde(default)]
    pub nonce: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct Pong {
    pub seq: u32,
    pub ts_ms: u64,
    #[serde(default)]
    pub rtt_ms: u32,
    /// 2.5.0：回显 `Ping.nonce`；不匹配即视为未应答。
    #[serde(default)]
    pub nonce: u64,
}

/// 跨端 8 平面发送优先级协商。
///
/// 发起方发 `ack=false`，接收方应用后回同一 `req_id`/`priorities` 的
/// `ack=true`；双方都以最终数组设置本地 QUIC 流权重。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanePriorities {
    pub req_id: u32,
    pub priorities: [i32; 8],
    #[serde(default)]
    pub ack: bool,
}

/// 默认平面权重：control/input/video/file/cursor/audio/feedback/clipboard。
pub const DEFAULT_PLANE_PRIORITIES: [i32; 8] = [100, 90, 50, 10, 60, 40, 30, 20];

/// 依据各平面 backlog 调整权重；只改调度，不改线格式。
#[derive(Debug, Clone)]
pub struct AdaptivePriorities {
    base: [i32; 8],
    ema: [f64; 8],
}

impl AdaptivePriorities {
    pub fn new(base: [i32; 8]) -> Self {
        Self {
            base,
            ema: [0.0; 8],
        }
    }

    pub fn observe(&mut self, backlog_bytes: [u64; 8]) -> [i32; 8] {
        for (i, bytes) in backlog_bytes.into_iter().enumerate() {
            let mb = bytes as f64 / (1024.0 * 1024.0);
            self.ema[i] = self.ema[i] * 0.7 + mb * 0.3;
        }
        let video = self.ema[2];
        let bulk = self.ema[3] + self.ema[5] + self.ema[7];
        let mut out = self.base;
        out[1] += (video * 6.0).min(30.0) as i32;
        out[2] += (video * 10.0).min(40.0) as i32;
        out[3] = (out[3] - (bulk * 5.0).min(10.0) as i32).max(1);
        out[4] += (video * 2.0).min(10.0) as i32;
        out[5] = (out[5] - (bulk * 8.0).min(20.0) as i32).max(1);
        out[7] = (out[7] - (bulk * 4.0).min(10.0) as i32).max(1);
        out
    }
}

/// 恢复票；TTL 300 s，单次使用，恢复成功即换新票（V3 §9.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeTicket {
    pub id: u64,
    pub nonce: [u8; 16],
    pub exp_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeError {
    TicketMismatch,
    Expired,
}

impl ResumeTicket {
    pub const TTL_MS: u64 = 300_000;

    /// 先比对 id/nonce，再判断过期，避免把“票是否存在”当成时序旁路。
    pub fn validate(&self, resume: &Resume, now_ms: u64) -> Result<(), ResumeError> {
        if self.id != resume.ticket_id || self.nonce != resume.nonce {
            return Err(ResumeError::TicketMismatch);
        }
        if now_ms >= self.exp_ms {
            return Err(ResumeError::Expired);
        }
        Ok(())
    }
}

/// TLS 后首消息二选一中的 `Resume`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    pub ticket_id: u64,
    pub nonce: [u8; 16],
    #[serde(default)]
    pub last_frame_id: u32,
    #[serde(default)]
    pub last_input_seq: u32,
}

/// `Resume` 的答复；失败时客户端回完整 `Hello`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct ResumeResult {
    pub ok: bool,
    #[serde(default)]
    pub code: u16,
    #[serde(default)]
    pub need: u64,
    #[serde(default)]
    pub ticket: Option<ResumeTicket>,
    #[serde(default)]
    pub session_id: u64,
    /// 恢复时主机必须回报当前权限 revision；客户端在 `0` 或落后时用
    /// `Bye{3}` 拒绝恢复（2.1.0）。
    #[serde(default)]
    pub permission_revision: u64,
}

/// client 发起流的通道入学首消息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelHello {
    pub channel: u8,
    pub session_id: u64,
    #[serde(default)]
    pub token: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelWelcome {
    pub channel: u8,
}

/// 通道入学或策略拒绝；`need` 用于 `NeedsUser` 类错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    pub code: u16,
    #[serde(default)]
    pub need: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screenshot {
    pub display: u8,
    /// 0 = PNG，1 = JPEG；保留其它值给后续格式。
    #[serde(default)]
    pub format: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub path: String,
}

/// Secure Attention Sequence（Ctrl+Alt+Del）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct SendCad {
    pub display: u8,
    /// 幂等键（2.2.0）：同 `op_id` 在窗口内只执行一次。
    #[serde(default)]
    pub op_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileMkdir {
    pub req_id: u32,
    pub dir: String,
    /// 幂等键（2.2.0）。
    #[serde(default)]
    pub op_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileDelete {
    pub req_id: u32,
    pub dir: String,
    pub name: String,
    #[serde(default)]
    pub recycle: bool,
    /// 幂等键（2.2.0）。
    #[serde(default)]
    pub op_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct FileRename {
    pub req_id: u32,
    pub dir: String,
    pub from: String,
    pub to: String,
    /// 幂等键（2.2.0）。
    #[serde(default)]
    pub op_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: u64,
    /// 0 = 独占，1 = 共享，2 = 抢占。
    #[serde(default)]
    pub share: u8,
    #[serde(default)]
    pub control_owner: Option<u64>,
    #[serde(default)]
    pub client_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEnded {
    pub code: u16,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlOwner {
    pub owner: u64,
    #[serde(default)]
    pub since_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRequest {
    pub req_id: u32,
    pub share: u8,
}

/// Privacy screen modes carried by `PrivacyState`.
pub mod privacy_mode {
    pub const OFF: u8 = 0;
    pub const ON: u8 = 1;
    pub const UNAVAILABLE: u8 = 2;
}

pub const MAX_PRIVACY_REASON: usize = 256;

/// Per-peer preview subscription request (C→H).
///
/// The host answers with `Ok` or `Error`; the wire type only carries the
/// requested budget and geometry so a host can reject or downgrade it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct PreviewSubscription {
    pub req_id: u32,
    pub viewer_id: u64,
    pub max_fps: u16,
    pub max_kbps: u32,
    pub width: u16,
    pub height: u16,
    pub codec: u8,
    pub quality: u8,
}

pub const PREVIEW_MAX_FPS: u16 = 240;
pub const PREVIEW_MAX_KBPS: u32 = 1_000_000;
pub const PREVIEW_MAX_DIM: u16 = 8192;
pub const PREVIEW_QUALITY_MAX: u8 = 3;

impl PreviewSubscription {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.max_fps == 0 || self.max_fps > PREVIEW_MAX_FPS {
            return Err("preview fps out of range");
        }
        if self.max_kbps == 0 || self.max_kbps > PREVIEW_MAX_KBPS {
            return Err("preview bitrate out of range");
        }
        if self.width == 0
            || self.height == 0
            || self.width > PREVIEW_MAX_DIM
            || self.height > PREVIEW_MAX_DIM
        {
            return Err("preview dimensions out of range");
        }
        if self.quality > PREVIEW_QUALITY_MAX {
            return Err("preview quality out of range");
        }
        Ok(())
    }
}

/// 键盘布局声明（C→H，2.2.0）：告诉主机注入端按什么布局解释 `vk`/`scan`。
///
/// 布局串采用 BCP 47 子集（`[A-Za-z0-9-]`，≤ `MAX_KEYBOARD_LAYOUT_LEN` B）。
/// 主机不支持某个布局时回 `Error{2}`；**不得**静默按默认布局注入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct KeyboardLayout {
    pub req_id: u32,
    pub layout: String,
    #[serde(default)]
    pub variant: String,
}

impl KeyboardLayout {
    pub fn new(req_id: u32, layout: impl Into<String>) -> Self {
        Self {
            req_id,
            layout: layout.into(),
            variant: String::new(),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.layout.is_empty() || self.layout.len() > MAX_KEYBOARD_LAYOUT_LEN {
            return Err("KeyboardLayout.layout must be 1..=64 bytes");
        }
        if self.variant.len() > MAX_KEYBOARD_LAYOUT_LEN {
            return Err("KeyboardLayout.variant too long");
        }
        for part in [&self.layout, &self.variant] {
            if !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err("KeyboardLayout must be BCP 47 style [A-Za-z0-9-_]");
            }
        }
        Ok(())
    }
}

pub const MAX_KEYBOARD_LAYOUT_LEN: usize = 64;

/// 显示模式请求（C→H，2.2.0）：按 `display_key` 请求分辨率/刷新率/缩放。
///
/// 能力位复用 `FEATURE_DISPLAY_MODES`（bit 41）与 `FEATURE_RESOLUTION_PREF`
/// （bit 44），不另造新位；主机用 `DisplayModeResult` 回执实际生效四元组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct DisplayMode {
    pub req_id: u32,
    pub display_key: u64,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    /// 缩放百分比（100 = 原生）。
    pub scale: u16,
}

/// 显示模式回执（H→C，2.2.0）：`req_id` 成对回显，`display_key` 不匹配即拒绝。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct DisplayModeResult {
    pub req_id: u32,
    pub accepted: bool,
    pub display_key: u64,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub scale: u16,
}

/// 显示模式的取值域；超出即 `Error{8 ProtocolError}`。
pub const DISPLAY_MAX_DIM: u16 = 8_192;
pub const DISPLAY_MAX_FPS: u16 = 240;
pub const DISPLAY_SCALE_MIN: u16 = 25;
pub const DISPLAY_SCALE_MAX: u16 = 400;

fn validate_display_quadruple(
    width: u16,
    height: u16,
    fps: u16,
    scale: u16,
) -> Result<(), &'static str> {
    if width == 0 || height == 0 || width > DISPLAY_MAX_DIM || height > DISPLAY_MAX_DIM {
        return Err("display mode dimensions out of range");
    }
    if fps == 0 || fps > DISPLAY_MAX_FPS {
        return Err("display mode fps out of range");
    }
    if !(DISPLAY_SCALE_MIN..=DISPLAY_SCALE_MAX).contains(&scale) {
        return Err("display mode scale out of range");
    }
    Ok(())
}

impl DisplayMode {
    pub fn new(
        req_id: u32,
        display_key: u64,
        width: u16,
        height: u16,
        fps: u16,
        scale: u16,
    ) -> Self {
        Self {
            req_id,
            display_key,
            width,
            height,
            fps,
            scale,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.display_key == 0 {
            return Err("DisplayMode.display_key must be non-zero");
        }
        validate_display_quadruple(self.width, self.height, self.fps, self.scale)
    }
}

impl DisplayModeResult {
    /// 由请求与实际生效值构造（`accepted = false` 时四元组是回退后的实际值）。
    pub fn new(
        request: &DisplayMode,
        accepted: bool,
        width: u16,
        height: u16,
        fps: u16,
        scale: u16,
    ) -> Self {
        Self {
            req_id: request.req_id,
            accepted,
            display_key: request.display_key,
            width,
            height,
            fps,
            scale,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        validate_display_quadruple(self.width, self.height, self.fps, self.scale)
    }
}

/// Host-authoritative permission change (H→C, 2.1.0).
///
/// `revision` must strictly increase; a receiver that already holds the same or a
/// newer revision ignores the message instead of rolling back. `before` is the
/// sender's view of the previous set, so a receiver whose view differs rejects the
/// change as drift instead of silently adopting a broken baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct PermissionChanged {
    pub revision: u64,
    /// 触发变更的主体；`0` 表示主机本地策略。
    pub actor: u64,
    /// `SessionRole` 的线上值：0 owner / 1 controller / 2 viewer。
    pub role: u8,
    #[serde(default)]
    pub before: u16,
    pub after: u16,
}

impl PermissionChanged {
    pub fn new(revision: u64, actor: u64, role: u8, before: u16, after: u16) -> Self {
        Self {
            revision,
            actor,
            role,
            before,
            after,
        }
    }

    /// 线格式校验：角色已知、`after` 非空（没有任何权限的会话没有意义）。
    pub fn validate(&self) -> Result<(), &'static str> {
        if crate::permission::SessionRole::from_id(self.role).is_none() {
            return Err("unknown session role");
        }
        if self.after == 0 {
            return Err("PermissionChanged.after must grant at least one permission");
        }
        Ok(())
    }
}

/// Host-authoritative privacy screen state.
///
/// `revision` is monotonic; newer revisions replace older ones. The client may
/// dismiss its local overlay for one revision without echoing that choice back
/// to the host (`local_unlock_revision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct PrivacyState {
    pub revision: u64,
    pub state: u8,
    #[serde(default)]
    pub overlay_active: bool,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub local_unlock_revision: u64,
}

impl PrivacyState {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !matches!(
            self.state,
            privacy_mode::OFF | privacy_mode::ON | privacy_mode::UNAVAILABLE
        ) {
            return Err("invalid privacy mode");
        }
        if self.reason.len() > MAX_PRIVACY_REASON {
            return Err("privacy reason too long");
        }
        if self.local_unlock_revision > self.revision {
            return Err("local unlock revision ahead of host revision");
        }
        Ok(())
    }
}

/// 2.0.0：公开类型全部 `#[non_exhaustive]`，下游必须通过 `Default` 或构造器
/// 建实例，新增字段与变体不再破坏源码兼容。
impl Default for DisplayInfo {
    fn default() -> Self {
        Self {
            id: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            scale: 100,
            primary: false,
            name: String::new(),
            display_key: 0,
        }
    }
}

impl DisplayInfo {
    pub fn new(id: u8, x: i32, y: i32, w: u32, h: u32) -> Self {
        Self {
            id,
            x,
            y,
            w,
            h,
            ..Self::default()
        }
    }
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            req_id: 0,
            enabled: true,
            keyboard: true,
            mouse: true,
            touch: true,
        }
    }
}

impl InputConfig {
    pub fn new(req_id: u32) -> Self {
        Self {
            req_id,
            ..Self::default()
        }
    }
}

impl Default for FileOffer {
    fn default() -> Self {
        Self {
            task_id: 0,
            dir: String::new(),
            name: String::new(),
            size: 0,
            sha256: Vec::new(),
            block_size: default_block_size(),
            credit: default_file_credit(),
            block_sha_root: Vec::new(),
            mtime_ms: 0,
            conflict: default_conflict(),
            compress: false,
            resume: false,
            extensions: Vec::new(),
        }
    }
}

impl FileOffer {
    pub fn new(task_id: u32, dir: impl Into<String>, name: impl Into<String>, size: u64) -> Self {
        Self {
            task_id,
            dir: dir.into(),
            name: name.into(),
            size,
            ..Self::default()
        }
    }
}

impl FileAccept {
    pub fn new(task_id: u32) -> Self {
        Self {
            task_id,
            ..Self::default()
        }
    }
}

impl FileGet {
    pub fn new(task_id: u32, dir: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            task_id,
            dir: dir.into(),
            name: name.into(),
            offset: 0,
        }
    }
}

impl Default for FileList {
    fn default() -> Self {
        Self {
            task_id: 0,
            dir: String::new(),
            offset: 0,
            limit: default_file_list_limit(),
            show_hidden: false,
        }
    }
}

impl FileList {
    pub fn new(task_id: u32, dir: impl Into<String>) -> Self {
        Self {
            task_id,
            dir: dir.into(),
            ..Self::default()
        }
    }
}

impl FileCancel {
    pub fn new(task_id: u32) -> Self {
        Self {
            task_id,
            reason: String::new(),
        }
    }
}

impl ClipOffer {
    pub fn new(seq: u32, owner: u8) -> Self {
        Self {
            seq,
            owner,
            items: Vec::new(),
            origin: clip_origin::UNKNOWN,
        }
    }
}

impl Ping {
    pub fn new(seq: u32, ts_ms: u64) -> Self {
        Self {
            seq,
            ts_ms,
            nonce: 0,
        }
    }

    /// 带 nonce 的探活 `Ping`（2.5.0）。
    pub fn probe(seq: u32, ts_ms: u64, nonce: u64) -> Self {
        Self { seq, ts_ms, nonce }
    }
}

impl Pong {
    pub fn new(seq: u32, ts_ms: u64, rtt_ms: u32) -> Self {
        Self {
            seq,
            ts_ms,
            rtt_ms,
            nonce: 0,
        }
    }
}

impl FileMkdir {
    pub fn new(req_id: u32, dir: impl Into<String>) -> Self {
        Self {
            req_id,
            dir: dir.into(),
            op_id: None,
        }
    }
}

impl FileDelete {
    pub fn new(req_id: u32, dir: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            req_id,
            dir: dir.into(),
            name: name.into(),
            recycle: false,
            op_id: None,
        }
    }
}

impl FileRename {
    pub fn new(
        req_id: u32,
        dir: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        Self {
            req_id,
            dir: dir.into(),
            from: from.into(),
            to: to.into(),
            op_id: None,
        }
    }
}

impl ErrorReply {
    pub fn class(&self) -> Option<ErrorClass> {
        match self.class {
            0 => Some(ErrorClass::RetryableTransport),
            1 => Some(ErrorClass::Retryable),
            2 => Some(ErrorClass::NeedsUser),
            3 => Some(ErrorClass::Fatal),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_reply_is_flat_and_keeps_published_code() {
        let info = ErrorInfo::new(crate::error::ErrorCode::EncoderInitFailed);
        let reply = ErrorReply::from_info(9, &info);
        let json = serde_json::to_string(&reply).unwrap();
        assert!(json.contains("\"code\":53"));
        assert!(json.contains("\"req_id\":9"));
        let back: ErrorReply = serde_json::from_str(&json).unwrap();
        assert_eq!(back, reply);
        assert_eq!(back.class(), Some(ErrorClass::Retryable));
    }

    #[test]
    fn file_offer_defaults_match_v3() {
        let json = r#"{"task_id":1,"dir":"D:/x","name":"a.bin","size":10}"#;
        let offer: FileOffer = serde_json::from_str(json).unwrap();
        assert_eq!(offer.block_size, 1 << 20);
        assert_eq!(offer.conflict, 1);
        assert!(!offer.compress);
        assert!(!offer.resume);
    }

    #[test]
    fn display_key_defaults_to_zero_and_is_stable() {
        let without_key: DisplayInfo = serde_json::from_str(
            r#"{"id":0,"x":0,"y":0,"w":1920,"h":1080,"scale":100,"primary":true,"name":"main"}"#,
        )
        .unwrap();
        assert_eq!(without_key.display_key, 0);

        let mut moved = without_key;
        moved.id = 3;
        moved.x = 100;
        moved.w = 1280;
        assert_eq!(moved.display_key, 0);
    }

    #[test]
    fn display_roundtrip() {
        let list = DisplayList {
            displays: vec![DisplayInfo {
                id: 0,
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                scale: 100,
                primary: true,
                name: "main".into(),
                display_key: 7,
            }],
        };
        let json = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::from_str::<DisplayList>(&json).unwrap(), list);
    }

    #[test]
    fn resume_ticket_validation_rejects_mismatch_and_expiry() {
        let ticket = ResumeTicket {
            id: 7,
            nonce: [9; 16],
            exp_ms: 1_000,
        };
        let good = Resume {
            ticket_id: 7,
            nonce: [9; 16],
            last_frame_id: 10,
            last_input_seq: 3,
        };
        assert_eq!(ticket.validate(&good, 999), Ok(()));

        let wrong_nonce = Resume {
            nonce: [8; 16],
            ..good
        };
        assert_eq!(
            ticket.validate(&wrong_nonce, 999),
            Err(ResumeError::TicketMismatch)
        );

        let mut wrong_id = good;
        wrong_id.ticket_id = 8;
        assert_eq!(
            ticket.validate(&wrong_id, 999),
            Err(ResumeError::TicketMismatch)
        );
        assert_eq!(ticket.validate(&good, 1_000), Err(ResumeError::Expired));
    }

    #[test]
    fn adaptive_priorities_raise_video_and_lower_bulk_under_backlog() {
        let mut p = AdaptivePriorities::new(DEFAULT_PLANE_PRIORITIES);
        assert_eq!(p.observe([0; 8]), DEFAULT_PLANE_PRIORITIES);
        let video = p.observe([0, 0, 4 << 20, 8 << 20, 0, 2 << 20, 0, 2 << 20]);
        assert!(video[2] > DEFAULT_PLANE_PRIORITIES[2]);
        assert!(video[1] > DEFAULT_PLANE_PRIORITIES[1]);
        assert!(video[3] < DEFAULT_PLANE_PRIORITIES[3]);
        assert!(video[5] < DEFAULT_PLANE_PRIORITIES[5]);
        assert!(video[7] < DEFAULT_PLANE_PRIORITIES[7]);
    }

    #[test]
    fn file_list_limit_is_bounded() {
        let good = FileList {
            task_id: 1,
            dir: "D:/share".into(),
            offset: 0,
            limit: DEFAULT_FILE_LIST_LIMIT,
            show_hidden: false,
        };
        assert_eq!(good.validate(), Ok(()));
        assert_eq!(
            FileList {
                limit: 0,
                ..good.clone()
            }
            .validate(),
            Err("FileList.limit must be 1..=2000")
        );
        assert_eq!(
            FileList {
                limit: MAX_FILE_LIST_LIMIT + 1,
                ..good
            }
            .validate(),
            Err("FileList.limit must be 1..=2000")
        );
    }

    #[test]
    fn clipboard_format_domain_is_explicit() {
        assert_eq!(ClipFormat::from_u16(clip_format::TEXT), ClipFormat::Text);
        assert_eq!(ClipFormat::from_u16(clip_format::DIB), ClipFormat::Dib);
        assert!(!ClipFormat::from_u16(99).is_known());
        assert_eq!(ClipFormat::from_u16(99).as_u16(), 99);
    }

    #[test]
    fn clipboard_offer_enforces_aggregate_budget() {
        let item = |format| ClipItem {
            format,
            size: 16 << 20,
            sha256_prefix: Vec::new(),
        };
        let at_limit = ClipOffer {
            seq: 1,
            owner: 1,
            items: vec![
                item(clip_format::TEXT),
                item(clip_format::RTF),
                item(clip_format::HTML),
                item(clip_format::PNG),
            ],
            origin: clip_origin::UNKNOWN,
        };
        assert_eq!(at_limit.total_bytes(), MAX_CLIP_TOTAL_BYTES);
        assert_eq!(at_limit.validate(), Ok(()));

        let over = ClipOffer {
            items: vec![
                item(clip_format::TEXT),
                item(clip_format::RTF),
                item(clip_format::HTML),
                item(clip_format::PNG),
                item(clip_format::DIB),
            ],
            ..at_limit.clone()
        };
        assert_eq!(over.validate(), Err("clipboard aggregate exceeds 64 MiB"));

        let bad_format = ClipOffer {
            items: vec![item(99)],
            ..at_limit
        };
        assert_eq!(bad_format.validate(), Err("unknown clipboard format"));
    }

    #[test]
    fn input_status_and_host_stats_roundtrip() {
        let s = InputStatus {
            seq: 7,
            code: 1,
            injected: 15,
            failed: 1,
        };
        assert_eq!(
            serde_json::from_str::<InputStatus>(&serde_json::to_string(&s).unwrap()).unwrap(),
            s
        );
        let h = HostStats {
            max_fps: 60,
            actual_fps: 58,
            accepted_max_kbps: 8_000,
            capture_ms: 2,
            encode_ms: 5,
            drop_frames: 0,
            codec: 4,
        };
        assert_eq!(
            serde_json::from_str::<HostStats>(&serde_json::to_string(&h).unwrap()).unwrap(),
            h
        );
    }
}

/// 参考帧作废区间（C→H，2.3.0，需 `FEATURE_REF_INVALIDATION`）。
///
/// `first_frame_id..=last_frame_id` 内的帧不再可作为后续帧的参考：主机应丢弃
/// 这些仍在等片的帧（**释放 pending 名额**），并按需补发 IDR。
/// `RequestKeyframe` 仍是兜底路径。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct RequestReference {
    pub display: u8,
    pub first_frame_id: u32,
    pub last_frame_id: u32,
}

/// 每个 display 保留的作废区间条数上限。
pub const MAX_REF_INVALIDATION_RANGES: usize = 32;

impl RequestReference {
    pub fn new(display: u8, first_frame_id: u32, last_frame_id: u32) -> Self {
        Self {
            display,
            first_frame_id,
            last_frame_id,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.first_frame_id > self.last_frame_id {
            return Err("RequestReference.first_frame_id must not exceed last_frame_id");
        }
        Ok(())
    }

    /// 区间覆盖的帧数（含两端）。
    pub fn len(&self) -> u32 {
        self.last_frame_id
            .saturating_sub(self.first_frame_id)
            .saturating_add(1)
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn contains(&self, frame_id: u32) -> bool {
        frame_id >= self.first_frame_id && frame_id <= self.last_frame_id
    }
}
