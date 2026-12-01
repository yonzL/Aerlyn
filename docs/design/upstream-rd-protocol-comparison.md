# 上游远程桌面协议对比与 2.x 吸收清单

状态：调研结论与决策输入，**未实施**。  
对照基线：Aerlyn Wire 1.2.3 / 2.0 路线图（wire `400`）。  
定位：本文只回答「CrossDesk 与 PiuLink 的远程桌面协议做了什么、Aerlyn 该不该学、学到哪个里程碑」。线格式仍以 [协议规范](../architecture/protocol.md) 为唯一权威，版本与门禁以 [2.0 路线图](2.0-roadmap.md) 为准。

本文不引入执行面能力，不改变 2.0 的「远程看/控」边界，也不复制任何上游代码（见 §1.2）。

## 0. 结论

两家上游都没有 Aerlyn 已有的会话恢复票据与八平面独立背压；它们的价值集中在**丢包恢复的工程细节**、**多 viewer 的预算算术**、**侧效操作的幂等与授权复核**、**传输能力硬门**这四处。按吸收成本与收益分三档：

| 档 | 含义 | 条数 | 落点 |
|---|---|---|---|
| **A** | 纳入 2.x 里程碑，作为该版本交付的一部分 | 18 | 2.1 / 2.2 / 2.3 / 2.4 / 2.5 |
| **B** | 记入 2.x 候选，不插队；需要有需求再提升为 A | 7 | 见 §5 |
| **C** | 明确不采纳，或作为反例写进设计约束 | 9 | 见 §6 |

A 档里收益最高的三条，都是「Aerlyn 当前有已知缺口」的正面解法：

1. **A8 帧尾可分片长度自描述** —— 直接消掉 1.2.2 为兼容而保留的 FEC 尾组/帧尾片漏洞（[协议规范 §6.5](../architecture/protocol.md) 的「受保护范围」限制）。
2. **A10 参考帧作废区间** —— 用区间作废替代无差别 IDR，避免一个丢片换一个全帧。
3. **A14 多 viewer 预算算术** —— 把 2.3「多 viewer 共享编码」从口号变成可验收的分配规则。

## 1. 范围、快照与许可

### 1.1 快照与可复核性

| 项目 | 来源 | 快照标识 | 协议定位 |
|---|---|---|---|
| Aerlyn Wire | 本仓库 | 1.2.3（wire `400`） | 纯协议核心：线格式、状态机、窗口、纯算法；传输/编解码在宿主 |
| CrossDesk | 本地归档 `D:\dev_ai\_upstream\crossdesk-mcp.zip` 解出的 `crossdesk-mcp/`；上游自述仓库 `https://github.com/kunkundi/crossdesk`（`README_ZH.md` 的 release/npm 徽章均指向它），媒体栈 `https://github.com/kunkundi/minirtc`（`.gitmodules`，本地为空目录） | **无 git 元数据**，按文件内容对照；归档时间 2026-11-26 | C++ 产品：WSS 协商 + MiniRTC（WebRTC 派生）媒体；`libs/wire` 是跨端共享线契约 |
| PiuLink | `https://github.com/ATIpiu/PiuLink-Community` | `main` @ `ca8e198`（2026-11-30T15:36:50Z，2026-12-01 拉取）；`apps/stream-engine/upstream.json` 另记 `engineVersion=2026.516.143833-piulink.22`、`protocolVersion=2`、`releaseReady=false`，Sunshine 钉死 `v2026.516.143833` @ `14ffa6f` | 游戏串流：GameStream（RTSP over TLS + RTP + 加密 ENet）+ 自有 Rust 重实现 + 自有 ICE/QUIC 打洞隧道 |

**复核约定**：

1. 本文的 `path:line` 均相对上表快照的仓库根。行号会随上游提交漂移，复核时以文件内的**标识符**（常量名、函数名、章节标题）为准，不要只信行号。
2. PiuLink 可精确复现：`git clone https://github.com/ATIpiu/PiuLink-Community && git checkout ca8e198`。
3. CrossDesk 的快照**没有 commit 可锚定**：`README_ZH.md` 自述为 `kunkundi/crossdesk`，但本快照含 `apps/mcp`、`apps/cli` 与 `docs/deskhub.md`（自述仓库主线未声明这三个入口），无法断言等价 commit。复核本文引用的 CrossDesk 证据时，请对照这份最小文件集（共 13 个）：`docs/connection-architecture.md`、`docs/deskhub.md`、`README_ZH.md`、`.gitmodules`、`apps/desktop/src/network/lan/{lan_transport,lan_session_manager,lan_identity,lan_auth_limiter}.cpp`、`apps/desktop/src/gui/runtime/automation_runtime.cpp`、`apps/desktop/src/gui/features/input/remote_input_dispatcher.cpp`、`apps/desktop/src/gui/features/clipboard/clipboard_controller.cpp`、`apps/cli/agent.cpp`、`libs/wire/include/{preview_subscription,display_resolution,web_clipboard_protocol}.h`、`libs/controller/src/controller_requests.cpp`、`libs/controller/include/mobile_controller_protocol.h`。
4. 两家上游都**没有运行过**：结论只来自源码结构与公开文档，不含任何实测数字；只来自上游文档（而非源码）的结论在正文给出文档路径，不当作实测事实。

### 1.2 许可边界

| 项目 | 许可 | 本仓库可复用什么 |
|---|---|---|
| Aerlyn Wire | AGPL-3.0-only | — |
| CrossDesk | GPL-3.0-only | 只借设计思想与数值结论；不复制源码 |
| PiuLink | 分组件：`engines/rust` GPLv3；自有独立组件 PolyForm Noncommercial 1.0.0 | **只借设计思想**；PolyForm NC 组件禁止任何形式的代码复用（含改写） |

因此本文的每条吸收项都写成「协议层要满足的可测条件」，而不是「照抄某段实现」。

### 1.3 方法

1. 只读勘察（**未运行任何上游程序**）：CrossDesk 的 `docs/connection-architecture.md`、`docs/deskhub.md`、`apps/desktop/src/network/lan/`、`libs/wire/`、`apps/desktop/src/gui/runtime/automation_runtime.cpp`、`apps/cli/agent.cpp`；PiuLink 的 `engines/rust/integration/wire/`、`engines/rust/src/`、`packages/direct-tunnel/`、`packages/client-core/`、`services/rendezvous/`、`apps/stream-engine/`、`docs/`。
2. 每条结论带 `path:line`；文档说明与代码不一致时以代码为准并在 §6 标注。
3. 只采纳「能写成验收条件」的条目；说不清门禁的想法一律进 B 档。

