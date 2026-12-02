# 2.6.0 代码评审（历史快照）

> 评审对象：`v2.6.0`（提交 `7125605`，crate `aerlyn-wire 2.6.0`）
> 评审日期：2026-12-02
> 性质：v2.6.0 的只读代码评审快照，下列结论在评审时点均未修复。修复时以 [协议规范 2.6.0](protocol.md) 为准，并同步本页与相关条目状态。

## 方法与基线

- 范围：`src/` 全部 40 个模块（约 1.9 万行）、`tests/` 13 个测试文件、[协议规范 2.6.0](protocol.md) 与 [需求规格](requirements.md)。评审期间未修改代码。
- 方法：逐模块通读，按规范条目核对线格式、上限、状态机与不变量；第 1 条用一次性集成测试探针复现（探针运行后删除，未入库）。
- 基线：`cargo test` 341 passed / 0 failed（266 lib + 74 integration + 1 compile_fail）；工具链 cargo/rustc 1.99.1。
- 未覆盖：无 fuzz 与属性测试；未在真实 QUIC/TCP 宿主上做端到端与压力测试；性能结论来自代码路径分析，未做基准测量；MSRV 1.85 未实测。

严重度定义：

- **严重（P1）**：未认证或已认证对端可直接利用的机密性、完整性或可用性缺陷，或使安全边界失效。
- **高（P2）**：违反协议不变量，或导致跨实现不一致；需要宿主正确使用才能规避。
- **中（P3）**：资源边界、状态机或规范一致性缺陷，在特定输入下导致失真、拒绝服务或行为漂移。
- **轻（P4）**：公开 API、文档或测试与当前实现漂移，暂不导致运行时故障。

## 结论摘要

| 编号 | 严重度 | 问题 | 主要位置 |
|---|---|---|---|
| 1 | 严重 | 握手在验签前发出 Welcome，未认证对端可窃取 token 与恢复票 | `src/handshake.rs:310-325`、`src/handshake.rs:424-429` |
| 2 | 严重 | DATAGRAM 校验片映射对未受信输入无上限（单连接约 1.08 GiB） | `src/video_datagram.rs:102-109`、`src/video_datagram.rs:508-524` |
| 3 | 严重 | RS 解码用「最大校验片序号+1」推断 m，丢片时静默产出坏帧 | `src/video_datagram.rs:333-355`、`src/fec.rs:80-84` |
| 4 | 严重 | 恢复会话的权限门禁缺失，且 `reset_for_resume` 与严格递增 revision 互斥 | `src/machine.rs:369-381`、`src/permission.rs:221` |
| 5 | 高 | `ErrorCode::class()` 与协议 §13 有 10 个码相反，且直接写上线 | `src/error.rs:118-127` |
| 6 | 高 | 文件面状态机缺上限与关键校验：无界任务表、越权取消、非法续传 | `src/machine.rs:491-505`、`src/machine.rs:911-928` |
| 7 | 高 | 通道 token 的 60 s TTL 默认 fail-open | `src/machine.rs:217-219` |
| 8 | 中 | 文件 credit 直接采用对端声明，违反 INV-5 | `src/transfer.rs:457-471` |
| 9 | 中 | 音频抖动缓冲无容量上限，due 计算可溢出 panic | `src/audio.rs:68`、`src/audio.rs:242-245` |
| 10 | 中 | FEC 尾组保护实际无效、tail_len 不校验、hdr_len 过长吞载荷 | `src/video_datagram.rs:1059-1066`、`src/media.rs:203-212` |
| 11 | 中 | 时钟基线被单条时间戳永久污染，且从不重锚 | `src/timing.rs:75-108` |
| 12 | 轻 | 公开 API 与文档漂移（含两处会教错用法的测试） | `src/clipboard.rs:78-81`、`src/channel.rs:136-156` |

## 严重（P1）

### 1. 握手在验签前就发出 Welcome，未认证对端可窃取 token 与恢复票

