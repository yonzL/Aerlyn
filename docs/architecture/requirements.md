---
id: aerlyn-wire-requirements
type: goal-and-requirements
title: Aerlyn Wire 需求规格（代码反推）
status: active
references: [aerlyn-wire-protocol]
scope: aerlyn-wire
basis: 1.2.3（wire `400`）；1.0.0 冻结基线，1.1.0 补双向文件流，1.2.x 补功能位/未知消息/语义光标/隐私态/预览订阅并收紧 FEC、重组器上限与 file credit
method: 从 public API、类型不变量、编码器/解码器校验和测试反推；不以旧规格中的计划项为依据
---

# Aerlyn Wire 需求规格（代码反推）

> 配套使用说明：[接入指南](../guide/README.md)。本文回答“协议必须满足什么”，接入指南回答“怎么接、怎么调”。

## 1. 这是什么

`aerlyn-wire` 是一个**不持有 socket、不启动线程、不依赖编码器/OS** 的远程桌面协议引擎：

- 定义消息边界、通道分帧、握手、控制消息、媒体头、分片、文件/剪贴板/音频窗口；
- 提供纯逻辑状态机与校验器；
- 通过 `MessageIo` 与真实传输解耦；
- 真实 QUIC/TCP、异步泵、UI、编码器和文件 I/O 在 `opsdesk-*`。

因此“协议库完成”只表示 L0/L1 的行为可被独立验证，不等于产品端到端完成。

### 1.1 受众

| 受众 | 需要什么 |
|---|---|
| 传输实现者 | 实现 `MessageIo`，保证一次一条完整消息 |
| host/client 实现者 | 使用握手、控制消息、媒体/文件窗口和状态机 |
| 审计者 | 用本文件的 ID、证据和验收命令复核 |
| 第二个实现者 | 只依赖公开类型与线格式，不依赖 `opsdesk-*` |

### 1.2 边界

**属于本 crate**

- 线格式与消息注册表；
- 握手转录、签名输入、恢复票校验；
- `SessionMachine` 的方向/状态约束；
- 编码协商、媒体头、可靠分片、DATAGRAM 分片/FEC；
- 文件/剪贴板/音频窗口、位图、RED、抖动缓冲；
- 错误码、超时、优先级等纯策略类型。

**不属于本 crate**

- TLS/QUIC/TCP、连接建立、证书校验；
- 真实编码/解码、像素转换、压缩、SHA-256 计算；
- 文件系统、剪贴板、音频设备、输入注入；
- UI、会话窗口、重连循环；
- 版本协商（1.x 线只有单值 `version`；不做区间协商；wire 协商/降级留到 3.0，见 [`design/versioning.md`](../design/versioning.md)）。

## 2. 不变量

| ID | 不变量 |
|---|---|
| INV-01 | `MessageIo::send` 一次提交一条完整消息；`recv` 一次返回一条完整消息；半条消息必须 `UnexpectedEof`。 |
| INV-02 | ch0 是 JSON 控制消息，其它通道是二进制帧；首字节为 0 只可能是 control。 |
| INV-03 | 所有多字节整数使用网络序；媒体头为 36 B 固定头 + 8 B/矩形。 |
| INV-04 | 未知 control 类型保留原始 JSON；未知二进制 type 由上层计数/忽略，不使解码器崩溃。 |
| INV-05 | 任何长度/数量/索引都必须先校验再分配；不得用对端长度直接预分配无界内存。 |
| INV-06 | 协议层不做隐式降级；降级必须由显式错误码或显式 RAW/FEC 策略表达。 |

## 3. 需求

### 3.1 传输与分帧

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-001 | `aerlyn-wire` 只依赖 `MessageIo` 的 6 个动作：`recv`、`recv_control`（默认退化 `recv`，多流实现只取 ch0）、`recv_timeout`、`send`、`flush`、`close`；不依赖 socket/async 运行时。 | `src/transport.rs`；`Cargo.toml` 仅 `serde`/`serde_json`/`sha2` | `MessageIo` 可在 `MemoryConnection`/`ChoppyConnection` 上实现（`src/memory.rs` 单测）；依赖清单无网络/async crate |
| AW-REQ-002 | `recv_timeout` 超时返回 `WouldBlock`，正常关闭返回 `Ok(None)`；默认实现可返回 `Unsupported`。 | `src/transport.rs` | `memory::tests`、`channel` timeout 测试 |
| AW-REQ-003 | ch0 使用 `[u32 len][JSON]`；长度必须等于实际缓冲减 4，空消息/超限/尾随都拒绝。 | `src/channel.rs::read_control_bytes_limit` | control 长度越界测试 |
| AW-REQ-004 | 非 ch0 帧头固定 9 B：`u8 channel`、`u16 type`、`u16 flags`、`u32 len`，后接 payload；单帧 ≤16 MiB。 | `src/channel.rs::encode_frame`/`parse_frame` | `channel` 单测；分帧 property 测试 |
| AW-REQ-005 | 控制消息普通上限 1 MiB；未鉴权握手阶段单条 control ≤128 KiB，必须在 JSON 解析前拒绝。 | `MAX_CONTROL_LEN`、`MAX_HANDSHAKE_CONTROL_LEN` | `unauthenticated_oversized_hello_is_rejected_before_parse` |
| AW-REQ-006 | 通道号固定 0–7，语义为 control/input/video/file/cursor/audio/feedback/clipboard；未知通道拒绝。 | `src/channel.rs` 常量；`src/plane.rs` | 通道路由/拒绝测试 |

