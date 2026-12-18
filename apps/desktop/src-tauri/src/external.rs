//! 外部链接白名单与系统默认浏览器打开。
//!
//! 安全红线：只允许静态前缀白名单内的 GitHub 仓库地址，前缀后只能是
//! 结尾、`/`、`?` 或 `#`；拒绝任意 `file://`、`javascript:`、相似域名与空白/控制字符。

use crate::update::REPO_URL;

/// 允许打开的外链前缀（关于弹窗、更新提示里的项目入口）。
pub const ALLOWED_EXTERNAL_URL_PREFIXES: &[&str] = &[REPO_URL];

pub fn validate_external_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("链接为空".to_string());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("链接包含空白或控制字符，已拒绝".to_string());
    }
    for prefix in ALLOWED_EXTERNAL_URL_PREFIXES {
        if let Some(rest) = url.strip_prefix(prefix) {
            if rest.is_empty()
                || rest.starts_with('/')
                || rest.starts_with('?')
                || rest.starts_with('#')
            {
                return Ok(());
            }
        }
    }
    Err("链接不在允许打开的白名单内".to_string())
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    validate_external_url(&url)?;
    #[cfg(windows)]
    {
        crate::update::shell_execute_public("open", &url, None, 1)
    }
    #[cfg(not(windows))]
    {
        Err("仅支持 Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_repo_urls() {
        assert!(validate_external_url("https://github.com/ws1993/FastDelete").is_ok());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete/").is_ok());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete/issues").is_ok());
        assert!(
            validate_external_url("https://github.com/ws1993/FastDelete/releases/latest").is_ok()
        );
        assert!(validate_external_url("https://github.com/ws1993/FastDelete?tab=readme").is_ok());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete#readme").is_ok());
    }

    #[test]
    fn rejects_similar_prefix_and_dangerous_schemes() {
        assert!(validate_external_url("https://github.com/ws1993/FastDelete-evil/x").is_err());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete.evil.com").is_err());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete@evil.com").is_err());
        assert!(validate_external_url("https://github.com/OTHER/repo").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete/a b").is_err());
        assert!(validate_external_url("https://github.com/ws1993/FastDelete\n/x").is_err());
        assert!(validate_external_url("").is_err());
    }
}
