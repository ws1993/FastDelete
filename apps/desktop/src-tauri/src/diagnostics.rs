//! 诊断信息：给「关于」弹窗的「一键复制诊断信息」提供脱敏后的系统事实。
//!
//! 只包含版本号、系统版本、WebView2 版本与开关状态，绝不包含用户名、
//! 文件路径或任何凭据。

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfoDto {
    pub app_version: String,
    pub os_version: String,
    pub arch: String,
    pub webview2_version: String,
    pub context_menu_enabled: bool,
}

/// 从 `reg query` 输出中取命名值（`    pv    REG_SZ    123.0.0.0`）。
pub fn parse_reg_value(output: &str, value_name: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        let rest = match trimmed.strip_prefix(value_name) {
            // 值名后必须是空白，避免 `pv` 误命中 `pvx`
            Some(r) if r.starts_with(char::is_whitespace) => r.trim_start(),
            _ => continue,
        };
        if let Some(idx) = rest.find("REG_SZ") {
            let value = rest[idx + "REG_SZ".len()..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn reg_query(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("reg")
        .args(["query", args[0], "/v", args[1]])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    parse_reg_value(&text, args[1])
}

pub fn os_version() -> String {
    let product = reg_query(&[
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "ProductName",
    ]);
    let build = reg_query(&[
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuild",
    ]);
    match (product, build) {
        (Some(p), Some(b)) => format!("{p} (Build {b})"),
        (Some(p), None) => p,
        _ => format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
    }
}

pub fn webview2_version() -> String {
    reg_query(&[
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        "pv",
    ])
    .or_else(|| {
        reg_query(&[
            r"HKCU\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
            "pv",
        ])
    })
    .unwrap_or_else(|| "未知（系统自带或未安装）".to_string())
}

pub fn collect() -> SystemInfoDto {
    SystemInfoDto {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os_version: os_version(),
        arch: std::env::consts::ARCH.to_string(),
        webview2_version: webview2_version(),
        context_menu_enabled: fd_cli::is_registered(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reg_value_extracts_named_value() {
        let sample =
            "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\...\r\n    pv    REG_SZ    131.0.2903.86\r\n";
        assert_eq!(
            parse_reg_value(sample, "pv").as_deref(),
            Some("131.0.2903.86")
        );
        assert_eq!(parse_reg_value(sample, "ProductName"), None);
        // 前缀相同的其它值名不能被误命中
        let other = "    pvx    REG_SZ    1.0.0\r\n";
        assert_eq!(parse_reg_value(other, "pv"), None);
    }
}