### 3.2 握手、身份与恢复

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-010 | 1.x 使用单值 `version`，双方必须相等；不做版本区间协商。 | `ClientConfig.version`、`ServerConfig.version`、`handshake` | 版本不等返回 `VersionMismatch` |
| AW-REQ-011 | 握手为 Hello →（Challenge+Welcome）→ Auth；Challenge/Welcome 可同航班发出，Auth 通过后才接受业务消息。 | `src/handshake.rs:229-317` | 握手/签名失败测试 |
| AW-REQ-012 | `nonce` 与 `host_fp` 必须各 32 B；`caps_required` 必须是 host `caps` 的子集。 | `require_32`、`server_handshake` | 32 B/required 缺失测试 |
| AW-REQ-013 | 签名转录固定为 `nonce(32) ‖ u16be alpn_major ‖ u16be version ‖ host_fp(32) ‖ u64be caps ‖ u64be caps_required ‖ sha256(caps_ext) ‖ public_key`。 | `src/handshake.rs::transcript` | `transcript_covers_alpn_caps_required_and_ext_hash` |
| AW-REQ-014 | 签名/验签通过注入的 `Signer`/`Verifier` 完成；协议 crate 不绑定 ed25519 或 TLS 实现。 | `src/handshake.rs:17-23` | Fake/Echo signer 测试 |
| AW-REQ-015 | `expected_host_fp` 存在时必须与 Challenge 的 `host_fp` 相等；不等发 `Bye` 并失败。 | `client_handshake` | `FingerprintMismatch` 测试 |
| AW-REQ-016 | `Hello.caps_ext`/`Welcome.extensions` 必须携带非空 TLV：`wire_version=1`、`caps=2`；转录哈希覆盖实际字节。 | `handshake_extensions`、`EXT_WIRE_VERSION`/`EXT_CAPS` | `handshake_extensions_are_non_empty_and_roundtrip` |
| AW-REQ-017 | 恢复票有 TTL 且只能原子赎回一次；旧票重放失败；换票失败不消耗旧票。 | `TicketStore::{issue,register,redeem,prune}` | `tickets.rs` 5 个单测 |
| AW-REQ-018 | `Resume` 只允许在 TLS 后首消息；失败回 `ResumeResult{ok:false}`，调用方可改走完整 Hello。 | `client_resume`、`server_resume_with_validator` | 恢复/拒绝测试 |
| AW-REQ-019 | `ChannelHello` 的 token 有 60 s TTL，同一 channel 幂等回 `ChannelWelcome`；错误 token/TTL 回 `Rejected{TokenInvalid=13}`。 | `timeouts.rs`、`machine.rs` | `channel_token_expires_after_60_seconds` |

### 3.3 控制消息

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-020 | `ControlMessage` 有 60 个已结构化类型；未知 type 保留 `Unknown{type_name,raw}`，不得反序列化失败。 | `src/message.rs::ControlMessage`/`control_dispatch!` | control registry 往返/未知类型测试 |
| AW-REQ-021 | JSON 使用 `type` 字段分派；`to_json` 生成同一 tag；未知类型原样回写。 | `message.rs` | `full_control_registry_roundtrip` |
| AW-REQ-022 | control 类型表、`type_name`、分派由同一张表生成；新增类型不得只改一处。 | `control_dispatch!` | `protocol_spec_control_registry_matches_code`、`full_control_registry_roundtrip` |
| AW-REQ-023 | 状态机必须按方向表拒绝错误方向；`Unknown` 在状态机中静默忽略，不得 panic。 | `src/machine.rs`、`direction_allowed` | `machine` 方向/Unknown 测试 |

