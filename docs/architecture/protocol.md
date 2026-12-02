---
id: aerlyn-wire-protocol
type: architecture-design
title: Aerlyn Wire 协议规范 2.6.6（wire 400）
status: active
version: 2.6.6
wire_proto_version: 400
alpn: aerlyn/4
date: 2026-11-21
---

# Aerlyn Wire 协议规范 2.6.6

Aerlyn Wire 是桌面远控/远程桌面场景的二进制会话协议：八个并行平面（control / input / video / file / cursor / audio / feedback / clipboard）共享一条已认证的 QUIC 连接（可降级为 TCP），每个平面独立流、独立优先级、独立背压。本文是 2.6.6 的完整线格式与状态机规范；2.6.1–2.6.5 是四轮代码评审的修复补丁（握手改 3 RTT、FEC 校验片上界与固定槽位系数、恢复期权限门禁、音频时间戳校验与跳队恢复等），wire 始终 `400`；2.0.0 只改 Rust API 形状，2.1.0 新增 `PermissionChanged` 与错误码 14，2.2.0 新增输入事件 kind 8–11、`KeyboardLayout`/`DisplayMode`/`DisplayModeResult`、`ClipOffer.origin`、`op_id` 与错误码 36，既有字段与 1.2.3 逐字节相同。

**只有本文的数值与布局是规范性的。** 常量名指向 `src/` 中的定义处，便于逐条核对。

---

## 0. 范围、分层与名词

### 0.1 三层职责

| 层 | 内容 | 落点 |
|---|---|---|
| **wire** | 线格式、消息集合与字段、状态机与方向校验、常量与不变量、错误码、超时预算 | `src/` |
| **engine** | 纯逻辑算法：credit 窗口、位图续传、抖动缓冲、DATAGRAM 重组、XOR FEC、优先级策略、RTT/时钟基线 | `src/` |
| **参考实现** | IO 执行（QUIC/TCP 连接、流调度）、编解码器、zstd/SHA-256 计算、屏幕采集与注入、并发模型、指标 | `opsdesk-net` / `opsdesk-service` / `opsdesk-client-core` / `opsdesk-lan` |

规范里出现「执行在参考实现」的条目，描述的是**协议要求的行为**，不是线格式的一部分：私有实现只要满足同样的可观测语义，即视为符合本规范。

### 0.2 名词

| 名词 | 含义 |
|---|---|
| 平面（plane） | 一个逻辑数据面，对应一个 `CH_*` 通道号，多流模式下独占一条 QUIC 双向流 |
| 控制面 | `CH_CONTROL`（ch0），唯一承载 JSON 消息的通道 |
| 消息（message） | 一次 `MessageIo::send` 提交的完整字节串；接收方一次 `recv` 恰好得到一条 |
| 帧（frame） | 平面帧：`9 B 头 + 载荷` |
| 任务（task） | 一次文件/剪贴板传输，用 `task_id` 标识 |
| credit | 接收方授予发送方的「在途块数」额度，单位是块 |
| 票据（ticket） | 会话恢复凭证，一次性 |

---

## 1. 传输契约

### 1.1 ALPN 与协议版本

| 项 | 值 |
|---|---|
| ALPN（QUIC） | `aerlyn/4` |
| ALPN（TCP 降级） | `aerlyn/4-tcp` |
| 线协议主版本 | `proto_version = 400`（与 ALPN 主号 4 绑定，见 `handshake.rs:81` `ALPN_MAJOR = 4`） |

握手消息 `Hello.version` / `Challenge.version` / `Welcome.version` 是 **u16 单值**：双方必须完全相等，不做区间协商。

### 1.2 消息边界契约（`MessageIo`）

协议引擎只依赖下面六个动作（`src/transport.rs:11`）：

| 动作 | 语义 |
|---|---|
| `send(bytes)` | 一次提交**一条完整消息**；实现负责写入与分片，调用方不得二次分帧 |
| `recv()` | 一次返回**一条完整消息**；`Ok(None)` 表示对端正常关闭；半条消息必须报 `UnexpectedEof`，不得静默截断 |
| `recv_control()` | 读取下一条**控制面**消息。多流实现必须只从 control 流读取；单流实现默认退化为 `recv` |
| `recv_timeout(d)` | 带超时读取，超时返回 `WouldBlock`，正常关闭返回 `Ok(None)`；不支持时返回 `Unsupported` |
| `flush()` | 等待此前提交的 `send` 真正写出；默认空实现 |
| `close()` | 关闭传输 |

硬性要求：**多流实现必须实现 `recv_control`**。否则控制面读端会取到视频/文件平面帧，把 9 B 平面头当 `[u32 len]` 解析（典型故障：`bad control frame length`）。仅提供 `recv()` 的实现只允许用于单流模式。

平面级可选能力（同一 trait 家族的 `Transport`）：`recv_channel(channel)` 定点读取某通道、`last_channel()` 报告最近一次读取的通道、`set_stream_priorities()` 应用跨端流权重；不支持时返回 `Unsupported`，调用方必须降级到「应用层排队」而不是失败。

### 1.3 QUIC 基线参数

| 参数 | 值 |
|---|---|
| 双向流上限 | 16 |
| 单向流上限 | 64 |
| keep-alive | 15 s |
| idle timeout | 90 s |
| 单流接收窗口 | 8 MiB |
| 连接接收窗口 | 32 MiB |
| 拥塞控制 | Cubic（默认）；BBR 可经环境变量切换做 A/B |

多流模式（默认）：8 条双向流的第 *i* 条承载 channel *i*。单流兼容模式：全部平面复用同一条流，按平面头里的 channel 字节路由。

连接建立后写平面元数据的方式：发送方在流上先发 1 字节 channel 号（`open_extra`），接收方按该字节把流绑定到平面（`accept_extra`）；channel 号必须 < 8，否则为协议错误。

### 1.4 TCP 降级

TCP 不提供流隔离与 DATAGRAM，因此：

- 视频 DATAGRAM 路径禁用，全部走可靠流切片；
- 单流承载全部平面，按平面头路由；
- **必须清掉 `FEATURE_DATAGRAM`**（`caps_for_tcp`），并保持 `caps_required` 里的需求位不变：对端若要求 DATAGRAM，本次握手必须以 `Bye{2}` 失败，不得静默降级成 TCP 继续；
- 应用三档 QoS（`TcpTier`）：按 RTT 与丢包分档，`RTT ≥ 300 ms` 或 `丢包 ≥ 20‰` → Fair，`RTT ≥ 500 ms` 或 `丢包 ≥ 50‰` → Poor；**向下立刻生效、向上需连续 15 s 无劣化才升档**（步进 3 s，滞回防抖）。
- 每档限制视频帧率/码率与文件块上限：Good 为传输上限（`TCP_MAX_VIDEO_FPS = 30`、`TCP_MAX_VIDEO_KBPS = 8_000`），Fair 为 15 fps / 4 000 kbps / 128 KiB，Poor 为 8 fps / 2 000 kbps / 64 KiB。

### 1.5 分帧总则

| 位置 | 布局 |
|---|---|
| `CH_CONTROL`（ch0） | `[u32 len][JSON UTF-8]`，`len` 为 JSON 字节数，大端 |
| 其余平面 | `[u8 channel][u16 type][u16 flags][u32 len][payload]`，共 9 B 头（`FRAME_HEADER_LEN = 9`） |

上限：`MAX_CONTROL_LEN = 1 MiB`、`MAX_HANDSHAKE_CONTROL_LEN = 128 KiB`（握手期，任何握手消息超过即断）、`MAX_FRAME_LEN = 16 MiB`。超限必须拒绝，不得截断。

---

## 2. 通道与优先级

### 2.1 通道号

| ch | 名称 | 内容 |
|---|---|---|
| 0 | `CH_CONTROL` | JSON 消息（握手、控制、文件/剪贴板协商、优先级、恢复） |
| 1 | `CH_INPUT` | 输入批量（可靠流或 DATAGRAM，同载荷） |
| 2 | `CH_VIDEO` | 视频帧（可靠流切片 + DATAGRAM 并行） |
| 3 | `CH_FILE` | 文件块与 ack |
| 4 | `CH_CURSOR` | 光标形状/位置 |
| 5 | `CH_AUDIO` | 音频帧 |
| 6 | `CH_FEEDBACK` | FrameAck / NetReport / SliceNack |
| 7 | `CH_CLIPBOARD` | 剪贴板数据块与 ack |

### 2.2 默认权重

`[100, 90, 50, 10, 60, 40, 30, 20]`，顺序同 ch0…ch7（control 最高，file 最低）。权重是相对值，实现可映射为 QUIC 流优先级或应用层排队顺序。

### 2.3 优先级协商

`PlanePriorities`（JSON，双向）：

```json
{ "type": "PlanePriorities", "req_id": 7, "priorities": [100,90,50,10,60,40,30,20], "ack": false }
```

- 数组恒为 8 项，索引即通道号；
- 接收方应用后必须回一条**同 `req_id`**、`ack: true` 的消息；`ack: true` 的消息不再被回复；
- 已认证会话即可协商，不要求额外能力位。

### 2.4 自适应优先级（engine）

`AdaptivePriorities` 以默认权重为基线，按各平面积压字节做指数平滑调整：输入/视频/光标积压时上抬，批量平面（file/clipboard）积压下压。输出恒为 8 项合法权重，且不会把 control 降到非最高档。

### 2.5 背压队列容量

| 平面 | 队列容量（条） | 溢出策略 |
|---|---|---|
| control | 16 | 阻塞等待 |
| input | 4 096 | 丢最旧 |
| video | 1 | 覆盖（总是发最新帧） |
| cursor | 4 | 丢最旧 |

---

### 2.6 多 viewer 预算（engine 策略，2.3.0）

会话视频总预算只在**可见 viewer** 之间分配，音频、文件与普通连接不计入：

1. 总预算不足「可见数 × 保底」时**等分**（降级，不保底）；
2. 否则每人先拿保底（默认 300 kbps），余量按权重分配：展开/独立窗权重 4、缩略图权重 1；
3. 达到自己 `demand_kbps` 的 viewer 让出余量，余量按同一权重继续注水（water-filling），最终剩下的记为 unused；
4. 不可见 viewer 的份额与帧率恒为 0（`fps = 0` 暂停）；同设备另有可见独立窗口时由宿主把它标为可见；
5. 单纯重分配**不触发全体关键帧**——重分配不改编码参数，关键帧只由分辨率/编码器变更路径触发；
6. 预览缩略图默认最长边 320 px（**默认值，宿主可配**），按物理像素等比缩放，目标尺寸连续稳定 200 ms 后才切换编码尺寸。

