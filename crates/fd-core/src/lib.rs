//! fd-core — 删除引擎
//!
//! 三阶段流水：**枚举 → 规划 → 执行**（见 docs/技术方案-快速文件删除工具.md §3.4）。
//! 关键取舍：
//! - 先枚举完再统一删，不边遍历边删（避免目录索引收缩导致漏项）
//! - 按目录分片并行，同一目录的项交给同一 worker（减少目录索引锁争用）
//! - 目录树后序删除，根目录最后
//! - 进度节流每 100 ms 推一次，绝不每文件一次回调

pub mod filter;
pub mod guard;

use fd_scan::{Listing, Stats};
use fd_sys as sys;
use fd_sys::DeleteMethod;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use filter::FilterSpec;
pub use guard::check_target;

/// 进度推送节流间隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// 单目录超过该文件数时切片并行（避免扁平大目录退化成单线程）
const BIG_DIR_SHARD_THRESHOLD: usize = 512;
/// 单个大目录最多允许的并发切片数（过高会引发 NTFS 目录 B-tree 索引锁争用）
const BIG_DIR_MAX_SHARDS: usize = 4;
/// 单个切片最少包含的文件数
const BIG_DIR_MIN_CHUNK: usize = 256;

/// 卷根同卷暂存容器名（隐藏目录）
const TRASH_CONTAINER_NAME: &str = ".FastDelete-Trash";

static STAGE_SEQ: AtomicU64 = AtomicU64::new(1);

// ─────────────────────────── 规划 ───────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    File,
    Directory,
    /// 重解析点（junction / symlink）：只删链接本身，绝不递归
    ReparsePoint,
}

#[derive(Debug, Clone)]
pub struct PlanTarget {
    pub path: PathBuf,
    pub kind: TargetKind,
    /// 命中保护规则时的拦截理由
    pub blocked: Option<String>,
}

/// 独立文件目标（非目录树内的文件）
#[derive(Debug, Clone)]
pub struct PlanFile {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub targets: Vec<PlanTarget>,
    /// 目录树：后序（最深目录在前，根最后），每项含该目录下可删除的条目
    pub dirs: Vec<Listing>,
    /// 独立文件 / 重解析点目标
    pub files: Vec<PlanFile>,
    pub stats: Stats,
    pub warnings: Vec<String>,
    pub scan_errors: Vec<(PathBuf, u32)>,
    pub is_ntfs: bool,
    /// 是否启用过滤条件（启用后只删匹配的普通文件，目录与链接保留）
    pub filtered: bool,
    /// 被过滤条件跳过（未匹配）的条目数
    pub filtered_out: u64,
    /// 被过滤条件跳过的文件总字节数
    pub filtered_out_bytes: u64,
}

impl Plan {
    pub fn is_blocked(&self) -> bool {
        self.targets.iter().any(|t| t.blocked.is_some())
    }

    pub fn blocked(&self) -> Vec<(PathBuf, String)> {
        self.targets
            .iter()
            .filter_map(|t| t.blocked.as_ref().map(|r| (t.path.clone(), r.clone())))
            .collect()
    }

    /// 计划删除的文件总数（目录树内文件 + 独立文件）
    pub fn total_files(&self) -> u64 {
        self.stats.files + self.files.iter().filter(|f| !f.is_dir).count() as u64
    }

    pub fn total_bytes(&self) -> u64 {
        self.stats.bytes + self.files.iter().map(|f| f.size).sum::<u64>()
    }

    pub fn total_dirs(&self) -> u64 {
        if self.filtered {
            0
        } else {
            self.stats.dirs
        }
    }

    /// 需要在二次确认里提示的风险项
    pub fn risk_summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.filtered {
            out.push("已启用过滤条件：仅删除匹配的文件，目录结构与未匹配文件保留".into());
        }
        if self.stats.readonly > 0 {
            out.push(format!("含 {} 个只读文件", self.stats.readonly));
        }
        if self.stats.system > 0 {
            out.push(format!("含 {} 个系统文件", self.stats.system));
        }
        if self.stats.reparse > 0 {
            out.push(format!(
                "含 {} 个链接（junction/symlink），将只删除链接本身",
                self.stats.reparse
            ));
        }
        if !self.is_ntfs {
            out.push("目标不在 NTFS 卷上：POSIX 快速删除不可用，将自动降级".into());
        }
        out
    }
}

/// 生成删除计划（只读，不动文件系统）
pub fn plan(targets: &[PathBuf]) -> Plan {
    plan_with_progress(targets, 1, &|_| {})
}

/// 带扫描进度与并行度的规划（不过滤）。
///
/// `threads` 控制目录遍历并行度（1 = 串行）；
/// `on_scan` 会被节流调用（约每 100 ms 一次），并在结束时补一次最终值。
pub fn plan_with_progress(
    targets: &[PathBuf],
    threads: usize,
    on_scan: &(dyn Fn(fd_scan::ScanProgress) + Sync),
) -> Plan {
    plan_with_filter(targets, threads, None, on_scan)
}

