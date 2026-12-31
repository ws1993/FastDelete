//! 快速删除 · 桌面端命令层
//!
//! 设计约束（见 docs/技术方案-快速文件删除工具.md）：
//! - manifest 保持 asInvoker：提权进程收不到 Explorer 拖放（UIPI）
//! - 删除走 fd-core（POSIX 语义 + 按目录分片并行）
//! - 回收站走 fd-recycle（IFileOperation，STA 专用线程）
//! - 右键菜单多选靠 fd-cli 暂存队列聚合，单实例插件保证只弹一次确认

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{Emitter, Manager, State};

use fd_core::{ExecOptions, FilterSpec, Progress};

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

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FailureDto {
    path: String,
    code: u32,
    message: String,
}

#[derive(Clone, Serialize)]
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
struct StartDeleteDto {
    /// "background"（已同卷 rename 移走并转后台清理）或 "foreground"（前台已完成）
    mode: String,
    job_id: u64,
    staged_count: usize,
    staged_ms: u64,
    files_total: u64,
    dirs_total: u64,
    bytes_total: u64,
    report: Option<ReportDto>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BgProgressDto {
    job_id: u64,
    percent: f64,
    files_deleted: u64,
    files_total: u64,
    bytes_deleted: u64,
    bytes_total: u64,
    dirs_deleted: u64,
    dirs_total: u64,
    throughput: f64,
    elapsed_ms: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BgDoneDto {
    job_id: u64,
    staged_ms: u64,
    report: ReportDto,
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
    /// 计划缓存编号：start_delete 凭它复用本次扫描结果，避免删前二次扫描
    plan_id: u64,
    files: u64,
    dirs: u64,
    bytes: u64,
    is_ntfs: bool,
    targets: Vec<TargetDto>,
    risks: Vec<String>,
    scan_errors: Vec<String>,
    blocked: bool,
    /// 是否启用了过滤条件（启用后只删匹配文件，目录与未匹配文件保留）
    filtered: bool,
    /// 被过滤条件跳过的条目数
    filtered_out: u64,
    /// 被过滤条件跳过的文件字节数
    filtered_out_bytes: u64,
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

/// 最近一次统计（plan_targets）产出的删除计划
struct CachedPlan {
    id: u64,
    plan: fd_core::Plan,
}

#[derive(Default)]
struct AppState {
    cancel: Arc<AtomicBool>,
    /// 确认后 start_delete 直接取用，复用同一次扫描
    plan_cache: Arc<Mutex<Option<CachedPlan>>>,
    plan_seq: Arc<AtomicU64>,
    job_seq: Arc<AtomicU64>,
    /// 正在运行的后台清理任务数（关闭窗口时据此保护未完成的清理）
    bg_active: Arc<AtomicUsize>,
    bg_cancels: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
    exit_when_bg_done: Arc<AtomicBool>,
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

/// 扫描并生成删除计划，同时产出给前端的摘要；`Plan` 本体留作缓存供执行阶段复用。
fn build_plan(
    paths: Vec<String>,
    threads: usize,
    filter: Option<FilterSpec>,
    on_scan: Channel<ScanProgressDto>,
) -> (fd_core::Plan, PlanDto) {
    let targets: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let started = std::time::Instant::now();
    let filter = filter.map(|f| f.normalized());
    let plan = fd_core::plan_with_filter(
        &targets,
        threads,
        filter.as_ref(),
        &|p: fd_scan::ScanProgress| {
            let _ = on_scan.send(ScanProgressDto {
                files: p.files,
                dirs: p.dirs,
                bytes: p.bytes,
                elapsed_ms: started.elapsed().as_millis() as u64,
            });
        },
    );

    let dto = PlanDto {
        plan_id: 0,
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
        filtered: plan.filtered,
        filtered_out: plan.filtered_out,
        filtered_out_bytes: plan.filtered_out_bytes,
    };
    (plan, dto)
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

fn report_to_dto(report: fd_core::ExecReport) -> ReportDto {
    ReportDto {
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
    }
}

fn resolve_opts(threads: usize) -> ExecOptions {
    ExecOptions {
        threads: if threads == 0 {
            fd_core::default_threads()
        } else {
            threads
        },
    }
}

fn run_delete(
    plan: &fd_core::Plan,
    threads: usize,
    on_event: Channel<ProgressDto>,
    cancel: Arc<AtomicBool>,
) -> Result<ReportDto, String> {
    if plan.is_blocked() {
        return Err(plan
            .blocked()
            .iter()
            .map(|(p, r)| format!("{} → {r}", fd_sys::display_path(p)))
            .collect::<Vec<_>>()
            .join("; "));
    }

    cancel.store(false, Ordering::SeqCst);
    let opts = resolve_opts(threads);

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

    let report = fd_core::execute(plan, &opts, &cancel, &|p: &Progress| {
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

    Ok(report_to_dto(report))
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
fn cancel_bg_delete(job_id: u64, state: State<'_, AppState>) {
    if let Ok(map) = state.bg_cancels.lock() {
        if let Some(flag) = map.get(&job_id) {
            flag.store(true, Ordering::SeqCst);
        }
    }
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
    filter: Option<FilterSpec>,
    on_scan: Channel<ScanProgressDto>,
    state: State<'_, AppState>,
) -> Result<PlanDto, String> {
    let plan_cache = state.plan_cache.clone();
    let plan_seq = state.plan_seq.clone();
    let dto = tauri::async_runtime::spawn_blocking(move || {
        let (plan, mut dto) = build_plan(paths, threads, filter, on_scan);
        let id = plan_seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut slot) = plan_cache.lock() {
            *slot = Some(CachedPlan { id, plan });
        }
        dto.plan_id = id;
        dto
    })
    .await
    .unwrap_or_else(|_| PlanDto {
        plan_id: 0,
        files: 0,
        dirs: 0,
        bytes: 0,
        is_ntfs: false,
        targets: Vec::new(),
        risks: vec!["统计任务异常终止".to_string()],
        scan_errors: Vec::new(),
        blocked: true,
        filtered: false,
        filtered_out: 0,
        filtered_out_bytes: 0,
    });
    Ok(dto)
}

#[tauri::command]
async fn start_delete(
    plan_id: Option<u64>,
    paths: Vec<String>,
    threads: usize,
    filter: Option<FilterSpec>,
    on_event: Channel<ProgressDto>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<StartDeleteDto, String> {
    let cancel = state.cancel.clone();
    let plan_cache = state.plan_cache.clone();
    let job_seq = state.job_seq.clone();
    let bg_active = state.bg_active.clone();
    let bg_cancels = state.bg_cancels.clone();
    let exit_when_bg_done = state.exit_when_bg_done.clone();

    tauri::async_runtime::spawn_blocking(move || {
        // 优先复用确认前那次扫描产出的计划：一次扫描同时服务统计与执行
        let cached = plan_id.and_then(|id| {
            let mut slot = plan_cache.lock().ok()?;
            let matched = matches!(slot.as_ref(), Some(c) if c.id == id);
            if matched {
                slot.take().map(|c| c.plan)
            } else {
                None
            }
        });
        let mut plan = cached.unwrap_or_else(|| {
            // 缓存未命中（编号过期 / 外部调用）：退回按路径与过滤条件重新扫描
            let targets: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let filter = filter.map(|f| f.normalized());
            fd_core::plan_with_filter(&targets, threads, filter.as_ref(), &|_| {})
        });

        if plan.is_blocked() {
            return Err(plan
                .blocked()
                .iter()
                .map(|(p, r)| format!("{} → {r}", fd_sys::display_path(p)))
                .collect::<Vec<_>>()
                .join("; "));
        }

        let files_total = plan.total_files();
        let dirs_total = plan.total_dirs();
        let bytes_total = plan.total_bytes();

        // 含目录的永久删除：先尝试同卷原子 rename 移走原路径，全部移走后立即返回并转后台清理
        let stage = if dirs_total > 0 && !plan.filtered {
            Some(fd_core::stage_plan(&mut plan))
        } else {
            None
        };

        if let Some(stage_out) = stage {
            if stage_out.all_staged() {
                let job_id = job_seq.fetch_add(1, Ordering::Relaxed) + 1;
                let staged_count = stage_out.staged.len();
                let staged_ms = stage_out.elapsed.as_millis() as u64;
                let opts = resolve_opts(threads);
                let job_cancel = Arc::new(AtomicBool::new(false));
                if let Ok(mut map) = bg_cancels.lock() {
                    map.insert(job_id, job_cancel.clone());
                }
                bg_active.fetch_add(1, Ordering::SeqCst);

                let app_bg = app.clone();
                let bg_active_bg = bg_active.clone();
                let bg_cancels_bg = bg_cancels.clone();
                let exit_flag = exit_when_bg_done.clone();

                std::thread::spawn(move || {
                    let report = fd_core::execute(&plan, &opts, &job_cancel, &|p: &Progress| {
                        let secs = p.elapsed.as_secs_f64();
                        let throughput = if secs > 0.0 {
                            p.files_deleted as f64 / secs
                        } else {
                            0.0
                        };
                        let _ = app_bg.emit(
                            "bg-delete-progress",
                            BgProgressDto {
                                job_id,
                                percent: p.percent(),
                                files_deleted: p.files_deleted,
                                files_total: p.files_total,
                                bytes_deleted: p.bytes_deleted,
                                bytes_total: p.bytes_total,
                                dirs_deleted: p.dirs_deleted,
                                dirs_total: p.dirs_total,
                                throughput,
                                elapsed_ms: p.elapsed.as_millis() as u64,
                            },
                        );
                    });
                    fd_core::cleanup_empty_trash_containers(&stage_out);

                    if let Ok(mut map) = bg_cancels_bg.lock() {
                        map.remove(&job_id);
                    }
                    let _ = app_bg.emit(
                        "bg-delete-done",
                        BgDoneDto {
                            job_id,
                            staged_ms,
                            report: report_to_dto(report),
                        },
                    );

                    // 若用户此前已点关闭窗口，待最后一个后台任务收尾后自动干净退出
                    if bg_active_bg.fetch_sub(1, Ordering::SeqCst) == 1
                        && exit_flag.load(Ordering::SeqCst)
                    {
                        app_bg.exit(0);
                    }
                });

                return Ok(StartDeleteDto {
                    mode: "background".to_string(),
                    job_id,
                    staged_count,
                    staged_ms,
                    files_total,
                    dirs_total,
                    bytes_total,
                    report: None,
                });
            }

            // 部分/全部未能 rename（如目录被占用）：退回前台原地删除，结束后仍清理空暂存容器
            let rep = run_delete(&plan, threads, on_event, cancel)?;
            fd_core::cleanup_empty_trash_containers(&stage_out);
            return Ok(StartDeleteDto {
                mode: "foreground".to_string(),
                job_id: 0,
                staged_count: stage_out.staged.len(),
                staged_ms: stage_out.elapsed.as_millis() as u64,
                files_total,
                dirs_total,
                bytes_total,
                report: Some(rep),
            });
        }

        // 纯单文件/链接目标：微秒级完成，直接前台删完并返回
        let rep = run_delete(&plan, threads, on_event, cancel)?;
        Ok(StartDeleteDto {
            mode: "foreground".to_string(),
            job_id: 0,
            staged_count: 0,
            staged_ms: 0,
            files_total,
            dirs_total,
            bytes_total,
            report: Some(rep),
        })
    })
    .await
    .map_err(|e| format!("删除任务异常：{e}"))?
}

#[tauri::command]
async fn recycle_paths(
    paths: Vec<String>,
    filter: Option<FilterSpec>,
) -> Result<RecycleReportDto, String> {
    if filter.as_ref().is_some_and(|f| f.active()) {
        return Err("启用过滤条件时仅支持直接删除，不能移入回收站".to_string());
    }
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
            cancel_bg_delete,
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
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.bg_active.load(Ordering::SeqCst) > 0 {
                    // 后台清理尚未结束：先隐藏窗口让用户体感立即关闭，待后台彻底清完后自动退出
                    api.prevent_close();
                    state.exit_when_bg_done.store(true, Ordering::SeqCst);
                    let _ = window.hide();
                    // 二次检查防竞态：若隐藏瞬间后台恰好收尾完毕，立即退出
                    if state.bg_active.load(Ordering::SeqCst) == 0 {
                        window.app_handle().exit(0);
                    }
                }
            }
        })
        .setup(|app| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Tauri 应用失败");
}