预算策略与预览默认值不是 wire 常量，不进能力位；宿主可覆盖。

## 3. 握手（3 RTT）

### 3.1 时序

```
Client                                  Host
  |-- Hello{version,caps,caps_required,
  |         codec_caps,caps_ext,...} ----->|   RTT 1
  |<---- Challenge{nonce,host_fp,version, |
  |              caps,caps_ext} ----------|
  |-- Auth{signature} ------------------->|   RTT 2
  |                              （主机验签）|
  |<---- Welcome{version,caps,session_id, |
  |              token,host_fp,            |   RTT 3
  |              resume_ticket} -----------|
  |-- Ok/首条业务消息 ------------------->|
```

要点：

1. **验签成功后才发 `Welcome`**。`Welcome` 里的 `token` 与 `resume_ticket` 是凭证，不得在未认证阶段落到对端手里；2.6.0 及以前把 `Challenge`+`Welcome` 同航班发出（乐观应答），未认证对端能拿到可重放的恢复票，2.6.1 起已改为验签后发。
2. 因此正常路径是 3 RTT。多出的一轮是凭证不泄露的代价；如需降回 2 RTT，必须同时给恢复票做单次核销（`TicketStore::redeem`）并重新评估风险。
3. `Auth` 验签失败时主机直接回 `Bye{12}`，不产生会话；拿不到 `Welcome` 就没有任何凭证。
4. `Challenge.nonce` 是本次握手的一次性随机数；签名原文覆盖 `nonce`、双方 `version`、`caps` 与 `caps_ext`，防止降级与能力篡改。

### 3.2 消息字段

| 消息 | 字段 |
|---|---|
| `Hello` | `version: u16`、`public_key`、`caps: u64`、`caps_required: u64`、`codec_caps: CodecCap[]`、`caps_ext`、`actor_host`、`extensions` |
| `Challenge` | `nonce`、`host_fp`（主机指纹）、`version: u16`、`caps: u64`、`caps_ext` |
| `Auth` | `signature` |
| `Welcome` | `version: u16`、`caps: u64`、`session_id`、`token`、`host_fp`、`resume_ticket`、`extensions` |

### 3.3 版本与能力校验

- `Hello.version != 本端 version` → `Bye{1}`（UnsupportedVersion），不继续；
- `caps_required & !peer_caps != 0` → `Bye{2}`（UnsupportedCapability）；
- `Challenge.host_fp` 与期望指纹不符 → `Bye{11}`（HostFingerprintMismatch）；
- `Auth` 验签失败 → `Bye{12}`；
- `token` 失效/过期 → `Bye{13}`（TokenInvalid）。

### 3.4 扩展块

扩展有两种承载形式，语义相同（一组 `tag → value`），编码不同：

| 字段 | 类型 | 编码 |
|---|---|---|
| `Hello.extensions`、`Welcome.extensions`、`VideoConfig.extensions`、`FileAccept.extensions` | `Extension[]` | JSON 数组，元素为 `{"tag": u16, "value": byte[]}`；`value` 序列化为 0–255 的整数数组 |
| `Hello.caps_ext`、`FileOffer.extensions` | `byte[]` | 下面的带计数 TLV 字节容器 |

JSON 形式不设容器级计数上限，但整条消息仍受 `MAX_CONTROL_LEN`（1 MiB）约束；握手阶段的 `Hello`/`Challenge`/`Auth`/`Welcome` 另受 `MAX_HANDSHAKE_CONTROL_LEN`（128 KiB）约束。TLV 字节容器（大端）：

```text
u16 count
repeat count:
  u16 tag
  u16 len
  u8  value[len]
```

`count ≤ 64`、编码后总长 `≤ 4096 B`；已知 tag 不得重复。`count` 与实际条目数不符、`len` 超出剩余字节、尾随残余字节、超限都是协议错误。

握手同时使用两种形式且内容必须一致：`Hello.caps_ext` = `Hello.extensions` 的 TLV 编码；`Challenge.caps_ext` 原样复制 `Hello.caps_ext`。`caps_ext` 参与签名转录（`AW-REQ-013`），字节必须逐位一致。

`Welcome.extensions` 分两种情形：客户端给了非空 `extensions` 时原样回写同一组条目；`Hello.extensions` 为空时主机用**协商后**的 `version` 与 `caps`（`Hello.caps & 主机 caps`）自行生成 tag 1/2，此时 `EXT_CAPS` 是交集值，不保证等于 `Hello.caps_ext` 中的值。客户端不得假定 `Welcome.extensions` 等于 `Hello.extensions`。

| tag | 名称 | 值 |
|---|---|---|
| 1 | `EXT_WIRE_VERSION` | 线版本（冗余校验） |
| 2 | `EXT_CAPS` | 扩展能力位图 |

未知 tag 跳过并计数（其值不保留）；不得因未知 tag 拒绝消息或断开会话。

### 3.5 子通道握手

主会话建立后，附加流用 `ChannelHello` / `ChannelWelcome` 完成绑定：

- `ChannelHello`（C→H）携带会话 `token` 与目标平面；
- 会话 `token` TTL 60 s，过期即拒绝；
- 超时 1 s 未收到 `ChannelWelcome` 视为失败，关闭该流。

---

## 4. 会话恢复

### 4.1 票据

```rust
ResumeTicket { id: u64, nonce: [16]u8, exp_ms: u64 }
```

- TTL 300 s；
- **一次性**：成功换票后旧票立即作废，重放返回「已使用」。

### 4.2 恢复消息

| 消息 | 方向 | 字段 |
|---|---|---|
| `Resume` | C→H | `ticket_id: u64`、`nonce`、`last_frame_id: u32`、`last_input_seq: u32` |
| `ResumeResult` | H→C | `ok: bool`、`code: u16`、`need: u64`、`ticket`（新票）、`session_id`、`permission_revision: u64` |

### 4.3 续接状态

主机侧维护每会话的续接表：最近视频 `frame_id`、最近输入 `seq`、每个文件 `task_id` 的 `received_upto`、剪贴板 `seq`、音频序号。恢复成功后：

- 视频从主机下一个 IDR 继续，客户端丢弃 `frame_id ≤ last_frame_id` 的帧与分片；
- 输入按 `seq` 去重，`seq ≤ last_input_seq` 的事件不重复注入；
- 文件用 `received_upto` 续传，配合 `FileResumeHint` 让发送方跳过已确认区间；
- 剪贴板按 `seq` 续传。

失败码：`21` ResumeExpired、`35` ResumeMetaMismatch（票据与会话元数据不匹配）。恢复失败后客户端回到完整握手。

**权限快照（2.1.0）**：`ResumeResult.permission_revision` 是主机当前的权限 revision。

- 主机必须在恢复成功后**重发**当前 `PermissionChanged`（或携带同一 revision 的快照），`permission_revision` 必须等于该 revision；
- 客户端收到的 `permission_revision` 必须非 `0` 且不小于本地 revision，否则以 `Bye{3}`（Unauthorized）拒绝恢复；
- 门禁通过后本地权限**仍复位为「快照未知」**，直到主机重发快照才能解锁；快照可以是**同一 revision**（`before == after`），主机用 `SessionMachine::permission_snapshot()` 取要重发的那条。
- 客户端在收到快照前**不得**注入输入：`SessionMachine::input_allowed()` 在快照到达前为 `false`；
- handshake 返回的 `Session` 结构有一个 `permission_revision` 字段，表示本端当前广告的 revision；主机变更权限时必须同步它，否则下一次恢复会带旧 revision。

**恢复期的两侧责任（2.6.3）**：

| 侧 | 必须做 | 不做会怎样 |
|---|---|---|
| 主机 | 把上一会话的权限视图交给 `SessionMachine::restore_permissions()`，恢复后仍然按它执行门禁 | 新建 machine 默认是 owner + 全量，一个被降权的对端恢复后直接提权 |
| 主机 | 恢复后重发 `permission_snapshot()` | 对端一直等不到快照，注入被封 |
| 客户端 | 恢复**失败**时（`ResumeResult.ok == false` 或本地拒绝恢复）调 `begin_new_session()` | 上一会话的 revision 会把新会话的合法快照全判成 stale，注入永久锁死且不报错 |
| 客户端 | 恢复**成功**时不要调 `begin_new_session()`（重发快照仍用同 revision） | 会把上一会话的权限记忆全部丢掉 |

---

## 5. 能力与编码协商

### 5.1 能力位

`caps` 为 `u64` 位图。本规范定义视频相关位：

| 位 | 常量 | 含义 |
|---|---|---|
| 12 | `VIDEO_H264` | H.264 |
| 13 | `VIDEO_H265` | H.265 / HEVC |
| 14 | `VIDEO_VP8` | VP8 |
| 15 | `VIDEO_VP9` | VP9 |
| 16 | `VIDEO_AV1` | AV1 |
| 34 | `VIDEO_RAW` | 未压缩 BGRA 回退 |

功能能力位与 `version` 独立，本规范定义：

| 位 | 常量 | 含义 |
|---|---|---|
| 40 | `FEATURE_PRIVACY` | 隐私屏状态机与本地输入阻断 |
| 41 | `FEATURE_DISPLAY_MODES` | 显示模式枚举/切换 |
| 42 | `FEATURE_TEXT_INPUT` | 长文本注入 |
| 43 | `FEATURE_PREVIEW` | 逐 peer 预览订阅 |
| 44 | `FEATURE_RESOLUTION_PREF` | 按 `display_key` 持久化分辨率偏好 |
| 45 | `FEATURE_FPS15` | 15 fps 档 |
| 46 | `FEATURE_BANDWIDTH` | 逐 peer 带宽预算 |
| 47 | `FEATURE_FILE_BROWSER` | 文件浏览 |
| 48 | `FEATURE_FILE_CLIPBOARD` | 文件剪贴板 |
| 50 | `FEATURE_DATAGRAM` | 支持 QUIC DATAGRAM 平面 |
| 51 | `FEATURE_MTU1100` | 支持 1100 B DATAGRAM MTU |
| 52 | `FEATURE_SINGLE_STREAM` | 支持单流承载全部平面 |
| 53 | `FEATURE_IME_INPUT` | IME 合成/提交/取消事件 |
| 54 | `FEATURE_PEN_INPUT` | 笔输入事件 |
| 55 | `FEATURE_KEYBOARD_LAYOUT` | `KeyboardLayout` 声明 |
| 56 | `FEATURE_CLIP_ORIGIN` | `ClipOffer.origin` 回环抑制 |
| 57 | `FEATURE_REF_INVALIDATION` | `RequestReference` 参考帧作废区间 |
| 58 | `FEATURE_FEC_TAIL` | `FRAME_TAIL` 帧尾自描述 |
| 59 | `FEATURE_FEC_RS` | Reed–Solomon 纠擦除校验片 |