/// 带过滤条件的规划。
///
/// `filter` 为空或没有任何生效条件时等价于 `plan_with_progress`；
/// 生效时只保留匹配的普通文件，目录结构、链接与未匹配文件全部保留。
pub fn plan_with_filter(
    targets: &[PathBuf],
    threads: usize,
    filter: Option<&FilterSpec>,
    on_scan: &(dyn Fn(fd_scan::ScanProgress) + Sync),
) -> Plan {
    let active = filter.filter(|f| f.active());
    let mut plan = Plan {
        filtered: active.is_some(),
        ..Default::default()
    };

    for raw in targets {
        if let Some(reason) = guard::check_target(raw) {
            plan.targets.push(PlanTarget {
                path: raw.clone(),
                kind: TargetKind::File,
                blocked: Some(reason),
            });
            continue;
        }

        let attrs = sys::file_attributes(raw);
        if attrs == sys::INVALID_FILE_ATTRIBUTES {
            let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(2) as u32;
            plan.scan_errors.push((raw.clone(), code));
            continue;
        }

        let is_dir = attrs & sys::FILE_ATTRIBUTE_DIRECTORY != 0;
        let is_reparse = attrs & sys::FILE_ATTRIBUTE_REPARSE_POINT != 0;

        let kind = if is_reparse {
            TargetKind::ReparsePoint
        } else if is_dir {
            TargetKind::Directory
        } else {
            TargetKind::File
        };

        if kind == TargetKind::Directory {
            plan.targets.push(PlanTarget {
                path: raw.clone(),
                kind,
                blocked: None,
            });
            let outcome = fd_scan::walk_with_progress(raw, threads, on_scan);
            if let Some(f) = active {
                let (dirs, stats, skipped, skipped_bytes) = filter_listings(outcome.dirs, f);
                plan.dirs.extend(dirs);
                merge_stats(&mut plan.stats, &stats);
                plan.filtered_out += skipped;
                plan.filtered_out_bytes += skipped_bytes;
            } else {
                plan.dirs.extend(outcome.dirs);
                merge_stats(&mut plan.stats, &outcome.stats);
            }
            plan.scan_errors.extend(outcome.errors);
        } else {
            // 独立文件/链接：大小与修改时间在这里取（目标数量很少，一次 metadata 可接受）
            let meta = if is_dir {
                None
            } else {
                std::fs::metadata(raw).ok()
            };
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified_ms = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(i64::MAX);

            if let Some(f) = active {
                // 过滤模式只删除普通文件：链接与未匹配的独立文件都不登记为目标
                let name = raw
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let plain_file = kind == TargetKind::File;
                if !plain_file || !f.matches_file(&name, size, modified_ms) {
                    plan.filtered_out += 1;
                    plan.filtered_out_bytes += size;
                    continue;
                }
            }

            plan.targets.push(PlanTarget {
                path: raw.clone(),
                kind,
                blocked: None,
            });
            plan.files.push(PlanFile {
                path: raw.clone(),
                is_dir,
                size,
            });
        }
    }

    if let Some(t) = plan.targets.iter().find(|t| t.blocked.is_none()) {
        plan.is_ntfs = sys::volume_is_ntfs(&t.path);
    }

    if !plan.scan_errors.is_empty() {
        plan.warnings
            .push(format!("{} 个目标无法读取，将跳过", plan.scan_errors.len()));
    }
    plan
}

/// 过滤目录树：只保留匹配的普通文件，重算统计。
/// 返回 `(保留的目录列表, 统计, 被跳过条目数, 被跳过文件字节数)`。
fn filter_listings(dirs: Vec<Listing>, f: &FilterSpec) -> (Vec<Listing>, Stats, u64, u64) {
    let mut stats = Stats::default();
    let mut skipped = 0u64;
    let mut skipped_bytes = 0u64;
    let mut out = Vec::with_capacity(dirs.len());

    for mut listing in dirs {
        let mut kept = Vec::with_capacity(listing.entries.len());
        for e in listing.entries.drain(..) {
            // 过滤模式只删除普通文件：目录、链接（重解析点）一律保留
            if e.is_dir || e.is_reparse {
                skipped += 1;
                continue;
            }
            if f.matches_file(&e.name, e.size, filter::filetime_to_unix_ms(e.last_write)) {
                stats.files += 1;
                stats.bytes += e.size;
                if e.is_readonly {
                    stats.readonly += 1;
                }
                if e.is_system {
                    stats.system += 1;
                }
                kept.push(e);
            } else {
                skipped += 1;
                skipped_bytes += e.size;
            }
        }
        listing.entries = kept;
        out.push(listing);
    }

    (out, stats, skipped, skipped_bytes)
}

fn merge_stats(dst: &mut Stats, src: &Stats) {
    dst.files += src.files;
    dst.dirs += src.dirs;
    dst.bytes += src.bytes;
    dst.readonly += src.readonly;
    dst.system += src.system;
    dst.reparse += src.reparse;
}

// ─────────────────────── 同卷 Rename 前置 ───────────────────────

/// 单个已被同卷重命名移走的目标记录
#[derive(Debug, Clone)]
pub struct StagedTarget {
    pub original: PathBuf,
    pub staged: PathBuf,
    /// 若放到卷根独立暂存容器（如 `D:\.FastDelete-Trash`），清理完成后若空则顺手删容器
    pub trash_container: Option<PathBuf>,
}

/// 同卷 rename 前置结果
#[derive(Debug, Default)]
pub struct StageOutcome {
    /// 成功移走的目标列表
    pub staged: Vec<StagedTarget>,
    /// 未能移走、需原地删除的目标（例如目录被占用无法 rename）
    pub skipped: Vec<PathBuf>,
    pub elapsed: Duration,
}

