//! 应用内更新：GitHub Latest Release 检查、流式下载与脱离进程树安装。
//!
//! 约束（见桌面端标配基座规范）：
//! - 版本比较必须走 semver，不能用字符串不等；
//! - 检查/下载共用 `build_http_client`，三模式代理（system / none / custom）；
//! - 安装器不能直接在本进程树里起子进程（会被 Job Object 连带杀掉），
//!   必须经 PowerShell Helper + ShellExecuteW 脱离进程树后以 `/UPDATE` 启动。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

/// 仓库坐标（与 README、前端 `src/domain/about.ts` 同源；换仓库只改这两处）。
pub const REPO_URL: &str = "https://github.com/ws1993/FastDelete";
pub const ISSUES_URL: &str = "https://github.com/ws1993/FastDelete/issues";
pub const RELEASES_URL: &str = "https://github.com/ws1993/FastDelete/releases";
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/ws1993/FastDelete/releases/latest";

/// NSIS 覆盖升级参数（`tests` 中锁定不回归）。
pub const NSIS_UPDATE_ARG: &str = "/UPDATE";
pub const UPDATE_DIR_NAME: &str = "FastDelete_Update";
pub const USER_AGENT: &str = concat!("FastDelete-Updater/", env!("CARGO_PKG_VERSION"));

// ─────────────────────────── 代理配置 ───────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxyConfig {
    /// system | none | custom
    pub mode: String,
    pub url: String,
    pub username: String,
    pub password: String,
}

/// 校验自定义代理地址：协议白名单 http / https / socks4 / socks5，且必须有主机名。
pub fn validate_proxy_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("自定义代理地址不能为空，例如 http://127.0.0.1:7890".to_string());
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "代理地址格式不合法，例如 http://127.0.0.1:7890".to_string())?;
    match parsed.scheme() {
        "http" | "https" | "socks4" | "socks5" | "socks5h" => {}
        other => {
            return Err(format!(
                "不支持的代理协议 {other}，仅支持 http / https / socks4 / socks5"
            ))
        }
    }
    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err("代理地址缺少主机名，例如 http://127.0.0.1:7890".to_string());
    }
    Ok(trimmed.to_string())
}

/// 统一 HTTP 客户端构造：更新检查与安装包下载共用。
pub fn build_http_client(proxy: &ProxyConfig) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30));

    match proxy.mode.as_str() {
        // 直连：显式关闭系统代理
        "none" => {
            builder = builder.no_proxy();
        }
        // 自定义代理
        "custom" => {
            let url = validate_proxy_url(&proxy.url)?;
            let mut p = reqwest::Proxy::all(&url).map_err(|e| format!("代理地址无效：{e}"))?;
            if !proxy.username.is_empty() {
                p = p.basic_auth(&proxy.username, &proxy.password);
            }
            builder = builder.proxy(p);
        }
        // system（默认）：沿用操作系统代理配置
        _ => {}
    }

    builder
        .build()
        .map_err(|e| format!("HTTP 客户端初始化失败：{e}"))
}

// ─────────────────────────── 版本比较 ───────────────────────────

/// 语义化版本比较：仅当远端严格大于当前版本才判定可更新。
pub fn is_newer_version(remote: &str, current: &str) -> bool {
    let parse = |s: &str| semver::Version::parse(s.trim().trim_start_matches(['v', 'V']));
    match (parse(remote), parse(current)) {
        (Ok(r), Ok(c)) => r > c,
        _ => false,
    }
}

// ─────────────────────────── 检查更新 ───────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    pub notes: String,
    pub published_at: String,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub download_url: Option<String>,
    pub html_url: String,
    /// 尚未发布任何 Release 时为 true（404 不视为故障）
    pub not_released: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct ReleaseAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// 从 Release 资产列表中挑出 Windows 安装包（优先 `-setup.exe` 且 x64）。
pub fn pick_windows_asset(assets: &[(String, u64, String)]) -> Option<(String, u64, String)> {
    let is_setup = |n: &str| {
        let lower = n.to_ascii_lowercase();
        lower.ends_with("-setup.exe")
            || lower.ends_with("_setup.exe")
            || lower.ends_with("setup.exe")
    };
    let x64 = assets.iter().find(|(n, _, _)| {
        is_setup(n)
            && (n.to_ascii_lowercase().contains("x64") || n.to_ascii_lowercase().contains("amd64"))
    });
    let any_setup = assets.iter().find(|(n, _, _)| is_setup(n));
    x64.or(any_setup).cloned()
}

