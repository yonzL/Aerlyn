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
- [ ] `tests/compile_fail_check.rs` 通过（`#[non_exhaustive]` 仍然生效）。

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
