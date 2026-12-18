//! fd-scan — 批量目录枚举与目录树统计
//!
//! 用 `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)` 一次系统调用拿回整批目录项，
//! 自带大小 / 时间戳 / FileId，无需对每个条目再 stat。
//! 目录树遍历产出 **后序** 列表（最深优先，根最后），直接作为删除计划的执行顺序。

use fd_sys as sys;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

/// 扫描进度推送节流间隔（毫秒）
const PROGRESS_INTERVAL_MS: u64 = 100;

/// 单个目录项
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    /// 重解析点（junction / symlink / 云占位）：只删链接本身，绝不递归
    pub is_reparse: bool,
    pub is_readonly: bool,
    pub is_system: bool,
    pub size: u64,
    /// FILETIME
    pub last_write: i64,
}

/// 单个 worker 的产出：(目录列表, 统计, 错误)
type WorkerPart = (Vec<Listing>, Stats, Vec<(PathBuf, u32)>);

/// 一个目录的枚举结果（`entries` 只含可删除项，不含普通子目录）
#[derive(Debug, Clone)]
pub struct Listing {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub readonly: u64,
    pub system: u64,
    pub reparse: u64,
}

#[derive(Debug, Default)]
pub struct WalkOutcome {
    /// 后序：最深目录在前，根目录在最后
    pub dirs: Vec<Listing>,
    pub stats: Stats,
    /// (路径, Win32 错误码)
    pub errors: Vec<(PathBuf, u32)>,
}

const BUF_SIZE: usize = 256 * 1024;

fn to_entry(raw: sys::RawEntry) -> Entry {
    Entry {
        is_dir: raw.is_dir(),
        is_reparse: raw.is_reparse_point(),
        is_readonly: raw.is_readonly(),
        is_system: raw.attributes & sys::FILE_ATTRIBUTE_SYSTEM != 0,
        size: raw.size,
        last_write: raw.last_write,
        name: raw.name,
    }
}

/// 列单个目录。`entries` 分出三类：
/// - 普通文件 → 可删项
/// - 重解析点（含目录型）→ 可删项，但不递归
/// - 普通子目录 → 返回在 `subdirs` 中，由调用方递归
pub fn list_dir(dir: &Path, buf: &mut [u8]) -> Result<(Vec<Entry>, Vec<String>), u32> {
    let handle = sys::open_dir(dir)?;
    let raws = sys::list_dir_raw(&handle, buf)?;

    let mut entries = Vec::with_capacity(raws.len());
    let mut subdirs = Vec::new();
    for raw in raws {
        if raw.is_dir() && !raw.is_reparse_point() {
            subdirs.push(raw.name);
        } else {
            entries.push(to_entry(raw));
        }
    }
    Ok((entries, subdirs))
}