### 3.4 编码协商与视频

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-030 | 编码 id 固定：H264=0、H265=1、VP8=2、VP9=3、AV1=4、RAW=5；未知 id 保留在媒体头但解码器拒绝。 | `src/codec.rs::Codec`、`MediaHeader::decode_any` | codec registry/媒体头未知 codec 测试 |
| AW-REQ-031 | 客户端按 `codec_pref` 顺序选择；空列表用默认 `AV1 > H265 > VP9 > H264 > VP8 > RAW`；五种性能编码都不行时，双方有 RAW 才回落 RAW。 | `select_codec` | `default_prefers_av1`、`client_order_wins`、RAW 回落测试 |
| AW-REQ-032 | 协商必须同时满足 profile、chroma、bit depth、分辨率、fps、码率约束；profile 取交集最高位，chroma 优先 I420→I444→I422→BGRA，位深 8→10→12。 | `select_from_pair`/`choose_chroma`/`choose_bit_depth` | 约束矩阵测试 |
| AW-REQ-033 | 媒体头 36 B：`fmt=1`、flags、codec_id、hdr_len、frame_id、request_id、frag_idx/count、pts_us、capture_ms、encode_ms、rect_count、reserved；`hdr_len=36+8N`，N≤27。 | `src/media.rs` | `MediaHeader` 编解码/rect 上限测试 |
| AW-REQ-034 | 媒体 flags 定义 KEY/CURSOR_EXCLUDED/LAST_FRAG/INTRA_REFRESH/REGION 与 3-bit layer；未知 codec 可用 `decode_any` 保留。 | `frame_flags`、`MediaHeader::layer` | flags/layer/rect 测试 |
| AW-REQ-035 | 可靠视频单帧 ≤16 MiB，按 256 KiB 切片，最多 64 片；`fragment_video` 覆盖 frag_idx/count 并设置 LAST_FRAG。 | `src/fragment.rs` | `fragment`/`VideoReassembler` 测试 |
| AW-REQ-036 | 重组器同时跟踪 ≤8 个未完成帧，允许跨帧乱序，重复片幂等，元数据冲突拒绝；`missing_words_for` 支持大帧缺片。 | `VideoReassembler`、`MAX_PENDING_FRAMES` | `tracks_multiple_frames_concurrently`、property 测试 |
| AW-REQ-037 | 可靠流缺片后 20 ms 未补齐发一次 `RequestKeyframe`；`SliceNack` 固定 12 B + 0–16 个 8 B 扩展字，总长 ≤132 B，旧 12 B 兼容。 | `SliceRecovery`、`plane::SliceNack` | `recovery_nacks_then_requests_keyframe_after_20ms`、扩展 NACK 测试 |
| AW-REQ-038 | DATAGRAM 视频使用 20 B 头、1100 B MTU、1080 B 载荷、最多 1024 片；支持 KEY/PARITY 标志与每组 16 片的 XOR FEC。受保护范围限于满组内、且非帧尾那一片的单个丢片：发送方不为“覆盖短尾片的满组”生成校验片，接收方不还原最后一个数据分片槽位；其余丢片走 `SliceNack`/IDR。并发未完成帧 ≤ 8（`MAX_PENDING_DATAGRAM_FRAMES`），超出淘汰最早到达的帧。 | `src/video_datagram.rs` | 大帧 NACK、FEC 恢复测试；`fec_does_not_reconstruct_the_final_fragment`、`short_tail_loss_is_not_recovered_into_an_oversized_frame`、`pending_frames_are_capped_and_oldest_is_evicted`、`evicted_frame_reopens_from_scratch` |

### 3.5 文件与剪贴板

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-040 | 文件 ≤8 GiB、≤8192 块；块 64 KiB–4 MiB；**credit 2–64**（`FileOffer.credit` 越界拒绝，省略则取默认 8）；默认 1 MiB×8；自适应按 BDP 计算块/credit。`FileAck.credit = 0` 表示暂停发送，不走窗口校验。 | `FileWindowConfig`、`validate_file_offer`、`adaptive` | `adaptive_file_window_scales_with_bdp`、`file_credit_is_validated_into_the_documented_range`、`file_offer_credit_outside_range_is_rejected`、`ack_with_zero_credit_pauses_instead_of_being_rejected` |
| AW-REQ-041 | `FileOffer.credit` 是窗口契约；接收端必须用它建窗口并继续在 ACK 广告同一 credit，不能固定 8。 | `validate_file_offer`、`FileRecvWindow::ack` | `file_offer_carries_credit_into_window`、`ack_keeps_receiver_credit` |
| AW-REQ-042 | 发送窗口只允许 `peer_credit-in_flight` 个块；ACK 推进 `acked_upto`；跨边界/超尾/空洞/重复分别处理。 | `FileSendWindow`/`FileRecvWindow` | transfer 单测 |
| AW-REQ-043 | 位图 LSB-first，尾位必须为 0；支持连续前缀与稀疏块；`count`/`is_full` 为 O(1)，`first_missing` 按字节扫描。 | `FileBitmap` | 位图/边界测试 |
| AW-REQ-044 | 文件结束用 `FileEnd.sha256`（32 B）；zstd 块用 12 B 头 + 压缩体，压缩体与未压缩长度均受 4 MiB 限制。 | `plane::FileEnd`/`FileChunkZstd`、`payload` | 文件流/A-B 测试 |
| AW-REQ-045 | 剪贴板格式固定 0=TEXT、1=RTF、2=HTML、3=PNG、4=DIB；单项 1 B–16 MiB，聚合 ≤64 MiB；未知格式拒绝。 | `control::clip_format`、`ClipItem::validate`、`ClipOffer::validate` | `clipboard_format_domain_is_explicit`、聚合预算测试 |
| AW-REQ-046 | 剪贴板块 256 KiB，`ClipDataHeader` 10 B；发送/接收游标按 seq/offset/credit 推进。 | `ClipSendCursor`/`ClipRecvBuffer` | clipboard roundtrip 测试 |

