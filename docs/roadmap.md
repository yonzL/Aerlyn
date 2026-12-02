# Roadmap

当前版本：**2.6.0**（wire `400`）。本页只列有明确状态的事项，不承诺日期。

## 已完成

- 1.0.0：协议核心、握手/恢复、六平面、文件/剪贴板/音频、验收矩阵冻结。
- 1.1.0：文件平面拆 upload/download；`FileDone`/`FileError` 双向；`MAX_VIDEO_FRAGMENTS` 与 `MAX_FRAGMENTS` 分名。
- 1.2.0：功能位、Unknown 转发、`display_key`、语义光标、golden bytes、PrivacyState、PreviewSubscription/contract。
- 1.2.1：修复 Clippy 与文档路径；wire 仍 `400`。
- 1.2.2：FEC 不再还原帧尾短分片；DATAGRAM 重组器并发帧上限 8；`FileOffer.credit` 收敛到 2–64；wire 仍 `400`。
- 1.2.3：纯文档：规范/需求/测试基线统一锁到 `protocol.md`，新增 §12.6 文件协商消息字段；wire 仍 `400`。
- 2.0.0：API 可演进性：A 清单公开类型全部 `#[non_exhaustive]` + `Default`/构造器；`aerlyn-contract` 能力位与固定长度全量登记；手写 compile-fail harness；wire 仍 `400`。
- 2.1.0：会话权限：`SessionRole`/`PermissionSet`/`PermissionChanged`；host 入口强制 + 执行点复核；恢复后权限快照；控制权转移审计；错误码 14 `TooManyAttempts`；wire 仍 `400`。
- 2.2.0：输入/显示/剪贴板：IME 与笔事件 kind 8–11 + 合并规则；`KeyboardLayout`；`DisplayMode`/`DisplayModeResult`；`ClipOffer.origin` 与会话级剪贴板预算；`op_id` 幂等与错误码 36；路径边界；wire 仍 `400`。
- 2.3.0：媒体策略与多 viewer：预算分配算术与预览默认值；`RequestReference` 作废区间；丢包预测；内容自适应控制器；`VideoAdjusted` 码率确认；wire 仍 `400`。
- 2.4.0：媒体编码与恢复：`FRAME_TAIL`（ch2 type=3）+ 条件式 §6.5；`FEC_RS` 码后端（`flags` bit2/bit8–15）+ 冗余率由 `NetReport.loss_ppm` 自适应（1…4 片、20% 开销预算、滞回 0.2% / 保持 1 s）；经设计评审批准，两个能力位默认关闭；wire 仍 `400`。
- 2.5.0：韧性与可观测：传输硬门能力位 50–52 与 TCP 降级规则；`Ping.nonce` 活性判定与入站限流；`ErrorInfo.stage`；宿主指标导出契约；wire 仍 `400`。
- 2.6.0：一致性与冻结：2.x 里程碑验收表（M1–M7）、文档链接与模块文件自动检查、冻结检查清单；wire 仍 `400`。
- 2.6.1：评审修复补丁：握手改 3 RTT（验签后才发 Welcome）、FEC 校验片上界与固定槽位系数、恢复期权限门禁进主路径、文件任务表/入口校验、通道 token fail-closed；wire 仍 `400`。
- 2.6.2：评审 P3/P4 收尾：credit 夹取与块对齐、音频缓冲上限与 PTS 上限、时钟基线离群与重锚、窗口配置除零守卫、通道号判据统一；线上字节零变化。
- 2.6.3：第二轮独立评审 15 条：恢复期权限两侧责任、新会话 revision 复位、`clock_ms()` 统一、`FEC_RS` 系数与尾组宽度对齐规范（2.6.0 不互通）、音频锚点滑动、`hdr_len` 严格相等。
- 2.6.4：第三轮独立评审 12 条：音频锚点 P1（一个包永久静音）、估计器与锚点解耦、时钟引导期重锚、`set_tail` 交付、跳队上限、恢复期两侧 API。
- 2.6.5：第四轮独立评审（只审音频）：被拒首包不写锚点、跳队 200 ms 强制恢复、pts 校验改相对基准、淘汰按到达时间、seq 回绕处理。
- 2.6.6：CI 门禁（push/tag 自动跑四条，ubuntu+windows）、MSRV 单独 job、clippy 1.100 的 `needless_range_loop` 修复；产品行为零变化。

## 冻结状态

- `2.6.0` 是 2.x 的功能完成点：M1–M7 全绿，`cargo test` / `clippy` / `fmt` / `doc` 全绿，wire 仍 `400`。
- **2.6.0 已冻结**：2026-12-02 按 [冻结检查清单](development/freeze-checklist.md) 签署并打 annotated tag `v2.6.0`；逐项结果记录在该页「签署记录」。
- **2.6.1–2.6.3 是冻结后的 bugfix 补丁**（2.6.3 来自第二轮独立评审）：2.6.1 修 [2.6.0 代码评审](architecture/code-review-2.6.0.md) 的 P1（4 条）与 P2（3 条），2.6.2 修完 P3/P4 与附录项；见 [v2.6.1](development/release-notes/v2.6.1.md)、[v2.6.2](development/release-notes/v2.6.2.md) 发布说明。评审 12 条现已全部关闭。
- 冻结后只接受 patch（文档修正或明确 bug），新能力进下一里程碑。

## 维护中

- 文档结构与索引维护。
- 传输适配器契约（`MessageIo` / `Transport`）的边界说明。
- 历史审计页与当前规范的区分。

## 规划中（未实现）

- 2.x 已按 [2.0 路线图](design/2.0-roadmap.md) 完成到 2.6.0（验收见 [2.0 里程碑验收](architecture/2.0-acceptance.md)）。上游对照的 B1–B7 候选仍未排期，唯一权威是 [上游协议对比与 2.x 吸收清单](design/upstream-rd-protocol-comparison.md) §5。
- standalone 内的 client/host 示例；当前边界是只发布 wire。
- 编解码器、文件系统、压缩、SHA-256 的产品级实现；这些属于宿主。
- 3.0 候选：改既有 DATAGRAM/媒体头语义、新头版本分层；2.x 不碰。

## 相关页面

- [版本策略](design/versioning.md)
- [已知问题](known-issues.md)
- [实现状态](architecture/implementation-status.md)