其余位由实现按产品策略分配并在同一字段协商；**未知位必须原样保留**，不得因存在未知位而拒绝会话。旧端忽略未实现的功能位，新端只打开已实现的功能位；功能位不得用来替代协议版本判断。

`DisplayInfo.display_key` 是跨会话稳定的 64 位显示器身份，`0` 表示未知；它不随 `id`/分辨率/坐标变化而改变。旧端缺省按 `0` 处理。

#### 位分配纪律（2.0.0 起为规范条款）

新增任何一个 `caps` 位都必须**同批**改四处，否则 `tests/contract_sync.rs` 或 `tests/spec_consistency.rs` 失败：

1. 本节的能力位表（位号 + 常量名 + 含义）；
2. `src/caps.rs` 的常量与 `FeatureCaps::ALL` / `VideoCaps::ALL`；
3. `aerlyn-contract` 的具名常量与 `FEATURE_BITS` / `VIDEO_BITS` 登记表；
4. `tests/contract_sync.rs` 的引擎侧常量表。

三条硬规则：

- **永不复用位号**：即使某个功能废弃，其位号也不得重新分配，只标为废弃；
- **每位一行**：没有本节表行、没有 contract 常量、没有 sync 断言的位不算已分配；
- **区段归位**：40–49 是 1.2.x 已分配的功能位；50–52 是 2.5.0 的传输硬门（`FEATURE_DATAGRAM` / `FEATURE_MTU1100` / `FEATURE_SINGLE_STREAM`）；53 起按交付顺序分配，新位不得插进已用区段的空隙。

传输硬门的用法：需要硬要求时把这三位放进 `Hello.caps_required`，对端不满足即 `Bye{2}`；
**TCP 降级必须清掉 `FEATURE_DATAGRAM`**（`caps_for_tcp`），如果对端原本要求它，需求位保持不动，
让能力校验把它判成 `Bye{2}` 而不是静默降级（§1.4）。

2.2.0 分配了 53–56 四个输入/剪贴板功能位；发送新事件类型前必须确认对端声明了对应位（旧端遇到未知事件 kind 会丢掉**整批**输入）。

### 5.2 编解码能力描述

`CodecCap` 描述单个编码器的可用形态：

| 字段组 | 位图 | 位值 |
|---|---|---|
| 色度格式 | chroma | `I420=bit0`、`I444=bit1`、`I422=bit2`、`BGRA=bit3` |
| 位深 | bit_depth | `8=bit0`、`10=bit1`、`12=bit2` |
| 特性 | flags | `HW=bit0`、`SW=bit1`、`INTRA_REFRESH=bit2`、`TEMPORAL_LAYERS=bit3`、`LOSSLESS=bit4`、`RAW=bit5` |

### 5.3 协商流程

1. 客户端在 `Hello.codec_caps` 中列出全部可解码组合；
2. 客户端发 `VideoConfig`（**C→H**，含 `req_id` 与 `codec_pref`/`display`/`max_fps`/`max_kbps` 等约束）；
3. 主机在双方 `codec_caps` 的交集内选出满足全部约束的组合，回 `VideoReady`（**H→C**，回显同一 `req_id`，携带实际 `codec`/`profile`/`level`/`chroma`/`bit_depth`/`width`/`height`/`max_fps`/`max_kbps`/`hw`）；
4. 主机发 `CodecConfig`（编解码器私有初始化数据），随后发送以 `KEY` 标志开头的视频帧；中途更换编码器时重发 `VideoReady` + `CodecConfig`，旧帧在客户端按 `codec` 丢弃。

选择顺序：`codec_pref` 为空时用默认序 `AV1 > H265 > VP9 > H264 > VP8 > RAW`；非空时按 `codec_pref` 逐项尝试，跳过双方任一未声明、或约束不满足的编码；五种性能编码全部失败且双方 `codec_caps` 都列出 RAW 时回落到 RAW（`codec = 5`，BGRA 脏矩形）。`codec_pref` 中的未知 codec id 被忽略。

运行中帧率档位用 `VideoAdjusted`（方向 H→C，`max_fps`/`actual_fps`/`reason`）通知，码率档位不进 `VideoAdjusted`（其无码率字段），码率由 `HostStats` 上报；解码失败用 `DecodeError`（C→H）上报，主机据此降档或换编码器（`55` CodecFallback）。

### 5.4 相关消息

| 消息 | 方向 | 字段（JSON 名，缺省值以代码为准） |
|---|---|---|
| `VideoConfig` | C→H | `req_id: u32`（**必填**）、`display: u8`（**必填**）、`codec_pref: u8[]`（有序 codec id，空 = 主机默认序）、`max_fps: u16`（**必填**；`VideoConfig::default()` 为 60）、`max_kbps: u32`（**必填**；`default()` 为 8 000）、`active: bool`（默认 false）、`priority: u8`（`0` 延迟优先 / `1` 清晰优先，默认 `0`）、`scale: u16`（输出缩放百分比，默认 100）、`quality: u8`（默认 70）、`quality_mode: u8`（`0` lossless / `1` text / `2` balanced / `3` motion，默认 `2`）、`chroma_pref: u8`（§5.2 位图，默认 `0`）、`bit_depth_pref: u8`（§5.2 位图，默认 `0`）、`extensions: Extension[]` |
| `VideoReady` | H→C | `req_id: u32`（回显）、`display: u8`、`codec: u8`、`profile: u8`、`level: u16`、`chroma: u8`、`bit_depth: u8`、`width: u16`、`height: u16`、`max_fps: u16`、`max_kbps: u32`、`hw: bool` |
| `CodecConfig` | H→C | `display: u8`、`codec: u8`、`profile: u8`、`level: u16`、`chroma: u8`、`bit_depth: u8`、`extradata: byte[]`（H.264 SPS/PPS、H.265 VPS/SPS/PPS、AV1 sequence header；VP8/VP9/RAW 为空） |
| `VideoAdjusted` | H→C | `display: u8`、`max_fps: u16`、`actual_fps: u16`、`reason`（`CAPABILITY`/`CONTENT`/`CONGESTION`/`ENCODER_INIT`/`DECODER_ERROR`/`CODEC_FALLBACK`/`QUALITY_MODE`）、`retry_after_ms: u32`、`applied_kbps: u32`（2.3.0，主机实际生效码率，`0` = 未声明）、`accepted: bool`（2.3.0，缺省 `true`） |
| `VideoStop` | C→H | `display: u8` |
| `RequestKeyframe` | C→H | `display: u8`、`reason: u8`（默认 `0`） |
| `DecodeError` | C→H | `display: u8`、`codec: u8`、`frame_id: u32`、`reason: String` |

`chroma_pref` / `bit_depth_pref` 是 §5.2 的位图。协商时先与双方 `CodecCap` 的同名字段取交集，再在交集中按 `I420 → I444 → I422 → BGRA` 与 `8 → 10 → 12 bit` 的顺序取第一个命中项；因此位图未覆盖的形式一律视为「不接受」，交集为空即该编码在本次协商中不可用。

**这两个字段缺省为 `0`，而 `0` 不接受任何形式**——省略它们的 `VideoConfig` 会让五种性能编码全部不可选，只能回落 RAW（双方都声明 RAW 时）或返回 `NoCommonCodec`。客户端必须显式给出非零位图；主机必须把这两个值**原样**作为约束传入，不得用 `VideoConstraints::default()`（其位图为 `I420|I444` / `8|10`）兜底，否则两端对「是否省略」的理解会不一致。

---

## 6. 媒体平面（ch2）

### 6.1 帧头（36 B，大端）

| 偏移 | 宽度 | 字段 | 说明 |
|---|---|---|---|
| 0 | 1 | `fmt` | 恒为 1 |
| 1 | 1 | `flags` | 见 6.2 |
| 2 | 1 | `codec_id` | 编码器标识 |
| 3 | 1 | `hdr_len` | `36 + 8 * rect_count`，上限 255；**必须严格相等**，多一个字节即 `BadRectCount` |
| 4 | 4 | `frame_id` | 单调递增，恢复与 ack 的基准 |
| 8 | 4 | `request_id` | 回应 `VideoConfig.req_id`；`RequestKeyframe` 无 `req_id`，此时由主机填 `0` 或内部序号，客户端不据此匹配 |
| 12 | 2 | `frag_idx` | 分片序号，从 0 起 |
| 14 | 2 | `frag_count` | 本帧分片总数 |
| 16 | 8 | `pts_us` | 采集时间戳（µs） |
| 24 | 4 | `capture_ms` | 采集耗时 |
| 28 | 4 | `encode_ms` | 编码耗时 |
| 32 | 2 | `rect_count` | 脏矩形数，≤ `MAX_RECTS = 27` |
| 34 | 2 | `reserved` | 0 |

紧随其后每个矩形 8 B：`x u16 | y u16 | w u16 | h u16`。`rect_count = 0` 表示整帧。

### 6.2 flags 位

| 位 | 名称 | 含义 |
|---|---|---|
| 0 | `KEY` | 关键帧/IDR |
| 1 | `CURSOR_EXCLUDED` | 采集时已排除光标 |
| 2 | `LAST_FRAG` | 本帧最后一个分片 |
| 3 | `INTRA_REFRESH` | 帧内刷新（非 IDR 的渐进恢复） |
| 4 | `REGION` | 仅含脏矩形区域 |
| 5–7 | `LAYER_SHIFT`/`LAYER_MASK` | 时域层号 |

同一 `frame_id` 的 `hdr_len`、`frag_count`、`codec_id` 必须一致；不一致即为协议错误。

