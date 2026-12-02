//! 2.2.0 文件浏览的目录边界校验（路径规范化的**下限**）。
//!
//! 归一化、符号链接策略、大小写与驱动器映射仍由宿主定义（路线图 §6），
//! 但宿主不能拿「我自己会校验」当理由跳过这一层：协议层必须拒绝那些
//! 无论宿主怎么实现都不安全的路径——空串、NUL、以及任何 `..` 组件。
//!
//! 校验是**拒绝式**的：不做字符串改写，也不替宿主解码百分号或反斜杠转义。

/// 路径校验失败的原因；宿主要把它们映射成 `33 PathInvalid`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    Empty,
    Nul,
    ParentComponent,
    TooLong,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PathError {}

/// 路径长度上限（字节）。超出时宿主应改用 `FileGet`/`FileList` 分段请求。
pub const MAX_PATH_BYTES: usize = 4_096;

fn check(value: &str, allow_empty: bool) -> Result<(), PathError> {
    if value.is_empty() {
        return if allow_empty {
            Ok(())
        } else {
            Err(PathError::Empty)
        };
    }
    if value.len() > MAX_PATH_BYTES {
        return Err(PathError::TooLong);
    }
    if value.bytes().any(|b| b == 0) {
        return Err(PathError::Nul);
    }
    // 同时把 `/` 与 `\` 当分隔符：两端可能来自不同 OS，未规范化前都要检查。
    for part in value.split(['/', '\\']) {
        if part == ".." {
            return Err(PathError::ParentComponent);
        }
    }
    Ok(())
}

/// 目录必须非空且不含 `..`/NUL。
pub fn validate_dir(dir: &str) -> Result<(), PathError> {
    check(dir, false)
}

/// 目录 + 单级文件名（`FileDelete`/`FileRename` 的 `name`/`from`/`to`）。
///
/// 文件名必须是**单级**名字：不允许包含分隔符，否则等价于越出目录。
pub fn validate_name(name: &str) -> Result<(), PathError> {
    check(name, false)?;
    if name.contains(['/', '\\']) {
        return Err(PathError::ParentComponent);
    }
    Ok(())
}

/// `dir` + `name` 的组合校验。
pub fn validate_entry(dir: &str, name: &str) -> Result<(), PathError> {
    validate_dir(dir)?;
    validate_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_dirs_are_fine_but_parent_components_are_not() {
        assert_eq!(validate_dir("D:/recv"), Ok(()));
        assert_eq!(validate_dir("/home/user/inbox"), Ok(()));
        assert_eq!(
            validate_dir("D:/recv/../secret"),
            Err(PathError::ParentComponent)
        );
        assert_eq!(validate_dir(".."), Err(PathError::ParentComponent));
        assert_eq!(
            validate_dir("D:\\recv\\.."),
            Err(PathError::ParentComponent)
        );
    }

    #[test]
    fn empty_and_nul_are_rejected() {
        assert_eq!(validate_dir(""), Err(PathError::Empty));
        assert_eq!(validate_dir("D:/re\0cv"), Err(PathError::Nul));
        assert_eq!(validate_name(""), Err(PathError::Empty));
    }

    #[test]
    fn names_must_be_single_level() {
        assert_eq!(validate_entry("D:/recv", "a.bin"), Ok(()));
        assert_eq!(validate_name("sub/a.bin"), Err(PathError::ParentComponent));
        assert_eq!(validate_name("sub\\a.bin"), Err(PathError::ParentComponent));
        assert_eq!(
            validate_entry("D:/recv", ".."),
            Err(PathError::ParentComponent)
        );
    }

    #[test]
    fn absurdly_long_paths_are_rejected() {
        let long = "a".repeat(MAX_PATH_BYTES + 1);
        assert_eq!(validate_dir(&long), Err(PathError::TooLong));
    }
}
