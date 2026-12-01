//! 必须编译失败：`#[non_exhaustive]` 之后穷尽 `match` 不再合法（E0004）。
//!
//! `tests/compile_fail_check.rs` 断言本文件编译失败且诊断里出现 E0004。

fn classify(class: aerlyn_wire::ErrorClass) -> u8 {
    match class {
        aerlyn_wire::ErrorClass::RetryableTransport => 0,
        aerlyn_wire::ErrorClass::Retryable => 1,
        aerlyn_wire::ErrorClass::NeedsUser => 2,
        aerlyn_wire::ErrorClass::Fatal => 3,
    }
}

fn main() {
    let _ = classify(aerlyn_wire::ErrorClass::Fatal);
}