- 现象：`src/handshake.rs:310-325` 先写 `Welcome`，其中包含 `cfg.session_id`、`cfg.token.clone()` 与 `cfg.resume_ticket`；随后才读到 `Auth`（`src/handshake.rs:327`）并验签（`src/handshake.rs:344-346`）。验签失败只补发 `Bye{12}`。
- 放大：默认恢复路径不核销旧票。`server_resume` 调用 `ticket.validate`（`src/handshake.rs:424-429`），而 `src/control.rs:541-549` 只比较 id/nonce 与过期时间，没有 `used` 标志；只有 `src/tickets.rs` 的 `redeem` 才会把旧票标记为已用。
- 触发：任何能完成连接并发 `Hello` 的对端，无需私钥即可获得上述凭证；300 s 内用泄露票发 `Resume` 即被接受。探针实测：攻击者收到 `Bye{12}` 时票已在手，新连接 `Resume` 返回 `ok=true`。参考宿主也确实在握手前登记票、失败不回收（`D:/dev_ai/opsdesk/crates/opsdesk-service/src/lib.rs:441`）。
- 后果：会话身份被未认证接管，违反 [协议规范](protocol.md) 的票据一次性要求（`protocol.md:262`）与 INV-11。
- 建议修复（未实施）：把 `Welcome` 推迟到验签成功之后，或让 Challenge 单独先行；恢复路径改用 `TicketStore::redeem` 这类消费型校验；同步 §14 的超时预算（该表本就假定 Auth 在 Welcome 前）。

### 2. DATAGRAM RS 校验片映射对未受信输入无上限：单连接约 1.08 GiB + O(P²) CPU

- 现象：`src/video_datagram.rs:102-109` 只校验 `reserved∈2..=64` 与 `frag_index < frag_count/group`，从不校验 `parity_index`（flags 高字节，取值 0–255）。`src/video_datagram.rs:508-524` 直接以 `(frag_index, parity_index)` 为键插入，单片 ≤1080 B，没有任何总量上限。
- 触发：`frag_count=1024, group=2` 时可累积 512 个数据片 × 256 个奇偶索引 = 131072 片/帧 ≈135 MiB；pending 上限 8 帧 → ≈1.08 GiB。且每次插入都调用 `recover_fec`（`src/video_datagram.rs:537`），后者全量扫描 parity 并按组重建（`src/video_datagram.rs:326-331`），累计 O(P²)。
- 后果：已认证对端可用少量带宽造成内存与 CPU 拒绝服务。
- 建议修复（未实施）：校验 `parity_index < MAX_RS_PARITY` 并限制每帧校验片总量；按 `group` 建索引，避免每次插入全表扫描。

### 3. RS 解码用「最大校验片序号+1」推断 m，丢最高序号校验片时静默产出坏帧

- 现象：`src/video_datagram.rs:333-341` 取 `width = max(parity_index)+1`，`src/video_datagram.rs:355` 用 `FecRs::new(k, parity.len())`；而 Cauchy 系数依赖 m（`src/fec.rs:80-84`，`gf_inv(i ^ (m+j))`），发送端按配置的 m 生成校验片。
- 触发：发送 m=2、index=1 的校验片丢失，且再缺一个数据片 → 解码端按 m=1 求系数；`FecRs::decode` 的单擦除路径（`src/fec.rs:187-213`）仍返回 `Ok`，`src/video_datagram.rs:364-377` 把结果写回并计为已恢复。另有长度问题：`src/fec.rs:178-184` 以所有分片的最大长度为准、`src/fec.rs:211` 用 `resize(len,0)` 补零，对端发来 10 B 的短校验片也会被补零后「成功恢复」。
- 后果：静默产出坏帧（花屏、解码错误），违反 `protocol.md:463`「校验片自身丢失不影响正确性」与 `protocol.md:503`；且 `protocol.md:502` 的「按收到个数得知 m」本身无法区分「m 较小」与「最高序号校验片丢失」。
- 建议修复（未实施）：在帧级元数据中显式携带 m，或按 `reserved` 与固定组表推导；分片长度不等时直接拒绝，不补零。

### 4. 恢复会话的权限门禁缺失，且 `reset_for_resume` 与严格递增 revision 互斥