## 2. 三家协议栈对照

### 2.1 连接与传输

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 传输 | QUIC（ALPN `aerlyn/4`）+ TCP 降级（`aerlyn/4-tcp`）；`MessageIo` 是唯一 SPI | WSS（TLS **只 1.3**，禁 0-RTT/压缩/会话缓存）跑信令，媒体走 MiniRTC（DTLS/SRTP） | 媒体面 RTP/UDP；打洞面 ICE + QUIC + 同 socket 裸 UDP |
| 多流 | 8 平面 = 8 条双向流，独立优先级与背压 | 单一可靠控制通道 + 按流名复用（`control_data`/`mouse`/`keyboard`/`file`/…） | 单一控制通道（ENet）+ 视音频 RTP + 隧道 TCP 流复用 |
| 应用层分帧 | `[u32 len][JSON]`（ch0）；`[u8 ch][u16 type][u16 flags][u32 len]`（其余） | WS 帧边界即消息边界，JSON + `version:2` | 各面自带头：视频 8/12/24/41/44 B、分片 32 B、控制 24 B |
| 加密 | 由传输提供（TLS/QUIC）；wire 只做签名转录与指纹钉 | TLS 1.3 + DTLS/SRTP；LAN 会话要求 `dtls-srtp-all` | TLS 1.3（隧道）+ AES-128/256-GCM（分片级）+ 分方向 HKDF 密钥 |
| 传输能力门槛 | 无显式声明；DATAGRAM 不支持时适配器返回 `Unsupported`，调用方降级 | **硬门**：`Capabilities()` 四项，`Capable()` 缺一即失败（`lan_session_manager.cpp:27-37`） | 隐式：MQTT/中继缺失时直接失败，无降级（无 TURN） |
| 版本门 | 单值 `Hello.version` + ALPN 主号；不等即 `Bye{1}` | **三处**同步：路径 `/crossdesk/lan/v2`、子协议 `crossdesk.lan.v2`、消息 `version:2`（`lan_transport.cpp:26-27`、`lan_session_manager.cpp:351`） | RTSP 代际（major≥5 / `unified`）+ 头长按 6 级版本分层 |
| 客户端版本共存 | 能力位 `caps` + `caps_required` + 未知位保留 | 一组 `supports_*` 布尔 + 每特性独立 `version`，未知枚举值回退 legacy | 头部分解析标志 `HAS_KIND/HAS_LATENCY/HAS_TAIL/COMPLETE` |

### 2.2 控制面与能力协商

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 控制编码 | JSON + `type` 字符串，55 项注册表，未知类型转上层 | JSON + `type` + `version` + `session_id` + 严格递增 `seq`（gap 即 `Fail(InvalidSignal)`） | 二进制控制消息（ENet，`0x55A0/0x55A1` 扩展）+ 命名管道行式 JSON |
| 能力宣告 | `caps` u64 视频位 + 功能位（40–48）+ `caps_ext` TLV | `HostInfo` 12 个 `supports_*` 布尔 + `file_clipboard_version` | 扩展操作码 0=capabilities 返回位图（bitrate=1 / cursor=2 / content-adaptive=4） |
| 请求/回执 | `req_id` 成对回显（`VideoConfig`/`VideoReady`、`PlanePriorities` ack） | `request_id` 跳过 0，`IsNewerThan` 用 int32 差值支持 32 位回绕（`preview_subscription.h:42-43`；请求 ID 语义见 `docs/deskhub.md` §协议与接口） | 控制消息 `operation`+`value` 双 u32，无独立回执；靠遥测确认 |
| 非法输入策略 | 超限拒绝，未知 tag 跳过并计数 | **任一非法字段整条拒绝**（`PreviewSubscription::Parse` 返回 `{}`），不做部分应用 | 未统一：部分路径钳制（如码率 500–150000），部分丢弃 |
| 常量定位 | `aerlyn-contract` 子 crate（无依赖，供非 Rust 绑定） | `libs/wire` 头文件 + `static_assert` 锁定长结构与枚举值 | 头文件常量 + 差分测试（对 5 个钉死接收端跑 44 928 个用例） |

### 2.3 媒体与恢复

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 视频承载 | 可靠流 256 KiB 切片（≤64 片）+ DATAGRAM（≤1024 片，1100 B MTU）并行 | MiniRTC 单一视频流（内部实现不可读） | RTP/UDP 分片，每帧 ≤4 block，block 内 ≤1023 包 |
| 帧元数据 | 36 B 固定头：`capture_ms`/`encode_ms`/脏矩形/时域层/`request_id` | 无协议级帧头（由 MiniRTC 内部） | 短头 8 B：`kind`(2=IDR/5=invalidated/1=普通) + `latency`(100 µs) + **`tail`（末包有效载荷长度）**（`video_header.rs:11-44`） |
| 冗余 | XOR FEC，组 `G=16`，**只保护满组内、非帧尾的单个丢片** | 无（依赖 KCP 重传） | Cauchy over GF(256)（0x11d），最多 127 擦除；单擦除走快路径不做求逆（`recovery.rs:154-171`）；`fec_percentage` 随帧头下发 |
| 重传 | 可靠流保证 + `SliceNack`（132 B 覆盖 1024 片）+ 20 ms 未补齐则请求关键帧 | KCP 重传 | **无重传/ARQ**；FEC + 参考帧作废 |
| 丢包判定 | 固定 20 ms 等待（`SliceRecovery`， AW-REQ-037） | 无协议级 | 预测式：`missing > total - needed` 即判丢，仍允许迟到恢复（`loss.rs:3-9`） |
| 恢复粒度 | 全帧 IDR 请求（`RequestKeyframe{display, reason}`） | 由 MiniRTC 决定 | **区间作废** `[last-32, last]`，让编码器自己决定救哪些帧（`feedback.rs:121-150`） |
| 码率自适应 | 协议不实现；`NetReport`/`HostStats` 供宿主决策 | 应用只声明上限（`max_bitrate_bps`），传输取「网络可用 ∩ 预算」 | 内容自适应：只观测编码输出大小 + QP 的 EMA，**明确不做带宽推断**（`src/lib.rs:46-82`；`AutoBitrateController.cs:7-9`） |
| 会话恢复 | 一次性票据 + 每会话续接表（视频 `frame_id`、输入 `seq`、文件 `received_upto`、剪贴板 `seq`、音频序号） | **无**媒体层 resume；WSS 断开即清会话 | 重连退避 2s/5s/10s，最多 3 次，**无**会话续接 |

