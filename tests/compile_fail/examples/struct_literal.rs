//! 必须编译失败：`#[non_exhaustive]` 之后结构体字面量不再合法（E0639）。
//!
//! `tests/compile_fail_check.rs` 断言本文件编译失败且诊断里出现 E0639。

fn main() {
    let offer = aerlyn_wire::FileOffer {
        task_id: 1,
        dir: "D:/recv".to_owned(),
        name: "a.bin".to_owned(),
        size: 10,
        sha256: Vec::new(),
        block_size: 1 << 20,
        credit: aerlyn_wire::DEFAULT_FILE_CREDIT,
        block_sha_root: Vec::new(),
        mtime_ms: 0,
        conflict: 1,
        compress: false,
        resume: false,
        extensions: Vec::new(),
    };
    let _ = offer.task_id;
}