- 现象：`src/machine.rs:369-381` 的 `restore_resume` 不重置权限；`src/machine.rs:794-797` 对 `ResumeResult` 不处理；门禁只存在于需要调用方主动调用的 `check_resume_permissions`（`src/machine.rs:275-292`），`SessionMachine::handle` 不会调用它。
- 路径 A（复位后死锁）：`src/permission.rs:243-245` 的 `reset_for_resume` 只置 `snapshot_seen=false`、不清 revision；`src/permission.rs:221` 又要求 `revision > self.revision`，而 `protocol.md:284` 允许主权重发**同一 revision** 的快照 → 快照永远装不上 → `src/machine.rs:227` 的 `input_allowed()` 永久为 false。
- 路径 B（不复位则沿用旧权限）：成功恢复后旧 `snapshot_seen=true` 仍保留（`src/machine.rs:282-286` 只在失败分支复位），快照到达前即可注入，违反 `protocol.md:286`。
- 后果：恢复后要么永久拒绝输入，要么旧权限（可能含 owner 全权）继续生效。
- 建议修复（未实施）：`apply` 在 `snapshot_seen=false` 时允许 `revision == 当前`（或复位时清 revision）；在 `restore_resume` 内联复位与校验；把权限门禁纳入 `handle` 主路径。

## 高（P2）

### 5. `ErrorCode::class()` 与 protocol §13 有 10 个码相反，且直接写上线

- 现象：`src/error.rs:118-127` 把 `Busy`、`Timeout`、`FileLocked`、`ResumeMetaMismatch`、`VideoStalled`、`EncoderInitFailed`、`DecoderError`、`InjectFailed`、`NoDesktop`、`ClipboardBusy` 判为 `Retryable`；`protocol.md:962/964/976/979/982/984/985/987/988/991` 全部标为 `Fatal`。`ErrorInfo::new`（`src/error.rs:207-215`）用 `code.class().id()` 填 class 字段（id 表见 `src/error.rs:17-23`，0–3 与规范同序），该字节直接上线；`src/error.rs:260-269` 与 `src/control.rs:1201-1210` 的测试固化了现有映射。
- 触发：上述任一错误以 `Error` 控制消息发出。
- 后果：不可自愈的错误被对端无限重试，跨实现重试策略不可预测。
- 建议修复（未实施）：以 §13 表为准修改 `class()` 与测试；若某码确需 Retryable，先改规范再改实现。

### 6. 文件面状态机缺上限与关键校验：无界任务表、越权取消、非法续传

- 现象：`src/machine.rs:491-505` 的 `FileOffer`/`FileGet`/`FileList` 只做路径校验就 `insert_task`，`src/machine.rs:880-894` 只查重不限条数，`FileDone`（`src/machine.rs:525-529`）不删除条目，`snapshot()` 还全表克隆；`src/machine.rs:506-514` 的 `FileCancel` 只需 `require_stream_capable`，`required_permission`（`src/machine.rs:911-928`）与 `protocol.md:866-871` 的权限表都没有它；`FileAccept.resume_offset` 与 `FileMeta.size` 在 `src/machine.rs:515-521` 直接写入任务，已有校验 `src/transfer.rs:346-378` 从未在机器层调用；`FileOffer` 也不调用 `validate_file_offer`（`src/transfer.rs:322` 目前仅测试使用）。
- 触发：对端用不同 `task_id` 反复发 `FileGet`/`FileList`，任务表随会话单调增长；只有 FILE_READ 的客户端取消任意任务；越界或非块对齐的 `resume_offset` 进入快照。
- 后果：内存无界、越权取消、恢复后窗口状态非法。
- 建议修复（未实施）：给任务表设上限并按 `task_id` 校验归属；在机器层调用 `validate_file_accept`/`validate_file_offer`；为 `FileCancel` 定义权限位或限制为「只能取消本端发起的任务」。

### 7. 通道 token 的 60 s TTL 默认 fail-open

- 现象：`src/machine.rs:217-219` 用 `now_ms.saturating_sub(issued_ms) <= TOKEN_TTL_MS` 判活，但 `now_ms` 初值为 0（`src/machine.rs:186`），唯一更新入口 `set_now_ms`（`src/machine.rs:213`）在 crate 内只被测试调用（`src/machine.rs:1571`、`src/machine.rs:1585`）。宿主若未每步更新，`0.saturating_sub(约 1.7e12) = 0` 恒满足。`src/machine.rs:769-772` 在 `channel_token` 为 `None` 时 `is_none_or` 直接放行，token 比较也不是常量时间；`src/machine.rs:793` 把 `ChannelWelcome/Rejected` 静默吞掉，客户端无法从状态机得知 `ChannelHello` 被拒。
- 触发：宿主漏调 `set_now_ms` 或未设置 token；攻击者抓取旧 token 重放。
- 后果：60 s TTL 失效，token 可长期重放打开数据子通道；`ChannelHello` 失败不可观测。违反 `protocol.md:248` 与 AW-REQ-019。
- 建议修复（未实施）：`now_ms` 未知或早于 `issued_ms` 时 fail-closed；在 `set_channel_token` 内记录时钟；token 比较改常量时间；为 `Rejected` 提供状态访问器。