### 2.4 数据面（文件 / 剪贴板 / 音频 / 输入 / 光标）

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 文件 | credit 2–64 + LSB 位图 + 块级/整文件 SHA-256 + zstd 门限 90% + `FileResumeHint` | 64 KiB 块 + 1 MiB 在飞窗口 + 偏移 ack + 取消墓碑；无 FEC/压缩 | 隧道 TCP 端口转发（`'P','T',1,port`）；传文件走 SSDP/HTTP 辅助面 |
| 剪贴板 | 5 种格式、单项 16 MiB、聚合 64 MiB、块 256 KiB + credit | 原生裸 UTF-8 ≤128 KiB；Web 走 16 B 头 `{kind,id,total,offset}` + 16 KiB 分片 | 无协议级剪贴板面（沿用宿主） |
| 音频 | 48 kHz/10 ms、RED ≤3 包、抖动缓冲 20–200 ms、`clock_skew_ppm`、5 s 空闲重锚 | MiniRTC 音频流 + 静音门控 | RTP PT 97 + 每 4 包后 2 个冗余包（PT 127）；固定 4+2 FEC，任意 4 片可重建；播放保留 200 ms |
| 输入 | `INPUT_BATCH`（seq + ≤16 事件），可靠流与 DATAGRAM 同载荷 | 单控制端待处理 128 条、`move` 合并、溢出先释放全部按键（`remote_input_dispatcher.cpp:41-65`） | 合批保留边沿：同 8 字节前缀才合并、相对位移 i16 溢出即 Stop 不回绕、触点迁移保边沿（`input_batch.rs:12-84`） |
| 光标 | 语义光标 0…28 + `render_mode`/`hidden_reason` + 位图 fallback | 语义光标 0…28（与 Slint `MouseCursor` 对齐）+ `visual_offset` + `display_id` | 由客户端合成，协议级无（`cursor mode` 控制消息切换） |
| 多屏 | `display_key`（跨会话稳定 64 位身份）+ `DisplayList`/`DisplayChanged` | `display_key` 不透明原生身份 + 分辨率请求/回执 `request_id`/`accepted`（`display_resolution.h:34-79`） | Companion API `/v1/displays/*`（HTTP，复用配对证书做 mTLS） |

### 2.5 身份、准入与权限

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 身份证明 | 握手签名（`nonce ‖ alpn_major ‖ version ‖ host_fp ‖ caps ‖ caps_required ‖ sha256(caps_ext) ‖ public_key`）+ 可选 `host_fp` 钉 | LAN：自签 EC P-256 证书，**只校验有效期/自签/用途**，无 pinning/TOFU（`lan_identity.cpp:372-378`）；ID 模式另有设备密钥登录挑战 | 设备公钥指纹 + 私钥持有证明；一次性 challenge；绑定目标电脑 + 用途 + 本次连接 |
| 密码/准入 | 不在 wire 范围（宿主） | 6 位字母数字（大小写敏感）+ argon2id 校验值；双维失败预算（来源 IP 20 / 目标凭据 5，900 s 窗口）+ 原子预留 | PIN 配对（GameStream 基线）+ 本地 PIN 审批（120 s 窗口、并发 409）+ 已信任设备自动配对票据 |
| 权限模型 | 2.1 才引入 `SessionRole`/`PermissionSet`/`PermissionChanged` | 无角色矩阵；以「是否授权控制者」布尔判断 | 无角色矩阵；以「设备是否被信任」判断 |
| 执行点复核 | 目前无（2.1 门禁要求 host 入口强制） | **延迟执行前复核**：`ControllerEvents(remote_id)==source && IsAuthorizedController(remote_id)`，2 s 截止，队列 32（`automation_runtime.cpp:50-63`） | 单次 launch permit：`consume_device_launch` 校验 `owner/address/expires`（`patches/0021`） |
| 侧效幂等 | 无幂等键 | `automation` RPC 用单调 `id` + 结果表 ≤512（`controller_requests.cpp:6-18`）；CLI 层另有 `operation_id` + 128 条/300 s 重放缓存 + `side_effect_possible`/`outcome_unknown`（`agent.cpp:285-332`） | 隧道 lease 双 ticket 分角色；同签名 offer 重放返回同一 ticket（幂等） |

### 2.6 可观测

| 维度 | Aerlyn | CrossDesk | PiuLink |
|---|---|---|---|
| 反馈面 | `FrameAck`(20 B) / `NetReport`(18 B) / `SliceNack` / `HostStats` | `NetworkReport` JSON：`rtt`/`mode`/`srtp`/`decoder` + `video`/`audio`/`data`/`total` 各自 `inbound`/`outbound`/`loss` | 遥测行：`NegotiatedCeilingKbps`/`AutoTargetKbps`/`EngineTargetKbps`/`ReceivedMbps`/`ContentAdaptive{Requested,Confirmed,State}`/`FramesPerSecond`/`NetworkDroppedPercent`/`JitterDroppedPercent`/`RoundTripTimeMs`/`RoundTripVarianceMs`/`DecodeTimeMs`/`RenderTimeMs`（`PiuLinkEngineProtocol.cs:68-74`） |
| 防泄漏 | 未显式规定 | 诊断只转发白名单日志前缀，防 SDP/凭据/URL 落盘（`controller_diagnostics.cpp:12-40`） | 遥测行 ≤64 KiB，命名管道与媒体面隔离 |
| 会话健康口径 | 无统一判定 | 无 | 3 s 窗口 + 3 s 预热，`loss>=30 \|\| (loss>=15 && prior>=15)` → poor，`loss<=5` 恢复（`feedback.rs:15-48`） |

## 3. Aerlyn 已领先的项（2.x 必须守住）

这六项在两家上游都不存在或不完整；2.x 的新增能力不得以削弱它们为代价。

| 能力 | Aerlyn 现状 | 上游对照 | 守住它的门禁 |
|---|---|---|---|
| 会话恢复 | 一次性票据（TTL 300 s，换票即作废）+ 续接表覆盖视频/输入/文件/剪贴板/音频 | CrossDesk 无媒体层 resume；PiuLink 只有重连退避 | 2.4 断线/恢复失败回退用例；票据重放必须拒绝 |
| 平面隔离 | 8 平面独立流、独立背压、`AdaptivePriorities` 不把 control 降档 | 两家都靠单一可靠控制通道复用 | `recv_control` 只取 ch0 的压力测试 |
| 文件续传 | credit + LSB 位图 + `FileResumeHint` + 块级摘要 | CrossDesk 有窗口无位图续传/无压缩；PiuLink 委托 TCP | A/B 续传与乱序用例 |
| 剪贴板预算 | 单项 16 MiB / 聚合 64 MiB / 块 256 KiB + credit | CrossDesk 单条 ≤128 KiB、无聚合预算 | 大剪贴板与超限拒绝用例 |
| 隐私屏状态 | 主机权威、单调 `revision`、`local_unlock_revision` 只影响本地 overlay | 两家都无协议级隐私屏状态机 | revision 回退必须被丢弃 |
| 逐 peer 预览订阅 | `PreviewSubscription`（fps/码率/宽高/codec/quality） | CrossDesk 有等价的 `deskhub_preview` v1/v2 | 64 个 viewer 状态上限与最新胜出 |

