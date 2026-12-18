//! 快速删除 · 桌面端命令层
//!
//! 设计约束（见 docs/技术方案-快速文件删除工具.md）：
//! - manifest 保持 asInvoker：提权进程收不到 Explorer 拖放（UIPI）
//! - 删除走 fd-core（POSIX 语义 + 按目录分片并行）
//! - 回收站走 fd-recycle（IFileOperation，STA 专用线程）
//! - 右键菜单多选靠 fd-cli 暂存队列聚合，单实例插件保证只弹一次确认

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{Emitter, Manager, State};

use fd_core::{ExecOptions, Progress};

mod diagnostics;
mod external;
mod update;

use external::open_external_url;
use update::{check_update, download_update, install_update};

// ─────────────────────────── DTO ───────────────────────────

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressDto {
    percent: f64,
    files_deleted: u64,
    files_total: u64,
    bytes_deleted: u64,
    bytes_total: u64,
    dirs_deleted: u64,
    dirs_total: u64,
    current: String,
    elapsed_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FailureDto {
    path: String,
    code: u32,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportDto {
    files: u64,
    dirs: u64,
    bytes: u64,
    elapsed_ms: u64,
    throughput: f64,
    cancelled: bool,
    methods: Vec<u64>,
    failures: Vec<FailureDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetDto {
    path: String,
    kind: String,
    blocked: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanDto {
    files: u64,
    dirs: u64,
    bytes: u64,
    is_ntfs: bool,
    targets: Vec<TargetDto>,
    risks: Vec<String>,
    scan_errors: Vec<String>,
    blocked: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuResultDto {
    class: String,
    ok: bool,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecycleReportDto {
    requested: usize,
    aborted: bool,
    skipped: Vec<String>,
}

// ─────────────────────────── 状态 ───────────────────────────

#[derive(Default)]
struct AppState {
    cancel: Arc<AtomicBool>,
}

// ─────────────────────────── 命令 ───────────────────────────

/// 扫描阶段进度（不占主线程，约每 100 ms 一次）
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanProgressDto {
    files: u64,
    dirs: u64,
    bytes: u64,
    elapsed_ms: u64,
}

fn build_plan(paths: Vec<String>, threads: usize, on_scan: Channel<ScanProgressDto>) -> PlanDto {
    let targets: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let started = std::time::Instant::now();
    let plan = fd_core::plan_with_progress(&targets, threads, &|p: fd_scan::ScanProgress| {
        let _ = on_scan.send(ScanProgressDto {
            files: p.files,
            dirs: p.dirs,
            bytes: p.bytes,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    });

    PlanDto {
        files: plan.total_files(),
        dirs: plan.total_dirs(),
        bytes: plan.total_bytes(),
        is_ntfs: plan.is_ntfs,
        blocked: plan.is_blocked(),
        targets: plan
            .targets
            .iter()
            .map(|t| TargetDto {
                path: fd_sys::display_path(&t.path),
                kind: match t.kind {
                    fd_core::TargetKind::File => "文件".to_string(),
                    fd_core::TargetKind::Directory => "目录".to_string(),
                    fd_core::TargetKind::ReparsePoint => "链接".to_string(),
                },
                blocked: t.blocked.clone(),
            })
            .collect(),
        risks: plan.risk_summary(),
        scan_errors: plan
            .scan_errors
            .iter()
            .map(|(p, code)| {
                format!(
                    "{}：{}",
                    fd_sys::display_path(p),
                    fd_sys::win32_message(*code)
                )
            })
            .collect(),
    }
}

#[tauri::command]
fn ui_ready() -> Vec<String> {
    // 前端挂载自证：写一行就绪日志，同时取走启动期暂存的路径
    let dir = fd_cli::queue_dir();
    let base = dir
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.clone());
    let _ = std::fs::create_dir_all(&base);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(base.join("ui-ready.log"))
    {
        use std::io::Write;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "ui-ready {secs}");
    }

    fd_cli::drain_paths()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

fn run_delete(
    paths: Vec<String>,
    threads: usize,
    on_event: Channel<ProgressDto>,
    cancel: Arc<AtomicBool>,
) -> Result<ReportDto, String> {
    let targets: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let plan = fd_core::plan(&targets);

    if plan.is_blocked() {
        return Err(plan
            .blocked()
            .iter()
            .map(|(p, r)| format!("{} → {r}", fd_sys::display_path(p)))
            .collect::<Vec<_>>()
            .join("; "));
    }

    cancel.store(false, Ordering::SeqCst);
    let opts = ExecOptions {
        threads: if threads == 0 {
            fd_core::default_threads()
        } else {
            threads
        },
    };

    // 立刻推一次 0%，让界面一开始就显示「0 / N」，而不是空进度条
    let _ = on_event.send(ProgressDto {
        percent: 0.0,
        files_deleted: 0,
        files_total: plan.total_files(),
        bytes_deleted: 0,
        bytes_total: plan.total_bytes(),
        dirs_deleted: 0,
        dirs_total: plan.total_dirs(),
        current: String::new(),
        elapsed_ms: 0,
    });

    let report = fd_core::execute(&plan, &opts, &cancel, &|p: &Progress| {
        // 进度已在引擎内节流（100ms），这里直接转发
        let _ = on_event.send(ProgressDto {
            percent: p.percent(),
            files_deleted: p.files_deleted,
            files_total: p.files_total,
            bytes_deleted: p.bytes_deleted,
            bytes_total: p.bytes_total,
            dirs_deleted: p.dirs_deleted,
            dirs_total: p.dirs_total,
            current: p.current.clone(),
            elapsed_ms: p.elapsed.as_millis() as u64,
        });
    });

    Ok(ReportDto {
        files: report.files_deleted,
        dirs: report.dirs_deleted,
        bytes: report.bytes_deleted,
        elapsed_ms: report.elapsed.as_millis() as u64,
        throughput: report.throughput(),
        cancelled: report.cancelled,
        methods: report.methods.to_vec(),
        failures: report
            .failures
            .into_iter()
            .map(|f| FailureDto {
                path: fd_sys::display_path(&f.path),
                code: f.code,
                message: f.message,
            })
            .collect(),
    })
}

fn recycle_paths_blocking(paths: Vec<String>) -> Result<RecycleReportDto, String> {
    let targets: Vec<PathBuf> = paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| fd_core::check_target(p).is_none())
        .collect();

    if targets.len() != paths.len() {
        return Err("目标命中保护规则，已拒绝".to_string());
    }

    let r = fd_recycle::recycle_batch(&targets).map_err(|e| e.message)?;
    Ok(RecycleReportDto {
        requested: r.requested,
        aborted: r.aborted,
        skipped: r
            .skipped
            .iter()
            .map(|(p, why)| format!("{} → {why}", p.display()))
            .collect(),
    })
}

#[tauri::command]
fn cancel_delete(state: State<'_, AppState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn menu_status() -> bool {
    fd_cli::is_registered()
}

#[tauri::command]
fn register_menu() -> Vec<MenuResultDto> {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("FastDelete.exe"));
    fd_cli::register(&exe)
        .into_iter()
        .map(|(class, r)| MenuResultDto {
            class,
            ok: r.is_ok(),
            message: r.err().unwrap_or_default(),
        })
        .collect()
}

#[tauri::command]
fn unregister_menu() -> Vec<MenuResultDto> {
    fd_cli::unregister()
        .into_iter()
        .map(|(class, r)| MenuResultDto {
            class,
            ok: r.is_ok(),
            message: r.err().unwrap_or_default(),
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppMetaDto {
    version: String,
    repo_url: String,
    issues_url: String,
    releases_url: String,
}

/// 应用元信息：版本号与仓库链接的唯一真源（前端「关于」与更新弹窗使用）。
#[tauri::command]
fn app_meta() -> AppMetaDto {
    AppMetaDto {
        version: env!("CARGO_PKG_VERSION").to_string(),
        repo_url: update::REPO_URL.to_string(),
        issues_url: update::ISSUES_URL.to_string(),
        releases_url: update::RELEASES_URL.to_string(),
    }
}

/// 脱敏系统诊断信息（不包含用户名 / 路径 / 凭据）。
#[tauri::command]
async fn system_info() -> diagnostics::SystemInfoDto {
    tauri::async_runtime::spawn_blocking(diagnostics::collect)
        .await
        .unwrap_or(diagnostics::SystemInfoDto {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            os_version: "未知".to_string(),
            arch: std::env::consts::ARCH.to_string(),
            webview2_version: "未知".to_string(),
            context_menu_enabled: false,
        })
}

#[tauri::command]
fn take_queued() -> Vec<String> {
    fd_cli::drain_paths()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

// ─────────────────── 异步命令包装（关键：不占主线程） ───────────────────
//
// Tauri 的同步命令在主线程执行：全树遍历（本机实测 11.7 万条目约 1.9 s）
// 与删除本身都会把窗口卡成「未响应」。这里统一用 spawn_blocking 挪出主线程。

#[tauri::command]
async fn plan_targets(
    paths: Vec<String>,
    threads: usize,
    on_scan: Channel<ScanProgressDto>,
) -> PlanDto {
    tauri::async_runtime::spawn_blocking(move || build_plan(paths, threads, on_scan))
        .await
        .unwrap_or_else(|_| PlanDto {
            files: 0,
            dirs: 0,
            bytes: 0,
            is_ntfs: false,
            targets: Vec::new(),
            risks: vec!["统计任务异常终止".to_string()],
            scan_errors: Vec::new(),
            blocked: true,
        })
}

#[tauri::command]
async fn start_delete(
    paths: Vec<String>,
    threads: usize,
    on_event: Channel<ProgressDto>,
    state: State<'_, AppState>,
) -> Result<ReportDto, String> {
    let cancel = state.cancel.clone();
    tauri::async_runtime::spawn_blocking(move || run_delete(paths, threads, on_event, cancel))
        .await
        .map_err(|e| format!("删除任务异常：{e}"))?
}

#[tauri::command]
async fn recycle_paths(paths: Vec<String>) -> Result<RecycleReportDto, String> {
    tauri::async_runtime::spawn_blocking(move || recycle_paths_blocking(paths))
        .await
        .map_err(|e| format!("回收站任务异常：{e}"))?
}

// ─────────────────────────── 入口 ───────────────────────────

fn enqueue_from_argv() {
    // Explorer 为每个选中项各起一次进程：这里把路径投进暂存队列，
    // 由已在运行的实例（或本进程的界面）统一聚合确认。
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut expect = false;
    for a in &args {
        if a == "--enqueue" {
            expect = true;
            continue;
        }
        if expect {
            paths.push(PathBuf::from(a));
        }
    }
    if !paths.is_empty() {
        let _ = fd_cli::push_paths(&paths);
    }
}

fn main() {
    enqueue_from_argv();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // 第二次启动：只唤醒已有窗口，并把新入队的路径通知前端
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            // 直接把新增路径投递给前端，不依赖前端再来拉取
            let paths: Vec<String> = fd_cli::drain_paths()
                .unwrap_or_default()
                .into_iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let _ = app.emit("queue-paths", paths);
        }))
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            plan_targets,
            start_delete,
            recycle_paths,
            cancel_delete,
            menu_status,
            register_menu,
            unregister_menu,
            ui_ready,
            take_queued,
            app_meta,
            system_info,
            open_external_url,
            check_update,
            download_update,
            install_update,
        ])
        .setup(|app| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Tauri 应用失败");
}