## 中（P3）

### 8. 文件 credit 直接采用对端声明，违反 INV-5

- 现象：`src/transfer.rs:457-471` 的 `on_ack` 只校验 `received_upto <= next_offset`，随后 `self.peer_credit = ack.credit;`；稀疏窗口 `src/transfer.rs:663` 相同。`FileSendWindow` 也未校验 `received_upto` 的块对齐（稀疏窗口 `src/transfer.rs:641-649` 有）。
- 触发：对端回 `credit=65535`、`credit=0`，或非块对齐的 `received_upto`。
- 后果：突破 `protocol.md:1024` 的 INV-5 与 `protocol.md:644` 的 2–64 范围，背压被对端单方面操纵。
- 建议修复（未实施）：把 `ack.credit` 夹到 2..=64，0 按 `protocol.md:655` 单独处理为暂停；校验块对齐。

### 9. 音频抖动缓冲无容量上限，due 计算可溢出 panic

- 现象：`src/audio.rs:68` 的 `packets: BTreeMap<u32, Entry>` 在 `src/audio.rs:233-234` 无条件插入，全模块无淘汰（`src/audio.rs:140` 只暴露 `len()`）。`src/audio.rs:242-245` 的 `due = due_base + pts_us.saturating_sub(first_pts)` 是普通 u64 加法，而 `src/data.rs:651-658` 的 `AudioHeader::decode` 直接读 u64、不设上限。
- 触发：对端持续发送不同 seq 的音频包（每包 ≤64 KiB）；或发送 `ts_us=u64::MAX`。
- 后果：内存无界；debug 下加法溢出 panic，release（`panic="abort"`）回绕到错误时序。
- 建议修复（未实施）：按 seq 窗口淘汰旧包并设条数上限；`due` 用 `saturating_add`，并校验 PTS 合理范围。

### 10. FEC 尾组保护实际无效、tail_len 不校验、hdr_len 过长吞载荷

- 现象：`protect_tail` 时发送端为不足一组的尾组生成校验片（`src/video_datagram.rs:1059-1066`，`frag_index=组序号`、`reserved=G`），但接收端 `src/video_datagram.rs:107` 要求 `frag_index < frag_count/group`（整除）：`frag_count=17, G=16` 时 `1 < 17/16=1` 为假，整帧报 `BadFecGroup`；`recover_fec` 的 `start+group<=len` 判据（`src/video_datagram.rs:298`）同样不接受尾组。规范自身矛盾：`protocol.md:459` 与 `protocol.md:473` 对尾组是否保护说法相反。
- 另：`set_tail`（`src/video_datagram.rs:1173-1189`）只校验 `tail_len∈1..=1080`，不与实际末片长度比对，恢复时 `src/video_datagram.rs:370-373` 直接 truncate；`protocol.md:483` 要求不一致整帧丢弃。`src/media.rs:203-212` 只拒 `expected > hdr_len`，`src/plane_message.rs:118-125` 又按 `hdr_len` 切载荷，声明 `hdr_len=255, rect_count=0` 时 36–254 字节被静默丢弃；`protocol.md:403` 要求 `hdr_len == 36 + 8*rect_count`。
- 后果：2.4.0 的尾组保护空耗带宽且令整帧被拒；畸形头可吞掉载荷前缀且不报错。
- 建议修复（未实施）：接收端对尾组放行「`frag_index == 组序号`」并与发送端共用同一判定；`set_tail` 与末片长度比对；`MediaHeader::decode` 要求 `hdr_len == expected`。

### 11. 时钟基线被单条时间戳永久污染，且从不重锚

