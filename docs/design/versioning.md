# 版本策略

Aerlyn Wire 有两个独立版本概念：**库版本**（Cargo package）与 **wire 版本**（`proto_version`）。

## 当前版本

| 项目 | 值 |
|---|---|
| crate 版本 | `2.6.6` |
| wire `proto_version` | `400` |
| ALPN | `aerlyn/4` / `aerlyn/4-tcp` |
| 冻结基线 | `v1.0.0` |
| 当前协议标签 | `v2.6.6`（2026-12-03，CI 与 lint 补丁） |

2.6.1 是 [`code-review-2.6.0.md`](../architecture/code-review-2.6.0.md) 的 P1+P2 修复补丁：
握手改为**验签后才发 Welcome**（3 RTT，凭证不再落到未认证对端）、DATAGRAM 校验片加上界并把 Cauchy 系数固定到 4 个槽位（消除内存/CPU 放大与静默坏帧）、恢复期权限门禁进入状态机主路径、文件任务表与通道 token 硬化。
wire 仍 `400`，但 **`FEC_RS` 的校验片字节变了**（`flags` 语义不变，系数改为固定 4 槽），所以 2.6.0 ↔ 2.6.1 的 `FEC_RS` 对端不能混用；两个 FEC 能力位本来就是默认关闭的。

2.6.3 是第二轮独立评审（15 条）的修复补丁：恢复期权限在主机侧被锁死、新会话 revision 不复位、`now_ms` 缺省值只修一处、`FEC_RS` 系数与规范的跨实现不一致、音频播满 5 分钟后排期冻结等，全部关闭。

2.6.2 把评审剩下的 P3/P4 与附录项也修完：file credit 夹取与块对齐校验、音频缓冲上限与 PTS 上限、时钟基线离群样本与 `reanchor()`、窗口配置除零守卫、通道号判据三处统一、`compile_fail` 的 target 目录可覆盖。至此评审 12 条 + 附录项全部关闭，`FEC_RS` 的线上字节与 2.6.1 一致。

2.6.0 一致性与冻结：需求/实现/验收三方对齐（新增 [`2.0-acceptance.md`](../architecture/2.0-acceptance.md) 的 M1–M7 表）、文档链接与模块文件自动检查（`tests/consistency_audit.rs`）、[冻结检查清单](../development/freeze-checklist.md)。wire 仍 `400`。2.4.0 的 RS 后端在其上补了 `NetReport.loss_ppm` 驱动的自适应冗余率（见 [2.4 决策记录](2.4-fec-decisions.md)）。

2.5.0 韧性与可观测：传输硬门三位（`FEATURE_DATAGRAM`/`FEATURE_MTU1100`/`FEATURE_SINGLE_STREAM` = bit 50/51/52），TCP 降级清位不静默降级；`Ping`/`Pong` 的 `nonce` 与 15 s / 3 次的活性判定、入站 `Ping` 每秒 20 条限流回 `Bye{8}`；`ErrorInfo.stage`/`ErrorReply.stage` 阶段分类（超时必带）；宿主指标导出契约写进 `layering.md`（不进 wire）。

2.4.0 媒体编码与恢复（经设计评审批准）：`FRAME_TAIL`（ch2 type=3）能力位 `FEATURE_FEC_TAIL`(58) 使短尾片可被校验片还原且帧长精确；`FEC_RS`（GF(256)/`0x11d`/Cauchy，`flags` bit2 + bit8–15，能力位 `FEATURE_FEC_RS`(59)）让每组可救 1–4 片；§6.5 改写为条件结构。两个能力位默认关闭，未协商时与 1.2.3 逐字节等同。wire 仍 `400`。

2.3.0 媒体策略与多 viewer：预算分配算术（保底 + 权重注水 + 让出余量）、预览默认 320 px 与 200 ms 稳定窗口、`RequestReference` 参考帧作废区间（能力位 57，不支持回 `Error{2}`）、丢包预测（可判时不等 20 ms）、内容自适应控制器（`reason=CONTENT`，网络优先）、`VideoAdjusted.applied_kbps`/`accepted` 码率确认。只加一条 control 消息与两个可选字段；wire 仍 `400`。

2.2.0 输入/显示/剪贴板：输入事件 kind 8–11（IME preedit/commit/cancel、笔）+ 合并规则；`KeyboardLayout`、`DisplayMode` / `DisplayModeResult`（`display_key` 不匹配即拒绝）；`ClipOffer.origin` 回环抑制与会话级 64 MiB 聚合预算；`FileMkdir`/`FileDelete`/`FileRename`/`SendCad` 的可选 `op_id` 幂等（新增错误码 `36 OutcomeUnknown`）；文件浏览路径下限校验。能力位 53–56。wire 仍 `400`。