impl StageOutcome {
    /// 所有目标均已从原路径移走，可立即向用户反馈“原路径已移除”并转后台清理
    pub fn all_staged(&self) -> bool {
        !self.staged.is_empty() && self.skipped.is_empty()
    }
}

fn next_stage_id() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{ms}-{}-{seq}", std::process::id())
}

fn is_inside_trash_container(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(TRASH_CONTAINER_NAME)
    })
}

/// 将目标原子重命名到同卷隐藏暂存位置：
/// 1. 优先放到 `<卷根>\.FastDelete-Trash\fd-<id>`（使原父目录 100% 干净，不干扰 IDE/git 监听）
/// 2. 若卷根无写权限（例如普通用户权限下的 `C:\`），回落到同父目录隐藏名 `.fastdelete-tmp-<id>`
fn stage_single(orig: &Path) -> Result<StagedTarget, u32> {
    let id = next_stage_id();

    if !is_inside_trash_container(orig) {
        if let Some(vol) = sys::volume_root(orig) {
            let container = vol.join(TRASH_CONTAINER_NAME);
            if std::fs::create_dir_all(&container).is_ok() {
                let _ = sys::set_hidden(&container);
                let name = format!("fd-{id}");
                if sys::rename_same_volume(orig, &container, &name).is_ok() {
                    return Ok(StagedTarget {
                        original: orig.to_path_buf(),
                        staged: container.join(name),
                        trash_container: Some(container),
                    });
                }
            }
        }
    }

    // 回落：同父目录隐藏重命名（同目录一定同卷，且有删除权限就有重命名权限）
    let Some(parent) = orig.parent() else {
        return Err(5);
    };
    let sibling_name = format!(".fastdelete-tmp-{id}");
    sys::rename_same_volume(orig, parent, &sibling_name)?;
    let staged = parent.join(sibling_name);
    let _ = sys::set_hidden(&staged);
    Ok(StagedTarget {
        original: orig.to_path_buf(),
        staged,
        trash_container: None,
    })
}

fn remap_plan_paths(plan: &mut Plan, orig: &Path, staged: &Path) {
    for listing in &mut plan.dirs {
        if let Ok(rel) = listing.path.strip_prefix(orig) {
            listing.path = if rel.as_os_str().is_empty() {
                staged.to_path_buf()
            } else {
                staged.join(rel)
            };
        }
    }
    for f in &mut plan.files {
        if f.path == orig {
            f.path = staged.to_path_buf();
        }
    }
}

/// 同卷 rename 前置：把计划中的所有非拦截目标毫秒级移离原路径，并就地重映射 `Plan` 内部路径。
///
/// - 单个目标若因句柄占用等原因无法 rename，会自动记入 `skipped` 并保留原路径原地删除；
/// - 绝不跨卷复制、绝不重新扫描。
pub fn stage_plan(plan: &mut Plan) -> StageOutcome {
    let start = Instant::now();
    let mut outcome = StageOutcome::default();
    // 过滤计划必须保留目录结构与未匹配文件，禁止整体 rename 移走
    if plan.is_blocked() || plan.filtered {
        return outcome;
    }

    let targets: Vec<PathBuf> = plan
        .targets
        .iter()
        .filter(|t| t.blocked.is_none())
        .map(|t| t.path.clone())
        .collect();

    for orig in targets {
        // 若此前已把祖先目录移走，嵌套子目标无需重复 rename
        if outcome
            .staged
            .iter()
            .any(|s| orig.starts_with(&s.original) && orig != s.original)
        {
            continue;
        }
        match stage_single(&orig) {
            Ok(st) => {
                remap_plan_paths(plan, &st.original, &st.staged);
                outcome.staged.push(st);
            }
            Err(_) => {
                outcome.skipped.push(orig);
            }
        }
    }

    outcome.elapsed = start.elapsed();
    outcome
}

/// 后台清理完成后尝试移除空的卷根暂存容器（非空则由内核拒绝，静默保留，不影响并发任务）。
pub fn cleanup_empty_trash_containers(outcome: &StageOutcome) {
    let mut seen: Vec<&Path> = Vec::new();
    for item in &outcome.staged {
        if let Some(ref c) = item.trash_container {
            if !seen.contains(&c.as_path()) {
                seen.push(c.as_path());
                let _ = sys::delete_one(None, "", c, true);
            }
        }
    }
}

// ─────────────────────────── 执行 ───────────────────────────

#[derive(Debug, Clone)]
pub struct ExecOptions {
    /// 并行 worker 数；实测甜点 4~8
    pub threads: usize,
}

impl Default for ExecOptions {
    fn default() -> Self {
        Self {
            threads: default_threads(),
        }
    }
}

pub fn default_threads() -> usize {
    let n = std::thread::available_parallelism()
        .map(|v| v.get())
        .unwrap_or(4);
    (n / 2).clamp(2, 8)
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub files_deleted: u64,
    pub files_total: u64,
    pub bytes_deleted: u64,
    pub bytes_total: u64,
    pub dirs_deleted: u64,
    pub dirs_total: u64,
    /// 最近处理的路径（展示用）
    pub current: String,
    pub elapsed: Duration,
}