### 6.3 可靠流切片

编码帧按 **256 KiB** 切片，单片上限 `MAX_FRAME_LEN` 约束下全帧 ≤ 64 片，每片一个平面帧（`type = 1` `VIDEO_FRAME`），`flags` 带 `LAST_FRAG` 标记尾片。可靠流保证不丢片，重组只按 `frag_idx` 顺序拼接。

### 6.4 DATAGRAM 承载

QUIC DATAGRAM 路径并行存在，用于低延迟：一帧切成 ≤ `MAX_VIDEO_FRAGMENTS = 1024` 个数据报，单报 ≤ MTU 1100 B（头 20 B + 载荷 1080 B），因此单帧上限约 1.05 MiB。

数据报头（20 B，大端）：

| 偏移 | 宽度 | 字段 | 说明 |
|---|---|---|---|
| 0 | 4 | `frame_id` | 帧号 |
| 4 | 2 | `frag_index` | 数据分片为片序号；`PARITY` 分片为组序号 |
| 6 | 2 | `frag_count` | 本帧数据分片总数（校验片也填这个值） |
| 8 | 2 | `flags` | `KEY=bit0`、`PARITY=bit1`、`PARITY_RS=bit2`（2.4.0）、bit8–15 = `parity_index`（2.4.0） |
| 10 | 1 | `codec` | `0` H264 / `1` H265 / `2` VP8 / `3` VP9 / `4` AV1 / `5` RAW |
| 11 | 1 | `reserved` | 数据分片恒为 `0`；`PARITY` 分片表示组大小 `G`（`2…64`） |
| 12 | 8 | `pts_us` | 采集时间戳 |

规则：

- `frag_count == 0`、`frag_count > 1024`、`frag_index ≥ frag_count` → **整报丢弃**（0 不归一化为 1）；
- 同一帧内 `frag_count`、KEY 位（`flags` bit0）、`codec`、`pts_us` 不一致 → 丢弃该帧（`FrameMismatch`）；
- 重复的相同分片幂等忽略；同一 `frag_index` 内容不同 → 丢弃整帧（`DuplicateConflict`）；
- `PARITY` 分片的 `frag_index` 是**组序号**（不是片序号），`frag_count` 仍是该帧的数据分片总数；
- 丢片通过 `SliceNack` 上报，主机按需重发或整帧重发 IDR。

### 6.5 XOR FEC

每 `G` 个数据分片（默认 `G = 16`，即 `VIDEO_DATAGRAM_FEC_GROUP`）生成校验片。**`G` 写在校验片头的 `reserved` 字节里，接收方必须从该字节读取，不得假定为 16**；校验片的 `reserved ∉ 2…64` 或 `frag_index ≥ ceil(frag_count / G)` → 整报丢弃（组数含不足 `G` 片的尾组）。

校验片：`flags` 置 `PARITY`，`frag_index = 组序号`（必须 `< ceil(frag_count / G)`），载荷为该组全部数据分片逐字节 XOR。
不足 `G` 片的尾组按**缺位 0 补齐到 1080 B**（不是「按最长片对齐」：只装尾片的那一组只有 `tail_len` 字节，按最长片对齐会产出短校验片），因此校验片载荷**恒为 1080 B**。
接收端为向后兼容会额外接受「只装尾片那组按 `tail_len` 宽发出的短校验片」，等价于高位补 0。

恢复条件：某组内**恰好缺 1 片**，且该片不是帧尾槽位（除非该帧已声明 `FRAME_TAIL`，见下），可用校验片逐字节还原。缺 2 片及以上（RS 后端除外，见 §6.5.2）无法恢复，只能等重传或等 IDR。校验片自身丢失不影响正确性。

#### 6.5.1 受保护范围（条件式，2.4.0 起）

校验片载荷恒为 1080 B（只剩尾片的那组按缺位 0 补齐），因此它只能表达满长分片。是否保护尾组，取决于该帧有没有声明尾长：

| 情形 | 尾组（`frag_count % G != 0`） | 含短尾片的满组 | 还原最后一槽 |
|---|---|---|---|
| **未协商 `FEATURE_FEC_TAIL`**（1.2.3 行为） | 不生成校验片 | 不生成校验片 | **不得** |
| 已协商但该帧**没有** `FRAME_TAIL` | 不生成校验片 | 不生成校验片 | **不得** |
| 已协商且该帧**声明了** `FRAME_TAIL` | 生成（不足组按缺位 0 补齐） | 生成 | 允许，但只采信其中 `tail_len` 字节 |

`FRAME_TAIL`（ch2 `type=3`，6 B）：

| 偏移 | 宽度 | 字段 |
|---|---|---|
| 0 | 4 | `frame_id` |
| 4 | 2 | `tail_len`（1…1080，本帧最后一片的有效字节数） |

- 发送方在发送该帧的 DATAGRAM **之前**，在同一 ch2 可靠流上发一条；
- 同一帧只发一次；`tail_len` 与该帧实际末片长度不一致 → 整帧丢弃（`FrameMismatch`）；
- `FRAME_TAIL` 只带长度、不带像素数据，不改变 §6.6 的 8 帧并发上限。

因此 FEC 的可恢复范围是：受保护组内的单个丢片；声明了尾长的帧额外包括**帧尾那一槽**（按 `tail_len` 截断）。

同一帧的校验片必须携带相同的 `reserved`（`G`），否则整帧丢弃（`FecMismatch`）。

#### 6.5.2 Reed–Solomon 校验片（`FEC_RS`，2.4.0）

协商了 `FEATURE_FEC_RS` 时，发送方可以把一组内的 1–4 个校验片换成 RS 纠擦除码：

| 位 | 含义 |
|---|---|
| `flags` bit2 `PARITY_RS` | 本校验片是 RS，不是 XOR |
| `flags` bit8–15 | 本组内第几个校验片（`parity_index`，0…3） |

`reserved` 仍是组大小 `G`，`frag_index` 仍是组序号；**既有校验判据不变**（`reserved ∈ 2…64`、`frag_index < ceil(frag_count / G)`），所以未协商的接收方只会把这些校验片当成不认识的扩展而丢弃那几片，不会解错帧。

- 码元：GF(256)，多项式 `0x11d`，Cauchy 矩阵；单擦除走一次除法（不做矩阵求逆），多擦除做有界消元（≤ 4×4）；
- **系数是固定列号，不是「按收到的片数推断」**：`x_i = i`（`i` = `parity_index`，0…3）、`y_j = 4 + j`（`j` = 组内数据片序号），系数 `c_{i,j} = 1/(i ⊕ (4+j))` 只取决于 `(i, j)`，与本次实际发出了几片无关。接收方**不得**用收到的校验片个数或最大序号反推 `m`——那样一丢高序号校验片就会用错系数并静默产出坏帧；
- 每组校验片数 `m` 由发送方按 `NetReport.loss_ppm` 自适应（1…4），接收方按 `parity_index` 直接取对应行；接受任何 `parity_index < 4` 的校验片；
- 一组内丢片数 ≤ 可用 RS 校验片数时可恢复；超过时不得编造帧，回到 `SliceNack`/IDR；
- 一组里同时出现 XOR 与 RS 校验片时以 RS 为准（`parity_index` 为 0 的那片可能两种都不是，接收方按 bit2 判定）。

**冗余率自适应（规范性行为）**：`m` 不得写死，由观测到的丢包率算出：

1. 期望丢片 `E = G × loss_ppm / 10⁶`，乘安全系数（默认 200%）向上取整；
2. 夹在 `1…4`（与 `flags` bit8–15 的取值域一致）；
3. 再由开销预算封顶：`m / G ≤ overhead_ppm`（默认 20%），避免为低概率丢包烧带宽；
4. 变更必须带滞回（默认 0.2%）与保持窗口（默认 1 s），`loss_ppm` 抖动时不得每帧换冗余率；
5. 组大小与预算由宿主配置，改参数必须重跑 [自适应冗余率实验](../architecture/fec-adaptive-redundancy.md)。

实测：1% 丢包下用 1 片（开销 3.12%），2% 升到 2 片，5% 升到 4 片；10% 仍被 4 片上限夹住，
恢复率 70% 左右属已知边界——超过它只能靠重传或降码率，不得靠继续堆冗余。

**与 2.6.0 不互通（规范性警告）**：2.6.0 的实现用 `y_j = m + j` 求系数（m 为本次实发片数），与本节定义的固定列号不同。
`proto_version` 仍是 `400`、能力位也相同，双方**无法**探测对方版本，所以禁止在同一会话两端分别运行 2.6.0 与 2.6.1+ 的 `FEC_RS`；
未协商 `FEATURE_FEC_RS` 时不受影响。


### 6.6 重组与解码

- 重组器支持 8 帧并发（`BTreeMap<frame_id, PendingFrame>`），按 `frame_id` 递增交付；
- 可靠流与 DATAGRAM 两条重组器使用**同一上限**：未完成帧最多 8 个，超限时按**到达顺序淘汰最早的未完成帧**；被淘汰的 `frame_id` 若再来分片，从零重开。这是 `INV-05` 的要求（不得用对端给定的帧数占无界内存）；
- 一帧收齐后按 `frame_id` 顺序交给解码器；跳号时等待 `SliceNack` 补齐或等下一个 `KEY`；
- 解码器不接受非 `KEY` 起始的流。

### 6.7 关键帧请求

`RequestKeyframe`（C→H，字段为 `display` + `reason`）要求主机尽快发 IDR。`MediaHeader.request_id` 不由客户端指定：主机填 `0` 或内部序号，客户端不据此匹配。以下情形客户端必须主动请求：解码器报错、丢片无法恢复、恢复会话后、切换编码器后。

**参考帧作废区间（2.3.0，`FEATURE_REF_INVALIDATION`）**：`RequestReference`（C→H，`display` + `first_frame_id` + `last_frame_id`）声明该区间内的帧不再可作为参考。

- `first_frame_id` 不得大于 `last_frame_id`；每个 `display` 只保留最近 32 条区间；
- 主机收到后必须丢弃这些仍在等片的帧并**释放 pending 名额**（§6.6 的 8 帧上限不得被作废帧占住）；
- 主机不支持该能力时回 `Error{2 UnsupportedCapability}`，**不得**用 `50 CodecUnsupported`；
- `RequestKeyframe` 仍是兜底路径，二者不互斥。