/// 扫描进度快照（用于 UI 显示「已扫描 N 个文件」）
#[derive(Debug, Clone, Copy, Default)]
pub struct ScanProgress {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

#[derive(Default)]
struct Counters {
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
}

fn emit_progress(
    c: &Counters,
    start: Instant,
    last: &AtomicU64,
    cb: &(dyn Fn(ScanProgress) + Sync),
    force: bool,
) {
    let now = start.elapsed().as_millis() as u64;
    let prev = last.load(Ordering::Relaxed);
    if !force {
        if now.saturating_sub(prev) < PROGRESS_INTERVAL_MS {
            return;
        }
        if last
            .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
    } else {
        last.store(now, Ordering::Relaxed);
    }
    cb(ScanProgress {
        files: c.files.load(Ordering::Relaxed),
        dirs: c.dirs.load(Ordering::Relaxed),
        bytes: c.bytes.load(Ordering::Relaxed),
    });
}

/// 遍历整棵树，产出后序删除计划（单线程，等价于 threads=1）
pub fn walk(root: &Path) -> WalkOutcome {
    walk_with_progress(root, 1, &|_| {})
}

struct QueueState {
    dirs: Vec<PathBuf>,
    inflight: usize,
}

/// 并行遍历整棵树（动态工作队列 + Condvar）。
///
/// 当某个目录发现多个子目录时，本地沿第一个子目录继续深度遍历（零锁），
/// 其余子目录动态推入共享队列唤醒空闲 worker —— 即使顶层只有一个子目录
/// （如 `project/node_modules/...`），下层分叉也能立刻打满并行度。
/// 收尾按路径深度降序排序，保证子目录一定排在父目录之前（后序性质）。
pub fn walk_with_progress(
    root: &Path,
    threads: usize,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> WalkOutcome {
    let mut outcome = WalkOutcome::default();

    let attrs = sys::file_attributes(root);
    let is_reparse =
        attrs != sys::INVALID_FILE_ATTRIBUTES && attrs & sys::FILE_ATTRIBUTE_REPARSE_POINT != 0;
    let is_dir =
        attrs != sys::INVALID_FILE_ATTRIBUTES && attrs & sys::FILE_ATTRIBUTE_DIRECTORY != 0;
    if !is_dir || is_reparse {
        // 目标是文件或链接本身：不进树，交给执行器按项删除
        return outcome;
    }

    let counters = Counters::default();
    let start = Instant::now();
    let last_emit = AtomicU64::new(0);

    // 根目录先单独处理，拿到顶层子目录作为初始任务
    let mut buf = vec![0u8; BUF_SIZE];
    let (root_entries, root_subdirs) = match list_dir(root, &mut buf) {
        Ok(v) => v,
        Err(code) => {
            outcome.errors.push((root.to_path_buf(), code));
            return outcome;
        }
    };

    let mut stats = Stats::default();
    let mut listings = Vec::new();
    count_entries(&root_entries, &mut stats, &counters);
    stats.dirs += 1;
    counters.dirs.fetch_add(1, Ordering::Relaxed);
    listings.push(Listing {
        path: root.to_path_buf(),
        entries: root_entries,
    });
    emit_progress(&counters, start, &last_emit, on_progress, true);

    if !root_subdirs.is_empty() {
        let initial_dirs: Vec<PathBuf> = root_subdirs.into_iter().map(|n| root.join(n)).collect();
        let queue = (
            Mutex::new(QueueState {
                dirs: initial_dirs,
                inflight: 0,
            }),
            Condvar::new(),
        );
        let workers = threads.clamp(1, 32);
        let parts: Mutex<Vec<WorkerPart>> = Mutex::new(Vec::new());

        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut local_listings: Vec<Listing> = Vec::new();
                    let mut local_stats = Stats::default();
                    let mut local_errors: Vec<(PathBuf, u32)> = Vec::new();
                    let mut local_buf = vec![0u8; BUF_SIZE];

                    // 从共享队列领取首个任务
                    let mut current = {
                        let mut st = queue.0.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(d) = st.dirs.pop() {
                                st.inflight += 1;
                                break Some(d);
                            }
                            if st.inflight == 0 {
                                break None;
                            }
                            st = queue.1.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                    };

                    while let Some(dir) = current {
                        match list_dir(&dir, &mut local_buf) {
                            Ok((entries, subdirs)) => {
                                count_entries(&entries, &mut local_stats, &counters);
                                local_stats.dirs += 1;
                                counters.dirs.fetch_add(1, Ordering::Relaxed);
                                let mut sub_iter = subdirs.into_iter();
                                let next_local = sub_iter.next().map(|first| dir.join(first));
                                let extra: Vec<PathBuf> = sub_iter.map(|n| dir.join(n)).collect();

                                local_listings.push(Listing { path: dir, entries });
                                emit_progress(&counters, start, &last_emit, on_progress, false);

                                if !extra.is_empty() {
                                    let mut st = queue.0.lock().unwrap_or_else(|e| e.into_inner());
                                    st.dirs.extend(extra);
                                    queue.1.notify_all();
                                }
                                if let Some(next_dir) = next_local {
                                    // 本地沿首分支继续深度遍历，零锁开销
                                    current = Some(next_dir);
                                    continue;
                                }
                            }
                            Err(code) => {
                                local_errors.push((dir, code));
                            }
                        }

                        // 当前分支结束：释放 inflight 并尝试直接领取下一个任务
                        let mut st = queue.0.lock().unwrap_or_else(|e| e.into_inner());
                        st.inflight -= 1;
                        current = loop {
                            if let Some(d) = st.dirs.pop() {
                                st.inflight += 1;
                                break Some(d);
                            }
                            if st.inflight == 0 {
                                queue.1.notify_all();
                                break None;
                            }
                            st = queue.1.wait(st).unwrap_or_else(|e| e.into_inner());
                        };
                    }

                    if !local_listings.is_empty() || !local_errors.is_empty() {
                        if let Ok(mut p) = parts.lock() {
                            p.push((local_listings, local_stats, local_errors));
                        }
                    }
                });
            }
        });

        for (l, s, e) in parts.into_inner().unwrap_or_default() {
            listings.extend(l);
            stats.files += s.files;
            stats.dirs += s.dirs;
            stats.bytes += s.bytes;
            stats.readonly += s.readonly;
            stats.system += s.system;
            stats.reparse += s.reparse;
            outcome.errors.extend(e);
        }
    }

    // 后序：深度降序 → 子目录必先于父目录
    listings.sort_by_key(|l| std::cmp::Reverse(depth(&l.path)));
    emit_progress(&counters, start, &last_emit, on_progress, true);

    outcome.dirs = listings;
    outcome.stats = stats;
    outcome
}

