# 1.x → 2.0.0 迁移指南（Rust API）

2.0.0 **只改 Rust API 的形状，不改线格式**：`proto_version` 仍是 `400`，ALPN 仍是
`aerlyn/4` / `aerlyn/4-tcp`，消息 ID、字段号、36 B 媒体头与 20 B DATAGRAM 头逐字节不变。
与 1.2.3 的对端可以继续互通。

## 谁需要读

任何在仓库外**构造**或**穷尽匹配**下列 Aerlyn Wire 类型的下游代码。只读写 JSON、
只做 `serde` 反序列化、或用 `Default` 后改个别字段的代码通常不需要改动。

## 为什么会编译失败

`#[non_exhaustive]` 只禁止仓库外的两种写法：结构体字面量（含 `..Default::default()`
的函数式更新）与不带 `..` 的结构体模式；枚举则要求 `match` 带通配分支。这样后续版本
新增字段或变体时，下游不再被迫跟着改。

| 症状 | 错误码 | 迁移写法 |
|---|---|---|
| 结构体字面量 `T { a, b, c }` | `E0639` | `T::default()` 后逐字段赋值，或用 `T::new(..)` |
| 结构体字面量带 `..T::default()` | `E0639` | 同上（函数式更新同样被禁止） |
| 结构体模式缺字段 `let T { a } = ..` | `E0027` / `E0638` | 补 `..`：`let T { a, .. } = ..`，或列出全部字段 |
| 穷尽 `match` 枚举 | `E0004` | 末尾加 `_ => ..` 分支 |

`tests/compile_fail/` 是这三类失败的活文档，`tests/api_evolution.rs` 是对应的正确写法。

## 迁移示例

构造一条控制消息（1.x 用了结构体字面量）：

```rust
// 1.x
let msg = ControlMessage::FileOffer(FileOffer {
    task_id: 1,
    dir: "D:/recv".into(),
    name: "a.bin".into(),
    size: 10,
    ..Default::default()   // 1.x 里 FileOffer 还没有 Default
});

// 2.0.0
let msg = ControlMessage::FileOffer(FileOffer::new(1, "D:/recv", "a.bin", 10));
```

需要改非缺省字段时：

```rust
// 2.0.0
let mut config = VideoConfig::default();
config.req_id = 7;
config.max_fps = 30;
config.max_kbps = 4_000;
let msg = ControlMessage::VideoConfig(config);
```

匹配 `ErrorCode` 时不要穷尽——它「只增不改」：

```rust
// 1.x 可能这样写（2.0.0 起编译失败）
// match code { ErrorCode::Unauthorized => .., ErrorCode::Busy => .. }

// 2.0.0
let guard = match ErrorCode::from_code(raw_code) {
    Some(ErrorCode::Unauthorized | ErrorCode::PolicyDenied) => "needs-user",
    Some(other) => match other.class() {
        ErrorClass::RetryableTransport => "retry-transport",
        ErrorClass::Retryable => "retry",
        ErrorClass::NeedsUser => "needs-user",
        _ => "other",
    },
    None => "unknown-code",
};
```

## 受影响的类型（A 清单）

新增字段或变体会落在这些类型上，因此它们全部 `#[non_exhaustive]`：

| 类别 | 类型 |
|---|---|
| 控制消息 | `ControlMessage` |
| 握手与会话 | `Hello`、`Welcome`、`ResumeResult`、`ClientConfig`、`ServerConfig` |
| 错误 | `ErrorInfo`、`ErrorCode`、`ErrorClass` |
| 视频 | `VideoConfig`、`VideoReady`、`VideoAdjusted`、`CodecConfig` |
| 文件 | `FileOffer`、`FileAccept`、`FileGet`、`FileList`、`FileCancel`、`FileMkdir`、`FileDelete`、`FileRename` |
| 剪贴板 | `ClipOffer`、`ClipAccept`、`ClipData`、`ClipAck` |
| 显示与输入 | `DisplayInfo`、`DisplayList`、`DisplayChanged`、`InputConfig`、`InputState`、`InputStatus`、`SendCad` |
| 预览与隐私 | `PreviewSubscription`、`PrivacyState` |
| 心跳与统计 | `Ping`、`Pong`、`HostStats` |

不在清单里的类型保持原样，**尤其 `Codec`**：它的 6 个 id 是 wire 契约，加
`#[non_exhaustive]` 反而会让下游误以为可以自行扩展。

## 哪些地方没有变

- 线格式：全部消息 ID、字段号、固定头长度、错误码数值；`tests/golden_bytes.rs` 逐字节锁定。
- `Default` 与 `serde` 缺省一致：省略字段解析出来的值与 `T::default()` 相同（`tests/api_evolution.rs` 断言）。
- `ErrorCode` 的数值与 `class()` 映射；`52` 仍是保留空洞。

## 怎么验证迁移是否完整

```bash
cargo test --offline --test api_evolution       # A 清单每个类型的外部构造写法
cargo test --offline --test compile_fail_check  # non_exhaustive 仍然生效
cargo test --offline --test golden_bytes        # wire 面零变化
cargo clippy --offline --all-targets --all-features -- -D warnings
```
