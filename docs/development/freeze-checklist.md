# 冻结检查清单（2.6.0）

发布 2.x 冻结版本前逐条执行；任一项不通过就不打 tag。命令全部离线可复现。

## 1. 门禁命令

```bash
cargo test --workspace --all-targets --all-features --offline
cargo clippy --workspace --all-targets --all-features --offline -- -D warnings
cargo fmt --check
cargo doc --no-deps --offline
```

- [ ] 四条全绿；
- [ ] `cargo test` 的失败数为 0（含 `--all-targets`，不要只跑 lib）；
- [ ] `tests/compile_fail_check.rs` 通过（`#[non_exhaustive]` 仍然生效）；
- [ ] **CI 上同样四条是绿的**（[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) 的 `gate` job，ubuntu + windows）：
  推送 `v*` tag 会自动跑一遍，把它当作发布前的独立复验，而不是只看本地终端。

## 2. 三方对齐（需求 / 实现 / 验收）

- [ ] `docs/architecture/requirements.md` 的每个需求 ID 在代码里都有对应入口；
- [ ] `docs/architecture/2.0-acceptance.md` 的 M1–M7 全绿，且每行都指向真实存在的测试；
- [ ] `.thinkrail/context/TASK-2.0-roadmap.md` 的结论已回写进上述两份文档（临时文档不承担最终结论）；
- [ ] 没有新增「计划支持」「将来会」这类没有路线图条目的措辞。

## 3. wire 面零漂移

- [ ] `proto_version` 仍是 `400`，ALPN 仍是 `aerlyn/4` / `aerlyn/4-tcp`；
- [ ] `tests/golden_bytes.rs` 全绿；
- [ ] `git diff` 不出现 `MEDIA_HEADER_LEN`、`VIDEO_DATAGRAM_HEADER`、`FRAME_HEADER_LEN`、消息 ID 或字段号的变化；
- [ ] 2.x 的新能力只通过新增消息、能力位与可选字段进入；**不进 wire** 的东西（宿主指标导出、预算算术、码后端内部实现）没有写进 `protocol.md` 的字段表。

## 4. 文档与链接

- [ ] `tests/consistency_audit.rs` 全绿（链接、模块文件、需求 ID 唯一、里程碑表）；
- [ ] `docs/README.md` 与各目录 `README.md` 收录了新页面；
- [ ] `tests/spec_consistency.rs` 的 `include_str!` 路径没有指向历史快照；
- [ ] 版本号三处一致：`Cargo.toml`、`aerlyn-contract/Cargo.toml`、`Cargo.lock`；
- [ ] `docs/design/versioning.md` 的版本表与 `docs/development/release.md` 的发布历史同步。

## 5. 能力位与错误码

- [ ] 每个能力位都有四处同步：`protocol.md` §5.1 表、`src/caps.rs` 常量与 `FeatureCaps::ALL`、`aerlyn-contract` 常量与 `FEATURE_BITS`、`tests/contract_sync.rs`；
- [ ] 位号未复用；错误码只增不改，`52` 仍为空洞；
- [ ] `ErrorCode::ALL` 的项数与 `protocol.md` §13 表、附录 E 的「N 项」一致。

## 6. Tag 与发布

- [ ] 工作树干净，`git status` 无输出；
- [ ] tag 是 annotated 且指向本次 release 提交；
- [ ] 已发布 tag 不移动、不重写（唯一历史例外见 `docs/design/versioning.md`）；
- [ ] 下游用 `tag = "vX.Y.Z"` 依赖，不指向分支或本地路径；
- [ ] tag 里的文档自洽：`protocol.md` 标题版本 = crate 版本 = `versioning.md` 的当前版本。

## 7. 签署

- [ ] 维护者逐项勾选后在 `docs/roadmap.md` 标记该版本为「已冻结」；
- [ ] 冻结后只接受 patch（文档修正或明确 bug），新能力进下一里程碑。

## 签署记录

签署日期：2026-12-02。签署人：维护者（yonzL），经用户当次批准。

### 逐项结果

| 节 | 检查 | 结果 |
|---|---|---|
| §1 | `cargo test --workspace --all-targets --all-features --offline` | 341 passed / 0 failed（lib 266 + 15 个集成测试二进制） |
| §1 | `cargo clippy --workspace --all-targets --all-features --offline -- -D warnings` | 通过 |
| §1 | `cargo fmt --check` | clean |
| §1 | `cargo doc --no-deps --offline` | 通过 |
| §1 | `tests/compile_fail_check.rs` | 3 份样例按预期失败（E0004 / E0639 / E0027） |
| §2 | 需求 / 实现 / 验收三方对齐 | `spec_consistency` 11 项 + `consistency_audit` 5 项全绿；M1–M7 全绿 |
| §3 | `proto_version` / ALPN | `400` / `aerlyn/4` / `aerlyn/4-tcp`，与 v1.2.3 相同 |
| §3 | 固定头与字段号零漂移 | `src/media.rs`、`src/channel.rs` 相对 `v1.2.3` 无差异；36 B 媒体头与 20 B DATAGRAM 头的编码布局逐字节比对相同；A 清单类型无字段被删除或改名；1.2.3 的错误码数值无变化 |
| §3 | `golden_bytes` | 全绿（含 `FRAME_TAIL` 与 RS 校验片头快照） |
| §4 | 文档与链接 | `consistency_audit` 全绿（docs 下相对链接全部可解析、模块文件齐全、需求 ID 唯一） |
| §5 | 能力位四处同步 / 错误码 | `contract_sync` 6 项全绿；位号唯一；`52` 仍为空洞；`ErrorCode::ALL` 35 项与 §13 一致 |
| §6 | 版本号一致 | `Cargo.toml` / `aerlyn-contract/Cargo.toml` / `Cargo.lock` / `protocol.md` 标题 / `versioning.md` 均为 `2.6.0` |
| §6 | tag | annotated `v2.6.0`，指向本签署提交 |