fn depth(p: &Path) -> usize {
    p.components().count()
}

fn count_entries(entries: &[Entry], stats: &mut Stats, counters: &Counters) {
    let mut files = 0u64;
    let mut dirs = 0u64;
    let mut bytes = 0u64;
    for e in entries {
        if e.is_dir {
            dirs += 1;
            stats.dirs += 1;
        } else {
            files += 1;
            bytes += e.size;
            stats.files += 1;
            stats.bytes += e.size;
        }
        if e.is_readonly {
            stats.readonly += 1;
        }
        if e.is_system {
            stats.system += 1;
        }
        if e.is_reparse {
            stats.reparse += 1;
        }
    }
    counters.files.fetch_add(files, Ordering::Relaxed);
    counters.dirs.fetch_add(dirs, Ordering::Relaxed);
    counters.bytes.fetch_add(bytes, Ordering::Relaxed);
}

/// 单目录条目数（用于 UI 浏览，不做递归）
pub fn list_for_browse(dir: &Path) -> Result<Vec<Entry>, u32> {
    let mut buf = vec![0u8; BUF_SIZE];
    let handle = sys::open_dir(dir)?;
    let raws = sys::list_dir_raw(&handle, &mut buf)?;
    Ok(raws.into_iter().map(to_entry).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fd-scan-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn lists_files_and_subdirs_separately() {
        let root = scratch("list");
        fs::write(root.join("a.txt"), b"hello").unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub").join("b.txt"), b"xy").unwrap();

        let mut buf = vec![0u8; BUF_SIZE];
        let (entries, subdirs) = list_dir(&root, &mut buf).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(entries[0].size, 5);
        assert!(!entries[0].is_dir);
        assert_eq!(subdirs, vec!["sub".to_string()]);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn walk_is_post_order_and_counts() {
        let root = scratch("walk");
        fs::create_dir_all(root.join("d1").join("d2")).unwrap();
        fs::write(root.join("f0.bin"), vec![0u8; 10]).unwrap();
        fs::write(root.join("d1").join("f1.bin"), vec![0u8; 20]).unwrap();
        fs::write(root.join("d1").join("d2").join("f2.bin"), vec![0u8; 30]).unwrap();

        let out = walk(&root);

        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        assert_eq!(out.stats.files, 3);
        assert_eq!(out.stats.bytes, 60);
        // root, d1, d2 三个目录
        assert_eq!(out.stats.dirs, 3);

        // 后序：d2 必须排在 d1 之前，roots 最后
        let order: Vec<String> = out
            .dirs
            .iter()
            .map(|l| l.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let pos = |n: &str| order.iter().position(|x| x == n).unwrap();
        assert!(pos("d2") < pos("d1"), "d2 must come before d1: {order:?}");
        let root_name = root.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            order.last().unwrap(),
            &root_name,
            "root must be last: {order:?}"
        );
        assert_eq!(out.dirs.len(), 3, "root + d1 + d2: {order:?}");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    #[allow(clippy::permissions_set_readonly_false)] // Windows 上清除只读位是有效操作
    fn walk_counts_readonly_attributes() {
        let root = scratch("ro");
        let f = root.join("r.txt");
        fs::write(&f, b"x").unwrap();
        let mut perm = fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&f, perm).unwrap();

        let out = walk(&root);
        assert_eq!(out.stats.files, 1);
        assert_eq!(out.stats.readonly, 1);

        let mut perm = fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(false);
        fs::set_permissions(&f, perm).unwrap();
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn browse_lists_everything_including_dirs() {
        let root = scratch("browse");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.txt"), b"z").unwrap();

        let items = list_for_browse(&root).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|e| e.name == "sub" && e.is_dir));
        assert!(items.iter().any(|e| e.name == "a.txt" && !e.is_dir));

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn parallel_walk_matches_serial() {
        let root = scratch("par");
        // 造一个宽且深的树：8 个顶层目录 × 3 层
        for a in 0..8 {
            for b in 0..3 {
                let d = root.join(format!("g{a}")).join(format!("s{b}"));
                fs::create_dir_all(&d).unwrap();
                for f in 0..5 {
                    fs::write(d.join(format!("f{f}.bin")), vec![1u8; 16]).unwrap();
                }
            }
        }

        let serial = walk_with_progress(&root, 1, &|_| {});
        let par = walk_with_progress(&root, 8, &|_| {});

        assert_eq!(serial.stats.files, par.stats.files);
        assert_eq!(serial.stats.dirs, par.stats.dirs);
        assert_eq!(serial.stats.bytes, par.stats.bytes);
        assert_eq!(serial.dirs.len(), par.dirs.len());
        assert!(par.errors.is_empty());

        // 并行版依然必须满足后序：每个父目录排在其子目录之后
        let depths: Vec<usize> = par
            .dirs
            .iter()
            .map(|l| l.path.components().count())
            .collect();
        assert!(
            depths.windows(2).all(|w| w[0] >= w[1]),
            "后序被破坏：{depths:?}"
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_progress_is_reported() {
        let root = scratch("prog");
        for a in 0..4 {
            let d = root.join(format!("p{a}"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("x.bin"), b"12345").unwrap();
        }

        let last = Mutex::new(ScanProgress::default());
        let out = walk_with_progress(&root, 4, &|p| {
            *last.lock().unwrap() = p;
        });
        let seen = *last.lock().unwrap();

        assert_eq!(seen.files, out.stats.files);
        assert_eq!(seen.dirs, out.stats.dirs);
        assert_eq!(seen.files, 4);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn dynamic_parallel_walk_handles_single_top_branch_tree() {
        let root = scratch("narrow");
        // 顶层只有一个子目录，深层再分叉（旧版会退化为单线程）
        let neck = root.join("only_child").join("node_modules");
        for pkg in 0..16 {
            let d = neck.join(format!("pkg_{pkg:02}")).join("dist");
            fs::create_dir_all(&d).unwrap();
            for f in 0..3 {
                fs::write(d.join(format!("f{f}.js")), b"code").unwrap();
            }
        }

        let serial = walk_with_progress(&root, 1, &|_| {});
        let par = walk_with_progress(&root, 8, &|_| {});

        assert_eq!(serial.stats.files, par.stats.files);
        assert_eq!(serial.stats.dirs, par.stats.dirs);
        assert_eq!(serial.stats.bytes, par.stats.bytes);
        assert_eq!(par.stats.files, 48);
        assert!(par.errors.is_empty());

        fs::remove_dir_all(&root).ok();
    }
}