## 4. A 级：纳入 2.x 的吸收项

每条给出：**问题**（Aerlyn 当前缺什么）、**上游做法**（可核对的证据）、**落点**（里程碑与要写的可测条件）、**代价**（风险或前提）。所有落点都遵守 2.x 的「只增消息/能力位/可选字段」规则，不改既有字段语义。

### 4.1 2.1 会话权限

#### A1 延迟执行路径上的权限复核（防 TOCTOU）

- **问题**：2.1 只规定「host 在消息入口强制」，但排队后执行的输入/文件动作可能在执行时早已失去授权。
- **上游做法**：CrossDesk 的自动化任务入队后延迟执行，执行前重新校验 `ControllerEvents(remote_id)==source && IsAuthorizedController(remote_id)`，并有 2 s 截止与队列 32 上限（`automation_runtime.cpp:50-63`）。
- **落点**：2.1 增加「执行点复核」条款：`PermissionChanged` 之后，任何已在队列中的、会产生侧效的请求必须在下发前按当前 `revision` 重新判定；捕获到过期即回 `Error{3 Unauthorized}` 而不是静默丢弃。
- **代价**：宿主需要把「已入队」与「已提交」两个状态写进会话编排；协议侧只多一个错误码语义，不动 wire。

#### A2 限流与「需用户介入」的错误身份

- **问题**：Aerlyn 的 `ErrorInfo` 有 `retry_after_ms` 与 class，但没有一个表达「尝试过多、请等待」的码；认证冷却只能压成 `Busy{5}`。
- **上游做法**：CrossDesk 双维失败预算（来源 IP 20 / 目标凭据 5，900 s 窗口）+ 达阈值时从该次失败完成时刻重新计时完整 900 s + 被拦截请求不延长冷却；先原子预留额度再跑慢哈希（`lan_auth_limiter.cpp:36-77`）、桶满拒绝新 key 而非驱逐活跃记录（`:62-66`）。
- **落点**：2.1 新增错误码 `TooManyAttempts`（class = NeedsUser，必须携带 `retry_after_ms`），并规定同一凭证/来源连续失败后的冷却不得由新的失败请求延长。限流状态归宿主，不进 wire。
- **代价**：新错误码是纯增量（[协议规范 §13](../architecture/protocol.md) 只增不改）。

#### A3 恢复后的权限一致性

- **问题**：`Resume` 只续接媒体与传输状态；权限可能在断开期间变更。
- **上游做法**：CrossDesk 明确「信令重连 ≠ 新建远控会话」，但 LAN 侧断开即清会话；PiuLink 在串流引擎启动/恢复入口统一检查信任状态（`patches/0021`）。
- **落点**：2.1 规定恢复成功后 host 必须重发当前 `PermissionSet`（`revision` 只增），或直接以 `Bye{3}` 拒绝恢复并回完整握手；客户端在收到权限快照前不得注入任何输入。
- **代价**：`ResumeResult` 增加可选 `permission_revision`（可选字段，旧端忽略）。

### 4.2 2.2 输入 / 显示 / 剪贴板

#### A4 输入合并（coalescing）与溢出语义写成规范

- **问题**：`INPUT_BATCH` 只规定 `count ≤ 16` 与「按 `seq` 顺序注入」，没有规定合并策略；不同宿主会各自发明，导致同一手势在不同实现下产生不同边沿。
- **上游做法**：PiuLink 的合批函数把决策显式化为 `Merged/Skip/Stop`：只有 8 字节前缀相同的连续报告才可能合并；相对位移用 `checked_add`，i16 溢出即 `Stop`（**绝不回绕**）；绝对位移只在重复时合并 Y；触点状态迁移返回 `Stop/Skip` 以保边沿（`input_batch.rs:12-84`）。CrossDesk 在溢出时先释放全部按键/按钮再报 `overflow`（`remote_input_dispatcher.cpp:49-58`）。
- **落点**：2.2 写「合并规则」小节：可合并 = 同类型 + 同修饰 + 同触点集合；按键/按钮/滚轮边沿永不合并；位移溢出停止合并而非回绕；队列溢出时先释放所有按下态再报告。
- **代价**：纯文档 + 参考实现约束；wire 不动。

#### A5 显示模式请求/回执与 `display_key` 校验

- **问题**：Aerlyn 有 `FEATURE_RESOLUTION_PREF`（位 44）与 `display_key`，但没有任何「改分辨率/模式」的请求-回执消息；宿主要么自己造 JSON，要么改系统分辨率而不通知对端。
- **上游做法**：CrossDesk 用 `DisplayResolutionChange{display_id, display_key, resolution, request_id, accepted}` 成对请求/回执，`SupportsDisplayResolution` 同时比对 `display_id`、`display_key` 与该模式是否在 `modes` 内（`display_resolution.h:34-79`），偏好按 `display_key` 持久化而非会话内位置（`:60-67`）。
- **落点**：2.2 新增 `DisplayMode`（C→H：`req_id`、`display_key`、`width`、`height`、`fps`、`scale`）与 `DisplayModeResult`（H→C：`req_id`、`accepted`、`display_key`、实际生效四元组）；`display_key` 不匹配即拒绝（防热拔插改错屏）；请求与回执都必须回显同一 `req_id`。
- **能力位归属**：复用 [协议规范 §5.1](../architecture/protocol.md) 已声明的 bit 41 `FEATURE_DISPLAY_MODES`（消息存在与模式切换）与 bit 44 `FEATURE_RESOLUTION_PREF`（按 `display_key` 持久化）；不得另造新位，也不能让 41/44 继续空转。若实现前确认需要新位，必须在同一次变更里同步 §5.1 的能力位表与 `aerlyn-contract` 常量。
- **代价**：两条新控制消息 + 一个新门禁用例；旧端不认识即不发起。

#### A6 侧效操作的幂等键与「结果未知」分类

