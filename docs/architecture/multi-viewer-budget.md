# 多 viewer 预算基准（2.3.0）

本页记录 `src/viewer.rs` 的分配算术在两个场景下的实测数字，以及**这些数字的边界**。

## 测什么、不测什么

| 项目 | 是否本仓库测量 | 说明 |
|---|---|---|
| 分配算术的耗时（p95） | 是 | `tests/media_policy.rs` 每个场景 2 000 次分配的 p95 |
| 每个 viewer 的码率份额 | 是 | 同一组算式的输出 |
| active/后台帧率 | 是（折算） | 预算折算出的帧率上限：满足需求取 `demand_fps`，否则按份额比例折算，0 份额即 `fps = 0` |
| 编码器 CPU | 否 | 属宿主仓库（见 [分层与传输边界](layering.md)） |
| 端到端 p95 延迟 | 否 | 同上；本仓库只定义协议与时序算法 |

把编码 CPU 与端到端延迟搬到本仓库测，会得到一个只能证明编译器速度的数字。

## 场景与结果

环境：Windows x64、`cargo test --release` 等价配置（`[profile.dev] opt-level = 1`）、单线程。

| 场景 | viewer 配置 | 总预算 | 结果 |
|---|---|---|---|
| 按需求打满 | 2 个展开窗（4 000 kbps / 60 fps）+ 2 个缩略图（2 000 kbps / 30 fps） | 20 000 kbps | 全满足：12 000 kbps 分出去、8 000 kbps 归 unused；active 60 fps、后台 30 fps |
| 按预算让出 | 同上 | 2 000 kbps | 保底各 300 kbps，余量 800 kbps 按 4:4:1:1 注水：展开窗各 620、缩略图各 380；active/后台均未饿死，`fps` 仍取需求值但码率受压 |

分配算术耗时：两个场景的 p95 均 **< 1 µs**（实测 0.4 µs 量级），远低于 200 µs 的测试上限。

## 复现

```bash
cargo test --offline --test media_policy -- --nocapture
```

输出形如：

```text
scenario=demand viewers=4 active_fps=60 background_fps=30 allocated_kbps=12000 unused_kbps=8000 alloc_p95_us=0.40
scenario=yield viewers=4 expanded_kbps=1240 thumbnail_kbps=760 alloc_p95_us=0.40
```

## 门禁

`tests/media_policy.rs` 除了打印数字，还断言：

- 两场景的分配总额不超过总预算，unused 与 allocated 之和等于总预算；
- 「按预算让出」时余量严格按 4:4:1:1 分配（保底等额，权重只管余量）；
- 任何可见 viewer 都拿不到 0 份额（无饿死）；
- 不可见 viewer 的份额与帧率为 0，且不影响其他 viewer；
- 纯重分配不请求全体关键帧。

## 相关页面

- [协议规范 §2.6 多 viewer 预算](protocol.md)
- [需求规格](requirements.md)（AW-REQ-075 / AW-REQ-076）
- [分层与传输边界](layering.md)