**丢包预测（2.3.0）**：接收方可以在收齐之前就判断「剩余片数不足以凑齐本帧」——某组的缺失片数超过可用校验片数（0 或 1）时立即可 NACK/请求，不必等 20 ms 定时路径；判断不出时仍等 20 ms。迟到恢复路径不变。

**内容自适应（2.3.0）**：engine 层纯算法（`ContentController`）根据编码输出字节与 QP 给出目标码率建议，经 `VideoAdjusted{reason: CONTENT}` 下发。它与 `NetReport` 驱动的路径**严格分工**：先网络后内容，网络有建议时内容建议无效。

### 6.8 未压缩回退

`VIDEO_RAW` 能力位协商成功时，`codec_id` 标记为 RAW，帧载荷为 BGRA 像素（`w * h * 4`），按矩形下发时数据为各矩形拼接。RAW 只用于极小分辨率或调试。

---

## 7. 输入与光标

### 7.1 输入批量

`ch1` `type = 1`（`INPUT_BATCH`）；可靠流与 DATAGRAM 共用同一载荷。

| 偏移 | 宽度 | 字段 |
|---|---|---|
| 0 | 4 | `seq`（单调递增，恢复去重基准） |
| 4 | 8 | `ts_us`（客户端采集时刻） |
| 12 | 1 | `monitor`（显示器序号） |
| 13 | 1 | `count`（事件数，≤ `MAX_INPUT_EVENTS = 16`） |
| 14 | … | 事件序列 |

### 7.2 事件编码

每个事件以 `kind: u8 | flags: u8` 开头，随后是定长或定长+变长字段（全大端）：

| kind | 事件 | 后续字段 | 长度 |
|---|---|---|---|
| 1 | Move | `x i32`、`y i32` | 10 |
| 2 | MoveRel | `dx i32`、`dy i32` | 10 |
| 3 | Button | `down u8`（flags 位）、`button u8`、`x i32`、`y i32` | 11 |
| 4 | Wheel | `delta i32`、`pan i32`、`x i32`、`y i32` | 18 |
| 5 | Key | `down u8`（flags 位）、`vk u16`、`scan u32`、`chr u32`、`mods u16` | 14 |
| 6 | Text | `len u8`、`utf8[len]`（按**字符边界**截断到 255 B） | 3+len |
| 7 | Touch | `id u8`、`phase u8`、`x u16`、`y u16` | 8 |
| 8 | ImePreedit | `len u8`、`utf8[len]`（同 Text 的截断规则） | 3+len |
| 9 | ImeCommit | `len u8`、`utf8[len]` | 3+len |
| 10 | ImeCancel | 无 | 2 |
| 11 | Pen | `id u8`、`phase u8`、`x i32`、`y i32`、`pressure u16`、`tilt_x i16`、`tilt_y i16`、`buttons u8` | 19 |

鼠标按下/抬起的 `down` 存在 `flags` 字节里（bit0），`button` 字段紧跟其后。`mods` 为修饰键位图。`Text` 用于 IME 合成结果，按 UTF-8 边界截断。

`Touch.phase` / `Pen.phase`：`0` down、`1` move、`2` up、`3` cancel。`Pen.pressure` 是 0…65535 的归一化压感，`tilt_x`/`tilt_y` 单位 0.01 度（`-9000…9000`），`buttons` 为笔侧键位图。

事件 kind 8–11 是 2.2.0 新增，分别要求 `FEATURE_IME_INPUT`（8/9/10）与 `FEATURE_PEN_INPUT`（11）。**未协商就发送是协议错误**：旧端的解码器会把未知 kind 当成 `BadKind`，丢掉整批输入。

#### 合并规则（2.2.0，规范性）

发送端可以在入队时合并相邻事件，合并后必须与逐条注入等价：

- 只有**同类型 + 同修饰 + 同触点集合**才能合并；`Touch`/`Pen` 还要求同 `id`、同 `phase` 且都是 `MOVE`，`Pen` 还要求同 `buttons`；
- 按键、按钮、滚轮边沿**永不合并**（边沿丢失就是丢事件）；
- 相对位移（`MoveRel`）可以求和，但溢出 i32 时**停止合并**并保留两条，不得回绕；
- 队列溢出时先为所有按下中的按键/按钮/触点/笔生成释放事件并发出，再报告溢出；新事件可以丢弃，已在队列里的事件不得丢。

这些规则由 `crate::input::merge` / `InputQueue` 实现，可独立验收。

### 7.3 注入语义

- 注入端按 `seq` 顺序执行，`seq` 回退即丢弃；
- `count = 0` 的批量是合法的心跳式空批，接收方不得报错；
- 事件里坐标超出当前显示器边界时按实现策略裁剪到边界内，不得注入失败。

### 7.4 光标

| 消息 | `type` | 布局 |
|---|---|---|
| `CURSOR_SHAPE` | 1 | 15 B 头 `cursor_id u32\|generation u16\|hx i16\|hy i16\|width u16\|height u16\|format u8` + 形状数据 |
| `CURSOR_RESET` | 2 | 2 B（`generation u16`），表示回到默认光标 |
| `CURSOR_POS` | 3 | 15 B `x i32\|y i32\|shape_id u32\|generation u16\|visible u8` |
| `CURSOR_STATE` | 4 | 22 B `x i32\|y i32\|semantic u16\|render_mode u8\|hidden_reason u8\|visual_offset_x i16\|visual_offset_y i16\|display_id u8\|flags u8\|seq u32` |

`CURSOR_STATE` 是语义光标；位图 `CURSOR_SHAPE`/`CURSOR_POS` 仍是 fallback。`semantic` 为 0…28 的内置形状（0 default、1 arrow、2 ibeam、…、28 no-drop），未知值原样保留；`render_mode` 为 0 legacy/1 separate/2 embedded/3 hidden/4 unknown；`hidden_reason` 为 0 none/1 system-hidden/2 system-suppressed/3 no-pointing-device/4 sampling-failed/5 secure-desktop-pending/255 unknown；`flags` bit0 position-valid、bit1 visible。能力位 `FEATURE_SEMANTIC_CURSOR = 1<<49`。

形状 `format`：`0` BGRA8（数据长 `w*h*4`）、`1` PNG（≤ 1 MiB）、`2` 掩码（`2 * ceil(w/8) * h`）。`w`/`h` 取值 1…1024。形状数据总长 ≤ `MAX_CURSOR_BYTES = 1 MiB`；`generation` 递增，客户端丢弃旧代形状。

### 7.5 时钟与 RTT 基线

- `RttEstimator`：以采样最小值作基线，均值用 EWMA（α = 1/8）平滑；
- `ClockBaseline`：以 `min(recv_time − pts)` 为基线，允许 1 ms/s 的时钟向上漂移（`MAX_ADJUST_US_PER_SEC = 1000`）；
- **离群样本不得污染基线**：单条样本与当前基线的偏离超过 `OUTLIER_US`（5 s）时，该样本仍返回它自己的 `delta` 给调用方，但**不参与基线更新**，否则对端只要发一条极大的 `ts_us` 就能把后续所有延迟读数拉偏；
- **自恢复**：连续 `OUTLIER_STREAK`（8）条样本都被判离群时，基线重锚到当前样本——否则首样本被毒化后，后续合法样本会全部被当成离群丢弃，没有任何自动恢复（`reanchor()` 只在宿主显式调用时生效）；
- **重锚**：`reanchor()` 丢弃当前基线，下一次 `observe` 重新错；回退路径由宿主在重连/长时间空闲时调用；
- 二者供抖动缓冲与超时判定使用，属于 engine 层，不入线格式。

---

## 8. 文件平面（ch3）

### 8.1 消息与类型

| `type` | 名称 | 方向 | 布局 |
|---|---|---|---|
| 1 | `FILE_CHUNK` | 双向（上传 C→H，下载 H→C） | 8 B `offset u64` + 块数据（≤ 4 MiB） |
| 2 | `FILE_ACK` | 反向于当前块流 | 10 B `received_upto u64\|credit u16` |
| 3 | `FILE_END` | 同 `FILE_CHUNK` 方向 | 32 B `sha256[32]` |
| 4 | `FILE_ERROR` | 双向 | 8 B `task_id u32\|code u16\|detail_len u16` + UTF-8 说明（≤ 4 096 B） |
| 5 | `FILE_CHUNK_ZSTD` | 同 `FILE_CHUNK` 方向 | 12 B `offset u64\|uncompressed_len u32` + zstd 数据 |
| 6 | `FILE_RESUME_HINT` | 反向于当前块流 | 12 B `task_id u32\|resume_offset u64` |

协商类消息（`FileOffer`/`FileAccept`/`FileDone`/`FileCancel`/`FileGet`/`FileList`/`FileListing`/`FileMeta`/`FileMkdir`/`FileRename`/`FileDelete`）走 ch0。

### 8.2 窗口参数

| 参数 | 值 |
|---|---|
| 默认块大小 | 1 MiB（`DEFAULT_FILE_BLOCK`） |
| 块大小范围 | 64 KiB – 4 MiB |
| 默认 credit | 8 块（`DEFAULT_FILE_CREDIT`） |
| credit 范围 | 2 – 64 |
| 单文件上限 | 8 GiB |
| 块数上限 | 8 192 |
| 位图上限 | 1 024 B |

### 8.3 credit 协商

`FileOffer` 携带接收方视角的 `block_size` 与 `credit`：

- **发送方必须采纳 `FileOffer.credit`** 作为初始在途额度；忽略它会在第一条 ack 后被固定窗口覆盖，自适应窗口失效；
- 自适应算法（engine）：`bdp = 可用带宽 × max(RTT, 1 ms) / 8`，`block = clamp(bdp / 8, 64 KiB, 4 MiB)` 并按 4 KiB 对齐，`credit = clamp(ceil(bdp / block), 2, 64)`；
- 接收方在每条 `FILE_ACK` 里回带当前 `credit`，发送方据此更新窗口；`credit = 0` 表示暂停发送直到下一次 ack。
- **发送方必须夹取**：收到的 `credit` 为 `0` 时保持为 0（暂停），其余一律夹到 `2..=64`；`received_upto` 必须是块边界（或文件尾），否则回 `BadBlock`。对端不得单方面把背压改出协议区间（INV-5）。

### 8.4 位图与续传