- **问题**：`FileDelete`/`FileRename`/`FileMkdir`/`SendCad` 都是非幂等动作。Aerlyn 没有幂等键，宿主在超时后重试可能删两次或改两次。
- **上游做法**：CrossDesk 的自动化 RPC 用单调 `id` + 结果表（≤512）配对请求与回执（`controller_requests.cpp:6-18`）；CLI 层进一步用 `operation_id` + 128 条/300 s 重放缓存，并在错误里区分 `retryable` 与 `side_effect_possible`，提交后失败返回 `outcome_unknown`（`agent.cpp:285-332`）。
- **落点**：2.2 给所有侧效控制消息增加可选 `op_id: u64`；host 在窗口内（建议 300 s / 128 条，可配置下限）对同 `op_id` 重放返回首次结果而不重复执行；超时类错误必须能表达「可能已生效」（新增错误码 `OutcomeUnknown`，class = NeedsUser）。
- **代价**：新增可选字段 + 一个错误码；host 需要一张有界重放表（与 A2 的限流表分开计费）。

#### A7 剪贴板来源标记（防回环）

- **问题**：双向剪贴板同步在「写入后系统再回读」时会形成回环；Aerlyn 的 `seq` 单调只能去重，不能表达「这条是本端写入的回声」。
- **上游做法**：CrossDesk 的 Web 剪贴板协议用 `id==0` 表示「宿主剪贴板更新」、非零 ID 表示「浏览器写入」，并要求写入完成后才回 `APPLIED/REJECTED`（`web_clipboard_protocol.h:61-74`；`clipboard_controller.cpp:139-160`）。
- **落点**：2.2 在 `ClipOffer`/`ClipData` 上增加可选 `origin`（0=未知/兼容、1=本端用户、2=对端注入），并规定「`origin` 与本端一致的内容不得再次回送」。
- **代价**：一个可选字段；旧端缺省 `0` 时行为不变（仍按 `seq` 去重）。

### 4.3 媒体：2.3 策略 / 2.4 编码与恢复

按 [2.0 路线图](2.0-roadmap.md) §11 的风险分层，媒体项拆成两版：A10–A14 是纯策略（**2.3，不动线格式**），A8/A9 是唯一可能碰线格式的两项（**2.4 单独成版，开工前必须过设计评审**）。

#### A8 帧尾可分片长度自描述（消掉 FEC 尾组漏洞）

- **问题**：协议规范 §6.5 明确规定：校验片载荷恒为 1080 B，因此发送方不得为「覆盖短尾片的满组」生成校验片，接收方也不得还原最后一个数据分片槽位。这是 1.2.2 为向后兼容收敛出的正确行为，代价是**尾组与帧尾片失去单丢片容错**。
- **上游做法**：PiuLink 在帧头里直接写末包有效长度 `tail = ((payload % cap + 7) % cap + 1)`，接收端无需知道帧总长即可定位末包边界（`video_header.rs:23`），因此尾组可以正常生成校验片。
- **落点**：2.4 新增能力位 `FEATURE_FEC_TAIL`。协商成功后，发送方在帧首公布本帧载荷总长（或末片有效长度），接收方据此允许尾组参与保护、并允许还原最后一个槽位但只采信其中 `tail` 字节；未协商时行为与 1.2.3 完全一致。
- **代价**：这是本文唯一必须做设计评审的条目。2.x 的**实现路径已定为唯一一条**：能力位 + 新增 ch2 平面消息携带帧级尾长；**不得改 20 B DATAGRAM 头的既有字段语义**（`reserved` 已被 `G` 占用，`flags` bit0/bit1 已占用）。「新头版本分层」属 3.0 候选（见 §8），不在 2.x。
- **规范债**：落地后 [协议规范 §6.5](../architecture/protocol.md) 的「接收方不得还原最后一个数据分片槽位」必须从无条件规则改成「未协商不得 / 已协商可」的条件结构，与代码同批交付。
- **门禁**：短尾片恢复后帧长必须精确等于原帧；短尾片**未被**恢复时仍走 `SliceNack`/IDR；与 1.2.3 对端互通时行为逐字节等同；新增的 ch2 消息同步进 §6 与附录 A，平面 type 计数与 `plane::type_id` 常量一致。

#### A9 自适应冗余率与更强的擦除码

- **问题**：Aerlyn 的 XOR FEC 组大小固定 `G=16`、每帧每 16 片 1 个校验片（≈6.25% 冗余），丢 2 片即无法恢复；冗余率不随实测丢包变化。
- **上游做法**：PiuLink 用 Cauchy over GF(256)（多项式 `0x11d`），最多 127 擦除；**单擦除走快路径**直接按逆系数分布、不做矩阵求逆（`recovery.rs:154-171`），多擦除才做 ≤128×128 高斯消元（`:172-209`）；冗余率 `percentage` 随帧头下发，由发送端按丢包调整。
- **落点**：2.4 增加第二档冗余后端 `FEC_RS`（能力位协商），并把冗余率做成可协商参数；保留 XOR 作为最低成本档。冗余率由 `NetReport.loss_ppm` 驱动，写入 2.3 的码率/拥塞反馈闭环。
- **代价**：engine 层新增纯算法模块（GF(256) 表 + 快路径 + 有界消元），wire 新增能力位与冗余率字段；不能照抄上游实现（许可，见 §1.2）。

#### A10 参考帧作废区间替代无差别 IDR

- **问题**：`RequestKeyframe` 只能要一个完整 IDR。一个丢片就换一个全帧，在低带宽链路上代价过高。
- **上游做法**：PiuLink 请求 `[last-32, last]` 的**参考帧作废区间**（24 B，两个 u64 LE），让编码器自行决定哪些帧还能救；只有显式 IDR 请求才发 IDR（`feedback.rs:121-150`）。
- **落点**：2.3 新增 `RequestReference`（C→H：`display`、`first_frame_id`、`last_frame_id`），能力位 `FEATURE_REF_INVALIDATION`；host 可回 `Ok`（已作废）或 `Error{2 UnsupportedCapability}`（不支持该区间，客户端退回 `RequestKeyframe`）。**不得为此预占新错误码**：50 已是 `CodecUnsupported`、52 是保留空洞且不得复用（`published_v3_v4_codes_do_not_move`）；若 2.3 实现时确认必须区分「区间不支持」与「能力位缺失」，才在 §13 追加新码并同步 `aerlyn-contract`。`RequestKeyframe` 保留为兜底。
- **代价**：一条新控制消息 + 一个能力位；宿主需要把「作废区间」翻译成编码器能力（部分编码器只支持 RFI 或只支持 IDR）。
- **门禁（额外一条）**：作废区间命中**未完成帧**时必须释放 pending 名额，与 [协议规范 §6.6](../architecture/protocol.md) 的 8 帧上限一致；否则反复作废会把重组器名额占死。

