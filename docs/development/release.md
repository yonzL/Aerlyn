# 版本与发布

## 版本历史

| 版本 | 状态 | 说明 |
|---|---|---|
| `v1.0.0` | 冻结 | 首个 standalone 冻结基线 |
| `v1.1.0` | 历史 | 文件平面上传/下载双向流语义 |
| `v1.2.0` | 历史 | 功能位、未知消息、display_key、语义光标、隐私态、预览订阅、golden bytes |
| `v1.2.1` | 历史 | Clippy 清零；文档路径修正；无 wire/API 语义变化 |
| `v1.2.2` | 历史 | FEC 尾片还原、DATAGRAM 重组器并发上限、`FileOffer.credit` 2–64 三处行为修正；wire 仍 `400` |
| `v1.2.3` | 历史 | 纯文档：规范/需求/测试基线统一锁到 `protocol.md`，新增 §12.6 文件协商消息字段，附录 C 去重；修正 tag 内版本标注；wire 仍 `400` |
| `2.0.0` | 历史 | API 可演进性：A 清单公开类型全部 `#[non_exhaustive]`，补 `Default`/构造器，`aerlyn-contract` 全量登记，手写 compile-fail harness；wire 仍 `400`，线格式零变化 |
| `2.1.0` | 历史 | 会话权限：`SessionRole`/`PermissionSet`/`PermissionChanged`、host 入口强制与执行点复核、恢复权限快照、控制权审计、错误码 14 `TooManyAttempts`；wire 仍 `400` |
| `2.2.0` | 历史 | 输入/显示/剪贴板：IME 与笔事件、输入合并规则、`KeyboardLayout`、`DisplayMode`/`DisplayModeResult`、`ClipOffer.origin` 与会话级剪贴板预算、`op_id` 幂等（错误码 36 `OutcomeUnknown`）、路径边界；wire 仍 `400` |
| `2.3.0` | 历史 | 媒体策略与多 viewer：预算分配算术、预览默认值与稳定窗口、`RequestReference` 作废区间、丢包预测、内容自适应控制器、`VideoAdjusted` 码率确认；wire 仍 `400` |
| `2.4.0` | 历史 | 媒体编码与恢复：`FRAME_TAIL` 帧尾自描述与条件式 §6.5、`FEC_RS` 码后端（`flags` bit2/bit8–15）；两个能力位默认关闭，未协商时与 1.2.3 逐字节等同 |
| `2.5.0` | 历史 | 韧性与可观测：传输硬门能力位 50–52 与 TCP 降级规则、`Ping.nonce` 活性与入站限流、`ErrorInfo.stage`、宿主指标导出契约；wire 仍 `400` |
| `2.6.0` | 历史（tag `v2.6.0`，2026-12-02） | 一致性与冻结：2.x 里程碑验收表、文档链接/模块文件自动检查、冻结检查清单；含 2.4.0 的自适应冗余率；wire 仍 `400` |
| `2.6.1` | 历史 | 评审 P1+P2：握手改 3 RTT（验签后才发 Welcome）、FEC 校验片上界与固定槽位系数、恢复期权限门禁、文件任务表与通道 token 硬化；`FEC_RS` 校验片字节变更 |
| `2.6.2` | 历史 | 评审 P3/P4：credit 夹取与块对齐、音频缓冲上限与 PTS 上限、时钟基线离群与重锚、窗口配置除零守卫、通道号判据统一、compile_fail target 可覆盖；线上字节零变化 |
| `2.6.3` | 历史 | 第二轮评审 15 条：恢复期权限两侧责任、新会话 revision 复位、`clock_ms()` 统一、`FEC_RS` 系数与尾组宽度对齐规范、音频锚点滑动、`hdr_len` 严格相等 |
| `2.6.4` | 历史 | 第三轮评审 12 条：音频一个包永久静音（P1）、估计器解耦、时钟引导期重锚、`set_tail` 交付与尾长声明保留、跳队上限、恢复期两侧 API |
| `2.6.5` | 历史 | 第四轮评审（只审音频）：被拒首包不写锚点、跳队 200 ms 强制恢复、pts 校验改相对基准、淘汰按到达时间、seq 回绕 |
| `2.6.6` | 当前（CI 与 lint 补丁） | CI 门禁：push/tag 自动跑四条（ubuntu+windows）、`msrv` 单独 job、clippy 1.100 的 `needless_range_loop` 修复；产品行为零变化 |
| wire `400` | 当前 | 1.x 线格式；1.x 不协商 |

逐版发布说明（面向集成方，也用做 GitHub Release 正文）见 [发布说明目录](release-notes/README.md)：
最新为 [v2.6.6](release-notes/v2.6.6.md)。

## 发布前检查

```bash
cargo test --workspace --all-targets --all-features --offline
cargo clippy --workspace --all-targets --all-features --offline -- -D warnings
cargo fmt --check
cargo doc --no-deps --offline
```

这四条就是 CI 的 `gate` job（[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)）；
推送 `v*` tag 也会跑一遍，所以发布说明里的测试计数有对应的 Actions 运行可查。

文档-only 变更不升级版本、不移动 tag。协议行为变化必须：

1. 改代码与测试；
2. 更新 `architecture/protocol.md` 与 `architecture/requirements.md`；
3. 更新 `design/versioning.md` 的版本表；
4. 新建提交与 annotated tag。

## Tag 规则

- 已发布 tag 不移动、不重写。唯一例外见 [`design/versioning.md`](../design/versioning.md) 的「一次性例外（2026-12-01）」：`v1.2.2` 在发布当天被移到包含 P1 文档清理的提交。
- standalone 仓库只保留当前需要的 tag；历史 0.x tag 不迁入。
- 产品通过 Git tag 依赖：
  ```toml
  aerlyn-wire = { git = "ssh://git@github.com/yonzL/Aerlyn.git", tag = "v2.6.6" }
  ```
- 发布后由宿主刷新 `Cargo.lock`。

## 远端

- SSH：`git@github.com:yonzL/Aerlyn.git`。
- HTTPS 在当前网络下可能超时；发布使用 SSH。
- push 前确认工作树干净、tag 指向预期 commit。