#[tauri::command]
pub async fn check_update(proxy: ProxyConfig) -> Result<UpdateInfo, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = build_http_client(&proxy)?;

    let resp = client
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("检查更新失败：{e}"))?;

    if resp.status().as_u16() == 404 {
        return Ok(UpdateInfo {
            current_version: current.clone(),
            latest_version: current,
            available: false,
            notes: String::new(),
            published_at: String::new(),
            asset_name: None,
            asset_size: None,
            download_url: None,
            html_url: RELEASES_URL.to_string(),
            not_released: true,
        });
    }
    if !resp.status().is_success() {
        return Err(format!(
            "检查更新失败：GitHub 返回 HTTP {}（若为 403 可能是触发限流，请稍后重试）",
            resp.status().as_u16()
        ));
    }

    let body = resp
        .bytes()
        .await
        .map_err(|e| format!("读取更新信息失败：{e}"))?;
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("解析更新信息失败：{e}"))?;

    let tag = json["tag_name"].as_str().unwrap_or_default().to_string();
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let notes = json["body"].as_str().unwrap_or_default().to_string();
    let published_at = json["published_at"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let html_url = json["html_url"]
        .as_str()
        .unwrap_or(RELEASES_URL)
        .to_string();

    let assets: Vec<(String, u64, String)> = json["assets"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    Some((
                        a["name"].as_str()?.to_string(),
                        a["size"].as_u64().unwrap_or(0),
                        a["browser_download_url"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let installers: Vec<ReleaseAsset> = assets
        .iter()
        .map(|(name, size, browser_download_url)| ReleaseAsset {
            name: name.clone(),
            size: *size,
            browser_download_url: browser_download_url.clone(),
        })
        .collect();

    let picked = pick_windows_asset(
        &installers
            .iter()
            .map(|a| (a.name.clone(), a.size, a.browser_download_url.clone()))
            .collect::<Vec<_>>(),
    );

    let available = !latest.is_empty() && is_newer_version(&latest, &current);

    Ok(UpdateInfo {
        current_version: current,
        latest_version: if latest.is_empty() { tag } else { latest },
        available,
        notes,
        published_at,
        asset_name: picked.as_ref().map(|a| a.0.clone()),
        asset_size: picked.as_ref().map(|a| a.1),
        download_url: picked.as_ref().map(|a| a.2.clone()),
        html_url,
        not_released: false,
    })
}

// ─────────────────────────── 下载安装包 ───────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
    pub percent: f64,
}

pub fn update_dir() -> PathBuf {
    std::env::temp_dir().join(UPDATE_DIR_NAME)
}

/// 只允许写更新目录内的可执行文件名，拒绝目录穿越。
pub fn sanitize_file_name(raw: &str) -> Option<String> {
    let name = raw.rsplit(['/', '\\']).next()?.trim();
    if name.is_empty() || name.len() > 180 {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    if !name.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    Some(name.to_string())
}

/// 校验待安装文件确实位于更新临时目录内。
pub fn is_installer_in_update_dir(path: &Path) -> bool {
    let dir = update_dir();
    let dir_canon = std::fs::canonicalize(&dir).unwrap_or(dir);
    let file_canon = match std::fs::canonicalize(path) {
        Ok(p) => p,
        Err(_) => return false,
    };
    file_canon.starts_with(&dir_canon)
        && file_canon
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
}

#[tauri::command]
pub async fn download_update(
    url: String,
    file_name: String,
    proxy: ProxyConfig,
    on_progress: Channel<DownloadProgress>,
) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("只允许 HTTPS 下载地址".to_string());
    }
    let name = sanitize_file_name(&file_name).ok_or("安装包文件名不合法")?;
    let dir = update_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let final_path = dir.join(&name);
    let part_path = dir.join(format!("{name}.part"));

    let client = build_http_client(&proxy)?;
    let mut resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("下载失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "下载失败：服务器返回 HTTP {}",
            resp.status().as_u16()
        ));
    }

    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&part_path).map_err(|e| format!("写入安装包失败：{e}"))?;
    let mut downloaded: u64 = 0;
    let mut last_push = Instant::now();

    let emit = |downloaded: u64| {
        let percent = if total > 0 {
            (downloaded as f64 / total as f64 * 100.0).min(100.0)
        } else {
            0.0
        };
        let _ = on_progress.send(DownloadProgress {
            downloaded,
            total,
            percent,
        });
    };

    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("下载中断：{e}"))? {
        file.write_all(&chunk)
            .map_err(|e| format!("写入安装包失败：{e}"))?;
        downloaded += chunk.len() as u64;
        if last_push.elapsed() >= Duration::from_millis(100) {
            emit(downloaded);
            last_push = Instant::now();
        }
    }
    file.flush().ok();
    drop(file);

    // 校验完整字节数
    let written = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    if total > 0 && written != total {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!(
            "下载不完整：预期 {total} 字节，实际 {written} 字节"
        ));
    }
    if written == 0 {
        let _ = std::fs::remove_file(&part_path);
        return Err("下载到的安装包为空".to_string());
    }
    if final_path.exists() {
        let _ = std::fs::remove_file(&final_path);
    }
    std::fs::rename(&part_path, &final_path).map_err(|e| format!("落盘安装包失败：{e}"))?;
    emit(written);
    Ok(final_path.to_string_lossy().to_string())
}