#### A11 丢包预测先于超时

- **问题**：Aerlyn 的 `SliceRecovery` 固定等 20 ms 再发一次 `RequestKeyframe`（AW-REQ-037）。在已经能判定「剩余片数不足以凑齐本帧」时继续等 20 ms 只是增加延迟。
- **上游做法**：`pl_block_readiness(total, needed, pending, missing, reported, reordered)`：只要 `missing > total - needed` 且未上报、无乱序证据，就提前返回「预测丢包」，但仍允许迟到包恢复（`loss.rs:3-9` 及其测试）。
- **落点**：2.3 把 `SliceRecovery` 从「定时」改成「可判定即发、否则到期发」：能证明凑不齐就立刻 NACK/请求，凑不齐仍等 20 ms；迟到恢复路径不变。
- **代价**：纯 engine 逻辑；AW-REQ-037 的验收用例需要增补「提前判定」分支。

#### A12 内容自适应编码策略（作为 engine 纯算法）

- **问题**：Aerlyn 有 `quality_mode` 与 `VideoAdjusted.reason=QUALITY_MODE`，但没有规定编码侧应如何观测与降档；阈值全靠宿主自定，无法验收。
- **上游做法**：PiuLink 只观测「编码输出字节 + QP」的 EMA（α=1/8）：`load<=220 && qp<3600` 连续 `5×fps` 帧后把目标降到 `max(output×125%, floor)`，`floor = max(4000, ceiling×60%)`；`load>=520` 连续 3 帧或 `qp>=3600` 连续 2 帧回升；降/升冷却分别为 `fps` 与 `2×fps` 帧；**明确声明「收到的流量是内容需求，不是可用带宽」**（`src/lib.rs:46-82`；`AutoBitrateController.cs:7-9`）。
- **落点**：2.3 在 engine 层提供 `ContentAdaptiveController`（纯输入输出，无 I/O）：输入编码输出字节、QP、fps、当前目标；输出新目标与 `VideoAdjusted.reason=CONTENT`。与 `NetReport` 驱动的那条路径严格分工，并在文档写明两套控制器的仲裁顺序（先网络、后内容）。
- **代价**：新增一个纯算法模块与其参数表；不涉及 wire 新字段（`quality_mode` 与 `VideoAdjusted` 已存在）。

#### A13 码率变更必须被应用侧确认

- **问题**：`VideoAdjusted` 是单向通知（`max_fps`/`actual_fps`/`reason`/`retry_after_ms`），没有码率字段，也没有「已生效」语义；客户端无法区分「策略已下发」与「编码器已改」。
- **上游做法**：PiuLink 只在驱动 `submit` 成功后才更新策略状态（`live_rate.rs:17-70`），并按新旧码率等比缩放 VBV；改码率用 `NV_ENC_RECONFIGURE` 不重建编码器但 `forceIDR=1`（`patches/0001:21-43`），避免 AV1/HEVC 客户端停在旧帧。
- **落点**：2.3 给 `VideoAdjusted` 增加可选 `applied_kbps` 与 `accepted: bool`：host 只有在编码器实际接受后才置 `accepted: true`；客户端未收到 `accepted` 时不得把本地策略状态推进。改码率后必须显式重发关键帧。
- **代价**：两个可选字段（旧端忽略，行为不变）。

#### A14 多 viewer 预算算术与预览订阅稳定性

- **问题**：2.3 说「多 viewer 共享编码、active/后台帧率与 CPU 预算」，但没有分配规则，无法写出可验收的基准。
- **上游做法**：CrossDesk 桌面墙的完整算术：默认总预算 20 Mbps（可选 2/5/10/20/50/100），每台可见设备**先保底至多 100 Kbps**（总预算不足时等分），余量按权重分配且**展开/独立窗 = 缩略图的 4 倍**，`320×320@30` 的需求基准 **500 Kbps**；达到需求上限的设备**让出余量而不强制用满**；音频、文件传输、普通连接不计入预算；**单纯重新分配带宽不触发全体关键帧**，暂停用 `fps=0`、恢复时由暂停方自己请求关键帧（`docs/deskhub.md:76-104`）。预览订阅侧：默认最长边 ≤320 px、按物理像素请求、尺寸稳定 **200 ms** 后才更新、不可见即暂停但「同设备另有可见独立窗口」时继续（`:60-76`）。
- **落点**：2.3 写一节「预算分配算法」，把上述规则写成 host 侧必须满足的算术（保底 / 权重 4× / 达上限让出 / 排除项 / 重分配不触发关键帧），并用 `PreviewSubscription` 的现有字段承载；不需要新 wire 字段。
- **代价**：纯文档 + 基准；但 2.3 的「4 viewer 基准」门禁必须分「按需求打满」与「按预算让出」两种场景。

### 4.4 2.5 韧性与可观测

#### A15 传输 profile 显式声明与硬门

- **问题**：TCP 降级会关掉 DATAGRAM、FEC 与流隔离，但这是**实现静默变化**：对端只看到「没有 DATAGRAM」，不知道原因，也没有办法要求「必须是低延迟路径」。
- **上游做法**：CrossDesk 把「必须加密」写成可协商前置条件：`Capabilities()` 声明 `host-only-ipv4/ipv6`、`dtls-srtp-all`、`password-auth-v1`，`Capable()` 缺任一项即失败，**没有静默降级分支**（`lan_session_manager.cpp:27-37`）。
- **落点**（已决策：**用能力位，不加字段**）：2.5 新增 `FEATURE_DATAGRAM`、`FEATURE_MTU1100`、`FEATURE_SINGLE_STREAM`（位号按 [2.0 路线图](2.0-roadmap.md) §4.2 的位分配纪律分配，起始 bit 50）。需要硬要求时放进现有 `Hello.caps_required`，不满足即 `Bye{2}`（复用 UnsupportedCapability），不得降级继续。TCP 降级路径必须清除 `FEATURE_DATAGRAM` 并让 `caps_required` 校验生效。
- **代价**：三个能力位 × 三处同步（`protocol.md` §5.1 / `src/caps.rs` / `aerlyn-contract`）+ `contract_sync` 覆盖 + 一个门禁用例。**不加 `Hello.transport_profile` / `transport_profile_required` 字段**：那会与 `caps_required` 形成两条并列的 required 通道，宿主要判两次；这是本项与上游实现有意的偏离。