impl Progress {
    /// 综合完成度：目录（后序删除阶段）同样计入工作量。
    ///
    /// 只看文件数会在文件阶段结束时就显示 100%，而此时目录还在删，
    /// 造成「进度条走完但仍在执行」的错觉。
    pub fn percent(&self) -> f64 {
        let total = self.files_total + self.dirs_total;
        if total == 0 {
            return 100.0;
        }
        let done = self.files_deleted + self.dirs_deleted;
        (done as f64 / total as f64 * 100.0).min(100.0)
    }
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub path: PathBuf,
    pub code: u32,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct ExecReport {
    pub files_deleted: u64,
    pub dirs_deleted: u64,
    pub bytes_deleted: u64,
    pub failures: Vec<Failure>,
    pub cancelled: bool,
    pub elapsed: Duration,
    /// 各删除路径的命中次数：[0x13, 0x03, 0x01, win32]
    pub methods: [u64; 4],
}

impl ExecReport {
    pub fn succeeded(&self) -> bool {
        self.failures.is_empty() && !self.cancelled
    }

    pub fn method_summary(&self) -> String {
        format!(
            "posix(0x13)={} posix(0x03)={} posix(0x01)={} win32={}",
            self.methods[0], self.methods[1], self.methods[2], self.methods[3]
        )
    }

    pub fn throughput(&self) -> f64 {
        let secs = self.elapsed.as_secs_f64();
        if secs <= 0.0 {
            return 0.0;
        }
        self.files_deleted as f64 / secs
    }
}

fn method_index(m: DeleteMethod) -> usize {
    match m {
        DeleteMethod::PosixFull => 0,
        DeleteMethod::Posix => 1,
        DeleteMethod::Legacy => 2,
        DeleteMethod::Win32Fallback => 3,
    }
}

enum WorkItem<'a> {
    /// 删除 `plan.dirs[dir_idx]` 中 `start..end` 区间的文件项；完成后驱动 DAG 引用计数
    DirSlice {
        dir_idx: usize,
        start: usize,
        end: usize,
    },
    /// 初始即为空的叶目录（0 文件且 0 子目录），可直接删除并向上触发父目录
    EmptyDir(usize),
    /// 独立文件 / 重解析点目标
    File(&'a PlanFile),
}

struct Ctx<'a, P: Fn(&Progress) + Sync> {
    cancel: &'a AtomicBool,
    on_progress: &'a P,
    start: Instant,
    last_emit_ms: AtomicU64,
    files_total: u64,
    bytes_total: u64,
    dirs_total: u64,
    files_deleted: AtomicU64,
    bytes_deleted: AtomicU64,
    dirs_deleted: AtomicU64,
    methods: [AtomicU64; 4],
    failures: Mutex<Vec<Failure>>,
}

impl<'a, P: Fn(&Progress) + Sync> Ctx<'a, P> {
    fn record_success(&self, m: DeleteMethod, size: u64, is_dir: bool) {
        if is_dir {
            self.dirs_deleted.fetch_add(1, Ordering::Relaxed);
        } else {
            self.files_deleted.fetch_add(1, Ordering::Relaxed);
            self.bytes_deleted.fetch_add(size, Ordering::Relaxed);
        }
        self.methods[method_index(m)].fetch_add(1, Ordering::Relaxed);
    }

    fn record_failure(&self, path: PathBuf, code: u32) {
        if let Ok(mut v) = self.failures.lock() {
            v.push(Failure {
                path,
                code,
                message: sys::win32_message(code),
            });
        }
    }

    fn snapshot(&self, current: &Path) -> Progress {
        Progress {
            files_deleted: self.files_deleted.load(Ordering::Relaxed),
            files_total: self.files_total,
            bytes_deleted: self.bytes_deleted.load(Ordering::Relaxed),
            bytes_total: self.bytes_total,
            dirs_deleted: self.dirs_deleted.load(Ordering::Relaxed),
            dirs_total: self.dirs_total,
            current: sys::display_path(current),
            elapsed: self.start.elapsed(),
        }
    }