// ─────────────────────────── 脱离进程树安装 ───────────────────────────

/// 生成 PowerShell Helper 脚本：等待当前进程退出释放文件锁，再以 `/UPDATE` 启动安装器。
pub fn build_install_helper_script(pid: u32, installer: &Path, log_path: &Path) -> String {
    let esc = |p: &str| p.replace('\'', "''");
    let installer_s = esc(&installer.to_string_lossy());
    let log_s = esc(&log_path.to_string_lossy());
    format!(
        "$ErrorActionPreference = 'Continue'\r\n\
$log = '{log_s}'\r\n\
function Write-Log($m) {{ Add-Content -Path $log -Value (\"[{{0}}] {{1}}\" -f (Get-Date -Format 'HH:mm:ss'), $m) }}\r\n\
Write-Log 'update helper started'\r\n\
$targetPid = {pid}\r\n\
$deadline = (Get-Date).AddSeconds(90)\r\n\
while ((Get-Process -Id $targetPid -ErrorAction SilentlyContinue) -and ((Get-Date) -lt $deadline)) {{ Start-Sleep -Milliseconds 300 }}\r\n\
Start-Sleep -Milliseconds 800\r\n\
try {{\r\n\
  $p = Start-Process -FilePath '{installer_s}' -ArgumentList '{arg}' -PassThru\r\n\
  Write-Log (\"installer started pid={{0}}\" -f $p.Id)\r\n\
}} catch {{\r\n\
  Write-Log (\"installer failed: {{0}}\" -f $_.Exception.Message)\r\n\
}}\r\n",
        arg = NSIS_UPDATE_ARG
    )
}

#[cfg(windows)]
fn shell_execute(verb: &str, file: &str, params: Option<&str>, show: i32) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            op: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
    let verb_w = wide(verb);
    let file_w = wide(file);
    let params_w = params.map(wide);
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            std::ptr::null(),
            show,
        )
    };
    if r <= 32 {
        Err(format!("ShellExecuteW 失败（返回码 {r}）"))
    } else {
        Ok(())
    }
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle, installer_path: String) -> Result<(), String> {
    let path = PathBuf::from(&installer_path);
    if !is_installer_in_update_dir(&path) {
        return Err("安装包不在更新临时目录内，已拒绝启动".to_string());
    }
    let dir = update_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let script_path = dir.join("install-update.ps1");
    let log_path = dir.join("install.log");
    let pid = std::process::id();
    let script = build_install_helper_script(pid, &path, &log_path);
    std::fs::write(&script_path, script).map_err(|e| format!("写入安装助手失败：{e}"))?;

    let params = format!(
        "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\"",
        script_path.display()
    );

    #[cfg(windows)]
    {
        // SW_HIDE = 0：隐藏启动 PowerShell Helper，脱离当前进程树
        shell_execute("open", "powershell.exe", Some(&params), 0)?;
    }
    #[cfg(not(windows))]
    {
        let _ = params;
        return Err("仅支持 Windows 安装".to_string());
    }

    // 确认 Helper 已启动后再延迟退出，让安装器接管
    std::thread::sleep(Duration::from_millis(300));
    app.exit(0);
    Ok(())
}