#### A16 Ping 的 nonce 与活性语义 + 入站限速

- **问题**：Aerlyn 的 `Ping`/`Pong` 只是双向消息，没有 nonce、没有活性超时、没有入站频率限制；半开连接只能靠 90 s QUIC idle timeout 发现。
- **上游做法**：应用层每 5 s 发 8 字节随机 nonce（16 hex），15 s 未收到对应 pong 即 `HeartbeatTimeout` 断链；未 `opened` 超 8 s 即 `ConnectionTimeout`；入站 ping 的 nonce 非 16 hex 或每 5 s 超过 2 次即 Abort（`lan_transport.cpp:228-240`、`:394-401`）。
- **落点**：2.5 规定 `Ping` 必须携带 `nonce`、`Pong` 必须原样回显；定义「活性超时」为连续 N 个未回显 nonce（建议 15 s）；入站 `Ping` 速率超限直接 `Bye{8 ProtocolError}`。
- **代价**：`Ping`/`Pong` 加可选 `nonce`（旧端缺省回显空值即视为不支持活性检测）；超时表新增一行。

#### A17 错误带阶段身份

- **问题**：`ErrorInfo{code, class, need, retry_after_ms}` 只有 33 个码；握手期超时、媒体期超时、文件期超时压成同一个 `Timeout{7}`，宿主无法分类告警。
- **上游做法**：CrossDesk 给每个相位一个独立错误名：`Timeout` / `IceConnectionTimeout` / `SecureTransportFailed` / `InvalidSignal` / `CredentialsChanged` / `PeerPreparationFailed`，相位超时分别为 8/10/5/15/15 s（`lan_session_manager.cpp:45-68`）。
- **落点**：2.5 在 `ErrorInfo` 增加 `stage: u8`（0=未知、1=连接、2=TLS、3=握手、4=子通道、5=请求应答、6=媒体、7=文件、8=剪贴板、9=音频、10=输入），超时类错误**必须**带 `stage`。`stage` 是「错误发生在哪一段」的分类字段，**不与 §14 的超时条目一一对应**（§14 有九项，含 token TTL 与恢复票 TTL）；映射以 §14 表格 + `timeouts::TimeoutPhase` 为准。
- **代价**：一个可选字段；旧端缺省 `0`，行为不变。

#### A18 指标字段表与导出上限

- **问题**：2.5 要求「指标导出有字段表」，但目前没有候选字段集，也没有「不采集内容」的可执行约束。
- **上游做法**：PiuLink 的遥测行给出完整字段与范围校验（`PiuLinkEngineProtocol.cs:68-90`），并限制单行 ≤64 KiB、与媒体面隔离；CrossDesk 按面统计入/出/丢（`video`/`audio`/`data`/`total`）并带 `srtp`/`mode`/`decoder`（`mobile_controller_protocol.h:42-56`），诊断日志只转发白名单前缀以防 SDP/凭据落盘（`controller_diagnostics.cpp:12-40`）。
- **落点**（已决策：**宿主本地契约，不进 wire**）：2.5 把字段表写进 [分层与传输边界](../architecture/layering.md) 的适配器/宿主指引，作为实现约束而非协议约束；协议库只保证 `HostStats`/`NetReport` 已有字段的语义。字段至少包含：连接（`mode`=direct/degraded、`transport_profile` 描述、RTT 与方差）、视频（协商上限/当前目标/实际 fps/网络丢包率/抖动丢包率/解码耗时/渲染耗时/在途窗口）、文件（credit、在途块、重传次数）、音频（jitter、`target_ms`、`concealed`、`clock_reanchors`、`clock_skew_ppm`）、恢复（票据使用/拒绝计数）。导出必须满足：字段白名单、单条 ≤64 KiB、不含屏幕/剪贴板内容、不含 SDP/地址/凭证。
- **代价**：纯文档 + 宿主侧测试；**无 wire 变更**，也不进本仓库的协议门禁。指标名一旦进线格式，改名就是 breaking；而它的消费者是宿主自己的诊断导出，不是对端——这是有意偏离上游（CrossDesk/PiuLink 都把遥测放进控制面）。

## 5. B 级：2.x 候选（未排期）

按 2.0 路线图「新想法进 2.x 候选，不插队」处理：下表条目**没有**里程碑，也没有门禁；需要真实需求时先补验收条件再提升为 A。

| 编号 | 候选 | 上游依据 | 为什么暂不排期 |
|---|---|---|---|
| B1 | 一次性准入凭证（`AdmissionGrant`：绑定会话 + 传输对端 + 过期，单次消费，串流启动/恢复入口统一校验） | PiuLink `patches/0021-device-access-launch-gate.patch` 的 `arm_device_launch` / `consume_device_launch` | 与 2.1 的权限矩阵职责重叠；先看 2.1 落地后是否仍缺「按会话计的一次性许可」 |
| B2 | 早到消息有界缓冲（peer 未就绪时按序回放） | CrossDesk `pending_receive` ≤128 条，`lan_session_manager.cpp:471-486,726-734` | Aerlyn 的子通道有 `ChannelHello` 与 token TTL，竞态面更窄；需要先有实测竞态 |
| B3 | 端口/监听策略：绑定即持有、端口按 IP 为键、已保存端口冲突宁可报错不改号 | CrossDesk `lan_session_manager.cpp:207-221,317-323` | 属宿主/适配器职责，不是 wire 契约；应写进 `architecture/layering.md` 的适配器指引而非 roadmap |
| B4 | 单 socket 首字节分流（复用打洞后的 NAT 映射） | PiuLink `rawudp.go:16`（`rawMagic=0x21`）、`rendezvous.go:90-111` | 属 L2 适配器技术；Aerlyn 的 `Transport` 已有 `send_datagram`/`recv_datagram`，是否再加「第二路径」要看宿主需求 |
| B5 | ICE 候选预算按路径种类配额（每类先保一条再按优先级填满） | PiuLink `rendezvous.go:56-77` | 同上，L2/L3 边界外的编排策略 |
| B6 | 编码器热重配（不重建编码器 + 强制 IDR + VBV 等比缩放） | PiuLink `patches/0001:21-43`、`live_rate.rs:17-70` | A13 只要求「确认语义」；是否规定重配方式属于宿主对编码器的适配 |
| B7 | 音频 4+2 固定 FEC（任意 4 片可重建） | PiuLink `recovery.rs:213-216`、`audio_queue.rs:415-445` | Aerlyn 的 RED ≤3 包 + 抖动缓冲已覆盖大部分场景；需要先有「音频丢包实测」证明 RED 不足 |

