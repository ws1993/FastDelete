//! 保护目标拦截：在进入确认流程之前就把危险目标挡掉。
//!
//! 规则见 docs/技术方案-快速文件删除工具.md §4 末尾「兜底目标拦截」与 §10 风险清单。

use std::path::{Component, Path};

/// 命中保护规则时返回拦截理由；否则返回 None。
pub fn check_target(raw: &Path) -> Option<String> {
    let s = raw.to_string_lossy();
    if s.trim().is_empty() {
        return Some("路径为空".into());
    }

    // 必须是绝对路径（含 UNC 与盘符）
    if !raw.is_absolute() {
        return Some("拒绝相对路径，请给出完整路径".into());
    }

    // 盘符根 / UNC 共享根
    if is_root(raw) {
        return Some("拒绝删除驱动器根目录".into());
    }

    let norm = normalize(raw);

    // 逐级比对系统关键目录（含自身，不含其子目录）
    for (env, label) in [
        ("USERPROFILE", "用户主目录"),
        ("SystemRoot", "系统目录"),
        ("windir", "系统目录"),
        ("ProgramFiles", "程序目录"),
        ("ProgramFiles(x86)", "程序目录"),
        ("ProgramData", "系统数据目录"),
    ] {
        if let Ok(v) = std::env::var(env) {
            if !v.is_empty() && norm == normalize(Path::new(&v)) {
                return Some(format!("拒绝删除{label}本身：{v}"));
            }
        }
    }

    // 危险目录：只拦「目录自身」，不拦其下子项（子项由用户显式指定，属自主决定）
    let lower = norm.to_ascii_lowercase();
    for bad in [
        "\\$recycle.bin",
        "\\system volume information",
        "\\windows\\system32",
        "\\windows\\syswow64",
        "\\windows\\winsxs",
        "\\windows\\servicing",
    ] {
        if lower.ends_with(bad) {
            return Some(format!("拒绝删除系统保护目录：{bad}"));
        }
    }

    None
}

fn is_root(p: &Path) -> bool {
    let mut normal = 0;
    for c in p.components() {
        match c {
            Component::Normal(_) => normal += 1,
            Component::ParentDir => return false,
            _ => {}
        }
    }
    normal == 0
}

/// 归一化：小写、统一分隔符、去尾随分隔符（保留根）
pub fn normalize(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('/', "\\");
    let lower = s.to_ascii_lowercase();
    let mut out = lower.as_str();
    // 去 `\\?\` / `\\?\UNC\` 便于比较
    if let Some(rest) = out.strip_prefix(r"\\?\unc\") {
        s = format!(r"\\{rest}");
        out = s.as_str();
    } else if let Some(rest) = out.strip_prefix(r"\\?\") {
        s = rest.to_string();
        out = s.as_str();
    }
    let trimmed = out.trim_end_matches('\\');
    if trimmed.is_empty() || trimmed.ends_with(':') {
        out.to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn blocks_drive_roots() {
        assert!(check_target(Path::new(r"C:\")).is_some());
        assert!(check_target(Path::new(r"D:\")).is_some());
    }

    #[test]
    fn blocks_empty_and_relative() {
        assert!(check_target(Path::new("")).is_some());
        assert!(check_target(Path::new(r"some\relative\path")).is_some());
    }

    #[test]
    fn blocks_recycle_bin_paths() {
        assert!(check_target(Path::new(r"C:\$Recycle.Bin")).is_some());
        assert!(check_target(Path::new(r"D:\data\$RECYCLE.BIN")).is_some());
    }

    #[test]
    fn blocks_system_volume_information() {
        assert!(check_target(Path::new(r"C:\System Volume Information")).is_some());
    }

    #[test]
    fn blocks_user_profile_root() {
        let profile = PathBuf::from(std::env::var("USERPROFILE").unwrap());
        assert!(check_target(&profile).is_some());
    }

    #[test]
    fn allows_normal_paths() {
        assert!(check_target(Path::new(r"C:\Users\Public\Downloads\tmpdir")).is_none());
        assert!(check_target(Path::new(r"D:\projects\old\build")).is_none());
    }

    #[test]
    fn allows_children_of_protected_dirs() {
        // 用户主目录下的子目录可以删
        let profile = std::env::var("USERPROFILE").unwrap();
        let child = PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join("Temp")
            .join("x");
        assert!(check_target(&child).is_none());
    }

    #[test]
    fn normalize_strips_long_prefix_and_case() {
        assert_eq!(normalize(Path::new(r"\\?\C:\Windows")), r"c:\windows");
        assert_eq!(normalize(Path::new(r"C:\Windows\")), r"c:\windows");
        assert_eq!(
            normalize(Path::new(r"\\?\UNC\server\share")),
            r"\\server\share"
        );
    }
}
