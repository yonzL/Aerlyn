# 已知问题与边界

## 设计边界

- **不提供传输实现**：宿主必须实现 `MessageIo`；QUIC/TCP/内存适配器不在 standalone 内。
- **不提供编码器/文件系统**：视频编解码、压缩、SHA-256、落盘、原子改名由宿主执行。
- **不提供 client/host 驱动**：`send_file_stream`、`download_file`、`serve_file_get` 属于产品层。
- **不提供 UI/设备控制**：输入注入、抓屏、播放、剪贴板操作系统集成由宿主完成。

## 已知风险

1. **控制/数据隔离依赖适配器**：多流实现若未覆盖 `recv_control`，控制解析器可能读到视频/文件 body，表现为 `bad control frame length`。适配器必须只从 control 通道读取。
2. **1.x 不协商版本**：`Hello.version` 单值；混合版本直接拒绝。版本降级/双栈留到 3.0（`design/versioning.md`），2.0 不处理。
3. **历史审计页是快照**：`architecture/implementation-status.md`、`drift-audit.md`、`acceptance-matrix.md`、`design/protocol-v4-archive.md` 的“当前/未完成”是当时结论，不是实时状态；当前事实看 `protocol.md` 与代码。
4. **文档与测试路径耦合**：`tests/spec_consistency.rs` 通过 `include_str!` 读取固定路径；移动文档必须同步测试。
5. **DATAGRAM 无重传**：视频 DATAGRAM 丢失由关键帧/FEC 恢复；文件仍走可靠流。
6. **大帧分片上限**：可靠流 64 片，DATAGRAM 1024 片；超出必须由上层拆帧或拒绝。

## 2.6.0 评审遗留（P3/P4，2.6.1 未修）

来自 [`code-review-2.6.0.md`](architecture/code-review-2.6.0.md)。2.6.1 修了 P1+P2，下列条目仍然开着，**不要当成已修**：

| 编号 | 问题 | 当前行为 | 触发与后果 |
|---|---|---|---|
| 8 | 文件 credit 直接采用对端声明 | `on_ack` 仍 `peer_credit = ack.credit`，未夹 `2..=64`；普通窗口也未校验 `received_upto` 块对齐 | 对端回 `credit=0/65535` 或非对齐偏移时，背压被单方面操纵（INV-5） |
| 9 | 音频抖动缓冲无容量上限 | `JitterBuffer.packets` 无淘汰；`due` 仍用普通 `+` | 对端持续送不同 `seq` → 内存无界；`ts_us` 极大时 debug 溢出 panic |
| 11 | 时钟基线可被单条时间戳污染 | `ClockBaseline::observe` 只下调基线、无下限保护、无重锚 API | 一条极大 `ts_us` 会把后续延迟读数永久拉偏（§7.5 要求重锚） |
| 12 | 公开 API / 文档漂移 | `ClipBudget::close_before` 与 §9.3 语义冲突（machine 不调用）；`FileWindowConfig`/`ClipWindowConfig` 字段全 `pub`，`block_size=0` 会在 `div_ceil` panic；通道号判据三处不一致（写端只拒 ch0、`parse_frame` 1..=255、`read_incoming` 1..=7） | 误用时 panic 或静默丢帧，不会立即报错 |
| 附 | `tests/compile_fail_check.rs` 硬编码 `target/compile-fail` | `target/` 不可写时以 `os error 5` 失败 | 环境敏感，与编译期检查无关 |

修这些条目前先看评审页的原始描述与行号；修完同步更新评审页的状态列。

## 相关页面

- [协议规范](architecture/protocol.md)
- [分层与传输边界](architecture/layering.md)
- [版本策略](design/versioning.md)
- [Roadmap](roadmap.md)