## 6. C 级：不采纳与反例

| 编号 | 反例 | 上游证据 | 判断 |
|---|---|---|---|
| C1 | 版本号三处同步（路径 / 子协议 / 消息 `version`） | CrossDesk `lan_transport.cpp:26-27` + `lan_session_manager.cpp:351` | 不采纳。Aerlyn 的版本权威是 `proto_version` 单值 + ALPN 主号（[版本策略](versioning.md)）；仅改一处即静默不兼容的形态必须避免 |
| C2 | 无媒体层恢复 | CrossDesk 断开即清会话；PiuLink 只有重连退避 | 不采纳。这正是 Aerlyn 的领先项，2.4 继续加固而不是削弱 |
| C3 | 无中继兜底 | PiuLink `services/rendezvous/README.md` + `stun.go` 仅 IPv4 Binding | 不采纳。对称 NAT 下直接失败；Aerlyn 的传输适配器必须能表达「无可用路径」并回明确错误码 |
| C4 | 「自动码率」运行期不改目标 | PiuLink `AutoBitrateController.cs:7-9` 自述「运行期不再改目标」 | 不采纳该命名与行为组合。若要叫「自动」，就必须在运行期由 A12 的控制器真实改变目标 |
| C5 | 进程级共享丢包状态机 | PiuLink `feedback.rs:50-54` 的 `static HEALTH` | 不采纳。多会话会串扰；Aerlyn 的所有 engine 状态必须按会话实例化 |
| C6 | 协议层零测试 | CrossDesk 的 `lan_transport`/`lan_session_manager`/`web_clipboard`/`preview_subscription` 无任何测试引用 | 不采纳。Aerlyn 每个吸收项都必须带验收用例（见 §7 门禁列） |
| C7 | TLS 内明文固定长度密码 | CrossDesk 6 位密码 + `DecryptPassword` 硬编码 6 字节（`lan_identity.cpp:152`）+ 已弃用 SPAKE2+ 仅作迁移读取 | 不采纳。密码策略归宿主，但「长度双重写死」这类耦合要写进风险清单 |
| C8 | 自签证书无 pinning/TOFU | CrossDesk `lan_identity.cpp:372-378` 只校验有效期/自签/用途 | 不采纳。Aerlyn 的 `expected_host_fp` 是可选但必须可用的钉扎点；2.4 要把「钉扎缺失时的告警」写清楚 |
| C9 | 帧内 block 严格顺序（乱序即整帧丢弃） | PiuLink `frame.rs:44-73` | 不采纳。Aerlyn 的 `VideoReassembler` 支持跨帧乱序、重复幂等、8 帧并发；更宽容的重组器是优势，不退回严格顺序 |

## 7. 落点映射与新增门禁

| 里程碑 | 吸收项 | 新增门禁（都能跑） |
|---|---|---|
| `2.1.0` 会话权限 | A1 执行点复核、A2 `TooManyAttempts`、A3 恢复后权限快照 | 队列中动作在 `PermissionChanged` 后按新 revision 复核；恢复后未收到权限快照前注入输入必须被拒；`TooManyAttempts` 携带 `retry_after_ms` 且冷却不被新失败延长 |
| `2.2.0` 输入/显示/剪贴板 | A4 合并规则、A5 `DisplayMode`、A6 `op_id` 幂等、A7 剪贴板 `origin` | 合并规则表逐条用例（含溢出）；`display_key` 不匹配拒绝；同 `op_id` 重放返回首结果；`origin` 与本端一致不回送 |
| `2.3.0` 媒体策略与多 viewer | A10 参考帧作废、A11 丢包预测、A12 内容自适应、A13 码率确认、A14 预算算术（**不动线格式**） | 作废区间替代 IDR 的带宽对比；作废区间命中未完成帧必须释放 pending 名额；预测式丢包比定时早发；内容控制器参数表回归；未 `accepted` 时策略状态不推进；4 viewer 基准分「打满」与「让出」两场景 |
| `2.4.0` 媒体编码与恢复（唯一碰线候选） | A8 帧尾自描述、A9 自适应 FEC | 短尾片恢复后帧长精确；未协商时与 1.2.3 逐字节等同；丢 2 片在 `FEC_RS` 下可恢复；新增 ch2 消息同步进 §6 与附录 A |
| `2.5.0` 韧性与可观测 | A15 传输能力硬门（**能力位**）、A16 Ping nonce、A17 错误 `stage`、A18 指标导出（**宿主本地契约**） | 缺 DATAGRAM 且 `caps_required` 含该位时必须 `Bye{2}` 而非降级；半开连接在活性超时内被发现；超时错误必带 `stage`；能力位三处同步 |

## 8. 3.0 候选（本文不排期）

以下三项都**改既有 wire 语义**，按 [2.0 路线图](2.0-roadmap.md) §1 必须留到 3.0：

1. **帧头版本分层与局部头解析**：上游用 6 级头长表 + `HAS_KIND/HAS_LATENCY/HAS_TAIL/COMPLETE` 标志位让同一个解析器服务新旧客户端（PiuLink `video_header.rs:46-87`）。Aerlyn 现在是单版本 36 B 固定头；若 3.0 引入头版本，需要这套「声明长度超出实际仍返回可用字段」的降级语义。
2. **签名转录加协议域标签**：两家上游都用带版本号的 ASCII 标签做签名域隔离（CrossDesk `["crossdesk.device-login.v1", …]`、PiuLink `"piulink-auth-v1|…"`）。Aerlyn 的转录已含 `alpn_major`，构成部分域隔离，但没有显式协议名标签；只有在出现「同一密钥签多个协议」时才成为真实风险，届时应作为 3.0 的转录变更一次做完。
3. **wire 版本区间协商**：上游都在多代共存（RTSP 代际分支、三处版本门、头长分层）。Aerlyn 明确 1.x/2.x 不协商（[版本策略](versioning.md)）；引入区间协商必须先有跨大版本共存的实测需求，并同时解决 C1 的反例。

## 9. 相关页面

- [协议规范 1.2.3](../architecture/protocol.md)：线格式、状态机、常量、§6.5 FEC 受保护范围
- [需求规格](../architecture/requirements.md)：AW-REQ-001…063 与验收命令
- [分层与传输边界](../architecture/layering.md)：B3/B4/B5 这类适配器策略的归属
- [2.0 路线图](2.0-roadmap.md)：本文 A 档的落点与门禁
- [版本策略](versioning.md)：为什么 A8/A9 只能走能力位、§8 三项只能等 3.0
- [已知问题](../known-issues.md)：A8/A11/A17 对应的现存缺口