### 3.6 音频、反馈与策略

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-050 | 音频 48 kHz、10 ms/帧；抖动目标 20–200 ms，默认 50 ms；RED 最多 3 包、≤64 KiB；空闲 5 s 可重锚；慢漂移用 `clock_skew_ppm` + 最小二乘估计，target 扣除 skew（见 051）。 | `src/audio.rs` | audio 7 个测试（含 10 分钟 p95） |
| AW-REQ-051 | 音频慢漂移用到达时间对 RTP pts 的斜率估计，target 扣除 skew；斜率/ppm 不替代重锚。 | `clock_skew_ppm`、最小二乘、corrected delay | `clock_skew_is_estimated_and_removed_from_target` |
| AW-REQ-052 | `FrameAck` 线上固定 20 B（累计 ack_frame_id、recv_ts_us、decode_done_us、queue_depth、dropped），不是 JSON。 | `FrameAck::{encode,decode}` | FrameAck roundtrip |
| AW-REQ-053 | 反馈面含 `NetReport`、`SliceNack`、`RequestKeyframe`、`HostStats`；`PlanePriorities` 请求/ack 双向，默认权重 `[100,90,50,10,60,40,30,20]`。 | `plane.rs`、`control.rs`、`machine.rs` | priorities ack、net report 测试 |
| AW-REQ-054 | 7 段超时固定：连接 3 s、TLS 3 s、Hello→Challenge 2 s、Challenge→Auth 2 s、Auth→Welcome 3 s、ChannelHello 1 s、普通 control 5 s；token TTL 60 s；恢复票 300 s。 | `src/timeouts.rs`、`control.rs` | timeout 单测 |

### 3.7 错误与安全

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-060 | 错误码只增不改；码段 0–29 通用/会话、30–49 文件、50–69 视频/输入、70–89 剪贴板/音频；52 保留。 | `src/error.rs` | `protocol_spec_error_codes_match_code`、`reserved_error_code_52_stays_a_hole` |
| AW-REQ-061 | 错误必须带 class/need/retry_after_ms 语义；可由 `ErrorInfo` 平铺为 `Error` control 消息。 | `ErrorInfo`、`ErrorReply` | error reply 往返 |
| AW-REQ-062 | 协议层不替代 TLS；签名只证明持有 `public_key`，host 指纹可选固定；未鉴权消息有 128 KiB 上限。 | handshake、128 KiB 读限 | 签名/证书/上限测试 |
| AW-REQ-063 | 未知扩展 tag 跳过并计数；已知 tag 重复/超限/TLV 尾随拒绝。 | `Extensions` | TLV 测试 |

### 3.8 会话权限（2.1.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-064 | `SessionRole` 为 owner/controller/viewer；viewer 默认无输入/剪贴板写/文件写；`PermissionSet` 六位只增不复用，未知位保留。 | `src/permission.rs` | `role_defaults_follow_the_roadmap`、`unknown_bits_survive_and_are_reported` |
| AW-REQ-065 | `PermissionChanged.revision` 严格递增；重放/陈旧变更不回退；`before` 与本地视图不符视为漂移并拒绝应用。 | `PermissionState::apply`、`machine.rs` | `permission_change_requires_a_strictly_newer_revision`、权限矩阵测试 |
| AW-REQ-066 | host 在消息入口按权限表强制，越权回 `Error{3}`；已入队侧效动作在下发前按当前 revision 复核。 | `required_permission`、`denied_reply`、`ActionQueue::reauthorize` | 越权/复核测试 |
| AW-REQ-067 | 恢复后必须带 `ResumeResult.permission_revision` 快照，缺失或落后以 `Bye{3}` 拒绝；快照前不得注入输入。 | `SessionMachine::check_resume_permissions`、`input_allowed` | 恢复权限门禁测试 |
| AW-REQ-068 | 同一凭证连续失败进入冷却回 `Error{14 TooManyAttempts}` 且必带 `retry_after_ms`；冷却不被新失败延长；表满拒新 key。 | `RateLimiter` | `cooldown_is_not_extended_by_new_failures`、`full_rate_limit_table_rejects_new_keys_instead_of_evicting` |