接收方按 `received_upto` 声明连续前缀；缺块用位图表达，**LSB-first**：块 *i* 对应 `byte[i / 8] & (1 << (i % 8))`。`FileResumeHint` 让接收方在恢复会话时主动声明已有前缀，发送方从该偏移继续。

约束：块偏移必须单调、不得跨越文件尾、不得超出 `MAX_FILE_BYTES`；越界为协议错误。

### 8.5 摘要

- 每块可选携带块级 SHA-256（用于乱序/压缩路径校验）；
- `FILE_END` 携带整文件 SHA-256（空文件为 SHA-256 of empty）；
- 摘要计算与校验的执行在参考实现；wire 只约束字段长度与顺序，以及「`FILE_END` 之前不得宣告完成」；
- 校验失败 → `34` ShaMismatch。

### 8.6 上传与下载

**上传（push，控制端发文件给主机）**

`FileOffer`(C→H) → `FileAccept`(H→C) → `FILE_CHUNK`(C→H) / `FILE_ACK`(H→C) → `FILE_END`(C→H) → `FileDone`(H→C)。

**下载（pull，主机发文件给控制端）**

`FileGet`(C→H) → `FileMeta`(H→C) → `FILE_CHUNK`(H→C) / `FILE_ACK`(C→H) → `FILE_END`(H→C) → `FileDone`(C→H)。

两条流共用 ch3 的 `FILE_CHUNK`/`FILE_ACK`/`FILE_END`；方向由 `FileOffer` 或 `FileGet` 决定，控制面不得只按消息名判断方向。

### 8.7 压缩

`FILE_CHUNK_ZSTD` 载荷为 zstd 压缩块（默认 level 3），`uncompressed_len` 必须落在 1…4 MiB。压缩后不小于原块 90%（`ZSTD_MIN_RATIO_PERCENT = 90`）时应发送未压缩的 `FILE_CHUNK`，避免负收益。是否压缩由发送方决定，接收方必须两条路径都支持。

### 8.8 错误

`30` FileTooLarge、`31` DiskFull、`32` FileLocked、`33` PathInvalid、`34` ShaMismatch、`35` ResumeMetaMismatch。错误携带 `task_id`，接收方据此终止该任务并释放窗口。

---

## 9. 剪贴板平面（ch7）

### 9.1 格式

| 值 | 格式 |
|---|---|
| 0 | text |
| 1 | rtf |
| 2 | html |
| 3 | png |
| 4 | dib |

### 9.2 消息

| 位置 | 名称 | 布局 |
|---|---|---|
| ch7 `type=1` | `CLIP_DATA` | 10 B `seq u32\|format u16\|offset u32` + 数据（≤ 256 KiB） |
| ch7 `type=2` | `CLIP_ACK` | 10 B `seq u32\|received_upto u32\|credit u16` |
| ch0 | `ClipOffer`/`ClipPull`/`ClipAccept`/`ClipDone` | JSON 协商 |

### 9.3 约束

- 单条目 1 B – 16 MiB（`MAX_CLIP_BYTES`）；
- 默认块 256 KiB（`DEFAULT_CLIP_BLOCK`），credit 4（`DEFAULT_CLIP_CREDIT`）；
- **聚合预算 ≤ 64 MiB**：同一会话内所有未完成条目之和超限必须拒绝（`70` ClipboardTooLarge）；该预算按**跨消息累计**计算（`ClipBudget`），只由 `ClipDone`（或宿主超时）释放，新 `seq` 不释放旧条目；同时未完成条目最多 32 条；
- `seq` 单调，接收方丢弃旧 `seq`；`ClipAck.received_upto` 语义同文件平面（连续前缀）；
- **预算释放时机**：`ClipDone`、宿主超时（`ClipBudget::close_before`）或会话结束；`ClipOffer` 的新 `seq` 本身不释放旧条目（旧传输可能仍在途）。
- **来源标记**（2.2.0，`FEATURE_CLIP_ORIGIN`）：`ClipOffer.origin` 为 `0` 未知 / `1` 本端用户 / `2` 对端注入。值为 `2` 的内容**不得**再回送给对端，否则两端会互相回环；未知来源按 1.x 行为处理（仍可回送）。

---

## 10. 音频平面（ch5）

### 10.1 参数

| 参数 | 值 |
|---|---|
| 采样率 | 48 000 Hz |
| 帧长 | 10 ms |
| 编码 | Opus（默认） |
| RED 冗余 | 最多 3 个前序包（`MAX_RED_PACKETS`） |
| 抖动缓冲目标 | 50 ms（`DEFAULT_TARGET_MS`） |
| 抖动缓冲范围 | 20 – 200 ms |
| 单帧上限 | 64 KiB（`MAX_AUDIO_FRAME`） |

### 10.2 消息

| `type` | 名称 | 布局 |
|---|---|---|
| 1 | `AUDIO_FMT` | 7 B `codec u8\|rate u32\|channels u8\|frame_ms u8` |
| 2 | `AUDIO_FRAME` | 12 B `seq u32\|pts_us u64` + 载荷 |

### 10.3 抖动缓冲

- 到达间隔用 EWMA 平滑（到达 0.875 / 历史 0.125）；
- 目标延迟 = `clamp(平滑抖动 × 系数, 20 ms, 200 ms)`，初始 50 ms；
- 平均到达间隔**连续超过 5 s**（`CLOCK_REANCHOR_IDLE_MS`）触发重锚：重置首包时间、首包 pts、下一 `seq`，抖动归零，目标延迟回 50 ms，计数 `clock_reanchors += 1`；
- `clock_skew_ppm` 用最小二乘拟合到达时刻与 `pts_us` 的斜率，供长时间播放的漂移补偿；
- 统计字段：`received / played / dropped_late / duplicates / recovered_red / target_ms / max_jitter_ms / playout_delay_ms / clock_reanchors / clock_skew_ppm / seq_jump_forced`。
- **缓冲有界**：同时保留的包数 ≤ `MAX_JITTER_PACKETS = 512`（≈ 5.1 s 音频），超出丢最旧并计入 `dropped_late`；
- **时间戳合理性（相对基准，不要求同纪元）**：每个包算 `delta = pts - arrival`；开播前基准取最小 delta（首包被投毒时后续合法包会把基准拉回真实值），开播后只允许偏离基准不超过 `MAX_PTS_SKEW_US`（5 分钟），否则**入队前**丢弃并计 `dropped_late`。被拒的包不推任何锚点。
- **跳队上限 + 恢复**：队头缺失时允许向前跳 `MAX_SEQ_JUMP`（256 包 ≈ 2.5 s）；超过它先拒绝，但拒绝只持续 `MAX_JUMP_WAIT_MS`（200 ms）——真实的长断流靠这个窗口恢复，单包投毒则会在窗口内被插队的合法小 seq 顶掉。强制接受计入 `seq_jump_forced`。
- **淘汰按到达时间**：`MAX_JITTER_PACKETS` 满时丢**到达最久**的包，不按 seq 最小丢（后者在高 seq 洪泛时会先赶走播放头附近的合法包）。

---

## 11. 反馈平面（ch6）

| `type` | 名称 | 布局 |
|---|---|---|
| 1 | `FRAME_ACK` | 20 B `ack_frame_id u32\|recv_ts_us u64\|decode_done_us u32\|queue_depth u16\|dropped u16` |
| 2 | `NET_REPORT` | 18 B `rtt_us u32\|loss_ppm u32\|recv_bps u64\|queue_ms u16` |
| 3 | `SLICE_NACK` | 12 B `frame_id u32\|missing_bitmap u64` + 0–15 个 u64 扩展（12 – 132 B） |

### 11.1 FrameAck

客户端每解出一帧回一条 `FrameAck`。主机据此释放在途窗口，并计算端到端时延（`now − recv_ts_us`）与解码耗时（`decode_done_us`）。

在途窗口（参考实现）：32 帧 / 4 MiB；满窗时主机丢帧并置强制关键帧。**客户端必须持续回 ack**，否则窗口不会释放——这是协议层的强制义务，不是可选优化。

### 11.2 SliceNack

`missing_bitmap` 首字覆盖片 0–63，后续字依次覆盖到片 1023（`MAX_WORDS = 16`，最高 132 B）。缺失位置 1、收到位置 0。超过 1024 片的帧不需要 nack（本就超限）。

### 11.3 NetReport

`rtt_us` / `loss_ppm` 驱动主机侧码率、文件块与 TCP 分档；`recv_bps` 为客户端实测下行速率；`queue_ms` 为接收队列排队时长，用于自适应优先级。

---

## 12. 控制消息注册表（ch0）

### 12.1 编码

控制面载荷是 UTF-8 JSON，消息身份由 JSON 内的 `type` 字符串决定（serde tag），**没有数字类型号**。注册表共 60 项：

```
AudioStart AudioStop Auth Bye Challenge ChannelHello ChannelWelcome
ClipAccept ClipDone ClipOffer ClipPull CodecConfig ControlOwner DecodeError
DisplayChanged DisplayList DisplayMode DisplayModeResult Error FileAccept FileCancel FileDelete FileDone
FileError FileGet FileList FileListing FileMeta FileMkdir FileOffer FileRename
Hello HostStats InputConfig InputState InputStatus KeyboardLayout Ok PermissionChanged Ping PlanePriorities Pong PreviewSubscription PrivacyState
Rejected RequestKeyframe RequestReference Resume ResumeResult Saved Screenshot SendCad
SessionEnded SessionInfo ShareRequest VideoAdjusted VideoConfig VideoReady
VideoStop Welcome
```

结构性说明：`Error` 的载荷结构体名为 `ErrorReply`，`Ok` 为 `OkReply`，`FileError` 为 `FileErrorInfo`。**未知 `type` 必须保留并交给上层**：`SessionMachine` 将原始 JSON 放入有界队列（最多 64 条，超出丢弃最旧），应用可用 `take_unknown()` 取走；不得断开会话——新增类型只追加，不重排、不复用旧名。

### 12.2 方向表

接收方视角（`Host` 表示该消息由客户端发出、主机接收）：