/// 供外链模块复用的 ShellExecuteW 封装（Windows）。
#[cfg(windows)]
pub fn shell_execute_public(
    verb: &str,
    file: &str,
    params: Option<&str>,
    show: i32,
) -> Result<(), String> {
    shell_execute(verb, file, params, show)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_compare_is_not_string_equality() {
        assert!(is_newer_version("0.2.0", "0.1.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("v0.1.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        // 字符串比较会误判 0.10.0 < 0.9.0，semver 必须正确
        assert!(is_newer_version("0.10.0", "0.9.0"));
        // 开发预览版高于线上 Release 时不能弹降级更新
        assert!(!is_newer_version("0.1.0", "0.1.1"));
        assert!(!is_newer_version("not-a-version", "0.1.0"));
    }

    #[test]
    fn proxy_url_whitelist() {
        assert!(validate_proxy_url("http://127.0.0.1:7890").is_ok());

        assert!(validate_proxy_url("https://proxy.example.com:443").is_ok());
        assert!(validate_proxy_url("socks5://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("socks4://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("ftp://127.0.0.1:21").is_err());
        assert!(validate_proxy_url("file:///C:/x").is_err());
        assert!(validate_proxy_url("").is_err());
        assert!(validate_proxy_url("127.0.0.1:7890").is_err());
        assert!(validate_proxy_url("http://").is_err());
    }

    #[test]
    fn pick_windows_asset_prefers_x64_setup() {
        let assets = vec![
            (
                "app_0.2.0_arm64-setup.exe".to_string(),
                1,
                "https://x/a".to_string(),
            ),
            (
                "app_0.2.0_x64-setup.exe".to_string(),
                2,
                "https://x/b".to_string(),
            ),
            (
                "app_0.2.0_x64.msi".to_string(),
                3,
                "https://x/c".to_string(),
            ),
        ];
        let picked = pick_windows_asset(&assets).unwrap();
        assert_eq!(picked.0, "app_0.2.0_x64-setup.exe");
        assert_eq!(picked.1, 2);
    }

    #[test]
    fn sanitize_file_name_blocks_traversal() {
        assert_eq!(
            sanitize_file_name("FastDelete_0.2.0_x64-setup.exe").as_deref(),
            Some("FastDelete_0.2.0_x64-setup.exe")
        );
        assert_eq!(
            sanitize_file_name("..\\..\\Windows\\system32\\evil.exe").as_deref(),
            Some("evil.exe")
        );
        assert!(sanitize_file_name("evil.bat").is_none());
        assert!(sanitize_file_name("a b.exe").is_none());
        assert!(sanitize_file_name("a/b/c.exe").map(|s| s.contains('/')) != Some(true));
    }

    #[test]
    fn helper_script_locks_update_arg() {
        let script = build_install_helper_script(
            4242,
            Path::new(r"C:\Temp\FastDelete_Update\FastDelete_0.2.0_x64-setup.exe"),
            Path::new(r"C:\Temp\FastDelete_Update\install.log"),
        );
        assert!(
            script.contains("-ArgumentList '/UPDATE'"),
            "必须锁定 /UPDATE 覆盖升级参数"
        );
        assert!(script.contains("$targetPid = 4242"));
        assert!(script.contains("while ((Get-Process -Id $targetPid"));
        assert_eq!(NSIS_UPDATE_ARG, "/UPDATE");
    }

    #[test]
    fn helper_script_escapes_single_quotes() {
        let script = build_install_helper_script(
            1,
            Path::new(r"C:\Temp\it's\setup.exe"),
            Path::new(r"C:\Temp\it's\install.log"),
        );
        assert!(script.contains("it''s"));
        assert!(!script.contains("it's"));
    }
}