    /// 节流推送：距上次推送不足 100 ms 就直接返回
    fn maybe_emit(&self, current: &Path) {
        let now = self.start.elapsed().as_millis() as u64;
        let last = self.last_emit_ms.load(Ordering::Relaxed);
        if now.saturating_sub(last) < PROGRESS_INTERVAL.as_millis() as u64 {
            return;
        }
        if self
            .last_emit_ms
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            (self.on_progress)(&self.snapshot(current));
        }
    }

    /// 惰性路径节流推送：仅在 100 ms 窗口真正命中时才构造完整路径，避免热路径逐文件堆分配。
    fn maybe_emit_with<F>(&self, current: F)
    where
        F: FnOnce() -> PathBuf,
    {
        let now = self.start.elapsed().as_millis() as u64;
        let last = self.last_emit_ms.load(Ordering::Relaxed);
        if now.saturating_sub(last) < PROGRESS_INTERVAL.as_millis() as u64 {
            return;
        }
        if self
            .last_emit_ms
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            let path = current();
            (self.on_progress)(&self.snapshot(&path));
        }
    }

    fn emit_now(&self, current: &Path) {
        (self.on_progress)(&self.snapshot(current));
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// 执行删除计划。`cancel` 置位后尽快停止，并返回已完成部分。
pub fn execute<P>(
    plan: &Plan,
    opts: &ExecOptions,
    cancel: &AtomicBool,
    on_progress: &P,
) -> ExecReport
where
    P: Fn(&Progress) + Sync,
{
    let start = Instant::now();
    let ctx = Ctx {
        cancel,
        on_progress,
        start,
        last_emit_ms: AtomicU64::new(0),
        files_total: plan.total_files(),
        bytes_total: plan.total_bytes(),
        dirs_total: plan.total_dirs(),
        files_deleted: AtomicU64::new(0),
        bytes_deleted: AtomicU64::new(0),
        dirs_deleted: AtomicU64::new(0),
        methods: [
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
        ],
        failures: Mutex::new(Vec::new()),
    };

    // 构建目录依赖 DAG：每个目录的待完成计数 = 本目录文件分片数 + 直接子目录数。
    // 当任意目录计数归零时，当前 worker 顺手沿父链自底向上删除所有已清空祖先目录：
    // - 整个执行期仅建一次线程池，消除按深度逐层建/毁线程与全局同步屏障；
    // - 超过 BIG_DIR_SHARD_THRESHOLD 的扁平大目录自动切片（上限 4 并发），不再退化为单线程。
    let threads_req = opts.threads.clamp(1, 32);
    let mut path_to_idx: HashMap<&Path, usize> = HashMap::with_capacity(plan.dirs.len());
    for (idx, listing) in plan.dirs.iter().enumerate() {
        path_to_idx.insert(listing.path.as_path(), idx);
    }

    let mut parent: Vec<Option<usize>> = vec![None; plan.dirs.len()];
    let mut child_counts: Vec<usize> = vec![0; plan.dirs.len()];
    for (idx, listing) in plan.dirs.iter().enumerate() {
        if let Some(p) = listing.path.parent() {
            if let Some(&p_idx) = path_to_idx.get(p) {
                if p_idx != idx {
                    parent[idx] = Some(p_idx);
                    child_counts[p_idx] += 1;
                }
            }
        }
    }

    let max_dir_shards = threads_req.clamp(1, BIG_DIR_MAX_SHARDS);
    let mut remaining: Vec<AtomicUsize> = Vec::with_capacity(plan.dirs.len());
    let mut units: Vec<WorkItem> = Vec::with_capacity(plan.dirs.len() + plan.files.len());

    for (idx, listing) in plan.dirs.iter().enumerate() {
        let n = listing.entries.len();
        let file_shards = if n == 0 {
            0
        } else if n > BIG_DIR_SHARD_THRESHOLD && max_dir_shards > 1 {
            let shards = (n / BIG_DIR_MIN_CHUNK).clamp(2, max_dir_shards);
            let chunk = n.div_ceil(shards);
            let mut count = 0usize;
            let mut slice_start = 0usize;
            while slice_start < n {
                let slice_end = (slice_start + chunk).min(n);
                units.push(WorkItem::DirSlice {
                    dir_idx: idx,
                    start: slice_start,
                    end: slice_end,
                });
                count += 1;
                slice_start = slice_end;
            }
            count
        } else {
            units.push(WorkItem::DirSlice {
                dir_idx: idx,
                start: 0,
                end: n,
            });
            1
        };

        // 过滤模式只删匹配文件、目录一律保留：不建立目录删除依赖
        let pending = if plan.filtered {
            0
        } else {
            file_shards + child_counts[idx]
        };
        remaining.push(AtomicUsize::new(pending));
        if !plan.filtered && pending == 0 {
            units.push(WorkItem::EmptyDir(idx));
        }
    }
    units.extend(plan.files.iter().map(WorkItem::File));

    let next = AtomicUsize::new(0);
    let threads = threads_req.min(units.len().max(1));

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut scratch = sys::DeleteScratch::with_capacity(64);
                loop {
                    if ctx.cancelled() {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= units.len() {
                        return;
                    }
                    match units[i] {
                        WorkItem::DirSlice {
                            dir_idx,
                            start,
                            end,
                        } => {
                            let completed = delete_dir_slice(
                                &ctx,
                                &plan.dirs[dir_idx],
                                start..end,
                                &mut scratch,
                            );
                            if completed
                                && !plan.filtered
                                && remaining[dir_idx].fetch_sub(1, Ordering::AcqRel) == 1
                            {
                                remove_ready_dir_chain(&ctx, plan, &parent, &remaining, dir_idx);
                            }
                        }
                        WorkItem::EmptyDir(dir_idx) => {
                            remove_ready_dir_chain(&ctx, plan, &parent, &remaining, dir_idx);
                        }
                        WorkItem::File(f) => {
                            match sys::delete_one(None, "", &f.path, f.is_dir) {
                                Ok(m) => ctx.record_success(m, f.size, f.is_dir),
                                Err(e) => ctx.record_failure(f.path.clone(), e.code),
                            }
                            ctx.maybe_emit(&f.path);
                        }
                    }
                }
            });
        }
    });

    let cancelled = ctx.cancelled();
    let last: PathBuf = plan
        .dirs
        .last()
        .map(|l| l.path.clone())
        .or_else(|| plan.files.last().map(|f| f.path.clone()))
        .unwrap_or_default();
    ctx.emit_now(&last);

    let failures = ctx.failures.into_inner().unwrap_or_default();
    ExecReport {
        files_deleted: ctx.files_deleted.load(Ordering::Relaxed),
        dirs_deleted: ctx.dirs_deleted.load(Ordering::Relaxed),
        bytes_deleted: ctx.bytes_deleted.load(Ordering::Relaxed),
        failures,
        cancelled,
        elapsed: start.elapsed(),
        methods: [
            ctx.methods[0].load(Ordering::Relaxed),
            ctx.methods[1].load(Ordering::Relaxed),
            ctx.methods[2].load(Ordering::Relaxed),
            ctx.methods[3].load(Ordering::Relaxed),
        ],
    }
}