### 3.9 输入、显示与剪贴板（2.2.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-069 | 输入事件 kind 8–11（IME preedit、commit、cancel、笔）只能在对端声明 `FEATURE_IME_INPUT` / `FEATURE_PEN_INPUT` 后发送；文本按字符边界截断到 255 B。 | `src/data.rs`、`InputEvent::required_feature` | `ime_and_pen_events_roundtrip`、`long_text_is_truncated_on_a_char_boundary` |
| AW-REQ-070 | 输入合并规则：仅同类同修饰同触点可合并，边沿永不合并，相对位移溢出停止合并，队列溢出先释放按下态。 | `src/input.rs` | `src/input.rs` 6 个单测 |
| AW-REQ-071 | `DisplayMode` / `DisplayModeResult` 的 `req_id` 成对回显，`display_key` 不匹配即拒绝；宽高 ≤ 8192、fps ≤ 240、scale 25–400。 | `src/control.rs`、`machine.rs` | 显示模式用例 |
| AW-REQ-072 | 剪贴板来源标记 `origin`：值为 `2` 的内容不回送；会话聚合预算 64 MiB 跨条累计，同时未完成 ≤ 32 条。 | `src/clipboard.rs`、`ClipOffer::should_echo_back` | `src/clipboard.rs` 4 个单测 |
| AW-REQ-073 | 侧效 `op_id` 幂等：窗口内重放返回首次结果；未出结果回 `OutcomeUnknown`；表满回 `Busy` 且不执行。 | `src/idempotency.rs`、`SessionMachine::complete_op` | `src/idempotency.rs` 4 个单测 |
| AW-REQ-074 | 文件浏览路径下限校验：非空、≤ 4096 B、无 NUL、无 `..` 组件；文件名必须单级。 | `src/path.rs` | `src/path.rs` 4 个单测 |

### 3.10 媒体策略与多 viewer（2.3.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-075 | 预算分配：只算可见 viewer；总预算不足保底时等分降级；余量按权重（展开 4、缩略图 1）注水；满足后让出；不可见 `fps=0`；纯重分配不触发全体关键帧。 | `src/viewer.rs::allocate` | `src/viewer.rs` 6 个单测、`tests/media_policy.rs` 基准 |
| AW-REQ-076 | 预览默认最长边 320 px、按物理像素等比缩放、尺寸稳定 200 ms 后才切换。 | `preview_size`、`PreviewSizeStabilizer` | `preview_size_*` 两个单测 |
| AW-REQ-077 | `RequestReference` 区间 `first ≤ last`、每 display 存 32 条；命中未完成帧必须释放 pending 名额；不支持回 `Error{2}`。 | `machine.rs`、`VideoDatagramReassembler::discard_range` | 作废区间用例 |
| AW-REQ-078 | 丢包预测：某组缺失片数超过可用校验片数立即可 NACK，判不出时仍等 20 ms。 | `VideoDatagramReassembler::predict` | 预测用例 |
| AW-REQ-079 | 内容自适应：QP 高/低时按步长调整目标码率，有保持窗口与上下限；与网络路径仲裁时网络优先。 | `src/adaptive.rs` | `src/adaptive.rs` 5 个单测 |
| AW-REQ-080 | `VideoAdjusted` 的 `applied_kbps`/`accepted`：未 `accepted` 时客户端不推进本地策略状态；缺省按已接受处理以兼容 1.x。 | `machine.rs` `VideoAdjusted` 分支 | 码率确认用例 |

### 3.11 媒体编码与恢复（2.4.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-081 | `FRAME_TAIL`（ch2 type=3，6 B）只能在对端声明 `FEATURE_FEC_TAIL` 后发送；`tail_len` 1…1080，与实际末片不一致则丢弃整帧。 | `src/plane.rs::FrameTail`、`VideoDatagramReassembler::set_tail` | `frame_tail_golden_bytes`、`bad_tail_length_is_rejected` |
| AW-REQ-082 | §6.5 条件式：未声明尾长时不得生成尾组校验片、不得还原最后一片；声明后允许还原并只采信 `tail_len` 字节，帧长精确等于原帧。 | `fragment_video_fec_policy`、`PendingFrame::recover_group` | `declared_tail_is_recovered_exactly`、`without_a_tail_declaration_the_last_slot_stays_unrecovered` |
| AW-REQ-083 | 未协商时的校验片生成与 1.2.3 逐字节等同。 | `FecPolicy::default` 分支 | `default_policy_is_byte_identical_to_legacy_xor`、`golden_bytes` |
| AW-REQ-084 | `FEC_RS` 后端：GF(256)/`0x11d`/Cauchy；单擦除一次除法、多擦除有界消元；`flags` bit2=PARITY_RS、bit8–15=parity_index；丢 ≤ m 片可恢复，超过不得编造帧。 | `src/fec.rs`、`fragment_video_fec_policy` | `src/fec.rs` 7 个单测、`rs_recovers_two_erasures_in_a_group`、`rs_does_not_invent_a_frame_from_three_erasures` |
| AW-REQ-085 | 新增平面 type 必须同步附录 A 与 `plane::type_id`，附录 A 计数为 22（含 `FRAME_TAIL`）。 | `plane::type_id::video`、`tests/spec_consistency.rs` | `data_plane_registry_matches_spec` |