| 方向 | 消息 |
|---|---|
| C→H | Hello, Auth, Resume, ChannelHello, VideoConfig, VideoStop, RequestKeyframe, RequestReference, InputConfig, DecodeError, FileOffer, FileGet, FileList, FileCancel, ClipPull, AudioStart, AudioStop, Screenshot, SendCad, FileMkdir, FileDelete, FileRename, PreviewSubscription, ShareRequest, KeyboardLayout, DisplayMode |
| H→C | Challenge, Welcome, ResumeResult, ChannelWelcome, Rejected, VideoReady, CodecConfig, VideoAdjusted, DisplayList, DisplayChanged, InputState, InputStatus, HostStats, Saved, SessionInfo, SessionEnded, ControlOwner, PrivacyState, PermissionChanged, DisplayModeResult, FileAccept, FileMeta, FileListing |
| 双向 | Bye, Error, Ok, Ping, Pong, PlanePriorities, ClipOffer, ClipAccept, ClipDone, FileDone, FileError |

表中未列出的名字一律视为非法方向并报 `WrongDirection`。

### 12.3 关键字段约束

| 消息 | 约束 |
|---|---|
| `Hello` | `version` 为单值；`caps_required` 必须是 `caps` 的「需求」而非「声明」 |
| `Welcome` | 必须携带 `session_id`、`token` 与 `resume_ticket` |
| `VideoConfig` / `VideoReady` | `req_id` 必须成对回显；`VideoReady` 还须回 `width`/`height` |
| `PlanePriorities` | `priorities` 长度恒为 8；`ack: true` 必须回显同一 `req_id` |
| `FileOffer` | `block_size` 64 KiB – 4 MiB；`credit` 2 – 64，接收方值必须被采纳 |
| `FileGet` | `dir` 与 `name` 必填，`offset` 为续传起点；仅 C→H；host 回 `FileMeta` 后启动下载块流 |
| `FileList` | `limit` 取值 1 – 2 000，缺省 500；仅 C→H；越界报「FileList.limit must be 1..=2000」 |
| `FileCancel` | 携带 `task_id`；未知任务报 `UnknownTask` |
| `Resume` | `ticket_id` 必须对应未过期票据；`nonce` 必须与票据一致 |
| `Bye` | 携带错误码，服务端主动关闭时最先发出 |

### 12.4 PreviewSubscription

`PreviewSubscription`（C→H）是逐 peer 的预览预算请求：`{req_id,viewer_id,max_fps,max_kbps,width,height,codec,quality}`。`max_fps` 1…240、`max_kbps` 1…1 000 000、宽高 1…8192、`quality` 0…3；主机用 `Ok` 接受或用 `Error` 拒绝/降级。状态机按 `viewer_id` 保留最新请求，最多 64 个，供主机应用裁决。

### 12.4.1 PrivacyState

`PrivacyState` 是主机权威、单调 revision 的隐私屏状态：`{revision u64, state u8, overlay_active bool, reason String, local_unlock_revision u64}`。`state` 为 0 off / 1 on / 2 unavailable；`revision` 必须严格递增，客户端丢弃旧 revision；`local_unlock_revision` 记录客户端本地已关闭的最近 host revision，只影响本地 overlay，不回传主机。`reason` ≤ 256 B。

### 12.4.2 PermissionChanged（2.1.0）

`PermissionChanged`（H→C）是主机权威的权限变更：`{revision u64, actor u64, role u8, before u16, after u16}`。

`SessionRole`：`0` owner、`1` controller、`2` viewer。角色默认权限：

| role | 默认 `PermissionSet` |
|---|---|
| `0` owner | 全部六项 |
| `1` controller | 全部六项 |
| `2` viewer | `CLIPBOARD_READ`、`FILE_READ`、`AUDIO`（无输入、无剪贴板写、无文件写） |

`PermissionSet` 位定义（只增不复用）：

| 位 | 常量 | 含义 |
|---|---|---|
| 0 | `INPUT` | 注入键鼠/触摸/文本 |
| 1 | `CLIPBOARD_READ` | 读取对端剪贴板 |
| 2 | `CLIPBOARD_WRITE` | 写入对端剪贴板 |
| 3 | `FILE_READ` | `FileGet` / `FileList` |
| 4 | `FILE_WRITE` | `FileOffer` / `FileMkdir` / `FileDelete` / `FileRename` |
| 5 | `AUDIO` | 打开音频流 |

未知位必须原样保留，不得因为出现未知位拒绝变更。

规则：

- `revision` 必须**严格递增**；接收方已持有同值或更大 revision 时忽略该消息（不回退、不报错），重放不得改变状态；
- `before` 是发送方对上一集合的视图；与本端当前集合不相等即为漂移，接收方**不应用**该变更并记录审计，由主机重发快照；
- `after` 不得为 `0`；`role` 必须是已知值；
- 新会话的初始权限是 `revision = 1`、role `owner`、全部六项；
- 主机必须在**消息入口**按权限表强制（不只看 UI 按钮），越权请求回 `Error{3}`，不得静默丢弃：

| 消息 | 需要的权限 |
|---|---|
| `InputConfig` / `SendCad` / `Screenshot` | `INPUT` |
| `ClipPull` / `ClipAccept` | `CLIPBOARD_READ` |
| `ClipOffer` | `CLIPBOARD_WRITE` |
| `FileOffer` / `FileMkdir` / `FileDelete` / `FileRename` | `FILE_WRITE` |
| `FileCancel` | `FILE_WRITE`（取消是变更性操作，2.6.1 起） |
| `FileGet` / `FileList` | `FILE_READ` |
| `AudioStart` | `AUDIO` |

- **执行点复核**：已入队的侧效动作在下发前按当前 revision 重新判定，过期动作回 `Error{3}` 而不是静默丢弃；
- **文件任务表有界**：单个会话同时跟踪的文件任务上限 `MAX_FILE_TASKS = 64`，超出回 `Error{8}`；`FileOffer` 的窗口参数（`block_size`/`credit`/摘要长度）在入口即校验，`FileAccept.resume_offset` 不得越过文件尾（2.6.1）；
- **恢复**：`ResumeResult.permission_revision` 必须是主机当前 revision，否则客户端以 `Bye{3}` 拒绝恢复（见 §4.3）；
- **审计**：权限变更与控制权转移（`ControlOwner`）都必须留痕，上限 64 条，超出丢最旧；
- **限流身份**：同一凭证/来源连续失败进冷却时回 `Error{14 TooManyAttempts}`，必带 `retry_after_ms`；冷却期内新的失败请求**不得**延长冷却；限流表满时拒绝新 key，不驱逐活跃记录。

### 12.4.3 DisplayMode / DisplayModeResult（2.2.0）

`DisplayMode`（C→H）：`{req_id u32, display_key u64, width u16, height u16, fps u16, scale u16}`；`DisplayModeResult`（H→C）：`{req_id, accepted bool, display_key, width, height, fps, scale}`。

- `req_id` 成对回显；`display_key` 必须与请求一致，不一致即协议错误（不得「猜一个」应用）；
- 取值域：宽高 1…8192、`fps` 1…240、`scale` 25…400；超出即 `Error{8}`；
- `DisplayMode.display_key = 0`（未知身份）不得用于模式请求；
- 能力位复用 `FEATURE_DISPLAY_MODES`（bit 41）与 `FEATURE_RESOLUTION_PREF`（bit 44），不新增位；
- 角色偏好按 `display_key` 持久化由宿主负责；`accepted = false` 时四元组是**回退后实际生效**的值，客户端不得据此改写自己的偏好。

### 12.4.4 KeyboardLayout（2.2.0）

`KeyboardLayout`（C→H）：`{req_id u32, layout String, variant String}`，要求 `FEATURE_KEYBOARD_LAYOUT`。

- `layout`/`variant` 只允许 `[A-Za-z0-9-_]`，每条 ≤ 64 B，`layout` 不得为空；
- 主机不支持该布局时回 `Error{2}`，**不得**静默按默认布局注入；
- 布局只影响 `vk`/`scan` 的解释，不改事件编码。

### 12.4.5 侧效幂等与`op_id`（2.2.0）

`FileMkdir` / `FileDelete` / `FileRename` / `SendCad` 可携带可选 `op_id u32`。

- 主机在窗口内（建议 300 s / 128 条）对同 `op_id` **返回首次结果而不重复执行**；
- 首次执行尚未出结果就收到重放时，回 `Error{36 OutcomeUnknown}`（可能已生效，不得自动重试）；
- 幂等表满且无过期条目可回收时，回 `Error{5 Busy}` 并**拒绝执行**，不得在不保证幂等的前提下执行侧效；
- 表只回收过期条目，不驱逐活跃记录。

### 12.4.6 RequestReference（2.3.0）

`RequestReference`（C→H）：`{display u8, first_frame_id u32, last_frame_id u32}`，要求 `FEATURE_REF_INVALIDATION`。语义与门禁见 §6.7：`first ≤ last`、每 display 保留 32 条、命中未完成帧必须释放 pending 名额、不支持回 `Error{2}`。

### 12.4.7 Ping / Pong 与活性（2.5.0）

`Ping`（双向）`{seq u32, ts_ms u64, nonce u64}`；`Pong` 原样回显 `seq` 与 `nonce`。

- `nonce` 单调递增，`Pong.nonce` 必须等于对应 `Ping.nonce`；不匹配视为未应答；
- 连续 `3` 次探测在活性窗口 `15 s` 内未得到有效回显即判定失活，调用方必须关闭会话并重建，不得继续当作在线；
- 入站 `Ping` 限速：同一秒内超过 `20` 条回 `Bye{8 ProtocolError}` 并结束；
- `nonce = 0` 表示旧端未启用活性检测，行为与 1.2.3 一致。

### 12.5 目录浏览

`FileList`（C→H，`dir` + `limit`）→ `FileListing`（H→C，条目数组 + 是否还有更多）。条目含名字、类型、大小、修改时间。`FileGet` 用于请求一个文件的内容下载：host 先回 `FileMeta`，随后按 `offset` 发送 `FILE_CHUNK`；条目元数据浏览应使用 `FileList`。`FileList` 分页由客户端按 `limit` 自行循环，协议不提供游标。

**路径边界（2.2.0）**：协议层只做拒绝式的下限校验，不做字符串改写：