/// 删除目录下 `[range]` 区间的文件项。返回 `true` 表示完整走完（未中途取消）。
/// 注意：目录句柄在函数返回前关闭，保证后续立即删该目录本身时不会自锁。
fn delete_dir_slice<P>(
    ctx: &Ctx<'_, P>,
    listing: &Listing,
    range: Range<usize>,
    scratch: &mut sys::DeleteScratch,
) -> bool
where
    P: Fn(&Progress) + Sync,
{
    let slice = &listing.entries[range];
    if slice.is_empty() {
        return true;
    }

    // 目录句柄开一次，子项用相对名删除：省掉每项的完整路径解析与路径拼接分配
    if let Ok(handle) = sys::open_dir(&listing.path) {
        for entry in slice {
            if ctx.cancelled() {
                return false;
            }
            match sys::delete_relative(&handle, &entry.name, entry.is_dir, scratch, || {
                listing.path.join(&entry.name)
            }) {
                Ok(m) => {
                    let size = if entry.is_dir { 0 } else { entry.size };
                    ctx.record_success(m, size, entry.is_dir);
                }
                Err(e) => ctx.record_failure(listing.path.join(&entry.name), e.code),
            }
            ctx.maybe_emit_with(|| listing.path.join(&entry.name));
        }
        return true;
    }

    // 目录句柄打开失败时回落到全路径删除
    for entry in slice {
        if ctx.cancelled() {
            return false;
        }
        let full = listing.path.join(&entry.name);
        match sys::delete_one(None, "", &full, entry.is_dir) {
            Ok(m) => {
                let size = if entry.is_dir { 0 } else { entry.size };
                ctx.record_success(m, size, entry.is_dir);
            }
            Err(e) => ctx.record_failure(full.clone(), e.code),
        }
        ctx.maybe_emit(&full);
    }
    true
}

/// 沿 DAG 父链自底向上删除所有引用计数归零的空目录。
fn remove_ready_dir_chain<P>(
    ctx: &Ctx<'_, P>,
    plan: &Plan,
    parent: &[Option<usize>],
    remaining: &[AtomicUsize],
    start_idx: usize,
) where
    P: Fn(&Progress) + Sync,
{
    let mut cur = start_idx;
    loop {
        if ctx.cancelled() {
            return;
        }
        delete_dir_one(ctx, &plan.dirs[cur].path);
        let Some(p_idx) = parent[cur] else {
            return;
        };
        if remaining[p_idx].fetch_sub(1, Ordering::AcqRel) == 1 {
            cur = p_idx;
        } else {
            return;
        }
    }
}