### 3.8 能力位与扩展状态

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-055 | 功能位与 `version` 独立：`FEATURE_PRIVACY=1<<40` 到 `FEATURE_SEMANTIC_CURSOR=1<<49` 由 `caps` 声明；未知位必须原样保留，不得因存在未知位而拒绝会话；未协商的位不得发送对应消息。`display_key` 是跨会话稳定的 64 位显示器身份，`0` 表示未知，不随 `id`/分辨率/坐标变化。 | `src/caps.rs`、`src/capabilities.rs`、`src/control.rs` | 功能位往返、未知位保留测试；`display_key` 稳定用例 |
| AW-REQ-056 | `PrivacyState` 是主机权威、单调 `revision`：`revision` 不严格递增的状态必须丢弃且不产生副作用（包括不推进 `local_unlock_revision`）；`local_unlock` 只推进客户端本地的 `local_unlock_revision`，不回传主机；`reason` ≤256 B。 | `src/privacy.rs::PrivacyTracker`、`src/control.rs::PrivacyState::validate` | `PrivacyTracker` 冲突/回退测试 |
| AW-REQ-057 | `PreviewSubscription` 按 `viewer_id` 逐 peer 保留最新请求：同一 `viewer_id` 覆盖而不新增，最多 64 个，超出时必须返回 `Protocol` 错误而不是淘汰已有订阅；`max_fps` 1–240、`max_kbps` 1–1 000 000、宽高 1–8192、`quality` 0–3，越界拒绝整条。 | `src/machine.rs`（64 上限）、`src/control.rs::PreviewSubscription::validate` | `host_keeps_latest_preview_subscription_per_viewer`、范围校验测试 |

## 4. 非目标

- 不实现 QUIC/TCP 握手、证书校验、重连循环；
- 不实现编码器/解码器、像素格式转换、FEC 之外的信道编码；
- 不实现文件系统、压缩、SHA-256 计算、原子 rename；
- 不实现 UI、剪贴板/音频设备、输入注入；
- 不把 `opsdesk-service` 的参考编排当成协议强制行为；
- 不在 1.x 线做版本协商或跨大版本兼容。

## 5. 追溯

| 层 | 代码入口 |
|---|---|
| 传输边界 | `src/transport.rs`、`src/channel.rs`、`src/memory.rs` |
| 握手/恢复 | `src/handshake.rs`、`src/tickets.rs`、`src/timeouts.rs` |
| 控制/状态机 | `src/message.rs`、`src/control.rs`、`src/machine.rs` |
| 视频 | `src/codec.rs`、`src/media.rs`、`src/fragment.rs`、`src/video_datagram.rs` |
| 文件/剪贴板 | `src/transfer.rs`、`src/control.rs`、`src/payload.rs` |
| 音频/反馈 | `src/audio.rs`、`src/plane.rs`、`src/timing.rs` |

验收命令（本仓库自包含，不需要网络、编码器或 `opsdesk-*`）：

```bash
cargo test --offline
cargo test --test spec_consistency --offline
cargo fmt --check
cargo clippy --all-targets --offline -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --offline
```