| 检查 | 规则 |
|---|---|
| 目录 | 非空、≤ 4096 B、不含 NUL、任何 `..` 组件（`/` 与 `\` 都当分隔符） |
| 文件名 | 同上，且必须是**单级**名字（不含分隔符） |
| 越界 | 一律 `Error{8}`；宿主可再映射成 `33 PathInvalid` |

归一化、符号链接策略、大小写与驱动器映射仍由宿主定义，但宿主不能因此跳过上表。

### 12.6 文件协商消息字段

`VideoConfig` / `VideoReady` 的字段以 §5.4 为准；下表四条文件协商消息的 JSON 字段以本节为准。

带 `#[serde(default…)]` 的字段可以省略并取「可省略（缺省）」列的值；**其余字段必填**，缺失就是 JSON 解析错误（`MessageError::Json`），接收方不得静默补值。这条与 §12.3 的必填约束一致，本条不为任何消息开例外。

| 消息 | 必填字段 | 可省略字段（缺省） |
|---|---|---|
| `FileOffer` | `task_id`、`dir`、`name`、`size` | `sha256`（空）、`block_size`（1 MiB）、`credit`（8）、`block_sha_root`（空）、`mtime_ms`（0）、`conflict`（1）、`compress`（false）、`resume`（false）、`extensions`（空） |
| `FileGet` | `task_id`、`dir`、`name` | `offset`（0） |
| `FileList` | `task_id`、`dir` | `offset`（0）、`limit`（500）、`show_hidden`（false） |
| `FileCancel` | `task_id` | `reason`（空） |

`FileOffer.credit` 与 `block_size` 的取值约束见 §12.3；`extensions` 是 §3.4 的 TLV 字节容器（`Extensions::encode` 的输出），未知 tag 由接收端跳过并计数。

---

## 13. 错误码

错误码为 `u16`，`Error`/`Bye` 的载荷是 `ErrorInfo{ code: u16, class: u8, need: u64, retry_after_ms: u32, stage: u8 }`。`need` 是「需要补的能力位」，`retry_after_ms` 是建议重试间隔。

`stage`（2.5.0）是「错误发生在哪一段」的分类字段：`0` 未知 / `1` 连接 / `2` TLS / `3` 握手 / `4` 子通道 / `5` 请求应答 / `6` 媒体 / `7` 文件 / `8` 剪贴板 / `9` 音频 / `10` 输入。它与 §14 的九项超时预算**不做一一对应**，映射见下表；超时错误（`7`）**必须**带 `stage`。

| code | 名称 | 类别 |
|---|---|---|
| 0 | `Unspecified` | Fatal |
| 1 | `UnsupportedVersion` | NeedsUser |
| 2 | `UnsupportedCapability` | NeedsUser |
| 3 | `Unauthorized` | NeedsUser |
| 4 | `PolicyDenied` | NeedsUser |
| 5 | `Busy` | Retryable |
| 6 | `SessionGone` | RetryableTransport |
| 7 | `Timeout` | Retryable |
| 8 | `ProtocolError` | Fatal |
| 9 | `ShuttingDown` | RetryableTransport |
| 10 | `UnknownKey` | NeedsUser |
| 11 | `HostFingerprintMismatch` | Fatal |
| 12 | `SignatureInvalid` | Fatal |
| 13 | `TokenInvalid` | Fatal |
| 14 | `TooManyAttempts` | NeedsUser |
| 20 | `SessionTakenOver` | Fatal |
| 21 | `ResumeExpired` | RetryableTransport |
| 30 | `FileTooLarge` | Fatal |
| 31 | `DiskFull` | NeedsUser |
| 32 | `FileLocked` | Retryable |
| 33 | `PathInvalid` | Fatal |
| 34 | `ShaMismatch` | NeedsUser |
| 35 | `ResumeMetaMismatch` | Retryable |
| 36 | `OutcomeUnknown` | NeedsUser |
| 50 | `CodecUnsupported` | NeedsUser |
| 51 | `VideoStalled` | Retryable |
| 52 | （保留，不得复用） | — |
| 53 | `EncoderInitFailed` | Retryable |
| 54 | `DecoderError` | Retryable |
| 55 | `CodecFallback` | RetryableTransport |
| 60 | `InjectFailed` | Retryable |
| 61 | `NoDesktop` | Retryable |
| 62 | `UipiBlocked` | NeedsUser |
| 70 | `ClipboardTooLarge` | NeedsUser |
| 71 | `ClipboardBusy` | Retryable |
| 80 | `AudioUnsupported` | NeedsUser |

类别 id：`0 = RetryableTransport`（可原地重连/续传）、`1 = Retryable`、`2 = NeedsUser`（需要用户介入，如换版本、补权限）、`3 = Fatal`。

---

## 14. 超时预算

| 阶段 | 超时 | `stage` |
|---|---|---|
| QUIC 建连 | 3 s | `1` 连接 |
| TLS 握手 | 3 s | `2` TLS |
| Hello → Challenge | 2 s | `3` 握手 |
| Challenge → Auth | 2 s | `3` 握手 |
| Auth → Welcome | 3 s | `3` 握手 |
| ChannelHello → ChannelWelcome | 1 s | `4` 子通道 |
| 单条 control 请求（应答类） | 5 s | `5` 请求应答 |
| 会话 token 有效期 | 60 s | — |
| 恢复票有效期 | 300 s | — |

超时后按对应错误码终止：握手阶段用 `Bye`，会话内用 `Error{7}`（Timeout）。任何超时都不得导致「静默继续」——必须显式失败或显式重试。

---

## 15. 不变量

| 编号 | 不变量 |
|---|---|
| INV-1 | 一次 `send` 一条消息、一次 `recv` 一条消息；半条消息报 `UnexpectedEof`，禁止二次分帧 |
| INV-2 | 多流模式下控制面只从 ch0 读取；控制读端不得收到任何非 ch0 字节 |
| INV-3 | 未知 control `type` 必须保留并交给上层（有界队列），未知 TLV tag 跳过并计数（值不保留）；两者都不得导致断开 |
| INV-4 | 帧头 `len` 与实际载荷长度一致；超 `MAX_FRAME_LEN`/`MAX_CONTROL_LEN` 直接拒绝 |
| INV-5 | credit 只能由接收方声明；发送方不得超出在途额度 |
| INV-6 | 文件/剪贴板位图为 LSB-first，块 *i* ↔ `byte[i/8] & (1 << (i%8))` |
| INV-7 | `version` 为单值，双方不等即 `Bye{1}`，不做区间协商 |
| INV-8 | 同一 `frame_id` 的分片元数据（`frag_count`/`codec`/`hdr_len`）必须一致 |
| INV-9 | 方向表强制：非法方向报 `WrongDirection`，不得默默丢弃 |
| INV-10 | `PlanePriorities.priorities` 恒 8 项；`ack` 必须回显 `req_id` |
| INV-11 | 恢复票据一次性；重放必须拒绝并保留原会话状态 |
| INV-12 | 任何超时都必须显式失败或显式重试，不得静默继续 |
| INV-13 | 权限 revision 严格递增；越权请求必须回 `Error{3}`，重放旧 revision 不得回退权限 |

---

## 附录 A 平面 `type` 注册表

| 通道 | `type` | 名称 |
|---|---|---|
| ch1 input | 1 | `INPUT_BATCH` |
| ch2 video | 0 / 1 / 2 / 3 | `STREAM_HELLO` / `VIDEO_FRAME` / `STREAM_END` / `FRAME_TAIL` |
| ch3 file | 1 / 2 / 3 / 4 / 5 / 6 | `FILE_CHUNK` / `FILE_ACK` / `FILE_END` / `FILE_ERROR` / `FILE_CHUNK_ZSTD` / `FILE_RESUME_HINT` |
| ch4 cursor | 1 / 2 / 3 / 4 | `CURSOR_SHAPE` / `CURSOR_RESET` / `CURSOR_POS` / `CURSOR_STATE` |
| ch5 audio | 1 / 2 | `AUDIO_FMT` / `AUDIO_FRAME` |
| ch6 feedback | 1 / 2 / 3 | `FRAME_ACK` / `NET_REPORT` / `SLICE_NACK` |
| ch7 clipboard | 1 / 2 | `CLIP_DATA` / `CLIP_ACK` |

新增 `type` 只能追加，不得重排或复用。

## 附录 B 字节序、单位与计数

- 全部整数字段**大端**；
- 时间统一微秒（`*_us`），除显式标注 `_ms` 的耗时字段；
- 长度字段单位是字节；块/片计数单位是个；
- 字符串一律 UTF-8，长度前缀单位为字节；
- JSON 字段名大小写敏感，未知字段必须忽略（除 `type`）。

## 附录 C 握手扩展 TLV

容器布局、`count` 与总长的上限、以及 `EXT_*` 已知 tag 的**唯一权威是 §3.4**，本附录不复述。已知 tag 重复、`len` 超出剩余字节、尾随残余字节均为协议错误；未知 tag 跳过并计数，其值不保留（重复的未知 tag 也按跳过计数处理，不报错）。

## 附录 D 编解码器私有数据

`CodecConfig`（H→C）承载编解码器初始化数据：H.264 为 SPS/PPS，H.265 为 VPS/SPS/PPS，AV1 为 sequence header，VP8/VP9 为最小初始化。客户端必须在收到 `CodecConfig` 后、收到下一个 `KEY` 帧前完成解码器初始化；初始化失败用 `DecodeError` 上报，主机侧对应 `54`/`55`。

## 附录 E 实现检查表

实现声称符合本规范时，至少能逐条给出证据：

1. 多流模式下 `recv_control` 只取 ch0，且在压力下不串道；
2. 握手 3 RTT 成立（验签后才发 `Welcome`），`Auth` 失败时客户端只拿到 `Bye{12}`、拿不到任何凭证；
3. `FileOffer.credit` 被发送方采纳，自适应窗口在首条 ack 后不被覆盖；
4. 位图续传在乱序、丢块、重连三种场景下都能续；
5. DATAGRAM 丢 1 片能用 FEC 恢复、丢 2 片能整帧重发；
6. 音频 5 s 空闲后重锚，`clock_skew_ppm` 有值；
7. `PlanePriorities` 双向 ack 成对，`AdaptivePriorities` 不把 control 降档；
8. 所有超时按 §14 的预算触发并有日志；
9. 错误码表 35 项可往返映射（`code → 名称 → code`）；
10. 未知 `type` / 未知 TLV 不引起断开；
11. 声明了 `FRAME_TAIL` 的帧还原短尾片后长度精确等于原帧，未声明时尾槽不可还原；
12. `FEC_RS` 下丢 2 片可恢复，丢 3 片（`m = 2`）不会被编造成一帧。