- 现象：`src/timing.rs:75-97` 的 `observe` 仅在 `delta < baseline` 时下调基线，且无下限保护；向上漂移被限为 1 ms/s（`MAX_ADJUST_US_PER_SEC`，`src/timing.rs:88-92`）；`src/timing.rs:105-108` 的延迟 `clamp(0, u32::MAX)` 在基线被拉到极负后长期饱和。
- 触发：对端在 `InputBatch.ts_us` 中塞一条极大值（该字段无校验）。
- 后果：之后所有延迟读数与自适应决策失真，且没有重锚路径（`protocol.md:617` 要求「超出即重锚」）。
- 建议修复（未实施）：为 `delta` 设合理区间（例如 ±数秒），超限丢弃该样本而非更新基线；增加显式重锚。

## 轻（P4）

### 12. 公开 API 与文档漂移（含两处会教错用法的测试）

- `src/clipboard.rs:78-81` 的 `close_before` 保留 `>= seq` 的条目，与 `protocol.md:716`「只由 ClipDone/宿主超时释放、新 seq 不释放旧条目」冲突，`src/clipboard.rs:123-132` 的测试还固化了该语义；machine 目前未调用它，属悬空 API 陷阱。
- `FileWindowConfig`/`ClipWindowConfig` 字段全 `pub`（`src/transfer.rs:133-138`、`src/transfer.rs:863-869`，`src/lib.rs:146-149` 导出），绕过 `with_block` 后 `block_size=0`，触发 `src/transfer.rs:186` 的 `div_ceil` 除零 panic。
- 文档陈旧或矛盾：`README.md:7` 与 `docs/architecture/README.md:31` 仍写「XOR FEC」；`src/lib.rs:10` 把 `PROTO_VERSION=400` 标注为「(1.2.x line)」；`protocol.md:190` 的乐观握手与 §14（`protocol.md:1004-1006`）把 Auth 排在 Welcome 前的超时表冲突；`protocol.md:285` 与 `protocol.md:874`（及 `src/control.rs:576`）对 `permission_revision=0` 的规则相反。
- 通道号判据三处不一致：写端只拒 `ch0`（`src/channel.rs:136-156`），`read_frame` 接受 1..=255（`src/channel.rs:227-253`），`read_incoming` 只收 1..=7。

## 附：基线中的环境问题

`tests/compile_fail_check.rs:33` 把目标目录硬编码为仓库内的 `target/compile-fail`，并在 `tests/compile_fail_check.rs:66` 用 `CARGO_TARGET_DIR` 覆盖外层设置。仓库 `target/` 不可写时会以 `拒绝访问 (os error 5)` 失败，与编译期检查本身无关；评审时曾遇到一次，属环境问题。

## 总体评价

协议建模、边界检查与文档注释的密度明显高于同类 crate，主路径可读、回归测试成体系；但第 1–4 条属于发布阻断项：握手凭证泄露给未认证对端、FEC 对未受信输入的内存与 CPU 放大、RS 静默坏帧、恢复期权限门禁缺口。v2.6.0 目前不宜直接暴露给不可信对端。

## 相关页面

- [协议规范 2.6.0](protocol.md)
- [复盘：四轮评审与修复](../design/postmortem-2.6-review-rounds.md)
- [需求规格（从代码反推）](requirements.md)
- [漂移审计（历史快照）](drift-audit.md)
- [已知问题](../known-issues.md)
- [测试与验证](../development/testing.md)

## 修复状态（2026-12-02，2.6.1）

P1 与 P2 已在 `2.6.1` 修复；P3/P4 与附录项已在 `2.6.2` 修复。全量 12 条 + 附录项现已全部关闭。