2.1.0 加会话权限：`SessionRole`（owner/controller/viewer）、`PermissionSet` 六位、`PermissionChanged`（H→C，revision 严格递增）、host 入口强制与执行点复核、恢复后权限快照（`ResumeResult.permission_revision`）、控制权转移审计，以及错误码 `14 TooManyAttempts`。wire 仍 `400`，只新增一条 control 消息与一个错误码。

2.0.0 只改 **Rust API 形状**：按 [2.0 路线图](2.0-roadmap.md) §4.2 的 A 清单给公开类型加 `#[non_exhaustive]`、补 `Default`/构造器、全量同步 `aerlyn-contract`、加手写 compile-fail harness。wire 仍 `400`，消息 ID、字段号与固定头逐字节不变；迁移方法见 [1.x → 2.0.0 迁移指南](api-migration-2.0.md)。

1.2.2 是 1.2.0 功能线的补丁版本：收敛视频 FEC 的受保护范围与其重组器并发上限、把 `FileOffer.credit` 校验收敛到规范的 2–64、修正规范中的矛盾条款；wire 仍 `400`，消息 ID 与字段不变。1.2.1 只修 Clippy 与文档路径。1.2.0 的功能集见发布历史。

1.2.3 是**纯文档**补丁：把规范、需求与测试基线统一锁到 `protocol.md`（新增 §12.6 文件协商消息字段、附录 C 去重、补 `AW-REQ-055`–`057`），并把已发布 tag 内互相矛盾的版本标注对齐。wire 仍 `400`，无 Rust API 或线格式变化。

> **为什么文档-only 也发版**：`v1.2.2` 的 tag 内 `protocol.md` 标题写作 1.2.0，而本页写作当前标签 `v1.2.2`——发布物自身不自洽。1.2.3 只修这件事，**不构成「文档变更就要发版」的先例**；以后的文档-only 变更仍不发版。

## 1.x 规则

- **不做版本协商**。`Hello.version` / `Welcome.version` 是单值；不同版本直接拒绝。
- 1.x 内的兼容变更走补丁版本；需要新线格式时提升次版本并更新 wire 版本。
- 只有 2.0.0 才处理 Rust API 的 breaking 变更；wire 仍为 `400`，不在 2.0.0 引入协议版本协商。真正的 wire 版本协商/降级留到 3.0，除非届时出现明确的跨大版本共存需求。
- 已发布 tag 不移动；修复走新提交、新 tag。
- **一次性例外（2026-12-01）**：`v1.2.2` 在推送后数分钟内从 `0868063`（release 提交）移到 `d8c4327`（P1 文档清理），目的是让 pin `v1.2.2` 的下游拿到修正后的规范而不是自相矛盾的旧文档。该移动由用户当次授权，发生时无下游引用；**此后仍按「不移动、不重写」执行**，同类需求改为新 tag。

## 库版本与 wire 版本的关系

```text
库版本 2.6.6  ──  package / API / 文档
wire 400      ──  线格式 / 消息 ID / 字段
```

两者不必同步递增。文档-only、测试-only、注释-only 变更不提升任何版本。改变字段语义、常量或状态机时，必须同时提升库版本并说明 wire 是否变化。

## 发布与依赖

- standalone 仓库：`git@github.com:yonzL/Aerlyn.git`。
- 产品通过 Git tag 依赖，不通过本地路径：
  ```toml
  aerlyn-wire = { git = "ssh://git@github.com/yonzL/Aerlyn.git", tag = "v2.6.6" }
  ```
- 发布新 tag 后，宿主更新依赖并刷新 `Cargo.lock`。
- `v1.0.0` 是冻结基线，不重写历史；`2.0.0` 是当前协议版本（tag 待发布）。

## 2.x 规则

- **wire 不动**。2.x 的新能力只通过新增消息、能力位与可选字段进入；需要改既有字段语义（含 20 B DATAGRAM 头与 36 B 媒体头）的变更留到 3.0。
- **能力位先于功能**。新功能先由 `FeatureCaps` 声明，不靠库版本猜对端能力；位号分配纪律见 `architecture/protocol.md` §5.1。
- **API breaking 只在 2.0.0**。2.1 起只做新增；后续版本不重复破坏源码兼容。
- 每个 2.x 里程碑的出口门禁见 [2.0 路线图](2.0-roadmap.md) §3。

## 文档变更

纯文档重组、索引调整、链接修复不改变版本号，也不移动 tag。若文档修正伴随协议行为变化，先改代码/测试，再更新规范与 `design/versioning.md`。
