# 测试与验证

## 测试层次

| 层 | 位置 | 验证 |
|---|---|---|
| 单元 | `src/**` 的 `#[cfg(test)]` | 编码/解码、窗口、边界、状态机 |
| 协议一致性 | `tests/spec_consistency.rs` | 文档条目、消息注册表、错误码、字段表 |
| 平面回环 | `tests/plane_loopback.rs` | 六平面二进制帧 |
| 字节快照 | `tests/golden_bytes.rs` | 固定头长度断言 + golden bytes |
| 流程 | `tests/v4_flow.rs` | 握手、TicketStore、会话流程 |
| 传输替身 | `src/memory.rs` | `MemoryConnection` / `ChoppyConnection` 分帧 |

## 必跑命令

```bash
cargo test --workspace --all-targets --all-features --offline
cargo clippy --workspace --all-targets --all-features --offline -- -D warnings
cargo fmt --check
cargo doc --no-deps --offline
```

### CI 就是这四条

`.github/workflows/ci.yml` 的 `gate` job 原样跑上面四条（ubuntu + windows 各一份），
触发条件是 `push`（`main` 与 `v*` tag）、`pull_request`、手动触发。所以：

- 任何报告里的「N passed」都能在 Actions 里找到对应一次运行；
- tag 的推送也会跑一遍门禁，**发布前的数字可复验**；
- 本地不需要联网：CI 先用 `cargo fetch --locked` 把依赖下载一次，之后的四条命令仍然带 `--offline`。

`msrv` job（Rust 1.85.0，只做 `cargo check`）只在手动触发与每周计划里跑：
`Cargo.toml` 的 `rust-version = "1.85"` 在历史上没人实测过，它单独看、不阻塞主线。

### 工具链策略：gate 跟 stable

gate 用的就是 runner 上的 **stable**，不钉版本。好处是不用维护钉点，坏处是新 stable 带来的新 clippy lint 会让门禁变红——
**这是有意的**：新 lint 变红时按 lint 改代码，不用 `#[allow]` 绕过（绕过一个就等于关掉一条静态检查）。

首次运行的实例：clippy 1.100 的 `needless_range_loop` 抓到了 `src/video_datagram.rs` 里一个用下标的 XOR 恢复循环，
而开发机的 clippy 1.99 不报。这就是“本地全绿不等于对”——本地工具链版本与 CI 不一致时，以 CI 为准。

协议一致性测试通过 `include_str!` 读取**唯一权威规范**与四份审计/需求快照：

- `docs/architecture/protocol.md`（wire 线格式/状态机/常量；`SPEC` 基线）
- `docs/architecture/acceptance-matrix.md`
- `docs/architecture/implementation-status.md`
- `docs/architecture/drift-audit.md`
- `docs/architecture/requirements.md`

`docs/design/protocol-v4-archive.md` 是 1.0 前的历史档案（已 `deprecated`），**不再被任何断言读取**；新增约束请写进 `protocol.md`，否则没有测试信号。

移动/重命名这些文档时，必须同步 `tests/spec_consistency.rs` 的路径，否则编译失败。

## 加测试的规则

- 新常量：测边界值与拒绝路径。
- 新消息：测 JSON 往返、未知字段/未知 type、方向表。
- 新分片/窗口：测乱序、重复、空洞、超限、关闭。
- 新传输适配器：实现 `MessageIo`，至少测控制隔离、半包 `UnexpectedEof`、`WouldBlock` 与 `flush`。
- 测试不依赖外网、真实编码器或操作系统句柄；真实 I/O 测试放在外部产品仓库。

## 文档检查

除 `spec_consistency` 外，提交前用 Markdown 链接检查器检查相对链接；本仓库不内置脚本。至少确认：

- `docs/README.md` 与各子目录 `README.md` 的链接目标存在；
- 迁移文档后没有残留旧编号路径；
- 锚点不检查，链接目标文件必须存在。