| 编号 | 状态 | 落点 | 回归测试 |
|---|---|---|---|
| 1 | 已修 | `server_handshake` 改为**验签后才发 Welcome**（3 RTT）；`protocol.md` §3.1/附录 E、README、guide、architecture/README 同步 | `handshake::tests::bad_signature_rejected`（断言验签失败后不再有任何控制消息） |
| 2 | 已修 | 校验 `parity_index < RS_PARITY_SLOTS`；非 RS 校验片高字节必须为 0；新增 `MAX_PARITY_SHARDS_PER_FRAME`；`recover_fec` 只重算受影响的组 | `video_datagram::review_fix_tests::parity_index_from_the_wire_is_bounded`、`per_frame_parity_shards_are_capped` |
| 3 | 已修 | Cauchy 系数固定到 `RS_PARITY_SLOTS`（与实发片数无关）；校验片长度不符直接判不可用，不再补零 | `losing_a_higher_indexed_parity_shard_still_recovers_correctly`、`truncated_parity_shard_is_not_used_for_recovery` |
| 4 | 已修 | `apply` 在未见过快照时接受同 revision；`restore_resume` 复位；门禁移入 `handle` 主路径；新增 `permission_snapshot()` | `tests/review_fixes.rs::review_4_*`、`tests/permissions.rs` |
| 5 | 已修（改规范侧） | §13 的 10 个码类别改为与代码一致（`Retryable`），不改线上一字节；新增类别断言 | `spec_consistency::protocol_spec_error_classes_match_code` |
| 6 | 已修 | `MAX_FILE_TASKS = 64`；`FileCancel` 需 `FILE_WRITE`；`FileOffer` 入口校验窗口参数；`FileAccept.resume_offset ≤ size`；`FileMeta.size ≤ MAX_FILE_BYTES` | `tests/review_fixes.rs::review_6_*` |
| 7 | 已修 | 未绑 token 时 fail-closed；`now_ms == 0` 回退真实时钟；token 常量时间比较；`last_rejected` 可观测 | `tests/review_fixes.rs::review_7_*`、`machine::tests::channel_admission_and_session_events` |
| 10 | 已修 | 接收端按 `div_ceil` 接受尾组、恢复短尾组；`tail_len` 与实际末片长度比对；XOR 尾组路径不再跳过短尾组 | `short_tail_group_is_protected_and_recovered`、`tail_len_must_match_the_actual_last_fragment` |
| 8 | 已修（2.6.2） | `clamp_credit` 夹取 + 普通窗口块对齐校验 | `review_8_peer_credit_is_clamped_to_the_protocol_range` |
| 9 | 已修（2.6.2） | `MAX_JITTER_PACKETS` 上限 + `saturating_add` + `MAX_PTS_SKEW_US` | `review_9_audio_buffer_is_bounded_and_survives_absurd_pts` |
| 11 | 已修（2.6.2） | 离群样本不参与基线更新 + `reanchor()` | `review_11_clock_baseline_ignores_outliers_and_can_reanchor` |
| 12 | 已修（2.6.2） | `close_before` 语义对齐 §9.3、`effective_block` 防除零、通道号判据统一 | `review_12_*` |
| 附 | 已修（2.6.2） | `target_dir()` 支持环境变量覆盖与临时目录回退 | `compile_fail_check` |

> 第 5 条的取舍：改**规范**而不是改代码。理由是代码的 `Retryable` 判定符合 §13 自己的类别定义（瞬时错误可重试），
> 而改代码会在一个 patch 版本里静默改变线上的 `class` 字节与宿主重试行为。规范侧改动不产生任何运行时变化。

## 第二轮独立评审（2026-12-02，2.6.3 修复）

三路并行只读评审（媒体/FEC、握手/状态机/权限、传输/音频/时钟/规范一致性）在 2.6.2 上复核，
重点找「上一轮修复本身错或不完整」的地方。共 15 条，全部在 `2.6.3` 修复。

