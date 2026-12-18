//! fd-core — 删除引擎
//!
//! 三阶段流水：**枚举 → 规划 → 执行**（见 docs/技术方案-快速文件删除工具.md §3.4）。
//! 关键取舍：
//! - 先枚举完再统一删，不边遍历边删（避免目录索引收缩导致漏项）
//! - 按目录分片并行，同一目录的项交给同一 worker（减少目录索引锁争用）
//! - 目录树后序删除，根目录最后
//! - 进度节流每 100 ms 推一次，绝不每文件一次回调

pub mod guard;

use fd_scan::{Listing, Stats};
use fd_sys as sys;
use fd_sys::DeleteMethod;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use guard::check_target;

/// 进度推送节流间隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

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
        self.stats.dirs
    }

    /// 需要在二次确认里提示的风险项
    pub fn risk_summary(&self) -> Vec<String> {
        let mut out = Vec::new();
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

/// 带扫描进度与并行度的规划。
///
/// `threads` 控制目录遍历并行度（1 = 串行）；
/// `on_scan` 会被节流调用（约每 100 ms 一次），并在结束时补一次最终值。
pub fn plan_with_progress(
    targets: &[PathBuf],
    threads: usize,
    on_scan: &(dyn Fn(fd_scan::ScanProgress) + Sync),
) -> Plan {
    let mut plan = Plan::default();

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

        plan.targets.push(PlanTarget {
            path: raw.clone(),
            kind,
            blocked: None,
        });

        if kind == TargetKind::Directory {
            let outcome = fd_scan::walk_with_progress(raw, threads, on_scan);
            plan.dirs.extend(outcome.dirs);
            merge_stats(&mut plan.stats, &outcome.stats);
            plan.scan_errors.extend(outcome.errors);
        } else {
            // 独立文件/链接：大小在这里取（目标数量很少，一次 metadata 可接受）
            let size = if is_dir {
                0
            } else {
                std::fs::metadata(raw).map(|m| m.len()).unwrap_or(0)
            };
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

fn merge_stats(dst: &mut Stats, src: &Stats) {
    dst.files += src.files;
    dst.dirs += src.dirs;
    dst.bytes += src.bytes;
    dst.readonly += src.readonly;
    dst.system += src.system;
    dst.reparse += src.reparse;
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

enum Unit<'a> {
    Dir(&'a Listing),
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

    // 阶段 1：并行删除文件（按目录分片 → 同一目录的项由同一 worker 处理）
    let mut units: Vec<Unit> = plan.dirs.iter().map(Unit::Dir).collect();
    units.extend(plan.files.iter().map(Unit::File));

    let next = AtomicUsize::new(0);
    let threads = opts.threads.clamp(1, 32).min(units.len().max(1));

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                if ctx.cancelled() {
                    return;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= units.len() {
                    return;
                }
                match units[i] {
                    Unit::Dir(listing) => delete_dir_files(&ctx, listing),
                    Unit::File(f) => {
                        match sys::delete_one(None, "", &f.path, f.is_dir) {
                            Ok(m) => ctx.record_success(m, f.size, f.is_dir),
                            Err(e) => ctx.record_failure(f.path.clone(), e.code),
                        }
                        ctx.maybe_emit(&f.path);
                    }
                }
            });
        }
    });

    // 阶段 2：后序删除目录。plan.dirs 按深度降序排列（同深度内互不为祖先），
    // 因此可以对「同一深度层」并行删除，父目录永远等下一层。
    let mut i = 0;
    while i < plan.dirs.len() {
        if ctx.cancelled() {
            break;
        }
        let d = path_depth(&plan.dirs[i].path);
        let mut end = i + 1;
        while end < plan.dirs.len() && path_depth(&plan.dirs[end].path) == d {
            end += 1;
        }
        let layer = &plan.dirs[i..end];
        let n = opts.threads.clamp(1, 32).min(layer.len());
        let cursor = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..n {
                s.spawn(|| loop {
                    if ctx.cancelled() {
                        return;
                    }
                    let k = cursor.fetch_add(1, Ordering::Relaxed);
                    if k >= layer.len() {
                        return;
                    }
                    delete_dir_one(&ctx, &layer[k].path);
                });
            }
        });
        i = end;
    }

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

fn delete_dir_files<P>(ctx: &Ctx<'_, P>, listing: &Listing)
where
    P: Fn(&Progress) + Sync,
{
    // 目录句柄开一次，子项用相对名删除：省掉每项的完整路径解析
    let handle = sys::open_dir(&listing.path).ok();

    for entry in &listing.entries {
        if ctx.cancelled() {
            return;
        }
        let full = listing.path.join(&entry.name);
        match sys::delete_one(handle.as_ref(), &entry.name, &full, entry.is_dir) {
            Ok(m) => {
                let size = if entry.is_dir { 0 } else { entry.size };
                ctx.record_success(m, size, entry.is_dir);
            }
            Err(e) => ctx.record_failure(full.clone(), e.code),
        }
        ctx.maybe_emit(&full);
    }
}

fn path_depth(p: &Path) -> usize {
    p.components().count()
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
}