### 签署

- [x] 维护者逐项勾选后已在 `docs/roadmap.md` 标记该版本为「已冻结」；
- [x] 冻结后只接受 patch（文档修正或明确 bug），新能力进下一里程碑。

## 补丁记录

### v2.6.1（2026-12-02，评审修复补丁）

冻结后按「明确 bug」例外放行的补丁，修 [`code-review-2.6.0.md`](../architecture/code-review-2.6.0.md) 的 P1 + P2。

- [x] `cargo test --workspace --all-targets --all-features --offline` → 355 passed / 0 failed；
- [x] `clippy -D warnings` / `fmt --check` / `cargo doc --no-deps` → 全绿；
- [x] `consistency_audit` + `spec_consistency`（含新增的错误码类别断言）→ 全绿；
- [x] wire 常量、消息 ID、字段号未变（`proto_version` 仍 `400`）；
- [x] 已知行为变化逐条写进 [发布说明](../development/release-notes/v2.6.1.md)：3 RTT 握手、`ChannelHello` fail-closed、`FEC_RS` 校验片字节；
- [x] 未修项（P3/P4）转入 [已知问题](../known-issues.md)；
- [x] annotated tag `v2.6.1`，不移动 `v2.6.0`。

### v2.6.2（2026-12-02，评审 P3/P4 收尾）

- [x] `cargo test --workspace --all-targets --all-features --offline` → 360 passed / 0 failed；
- [x] clippy / fmt / doc 全绿；`consistency_audit` + `spec_consistency`（含 AW-REQ-095–098）全绿；
- [x] **线上字节零变化**：无新消息、无新能力位、无错误码改动，`FEC_RS` 校验片与 2.6.1 一致；
- [x] 变严的行为写进 [发布说明](../development/release-notes/v2.6.2.md)：credit 夹取、普通窗口块对齐、通道号 1..=7；
- [x] 评审页「修复状态」全部标为已修，`known-issues` 的遗留段标注已修；
- [x] annotated tag `v2.6.2`，不移动 `v2.6.0` / `v2.6.1`。

### v2.6.3（2026-12-02，第二轮独立评审）

- [x] `cargo test --workspace --all-targets --all-features --offline` → 370 passed / 0 failed；
- [x] clippy / fmt / doc 全绿；`consistency_audit` + `spec_consistency`（含 AW-REQ-099–105 与常量断言）全绿；
- [x] 两处**互操作变化**写进发布说明：`FEC_RS` 系数（2.6.0 不互通）、尾组校验片统一 1080 B；
- [x] 恢复路径的两侧责任写进规范 §4.3（主机 `restore_permissions`、客户端 `begin_new_session`）；
- [x] 评审页新增「第二轮独立评审」小节，第一轮第 10 条的过宽表述已修正；
- [x] annotated tag `v2.6.3`，不移动既有 tag。

### v2.6.4（2026-12-02，第三轮独立评审）

- [x] `cargo test --workspace --all-targets --all-features --offline` → 375 passed / 0 failed；
- [x] clippy / fmt / doc 全绿；`consistency_audit` + `spec_consistency`（含 AW-REQ-106–110）全绿；
- [x] 线上字节零变化（无新消息/能力位/错误码）；
- [x] P1 的根因（锚点滑动把对端可控 `pts` 当排期基准）写进评审页与发布说明；修法是把上限从排期移到入队；
- [x] 宿主侧 API 变化（`begin_resume` / `client_resume_with_result` / `restore_resume_with_permissions` / `take_ready`）逐条列进发布说明；
- [x] annotated tag `v2.6.4`，不移动既有 tag。

### v2.6.5（2026-12-02，第四轮独立评审：只审音频）

- [x] `cargo test --workspace --all-targets --all-features --offline` → 380 passed / 0 failed；
- [x] clippy / fmt / doc 全绿；`consistency_audit` + `spec_consistency`（含 AW-REQ-111–114）全绿；
- [x] 线上字节零变化；新增统计 `JitterStats::seq_jump_forced`；
- [x] 两条 P1（被拒首包写锚点、跳队无恢复）与 P2（pts 校验隐含同纪元）逐条写进评审页与发布说明；
- [x] AW-REQ-104 的音频句已退役并指向 AW-REQ-106（避免下一轮把锚点滑动加回来）；
- [x] annotated tag `v2.6.5`，不移动既有 tag。

### v2.6.6（2026-12-03，CI 与 lint 补丁）

- [x] `cargo test --workspace --all-targets --all-features --offline` → 380 passed / 0 failed；
- [x] clippy / fmt / doc 全绿（本地 clippy 1.99 + **CI 的 clippy 1.100**，后者抓到 `needless_range_loop` 并已修）；
- [x] **门禁可复验**：`.github/workflows/ci.yml` 的 `gate` job 在 push/tag 时跑同样四条，ubuntu + windows 各一份；
- [x] 产品行为零变化（无 wire/API 语义改动）；
- [x] annotated tag `v2.6.6` 的推送触发 CI，运行记录写进发布说明。