| 来源 | 问题 | 修法 |
|---|---|---|
| A1（P2） | 2.6.1 改了 `FEC_RS` 系数为固定 4 槽，但 §6.5.2 仍写「接收方按收到的片数推断 `m`」，跨实现会静默坏帧 | 规范钉死 `x_i = i`、`y_j = 4+j`、不得反推；并写清 2.6.0 与 2.6.1+ 的 `FEC_RS` 不互通 |
| A2（P2） | 规范写 `frag_index < frag_count / G`（整除），实现用 `ceil`；尾组校验片长度实现发 `tail_len`、规范说 1080 | 规范三处改 `ceil`；收发两端统一为满 1080 B（并兼容 2.6.2 的短形式） |
| A3（P3） | `MAX_PARITY_SHARDS_PER_FRAME = 64×4` 漏了小 `G`：`G=2` 时合法发送端有 512 片，第 257 片起被拒 | 每帧上限改为 `ceil(frag_count/G)×4`，硬上限 2048 |
| A4（P3） | `tail_len` 比对在写入状态**之后**，不符时帧卡在 pending 且 `missing=0`；`set_tail` 不做反向校验 | 比对前置 + 不符即丢帧；`set_tail` 对已到的末片做反向校验 |
| A5（P3） | 同组同槽位的 RS 与 XOR 撞键 → `DuplicateConflict` 整帧作废，与 §6.5.2「以 RS 为准」相反 | 键里带上类别，两种校验片并存 |
| A6（P4） | `hdr_len` 允许大于 `36+8*rect`（多余字节被当头部）；`PlaneMessage` 解不了 ch2 `FRAME_TAIL` | `hdr_len` 严格相等；`PlaneMessage` 增加 `FrameTail` |
| B1（P2） | `restore_resume` 对**主机**也复位权限 → 恢复后把所有受门禁消息拒成 `Error{3}` | 只对客户端复位；主机改用 `restore_permissions()` 装载上一会话视图 |
| B2（P2） | `revision` 不随新会话复位 → 恢复失败回退完整握手后，合法快照被判 stale，注入永久锁死且不报错 | 新增 `begin_new_session()`（权限 + 隐私复位），`ResumeResult.ok == false` 时调用 |
| B3（P2） | `now_ms == 0` 的时钟回退只在 token TTL 一处——第 21 条入站 `Ping` 直接 `Bye{8}`，幂等表永不回收 | 统一 `clock_ms()`，三处消费点全走它 |
| B4（P2） | `client_resume` 不校验 `permission_revision`，§4.3 的 `Bye{3}` 在自带恢复入口上不生效 | `client_resume` 拒绝 `permission_revision == 0` |
| B5（P4） | `FileDone.size` 无上限（同批只给 `FileMeta.size` 加了） | `FileDone.size` 同样封顶 |
| C1（P2） | `MAX_PTS_SKEW_US` 用「会话首包」作绝对基准 → 连续播放 5 分钟后排期冻结，抖动缓冲失效并丢包 | 锚点在样本健康时前移；测试改为比较首末分钟的排期延迟 |
| C2（P3） | `ClockBaseline` 的 `None` 分支对首样本无约束，首样本投毒后全被判离群且无自恢复 | 连续 8 条离群自动重锚 |
| C3（P4） | `effective_block` 只替换了部分调用点：`resume_at`/`on_ack` 仍可除零，1…63 KiB 的块大小会让块数与步进互相矛盾 | 所有除法走 `effective_block`；测试覆盖 0 与 4096 |
| C4（P4） | 2.6.2 新增的边界常量没有任何「代码 ↔ 规范」断言 | `spec_consistency::patch_bound_constants_match_spec` |

> **上一轮第 10 条的表述修正**：当时标「已修」只覆盖了尾组与 `tail_len`，`hdr_len` 与
> `PlaneMessage` 的解码盲区其实是 A6 才修完的——本轮一并关闭。

## 第三轮独立评审（2026-12-02，2.6.4 修复）

另开三路并行只读评审，对象是 `325d7eb..ec12282`（2.6.3 的修复本身）加它们直接相互作用的代码。
共 12 条，其中 **1 条 P1 是 2.6.3 引入的**。

