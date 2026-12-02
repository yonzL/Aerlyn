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

## 2.6.0 评审遗留（P3/P4，已在 2.6.2 修复）

来自 [`code-review-2.6.0.md`](architecture/code-review-2.6.0.md)。下表保留「当初坏在哪」，
**当前状态是已修**；明细与行号见评审页的「修复状态」一节。

| 编号 | 问题 | 2.6.2 的修法 | 回归测试 |
|---|---|---|---|
| 8 | 文件 credit 直接采用对端声明 | `clamp_credit`：`0` 保持暂停，其余夹到 `2..=64`；普通窗口补块对齐校验 | `review_8_peer_credit_is_clamped_to_the_protocol_range` |
| 9 | 音频抖动缓冲无上限、`due` 可溢出 | `MAX_JITTER_PACKETS = 512` + 丢最旧计 `dropped_late`；`saturating_add` + `MAX_PTS_SKEW_US` | `review_9_audio_buffer_is_bounded_and_survives_absurd_pts` |
| 11 | 时钟基线可被单条时间戳污染 | 偏离基线超过 5 s 的样本不参与更新；新增 `reanchor()` | `review_11_clock_baseline_ignores_outliers_and_can_reanchor` |
| 12 | 公开 API / 文档漂移 | `close_before` 改成「宿主超时清理」并与 §9.3 对齐；窗口算式走 `effective_block`（0 不再除零）；通道号三处统一 1..=7 | `review_12_*`（2 个） |
| 附 | `compile_fail` 硬编码 target 目录 | 支持 `AERLYN_COMPILE_FAIL_TARGET_DIR` 覆盖；仓库目录不可写时回退系统临时目录 | `compile_fail_check` |

## 相关页面

- [协议规范](architecture/protocol.md)
- [分层与传输边界](architecture/layering.md)
- [版本策略](design/versioning.md)
- [Roadmap](roadmap.md)

## 第四轮评审的已知取舍（2.6.5）

- **`max_jitter_ms` 单调不衰减**：一个 `pts` 异常（但在 5 分钟窗口内）的包会把该统计永久抬高；它只影响导出给宿主的观测值，不影响排期。
- **开播后时间戳基准不再下调**：对端在会话中途把 `pts` 纪元整体前移超过 5 分钟会被判为不可信并丢弃（设计要求如此）；纪元整体后移同理。真有换纪元需求请走新的媒体会话。