/// 删除单个目录并上报结果。
fn delete_dir_one<P>(ctx: &Ctx<'_, P>, path: &Path)
where
    P: Fn(&Progress) + Sync,
{
    match sys::delete_one(None, "", path, true) {
        Ok(m) => ctx.record_success(m, 0, true),
        Err(e) => {
            // 目录非空通常是内部文件删除失败的连带结果，不重复上报
            if e.code != 145 {
                ctx.record_failure(path.to_path_buf(), e.code);
            }
        }
    }
    ctx.maybe_emit(path);
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    fn scratch(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fd-core-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn build_tree(root: &Path) {
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        fs::write(root.join("f0.bin"), vec![7u8; 100]).unwrap();
        fs::write(root.join("a").join("f1.bin"), vec![7u8; 200]).unwrap();
        fs::write(root.join("a").join("b").join("f2.bin"), vec![7u8; 300]).unwrap();
    }

    #[test]
    fn percent_includes_directories() {
        // 文件阶段刚走完、目录阶段尚未开始时，进度不能是 100%
        let files_done = Progress {
            files_total: 10,
            files_deleted: 10,
            dirs_total: 4,
            dirs_deleted: 0,
            ..Default::default()
        };
        assert!(files_done.percent() < 100.0);
        assert!((files_done.percent() - 1000.0 / 14.0).abs() < 1e-9);

        let all_done = Progress {
            dirs_deleted: 4,
            ..files_done
        };
        assert_eq!(all_done.percent(), 100.0);

        // 空计划仍视为完成
        assert_eq!(Progress::default().percent(), 100.0);
    }

    #[test]
    fn plan_counts_tree() {
        let root = scratch("plan").join("tree");
        build_tree(&root);

        let p = plan(std::slice::from_ref(&root));
        assert!(!p.is_blocked());
        assert_eq!(p.total_files(), 3);
        assert_eq!(p.total_bytes(), 600);
        assert_eq!(p.total_dirs(), 3);
        assert!(p.scan_errors.is_empty());

        fs::remove_dir_all(root.parent().unwrap()).ok();
    }

    #[test]
    fn plan_blocks_protected_targets() {
        let p = plan(&[PathBuf::from(r"C:\")]);
        assert!(p.is_blocked());
        assert!(p.total_files() == 0);
    }

    #[test]
    fn execute_removes_everything() {
        let base = scratch("exec");
        let root = base.join("tree");
        build_tree(&root);

        let p = plan(std::slice::from_ref(&root));
        let cancel = AtomicBool::new(false);
        let seen = Mutex::new(0usize);
        let report = execute(
            &p,
            &ExecOptions { threads: 4 },
            &cancel,
            &|_pr: &Progress| {
                *seen.lock().unwrap() += 1;
            },
        );

        assert!(!report.cancelled);
        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, 3);
        assert_eq!(report.bytes_deleted, 600);
        assert_eq!(report.dirs_deleted, 3);
        assert!(!root.exists(), "root should be gone");
        assert!(
            *seen.lock().unwrap() >= 1,
            "progress must fire at least once"
        );

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_deletes_readonly_via_ignore_flag() {
        let base = scratch("ro");
        let root = base.join("tree");
        fs::create_dir_all(&root).unwrap();
        let f = root.join("locked.txt");
        fs::write(&f, b"data").unwrap();
        let mut perm = fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&f, perm).unwrap();

        let p = plan(std::slice::from_ref(&root));
        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 2 }, &cancel, &|_: &Progress| {});

        assert!(
            report.failures.is_empty(),
            "只读文件应由 IGNORE_READONLY 一次删除：{:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, 1);
        assert!(!root.exists());

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_stops_when_cancelled() {
        let base = scratch("cancel");
        let root = base.join("tree");
        build_tree(&root);

        let p = plan(std::slice::from_ref(&root));
        let cancel = AtomicBool::new(true); // 一开始就取消
        let report = execute(&p, &ExecOptions { threads: 2 }, &cancel, &|_: &Progress| {});

        assert!(report.cancelled);
        assert_eq!(report.files_deleted, 0);
        assert!(root.exists(), "取消后目标必须原样保留");

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn plan_treats_single_file_as_file() {
        let base = scratch("single");
        let f = base.join("one.txt");
        fs::write(&f, b"abc").unwrap();

        let p = plan(std::slice::from_ref(&f));
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.total_files(), 1);
        assert!(p.dirs.is_empty());

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 1 }, &cancel, &|_: &Progress| {});
        assert!(report.failures.is_empty());
        assert!(!f.exists());

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_removes_tree_with_junction_without_touching_target() {
        let base = scratch("junction");
        let victim = base.join("victim");
        let external = base.join("external_keep");
        fs::create_dir_all(&victim).unwrap();
        fs::create_dir_all(&external).unwrap();
        let keep_file = external.join("precious.txt");
        fs::write(&keep_file, b"do not delete").unwrap();
        fs::write(victim.join("normal.txt"), b"ok").unwrap();

        let link = victim.join("link_to_external");
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&external)
            .status()
            .expect("mklink /J should run");
        assert!(st.success());

        let p = plan(std::slice::from_ref(&victim));
        assert_eq!(p.stats.reparse, 1);

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 2 }, &cancel, &|_: &Progress| {});
        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert!(!victim.exists(), "victim tree must be removed");
        assert!(external.exists(), "external junction target must survive");
        assert!(keep_file.exists(), "file in junction target must survive");

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn stage_plan_moves_immediately_and_execute_purges_remapped_tree() {
        let base = scratch("stage");
        let root = base.join("tree");
        build_tree(&root);

        let mut p = plan(std::slice::from_ref(&root));
        let staged = stage_plan(&mut p);

        assert!(
            staged.all_staged(),
            "directory should be staged on same volume"
        );
        assert!(
            !root.exists(),
            "original directory must vanish immediately after stage_plan"
        );
        assert!(
            staged.staged[0].staged.exists(),
            "staged directory should exist before purge"
        );

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 4 }, &cancel, &|_: &Progress| {});
        cleanup_empty_trash_containers(&staged);

        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, 3);
        assert_eq!(report.dirs_deleted, 3);
        assert!(
            !staged.staged[0].staged.exists(),
            "staged directory must be completely purged"
        );

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_deletes_large_flat_dir_via_sharding() {
        let base = scratch("flat-shard");
        let root = base.join("flat");
        fs::create_dir_all(&root).unwrap();
        let count = BIG_DIR_SHARD_THRESHOLD + 200;
        for i in 0..count {
            fs::write(root.join(format!("item_{i:04}.tmp")), b"x").unwrap();
        }

        let p = plan(std::slice::from_ref(&root));
        assert_eq!(p.total_files(), count as u64);
        assert_eq!(p.total_dirs(), 1);

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 4 }, &cancel, &|_: &Progress| {});
        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, count as u64);
        assert_eq!(report.dirs_deleted, 1);
        assert!(!root.exists());

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_deletes_empty_and_deep_nested_dirs_via_dag() {
        let base = scratch("dag-empty");
        let root = base.join("tree");
        fs::create_dir_all(root.join("empty_a").join("empty_b").join("empty_c")).unwrap();
        fs::create_dir_all(root.join("mixed").join("leaf_empty")).unwrap();
        fs::create_dir_all(root.join("mixed").join("leaf_files")).unwrap();
        fs::write(root.join("mixed").join("leaf_files").join("a.txt"), b"123").unwrap();

        let p = plan(std::slice::from_ref(&root));
        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 4 }, &cancel, &|_: &Progress| {});

        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, 1);
        assert_eq!(report.dirs_deleted, p.total_dirs());
        assert!(
            !root.exists(),
            "all empty and nested dirs must be removed by DAG"
        );

        fs::remove_dir_all(&base).ok();
    }

    fn filter_spec_txt_over_500() -> FilterSpec {
        FilterSpec {
            min_size: Some(500),
            extensions: vec!["txt".into()],
            ..Default::default()
        }
    }

    #[test]
    fn filter_only_matches_files_and_preserves_dirs_and_unmatched() {
        let base = scratch("filter-match");
        let root = base.join("tree");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.bin"), vec![7u8; 100]).unwrap();
        fs::write(root.join("big.txt"), vec![7u8; 1000]).unwrap();
        fs::write(root.join("small.txt"), vec![7u8; 10]).unwrap();
        fs::write(root.join("sub").join("c.txt"), vec![7u8; 2000]).unwrap();
        fs::write(root.join("sub").join("keep.md"), vec![7u8; 5]).unwrap();

        let filter = filter_spec_txt_over_500();
        let p = plan_with_filter(std::slice::from_ref(&root), 2, Some(&filter), &|_| {});

        assert!(p.filtered);
        assert_eq!(p.total_files(), 2, "仅 big.txt 与 sub/c.txt 匹配");
        assert_eq!(p.total_bytes(), 3000);
        assert_eq!(p.total_dirs(), 0, "过滤模式不删除目录");
        assert_eq!(p.filtered_out, 3, "a.bin / small.txt / keep.md 未匹配");
        assert_eq!(p.filtered_out_bytes, 115);

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 4 }, &cancel, &|_: &Progress| {});

        assert!(
            report.failures.is_empty(),
            "failures: {:?}",
            report.failures
        );
        assert_eq!(report.files_deleted, 2);
        assert_eq!(report.dirs_deleted, 0);
        assert!(!root.join("big.txt").exists());
        assert!(!root.join("sub").join("c.txt").exists());
        assert!(root.join("a.bin").exists(), "未匹配文件必须保留");
        assert!(root.join("small.txt").exists());
        assert!(root.join("sub").join("keep.md").exists());
        assert!(root.join("sub").exists(), "目录结构必须保留");
        assert!(root.exists(), "根目录必须保留");

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn filter_with_no_matches_deletes_nothing() {
        let base = scratch("filter-none");
        let root = base.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), b"hello").unwrap();

        let filter = FilterSpec {
            extensions: vec!["txt".into()],
            ..Default::default()
        };
        let p = plan_with_filter(std::slice::from_ref(&root), 2, Some(&filter), &|_| {});
        assert_eq!(p.total_files(), 0);
        assert_eq!(p.filtered_out, 1);

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 2 }, &cancel, &|_: &Progress| {});
        assert!(report.failures.is_empty());
        assert_eq!(report.files_deleted, 0);
        assert!(root.join("a.md").exists());
        assert!(root.exists());

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn filter_time_cutoff_compares_modified_time() {
        let base = scratch("filter-time");
        let root = base.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("old.txt"), b"old").unwrap();
        fs::write(root.join("cur.txt"), b"cur").unwrap();

        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;

        // 截止时间在未来：两个文件都“早于”它 → 都匹配
        let future = FilterSpec {
            modified_before_ms: Some(now_ms + 86_400_000),
            ..Default::default()
        };
        let p = plan_with_filter(std::slice::from_ref(&root), 1, Some(&future), &|_| {});
        assert_eq!(p.total_files(), 2);

        // 截止时间在一小时前：刚创建的文件都不匹配
        let past = FilterSpec {
            modified_before_ms: Some(now_ms - 3_600_000),
            ..Default::default()
        };
        let p = plan_with_filter(std::slice::from_ref(&root), 1, Some(&past), &|_| {});
        assert_eq!(p.total_files(), 0);
        assert_eq!(p.filtered_out, 2);

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn filter_applies_to_standalone_file_targets() {
        let base = scratch("filter-files");
        let txt = base.join("one.txt");
        let md = base.join("two.md");
        fs::write(&txt, vec![1u8; 600]).unwrap();
        fs::write(&md, vec![1u8; 600]).unwrap();

        let filter = filter_spec_txt_over_500();
        let p = plan_with_filter(&[txt.clone(), md.clone()], 1, Some(&filter), &|_| {});

        assert!(p.filtered);
        assert_eq!(p.total_files(), 1);
        assert_eq!(p.targets.len(), 1, "未匹配的独立文件不登记为目标");
        assert_eq!(p.filtered_out, 1);

        let cancel = AtomicBool::new(false);
        let report = execute(&p, &ExecOptions { threads: 1 }, &cancel, &|_: &Progress| {});
        assert!(report.failures.is_empty());
        assert!(!txt.exists());
        assert!(md.exists(), "未匹配的独立文件必须保留");

        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn stage_plan_refuses_filtered_plan() {
        let base = scratch("filter-stage");
        let root = base.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), vec![7u8; 600]).unwrap();
        fs::write(root.join("b.md"), vec![7u8; 600]).unwrap();

        let filter = filter_spec_txt_over_500();
        let mut p = plan_with_filter(std::slice::from_ref(&root), 1, Some(&filter), &|_| {});
        let staged = stage_plan(&mut p);
        assert!(staged.staged.is_empty(), "过滤计划不得整体 rename 移走");
        assert!(root.join("a.txt").exists());
        assert!(root.join("b.md").exists());

        fs::remove_dir_all(&base).ok();
    }
}
