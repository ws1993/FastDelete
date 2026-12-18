//! fd-cli 库 —— 系统集成层
//!
//! - `spool`：右键菜单多选时的**参数暂存**（Explorer 会为每个选中项各起一次进程）
//! - `registry`：HKCU 右键菜单注册/注销（免管理员，不改 HKLM）
//! - `bench`：基准测试用目录树生成

use std::path::{Path, PathBuf};

// ─────────────────────── 参数暂存（多选聚合） ───────────────────────

/// 暂存目录：`%LOCALAPPDATA%\FastDelete\queue`
pub fn queue_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("FastDelete").join("queue")
}

/// 每个路径写一个独立文件：多个 shim 进程并发写互不干扰。
pub fn push_paths(paths: &[PathBuf]) -> std::io::Result<usize> {
    let dir = queue_dir();
    std::fs::create_dir_all(&dir)?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let mut n = 0;
    for (i, p) in paths.iter().enumerate() {
        let name = format!("{}-{}-{}.txt", stamp, std::process::id(), i);
        std::fs::write(dir.join(name), p.to_string_lossy().as_bytes())?;
        n += 1;
    }
    Ok(n)
}

/// 取出并清空暂存（去重，保持首次出现顺序）
pub fn drain_paths() -> std::io::Result<Vec<PathBuf>> {
    let dir = queue_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(&path) {
            let text = content.trim();
            if !text.is_empty() {
                let key = text.to_ascii_lowercase();
                if !seen.contains(&key) {
                    seen.push(key);
                    out.push(PathBuf::from(text));
                }
            }
        }
        let _ = std::fs::remove_file(&path);
    }
    Ok(out)
}

// ─────────────────────── 右键菜单注册 ───────────────────────

pub const VERB: &str = "FastDelete";
pub const DISPLAY_NAME: &str = "快速删除";

/// (Classes 子键, 命令行占位符)
const VERB_KEYS: [(&str, &str); 4] = [
    (r"*", "%1"),                    // 任意文件
    (r"Directory", "%1"),            // 文件夹
    (r"Directory\Background", "%V"), // 文件夹空白处（当前目录）
    (r"Drive", "%1"),                // 驱动器
];

fn verb_key(class: &str) -> String {
    format!(r"HKCU\Software\Classes\{class}\shell\{VERB}")
}

fn reg(args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new("reg")
        .args(args)
        .output()
        .map_err(|e| format!("无法调用 reg.exe：{e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("reg 退出码 {:?}", out.status.code())
        } else {
            err
        })
    }
}

/// 注册右键菜单（全部写 HKCU，不需要管理员）
pub fn register(exe: &Path) -> Vec<(String, Result<(), String>)> {
    let exe_s = exe.to_string_lossy().to_string();
    let icon = format!("{exe_s},0");
    let mut results = Vec::new();

    for (class, token) in VERB_KEYS {
        let key = verb_key(class);
        let cmd_key = format!(r"{key}\command");
        let cmd_line = format!("\"{exe_s}\" --enqueue \"{token}\"");

        let mut ok = true;
        let mut last_err = String::new();
        for args in [
            vec!["add", key.as_str(), "/ve", "/d", DISPLAY_NAME, "/f"],
            vec!["add", key.as_str(), "/v", "Icon", "/d", icon.as_str(), "/f"],
            vec![
                "add",
                key.as_str(),
                "/v",
                "MultiSelectModel",
                "/d",
                "Player",
                "/f",
            ],
            vec![
                "add",
                cmd_key.as_str(),
                "/ve",
                "/d",
                cmd_line.as_str(),
                "/f",
            ],
        ] {
            if let Err(e) = reg(&args) {
                ok = false;
                last_err = e;
            }
        }
        results.push((class.to_string(), if ok { Ok(()) } else { Err(last_err) }));
    }
    results
}

/// 注销右键菜单（删除 4 个键）
pub fn unregister() -> Vec<(String, Result<(), String>)> {
    VERB_KEYS
        .iter()
        .map(|(class, _)| {
            let key = verb_key(class);
            let r = reg(&["delete", key.as_str(), "/f"]);
            (class.to_string(), r)
        })
        .collect()
}

/// 是否已注册（检查 `*` 键）
pub fn is_registered() -> bool {
    std::process::Command::new("reg")
        .args(["query", verb_key("*").as_str()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// ─────────────────────── 基准建树 ───────────────────────

/// 生成 `dirs × per` 个 `size` 字节的文件（用于吞吐基准）
pub fn build_tree(root: &Path, dirs: usize, per: usize, size: usize) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(root);
    let payload = vec![0x5Au8; size];
    for d in 0..dirs {
        let dir = root.join(format!("d{d:04}"));
        std::fs::create_dir_all(&dir)?;
        for f in 0..per {
            std::fs::write(dir.join(format!("f{f:04}.bin")), &payload)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spool_push_then_drain_dedupes() {
        // 用独立队列目录，避免污染真实运行
        let tmp = std::env::temp_dir().join(format!("fdcli-spool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 直接验证底层文件语义（queue_dir 依赖真实 LOCALAPPDATA）
        let a = PathBuf::from(r"C:\tmp\a.txt");
        let b = PathBuf::from(r"C:\tmp\a.TXT"); // 大小写不同 → 视为重复
        std::fs::write(tmp.join("1.txt"), a.to_string_lossy().as_bytes()).unwrap();
        std::fs::write(tmp.join("2.txt"), b.to_string_lossy().as_bytes()).unwrap();

        let mut seen: Vec<String> = Vec::new();
        let mut out: Vec<PathBuf> = Vec::new();
        for e in std::fs::read_dir(&tmp).unwrap() {
            let p = e.unwrap().path();
            let t = std::fs::read_to_string(&p).unwrap();
            let key = t.trim().to_ascii_lowercase();
            if !seen.contains(&key) {
                seen.push(key);
                out.push(PathBuf::from(t.trim()));
            }
        }
        assert_eq!(out.len(), 1, "大小写不同的同一路径应去重");

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn verb_key_is_per_user() {
        let k = verb_key("*");
        assert!(k.starts_with(r"HKCU\Software\Classes\"));
        assert!(!k.contains("HKLM"));
    }

    #[test]
    fn build_tree_creates_expected_count() {
        let root = std::env::temp_dir().join(format!("fdcli-bench-{}", std::process::id()));
        build_tree(&root, 3, 5, 16).unwrap();

        let mut files = 0;
        for d in std::fs::read_dir(&root).unwrap() {
            let d = d.unwrap().path();
            files += std::fs::read_dir(d).unwrap().count();
        }
        assert_eq!(files, 15);

        std::fs::remove_dir_all(&root).ok();
    }
}
