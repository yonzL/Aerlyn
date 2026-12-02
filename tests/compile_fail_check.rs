//! 手写 compile-fail harness（不引入 `trybuild`，保持全仓库 `--offline`）。
//!
//! 2.0.0 给公开类型加了 `#[non_exhaustive]`。这件事只能从**仓库外**观察到，
//! 所以样例放在独立 crate `tests/compile_fail/`，由本测试用 `cargo check`
//! 编译并断言失败原因：
//!
//! | 样例 | 期望诊断 | 含义 |
//! |---|---|---|
//! | `exhaustive_match` | `E0004` | 穷尽 `match` 不再编译 |
//! | `struct_literal` | `E0639` | 结构体字面量不再允许 |
//! | `struct_pattern` | `E0027` | 结构体模式必须写全字段或带 `..` |
//!
//! 样例目录是独立 workspace（自带 `[workspace]` 表），不会污染主 workspace 的
//! 成员列表；`CARGO_TARGET_DIR` 指到 `target/compile-fail`，与主构建的锁分离。

use std::path::PathBuf;
use std::process::Command;

const SAMPLES: &[(&str, &str)] = &[
    ("exhaustive_match", "E0004"),
    ("struct_literal", "E0639"),
    ("struct_pattern", "E0027"),
];

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/compile_fail/Cargo.toml")
}

fn target_dir() -> PathBuf {
    // 允许外部覆盖；否则用仓库内目录，但仓库不可写时回退到系统临时目录，
    // 否则一道与「编译期检查」无关的环境问题会让整个 harness 变红（评审附）。
    if let Some(dir) = std::env::var_os("AERLYN_COMPILE_FAIL_TARGET_DIR") {
        return PathBuf::from(dir);
    }
    let in_repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/compile-fail");
    if std::fs::create_dir_all(&in_repo).is_ok() && is_writable(&in_repo) {
        return in_repo;
    }
    std::env::temp_dir().join("aerlyn-compile-fail")
}

fn is_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(".write-probe");
    let ok = std::fs::write(&probe, b"1").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[test]
fn non_exhaustive_rejects_downstream_exhaustive_code() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let manifest = manifest();
    assert!(
        manifest.is_file(),
        "compile-fail 样例缺少 manifest：{}",
        manifest.display()
    );

    for (sample, expected) in SAMPLES {
        let output = Command::new(&cargo)
            .args([
                "check",
                "--offline",
                "--quiet",
                "--manifest-path",
                manifest.to_str().expect("manifest path must be UTF-8"),
                "--example",
                sample,
            ])
            .env("CARGO_TARGET_DIR", target_dir())
            .env("CARGO_TERM_COLOR", "never")
            .output()
            .unwrap_or_else(|e| panic!("无法运行 cargo check（{sample}）：{e}"));

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "样例 {sample} 竟然编译通过了；`#[non_exhaustive]` 可能被移除。stdout:\n{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(
            stderr.contains(&format!("error[{expected}]")),
            "样例 {sample} 的失败原因不是 {expected}；实际诊断：\n{stderr}"
        );
    }
}
