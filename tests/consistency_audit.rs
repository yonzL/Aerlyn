//! 2.6.0 一致性审计：文档链接、模块文件、需求 ID 唯一性与里程碑表完整性。
//!
//! 这些检查是「冻结清单」里能自动化的那一半：它们不判断证据是否充分，只保证
//! 文档指向的文件真的存在、`lib.rs` 里的模块都有实现文件、需求 ID 不重复、
//! 2.x 里程碑表没有被悄悄删行或改成非绿状态。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// 行内链接 `[text](target)` 的目标；图片 `![]()` 同样适用。
fn link_targets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b']' && bytes[index + 1] == b'(' {
            let start = index + 2;
            if let Some(end_rel) = text[start..].find(')') {
                let target = &text[start..start + end_rel];
                out.push(target.trim().to_owned());
                index = start + end_rel;
                continue;
            }
        }
        index += 1;
    }
    out
}

#[test]
fn every_relative_markdown_link_resolves() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_markdown(&root.join("docs"), &mut files);
    files.push(root.join("README.md"));
    assert!(files.len() > 20, "应该找到 docs 下的全部页面");

    let mut broken = Vec::new();
    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for target in link_targets(&text) {
            if target.is_empty()
                || target.starts_with('#')
                || target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("mailto:")
            {
                continue;
            }
            let path_part = target.split('#').next().unwrap_or("");
            if path_part.is_empty() {
                continue;
            }
            let resolved = file.parent().unwrap_or(&root).join(path_part);
            if !resolved.exists() {
                broken.push(format!(
                    "{} -> {}",
                    file.strip_prefix(&root).unwrap_or(file).display(),
                    target
                ));
            }
        }
    }
    assert!(broken.is_empty(), "存在失效链接：\n{}", broken.join("\n"));
}

#[test]
fn every_declared_module_has_a_source_file() {
    let root = repo_root();
    let lib = fs::read_to_string(root.join("src/lib.rs")).expect("src/lib.rs");
    let mut modules = Vec::new();
    for line in lib.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("pub mod ") {
            if let Some(name) = rest.strip_suffix(';') {
                modules.push(name.trim().to_owned());
            }
        }
    }
    assert!(modules.len() > 25, "lib.rs 应声明全部协议模块");
    for name in modules {
        let path = root.join("src").join(format!("{name}.rs"));
        assert!(path.is_file(), "lib.rs 声明了 `{name}` 但没有 {path:?}");
    }
}

#[test]
fn requirement_ids_are_unique_and_numbered() {
    let root = repo_root();
    let doc = fs::read_to_string(root.join("docs/architecture/requirements.md"))
        .expect("requirements.md");
    let mut seen = BTreeSet::new();
    let mut count = 0;
    for token in doc.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if let Some(number) = token.strip_prefix("AW-REQ-") {
            let number: u32 = number
                .parse()
                .unwrap_or_else(|_| panic!("非法需求 ID {token}"));
            assert!(seen.insert(number), "需求 ID 重复：{token}");
            count += 1;
        }
    }
    assert!(
        count >= 70,
        "需求规格至少应覆盖 2.0 起的新条款，实际 {count}"
    );
}

#[test]
fn milestone_matrix_is_complete_and_green() {
    let root = repo_root();
    let doc = fs::read_to_string(root.join("docs/architecture/2.0-acceptance.md"))
        .expect("2.0-acceptance.md");
    let mut rows = Vec::new();
    for line in doc.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 8 {
            continue;
        }
        if !cells[1].starts_with('M') || cells[1] == "M#" {
            continue;
        }
        rows.push((cells[1].to_owned(), cells[6].to_owned()));
    }
    assert_eq!(rows.len(), 7, "2.x 里程碑表应有 M1–M7 共 7 行");
    for (index, (id, status)) in rows.iter().enumerate() {
        assert_eq!(*id, format!("M{}", index + 1), "里程碑行顺序或编号断了");
        assert_eq!(status, "绿", "{id} 状态不是绿；先改代码/证据再改表");
    }
    // 汇总与矩阵必须一致。
    let green = rows.iter().filter(|(_, s)| s == "绿").count();
    assert!(
        doc.contains(&format!("| 绿 | {green} |")),
        "汇总的绿计数必须等于矩阵里的绿行数"
    );
}

#[test]
fn freeze_checklist_exists_and_covers_the_release_steps() {
    let root = repo_root();
    let doc = fs::read_to_string(root.join("docs/development/freeze-checklist.md"))
        .expect("freeze-checklist.md");
    for needle in [
        "cargo test --workspace --all-targets --all-features --offline",
        "cargo clippy",
        "cargo fmt --check",
        "cargo doc --no-deps",
        "不进 wire",
        "需求 ID",
        "tag",
    ] {
        assert!(doc.contains(needle), "冻结清单缺少「{needle}」这一项");
    }
}