| 组 | 严重度 | 问题 | 修法 |
|---|---|---|---|
| 音频 | **P1** | 锚点滑动的「健康」判据 `arrival.saturating_sub(pts)` 对**未来时间戳**恒为 0，一个包即可把播放头推到任意远；队列被抽空后 `pop` 跳队，之后合法包全被当重复丢掉 → 永久静音 | 删除锚点滑动；改为「`pts` 与自身到达时刻偏离 > `MAX_PTS_SKEW_US` 即入队前丢弃」，排期不夹上限；跳队加 `MAX_SEQ_JUMP`（256 包）上限 |
| 音频 | P2 | 滑动不重基最小二乘/EWMA，`clock_skew_ppm` 与 `target_ms` 每 5 分钟抖一次 | 估计器原点与播放锚点解耦（`est_pts_us`/`est_arr_us`） |
| 音频 | P4 | 10 分钟看守的断言依赖上述两个缺陷互相抵消 | 改为「首末分钟排期延迟相差 ≤20 ms + 不丢包」 |
| 时钟 | P3 | `OUTLIER_STREAK` 自恢复允许 8 条同向样本把基线搬到任意位置（并把「向上搬」变成新能力） | 只允许在引导期（`BOOTSTRAP_SAMPLES = 16`）内自恢复 |
| FEC | P3 | `set_tail` 补齐的帧永远交不出去（`missing=0`、不 NACK、占名额） | 补齐的帧进 `ready` 队列，宿主用 `take_ready()` 取 |
| FEC | P3 | 尾长不符丢弃时把 `tails` 声明一起删了 → 重传可绕过校验 | 保留声明 |
| FEC | P4 | 每帧校验片上限按「4 槽」算，但一组可同时有 4 个 RS + 1 个 XOR | 上限与硬上限都改为 `4+1` |
| 规范 | P4 | §6.5「按最长片对齐」与「校验片恒为 1080 B」自相矛盾；短形式容错没进规范 | 改为「缺位 0 补齐到 1080 B」并写明接收端的短形式兼容 |
| 恢复 | P2 | `client_resume` 只查 `permission_revision != 0`，主机 revision 回落时客户端仍「恢复成功」并静默锁死 | 新增 `client_resume_with_result()`，把 `ResumeResult` 交给唯一门禁 |
| 恢复 | P2 | 主机不调 `restore_permissions()` 即退回默认 owner（静默提权） | 新增 `restore_resume_with_permissions()`（必填参数形态）；剩余风险记在规范 |
| 恢复 | P3 | 杂散 `ResumeResult{ok:false}` 会清掉已建立的新会话 | 新增 `resuming` 标志（`begin_resume()`），只在该状态下复位 |
| 恢复 | P4 | `begin_new_session()` 的 docstring 让主机也调它，主机调完会拒掉一切 | 文档收窄为客户端专用 |

> 这一轮的 P1 说明一件事：**为修一个边界（`due` 不冻结）而引入「锚点滑动」，等于把对端可控的 `pts`
> 变成排期基准**。最终做法是把上限从「排期」移到「入队校验」，滑动的复杂度整个消失。

## 第四轮独立评审（2026-12-02，2.6.5 修复）

两路并行只读评审，对象只有 `ec12282..7081eee -- src/audio.rs`（2.6.4 的音频改动）。
两条独立评审各自复现了同一组问题：**2.6.4 换掉了 2.6.3 的 P1，却又引入两条新的静音通路**。

| 严重度 | 问题 | 修法 |
|---|---|---|
| **P1** | 时间戳校验写在锚点赋值**之后**：被拒的首包已经把 `first_pts_us`/`next_seq` 写死 → 之后合法包要么被判重复、要么 `skew` 恒 0（排期塌陷） | 校验前移到任何状态写入之前；被拒包不动 `last_arrival_us`/`first_*`/`next_seq` |
| **P1** | `MAX_SEQ_JUMP` 拒绝后**没有恢复路径**：2.57 s 以上的正常断流永久静音（2.6.3 能扛过去） | 拒绝只持续 `MAX_JUMP_WAIT_MS`（200 ms），过后强制接受并计 `seq_jump_forced` |
| **P2** | 校验用 `pts` 与 `arrival` 的**绝对**差 → 隐含要求两端同纪元；对端用媒体纪元时 100% 丢包 | 改成相对基准 `delta = pts - arrival`（开播前取最小），纪元无关 |
| P2 | 10 分钟看守测的是「pop − 采集」，2.6.2 的排期冻结反而让它变小，测不出回归 | 改测「pop − 该包到达」的缓冲停留时间 |
| P3 | 淘汰按 seq 最小，高 seq 洪泛时先赶走播放头附近的合法包 | 改按到达时间最旧淘汰 |
| P3 | seq 回绕时 `keys().next()` 选出错误候选、两处 `<` 比较在回绕后误判 | 候选按前向距离最小；`behind` 用 `wrapping_sub as i32 < 0` |
| P4 | AW-REQ-104 仍要求「音频锚点前移」（代码已删） | 退役该句并指向 AW-REQ-106 |

> 四轮下来的形态完全一致：**把对端可控的输入当成本地状态的可信基准**。2.6.4 的教训更具体——
> 「拒绝」本身如果不带恢复路径，就是一种新的拒绝服务；「校验」放在状态写入之后，就等于没校验。
