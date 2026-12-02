---
id: aerlyn-wire-layering
type: module-design
title: 分层与传输边界
status: active
references: [aerlyn-wire-protocol]
---

# 分层与传输边界

本文说明 `aerlyn-wire` 与传输适配器、宿主应用之间的契约。它不是线格式规范；线格式见 [protocol.md](protocol.md)。

## 四层模型

| 层 | 位置 | 负责 | 不负责 |
|---|---|---|---|
| L0 contract | `aerlyn-contract` | 无依赖常量：版本、ALPN、固定头长度、预览/隐私边界 | 状态机、JSON、I/O |
| L0 wire | `src/channel.rs`、`src/message.rs`、`src/control.rs`、`src/plane.rs` | 长度前缀、JSON control、二进制头、TLV、常量 | socket、线程、重试 |
| L1 engine | `src/handshake.rs`、`src/machine.rs`、`src/fragment.rs`、`src/transfer.rs`、`src/audio.rs` | 握手、状态机、分片/重组、窗口、纯算法 | I/O 阻塞、编码器、文件系统 |
| L2 transport | 外部适配器（参考：`opsdesk-net`） | `MessageIo`、流/通道映射、DATAGRAM、异步写泵、TCP 降级 | 消息语义、状态机 |
| L3 host | 外部产品（参考：`opsdesk-service` / `opsdesk-client-core`） | 会话编排、编码器、文件 IO、压缩、UI | 线格式重定义 |

## 可绑定 contract

`aerlyn-contract` 是独立的无依赖 crate，只放 Swift/Kotlin/JS 绑定需要的稳定常量：`PROTO_VERSION`、ALPN、固定头长度、隐私/预览边界与语义光标能力位。它不依赖 `aerlyn-wire`，也不含状态机；`tests/contract_sync.rs` 在仓库内做常量同步检查。

## MessageIo 契约

```rust
pub trait MessageIo: Send {
    fn recv(&mut self) -> io::Result<Option<Vec<u8>>>;
    fn recv_control(&mut self) -> io::Result<Option<Vec<u8>>>;
    fn recv_timeout(&mut self, timeout: Duration)
        -> io::Result<Option<Vec<u8>>>;
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
    fn close(&mut self) -> io::Result<()>;
}
```

语义：

- `send` 一次提交一条完整消息；字节流实现自行加长度前缀。
- `recv` 一次返回一条完整消息；半条消息必须返回 `UnexpectedEof`，不得静默拼接。
- `recv_control` 只能读取控制通道；单流实现可默认退化为 `recv`。多流实现必须覆盖，否则视频/文件 body 可能被控制解析器误读。
- `recv_timeout` 超时返回 `WouldBlock`；正常关闭返回 `Ok(None)`。
- `flush` 等待已提交的写入真正落地；没有异步写的实现可返回 `Ok(())`。
- `close` 幂等；关闭后 `send` 应返回错误。

## 可选 Transport 扩展

异步视频、通道提示、stream 优先级与 QUIC DATAGRAM 不属于 `aerlyn-wire` 的核心 trait。参考适配器在外部定义：

```rust
pub trait Transport: MessageIo {
    fn recv_channel(&mut self) -> io::Result<Option<(u8, Vec<u8>)>>;
    fn last_channel(&self) -> Option<u8>;
    fn supports_async_video(&self) -> bool;
    fn send_video_batch(&mut self, frames: Vec<Vec<u8>>) -> io::Result<()>;
    fn is_tcp(&self) -> bool;
    fn set_stream_priorities(&mut self, p: [i32; 8]) -> io::Result<()>;
    fn stream_priorities(&self) -> Option<[i32; 8]>;
    fn send_datagram(&mut self, data: &[u8]) -> io::Result<()>;
    fn recv_datagram(&mut self) -> io::Result<Option<Vec<u8>>>;
    fn max_datagram_size(&self) -> usize;
}
```

`aerlyn-wire` 只依赖 `MessageIo`；它不知道 TCP、异步 writer、优先级或 DATAGRAM 的存在。

## 适配器必须保证

1. **控制/数据隔离**：`recv_control` 不返回 ch2/ch3 等数据 body。
2. **消息边界**：按协议长度前缀重组；短读/半包不得当成完整消息。
3. **背压/关闭**：`flush` 在返回前排空已提交数据；`close` 先停读、再停写、最后关闭底层连接。
4. **错误映射**：底层错误映射为 `io::Error`；不要吞掉 `UnexpectedEof`。
5. **不重写语义**：分片、窗口、credit、状态转换由协议引擎决定，传输层不得自行改变。

## 常见反模式

- 让 `recv()` 返回任意通道的 body，然后在握手处“猜”当前是哪一帧。
- 在传输层重新实现 `SessionMachine` 的方向表。
- 把编码器/文件 SHA/压缩放进 `aerlyn-wire`。
- 把 `MessageIo` 的 `send` 当成“字节流写入”，调用方再切半条消息。

## 宿主指标导出契约（2.5.0，A18）

指标是**宿主本地契约**：不进 wire、不进本仓库的协议门禁，字段名不进 `protocol.md`。
把指标名写进 wire 后改名就是破坏；消费者是宿主自己的诊断导出，不是对端。
协议库只保证 `HostStats` / `NetReport` / `HostStats` 已有字段的语义不变。

### 字段表（白名单）

| 组 | 字段 | 单位 |
|---|---|---|
| 连接 | `session_id`、`role`、`proto_version`、`caps`、`caps_required`、`rtt_ms`、`loss_ppm`、`reconnect_count` | 计数/毫秒/ppm |
| 视频 | `display_key`、`codec`、`width`、`height`、`fps_target`、`fps_actual`、`kbps_target`、`kbps_applied`、`frames_dropped`、`keyframe_requests` | 计数/像素/毫秒 |
| 文件 | `task_id`、`bytes_sent`、`bytes_received`、`blocks_reused`、`sha_mismatch`、`resume_offset` | 字节/块 |
| 音频 | `codec`、`rate`、`frame_ms`、`jitter_ms`、`playout_delay_ms`、`clock_reanchors`、`clock_skew_ppm` | 毫秒/ppm |
| 恢复 | `resume_attempts`、`resume_ok`、`resume_expired`、`permission_revision` | 计数 |
| 错误 | `code`、`class`、`stage`、`count` | 计数 |

### 硬约束

- **单条导出 ≤ 64 KiB**，超出必须分片而不是截断；
- **禁止导出**：屏幕像素、剪贴板内容、文件内容、任何文本注入内容；会话地址/端口/凭据/token/票据/nonce；SDP 或任何候选地址；公钥以外的密钥材料；
- `session_id` 可导出，但不得与主机名/用户名拼成可识别个体的字符串；
- 导出失败不得影响会话；指标路径上的错误一律忍下并计数。

### 验收在哪里

该契约的测试在宿主仓库。本仓库只锁定本文的字段表与硬约束仍然存在（
`tests/spec_consistency.rs::metrics_contract_stays_documented`），不伪造宿主指标测试。

## 参考实现边界

- `opsdesk-net`：QUIC/TCP、通道映射、异步视频泵、`Transport`。
- `opsdesk-service` / `opsdesk-client-core`：host/client 编排、文件流、编码器、音频播放。
- standalone `aerlyn` 不包含上述产品层；只包含本 crate 与文档。