通过只说明本文件列出的可测条款成立；不代表产品端到端完成。当前测试基线见 [`implementation-status.md` §1.1](implementation-status.md#11-standalone-当前基线)。

### 3.12 韧性与可观测（2.5.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-086 | 传输硬门三位（50/51/52）表达「对端必须支持」：放进 `caps_required`，不满足即 `Bye{2}`；TCP 降级必须清掉 `FEATURE_DATAGRAM` 且保持需求位，不得静默降级。 | `src/caps.rs::caps_for_tcp`、`transport_requirements_met` | `src/caps.rs` 2 个单测、`tests/robustness.rs` |
| AW-REQ-087 | `Ping.nonce`/`Pong.nonce` 原样回显；连续 3 次探测在 15 s 窗口内未回显即判定失活；入站 `Ping` 每秒 > 20 条回 `Bye{8}`。 | `src/liveness.rs`、`SessionMachine` 的 Ping 分支 | `src/liveness.rs` 5 个单测、`tests/robustness.rs` |
| AW-REQ-088 | `ErrorInfo.stage`/`ErrorReply.stage` 分类为 0–10；超时错误必须带 `stage`，映射以 §14 表与 `TimeoutPhase` 为准。 | `src/error.rs::stage`、`stage_for_phase`、`ErrorInfo::timeout` | `error.rs::stage_tests` |
| AW-REQ-089 | 宿主指标导出契约写进 `layering.md`：字段白名单、单条 ≤ 64 KiB、禁止导出屏幕/剪贴板/SDP/地址/凭据，测试在宿主仓库。 | `docs/architecture/layering.md` | `spec_consistency::metrics_contract_stays_documented` |
| AW-REQ-090 | 断线/弱网/半开连接、恢复失败回退各自有可执行用例；错误不得全部压成 `Io`。 | `tests/robustness.rs`、`machine.rs` | `tests/robustness.rs` |

### 3.13 一致性与冻结（2.6.0）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-091 | 文档相对链接必须可解析、`lib.rs` 声明的模块必须有实现文件、需求 ID 唯一。 | `tests/consistency_audit.rs` | `every_relative_markdown_link_resolves`、`every_declared_module_has_a_source_file`、`requirement_ids_are_unique_and_numbered` |
| AW-REQ-092 | 2.x 里程碑表 M1–M7 必须齐全且全绿，汇总计数与矩阵一致；冻结清单必须覆盖门禁/对齐/零漂移/文档/能力位/tag 六类检查。 | `docs/architecture/2.0-acceptance.md`、`docs/development/freeze-checklist.md` | `milestone_matrix_is_complete_and_green`、`freeze_checklist_exists_and_covers_the_release_steps` |

### 3.14 自适应冗余率（2.4.0 / A9）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-093 | 每组 RS 校验片数 `m` 由 `NetReport.loss_ppm` 算出：期望丢片 × 安全系数向上取整，夹在 1…4，再按 `m/G ≤ overhead_ppm` 封顶；带滞回与保持窗口，不得随丢包抖动逐帧切换。 | `src/redundancy.rs::parity_for`、`RedundancyController::observe` | `src/redundancy.rs` 6 个单测、`tests/redundancy_experiment.rs` |
| AW-REQ-094 | 自适应冗余必须有可复现的恢复率/开销曲线：每个丢包档位恢复率不低于固定 1 片，高丢包档位有实质收益且开销不超预算。 | `tests/redundancy_experiment.rs`、`docs/architecture/fec-adaptive-redundancy.md` | `adaptive_redundancy_beats_fixed_one_shard_within_budget` |

### 3.15 评审修复补丁（2.6.1 / 2.6.2）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-095 | 发送方必须把对端 `FileAck.credit` 夹到 `2..=64`，`0` 表示暂停；`received_upto` 必须是块边界或文件尾，否则 `BadBlock`。 | `src/transfer.rs::clamp_credit`、两个窗口的 `on_ack` | `tests/review_fixes.rs::review_8_*` |
| AW-REQ-096 | 抖动缓冲同时保留 ≤ 512 包，超出丢最旧并计 `dropped_late`；PTS 偏移夹到 5 分钟且用 `saturating_add`，畸形时间戳不得 panic 或卡住队头。 | `src/audio.rs` | `tests/review_fixes.rs::review_9_*` |
| AW-REQ-097 | `ClockBaseline` 忽略偏离基线超过 5 s 的离群样本（仍返回其 delta），并提供 `reanchor()`。 | `src/timing.rs` | `tests/review_fixes.rs::review_11_*` |
| AW-REQ-098 | 平面通道号判据三处一致（1..=7）；`block_size = 0` 的窗口配置不得触发除零 panic。 | `src/channel.rs`、`src/transfer.rs::effective_block` | `tests/review_fixes.rs::review_12_*` |

### 3.16 第二轮评审修复（2.6.3）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-099 | `restore_resume` 只对客户端复位权限；主机用 `restore_permissions()` 装载上一会话的权限视图，否则会把整个会话锁成 `Error{3}` 或把降权对端提成 owner。 | `SessionMachine::restore_resume`、`restore_permissions` | `tests/review_fixes.rs::review_b1_*` |
| AW-REQ-100 | 恢复失败/重新握手时必须 `begin_new_session()`：权限与隐私副本全部复位，新会话的 revision 从 1 重新开始。 | `PermissionState::reset_for_new_session`、`PrivacyTracker::reset`、`SessionMachine::begin_new_session` | `tests/review_fixes.rs::review_b2_*` |
| AW-REQ-101 | `now_ms == 0` 的时钟回退必须走统一入口 `clock_ms()`：通道 token TTL、入站 Ping 限流、幂等表窗口都不得拿裸 `0` 做时间运算。 | `SessionMachine::clock_ms` | `tests/review_fixes.rs::review_b3_*`、`review_7_token_ttl_*` |
| AW-REQ-102 | `client_resume` 必须拒绝 `permission_revision == 0` 的恢复；`FileDone.size` 与 `FileMeta.size` 同样受 `MAX_FILE_BYTES` 约束。 | `client_resume`、`machine.rs` 的 FileDone 分支 | `tests/review_fixes.rs::review_b5_*` |
| AW-REQ-103 | `FEC_RS` 的 Cauchy 系数是固定列号（`y_j = 4 + j`），不得按收到的片数反推 `m`；尾组校验片恒为 1080 B 并接受 2.6.2 的短形式；`tail_len` 在写状态前比对且不符即丢帧；RS 与 XOR 同槽位不冲突。 | `src/fec.rs::RS_PARITY_SLOTS`、`video_datagram.rs` 的 `shard_len_acceptable`/`push`/`set_tail` | `src/video_datagram.rs::round2_fix_tests`（4 个） |
| AW-REQ-104 | ~~音频锚点在 PTS 偏移超过 `MAX_PTS_SKEW_US` 且样本健康时前移~~ **已退役**（2.6.4 删除锚点滑动，音频侧改由 §3.17 的时间戳校验承担）；仍生效的只有 `ClockBaseline` 的离群与重锚部分。 | `src/timing.rs` | `tests/review_fixes.rs::review_11_*` |
| AW-REQ-105 | `hdr_len` 必须严格等于 `36 + 8*rect_count`；`PlaneMessage` 必须能解码 ch2 `FRAME_TAIL`；窗口算式的所有除法都走 `effective_block`。 | `src/media.rs::decode_any`、`src/plane_message.rs`、`src/transfer.rs` | `media::tests::extra_header_bytes_are_rejected`、`tests/review_fixes.rs::review_c3_*` |

### 3.17 第三轮评审修复（2.6.4）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-106 | 音频时间戳必须按「与自身到达时刻的偏离」判定可信度并**入队前**丢弃畸形包；排期不夹上限；队头缺失的跳队距离 ≤ `MAX_SEQ_JUMP`。 | `src/audio.rs::push`/`pop` | `tests/review_fixes.rs::review_r3_audio_*`、`review_r3_seq_jump_is_bounded` |
| AW-REQ-107 | 抖动/漂移估计器使用独立于播放锚点的原点，锚点变动不得污染 `clock_skew_ppm`/`target_ms`。 | `src/audio.rs` 的 `est_*`、`audio.rs` 10 分钟排期测试 | `audio::tests::ten_minute_playout_delay_stays_bounded` |
| AW-REQ-108 | `ClockBaseline` 的自动重锚只允许发生在引导期（重锚后前 `BOOTSTRAP_SAMPLES` 条），之后连续离群不得搬动基线。 | `src/timing.rs` | `tests/review_fixes.rs::review_11_*` |
| AW-REQ-109 | `set_tail` 期间补齐的帧必须可取出（`take_ready`）；尾长不符丢弃时保留声明，重传仍被拦下；每帧校验片上限含 XOR 槽位（`4+1`）。 | `src/video_datagram.rs` | `round3_fix_tests`（2 个）、`round3_width_tests`（1 个） |
| AW-REQ-110 | 恢复必须由 `begin_resume()` 显式开启；杂散 `ResumeResult{ok:false}` 不得清掉已建立的会话；主机侧提供 `restore_resume_with_permissions()`；客户端提供 `client_resume_with_result()` 以便跑完整权限门禁。 | `src/machine.rs`、`src/handshake.rs` | `tests/review_fixes.rs::review_r3_stray_resume_result_*`、`review_b2_*` |

### 3.18 第四轮评审修复（2.6.5）

| ID | 需求 | 代码证据 | 验收 |
|---|---|---|---|
| AW-REQ-111 | 时间戳校验必须先于任何锚点写入；被拒的包不得推进 `first_*`、`next_seq` 或空闲计时。 | `src/audio.rs::push` | `tests/review_fixes.rs::review_r4_poisoned_first_packet_*` |
| AW-REQ-112 | 时间戳基准是**相对**的（`pts - arrival` 的最小值），不得要求对端 `pts` 与本端 `arrival` 同纪元。 | `src/audio.rs` 的 `base_delta` | `review_r4_remote_pts_epoch_still_plays` |
| AW-REQ-113 | 跳队被拒必须有恢复路径：拒绝只持续 `MAX_JUMP_WAIT_MS`（200 ms），过后强制接受并计 `seq_jump_forced`。 | `src/audio.rs::pop` | `review_r4_long_outage_recovers` |
| AW-REQ-114 | 缓冲淘汰按到达时间最旧，不按 seq 最小；seq 回绕按前向距离处理。 | `src/audio.rs` | `review_r4_sequence_wrap_keeps_playing_in_order`、`audio.rs` 测试 |
