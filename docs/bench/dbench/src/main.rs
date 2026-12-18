//! dbench — Windows 小文件删除吞吐微基准（零外部依赖，手写 ntdll/kernel32 FFI）
//!
//! 用法: dbench run <root> <dirs> <files_per_dir> <file_size>

#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::all)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

type HANDLE = isize;
type NTSTATUS = i32;

const INVALID_HANDLE_VALUE: HANDLE = -1isize;

const DELETE: u32 = 0x0001_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
const SHARE_ALL: u32 = 0x0000_0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;

const FILE_DISPOSITION_INFORMATION_EX_CLASS: u32 = 64; // FileDispositionInformationEx
const FILE_ID_BOTH_DIR_RESTART: i32 = 11;
const FILE_ID_BOTH_DIR: i32 = 10;

// FILE_DISPOSITION_FLAG_*
const FLAG_DELETE: u32 = 0x01;
const FLAG_POSIX_SEMANTICS: u32 = 0x02;
const FLAG_IGNORE_READONLY: u32 = 0x10;

const STATUS_SUCCESS: NTSTATUS = 0;
const STATUS_OBJECT_NAME_NOT_FOUND: NTSTATUS = 0xC000_0034u32 as i32;

#[repr(C)]
struct IO_STATUS_BLOCK {
    Status: NTSTATUS,
    Information: usize,
}

#[repr(C)]
struct UNICODE_STRING {
    Length: u16,
    MaximumLength: u16,
    Buffer: *mut u16,
}

#[repr(C)]
struct OBJECT_ATTRIBUTES {
    Length: u32,
    RootDirectory: HANDLE,
    ObjectName: *mut UNICODE_STRING,
    Attributes: u32,
    SecurityDescriptor: *mut c_void,
    SecurityQualityOfService: *mut c_void,
}

#[repr(C)]
struct FILE_DISPOSITION_INFO_EX {
    Flags: u32,
}

#[repr(C)]
struct WIN32_FIND_DATAW {
    dwFileAttributes: u32,
    ftCreationTime: [u32; 2],
    ftLastAccessTime: [u32; 2],
    ftLastWriteTime: [u32; 2],
    nFileSizeHigh: u32,
    nFileSizeLow: u32,
    dwReserved0: u32,
    dwReserved1: u32,
    cFileName: [u16; 260],
    cAlternateFileName: [u16; 14],
}

#[link(name = "ntdll")]
extern "system" {
    fn NtCreateFile(
        FileHandle: *mut HANDLE,
        DesiredAccess: u32,
        ObjectAttributes: *mut OBJECT_ATTRIBUTES,
        IoStatusBlock: *mut IO_STATUS_BLOCK,
        AllocationSize: *mut i64,
        FileAttributes: u32,
        ShareAccess: u32,
        CreateDisposition: u32,
        CreateOptions: u32,
        EaBuffer: *mut c_void,
        EaLength: u32,
    ) -> NTSTATUS;

    fn NtSetInformationFile(
        FileHandle: HANDLE,
        IoStatusBlock: *mut IO_STATUS_BLOCK,
        FileInformation: *const c_void,
        Length: u32,
        FileInformationClass: u32,
    ) -> NTSTATUS;

    fn RtlNtStatusToDosError(Status: NTSTATUS) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: u32,
        dwShareMode: u32,
        lpSecurityAttributes: *mut c_void,
        dwCreationDisposition: u32,
        dwFlagsAndAttributes: u32,
        hTemplateFile: HANDLE,
    ) -> HANDLE;

    fn CloseHandle(hObject: HANDLE) -> i32;
    fn DeleteFileW(path: *const u16) -> i32;

    fn FindFirstFileW(name: *const u16, data: *mut WIN32_FIND_DATAW) -> HANDLE;
    fn FindNextFileW(h: HANDLE, data: *mut WIN32_FIND_DATAW) -> i32;
    fn FindClose(h: HANDLE) -> i32;

    fn GetFileInformationByHandleEx(h: HANDLE, class: i32, buf: *mut c_void, size: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ───────────────────────────── 删除原语 ─────────────────────────────

/// 全路径 + CreateFileW + NtSetInformationFile(FileDispositionInformationEx)
fn posix_delete_path(path: &Path) -> NTSTATUS {
    let w = wide(&path.to_string_lossy());
    unsafe {
        let h = CreateFileW(
            w.as_ptr(),
            DELETE | SYNCHRONIZE,
            SHARE_ALL,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return -1;
        }
        let mut iosb = IO_STATUS_BLOCK { Status: 0, Information: 0 };
        let mut info = FILE_DISPOSITION_INFO_EX {
            Flags: FLAG_DELETE | FLAG_POSIX_SEMANTICS | FLAG_IGNORE_READONLY,
        };
        let mut st = NtSetInformationFile(
            h,
            &mut iosb,
            &info as *const _ as *const c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
            FILE_DISPOSITION_INFORMATION_EX_CLASS,
        );
        if st != STATUS_SUCCESS {
            // 退回 0x11（POSIX + 忽略只读，不带需要独占的路径）再退回 0x03
            info.Flags = FLAG_DELETE | FLAG_POSIX_SEMANTICS;
            st = NtSetInformationFile(
                h,
                &mut iosb,
                &info as *const _ as *const c_void,
                std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                FILE_DISPOSITION_INFORMATION_EX_CLASS,
            );
        }
        CloseHandle(h);
        st
    }
}

/// 子项名相对父目录句柄删除：省掉每次的完整路径解析（多级路径 → 单次查表）
fn posix_delete_relative(dir_handle: HANDLE, name: &str) -> NTSTATUS {
    let mut name_w: Vec<u16> = name.encode_utf16().collect();
    unsafe {
        let mut us = UNICODE_STRING {
            Length: (name_w.len() * 2) as u16,
            MaximumLength: (name_w.len() * 2) as u16,
            Buffer: name_w.as_mut_ptr(),
        };
        let mut oa = OBJECT_ATTRIBUTES {
            Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: dir_handle,
            ObjectName: &mut us,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: std::ptr::null_mut(),
            SecurityQualityOfService: std::ptr::null_mut(),
        };
        let mut iosb = IO_STATUS_BLOCK { Status: 0, Information: 0 };
        let mut h: HANDLE = INVALID_HANDLE_VALUE;
        let st = NtCreateFile(
            &mut h,
            DELETE | SYNCHRONIZE,
            &mut oa,
            &mut iosb,
            std::ptr::null_mut(),
            0,
            SHARE_ALL,
            OPEN_EXISTING,
            FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null_mut(),
            0,
        );
        if st != STATUS_SUCCESS {
            return st;
        }
        let mut info = FILE_DISPOSITION_INFO_EX {
            Flags: FLAG_DELETE | FLAG_POSIX_SEMANTICS | FLAG_IGNORE_READONLY,
        };
        let st2 = NtSetInformationFile(
            h,
            &mut iosb,
            &info as *const _ as *const c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
            FILE_DISPOSITION_INFORMATION_EX_CLASS,
        );
        if st2 != STATUS_SUCCESS {
            info.Flags = FLAG_DELETE | FLAG_POSIX_SEMANTICS;
            let _ = NtSetInformationFile(
                h,
                &mut iosb,
                &info as *const _ as *const c_void,
                std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                FILE_DISPOSITION_INFORMATION_EX_CLASS,
            );
        }
        CloseHandle(h);
        st2
    }
}

fn win32_delete_path(path: &Path) -> i32 {
    let w = wide(&path.to_string_lossy());
    unsafe { DeleteFileW(w.as_ptr()) }
}

fn open_dir_handle(path: &Path) -> HANDLE {
    let w = wide(&path.to_string_lossy());
    unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            SHARE_ALL,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            0,
        )
    }
}

// ───────────────────────────── 并行执行器 ─────────────────────────────

fn run_parallel<F>(items: &[F], threads: usize, f: &(impl Fn(&F) -> bool + Sync))
where
    F: Sync,
{
    if threads <= 1 {
        for it in items {
            f(it);
        }
        return;
    }
    let chunk = (items.len() + threads - 1) / threads.max(1);
    std::thread::scope(|s| {
        for part in items.chunks(chunk.max(1)) {
            s.spawn(move || {
                for it in part {
                    f(it);
                }
            });
        }
    });
}

// ───────────────────────────── 建树 / 枚举 ─────────────────────────────

fn build_tree(root: &Path, dirs: usize, per_dir: usize, size: usize) {
    let _ = std::fs::remove_dir_all(root);
    let payload = vec![0x5Au8; size];
    for d in 0..dirs {
        let dir = root.join(format!("d{:04}", d));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..per_dir {
            std::fs::write(dir.join(format!("f{:04}.bin", f)), &payload).unwrap();
        }
    }
}

/// 用 std::read_dir 收集（收集成本不计入被测时间）
fn collect_tree(root: &Path) -> Vec<(PathBuf, Vec<String>)> {
    fn walk(p: &Path, out: &mut Vec<(PathBuf, Vec<String>)>) {
        let mut names = Vec::new();
        let mut subs = Vec::new();
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                if is_dir {
                    subs.push(e.path());
                } else {
                    names.push(e.file_name().to_string_lossy().into_owned());
                }
            }
        }
        out.push((p.to_path_buf(), names));
        for s in subs {
            walk(&s, out);
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

fn enum_findfirst(root: &Path) -> u64 {
    fn walk(p: &Path, count: &mut u64) {
        let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let dptr = &mut data as *mut WIN32_FIND_DATAW;
        let pattern = wide(&format!("{}\\*", p.to_string_lossy()));
        let mut subs: Vec<PathBuf> = Vec::new();
        unsafe {
            let h = FindFirstFileW(pattern.as_ptr(), dptr);
            if h == INVALID_HANDLE_VALUE {
                return;
            }
            loop {
                let (name, attrs) = {
                    let d = &*dptr;
                    let len = d.cFileName.iter().position(|&c| c == 0).unwrap_or(0);
                    (
                        String::from_utf16_lossy(&d.cFileName[..len]),
                        d.dwFileAttributes,
                    )
                };
                if name != "." && name != ".." {
                    *count += 1;
                    if attrs & 0x10 != 0 {
                        subs.push(p.join(&name));
                    }
                }
                if FindNextFileW(h, dptr) == 0 {
                    break;
                }
            }
            FindClose(h);
        }
        for s in subs {
            walk(&s, count);
        }
    }
    let mut c = 0u64;
    walk(root, &mut c);
    c
}

fn enum_both_dir(root: &Path) -> u64 {
    let mut buf = vec![0u8; 256 * 1024];
    fn walk(p: &Path, count: &mut u64, buf: &mut [u8]) {
        let h = open_dir_handle(p);
        if h == INVALID_HANDLE_VALUE {
            return;
        }
        let mut subs: Vec<PathBuf> = Vec::new();
        unsafe {
            let mut class = FILE_ID_BOTH_DIR_RESTART;
            loop {
                let ok = GetFileInformationByHandleEx(
                    h,
                    class,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                );
                if ok == 0 {
                    break;
                }
                class = FILE_ID_BOTH_DIR;
                let mut off = 0usize;
                loop {
                    let base = buf.as_ptr().add(off);
                    let next = *(base as *const u32) as usize;
                    let attrs = *(base.add(56) as *const u32);
                    let name_len = *(base.add(60) as *const u32) as usize;
                    let name_ptr = base.add(104) as *const u16;
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                        name_ptr,
                        name_len / 2,
                    ));
                    if name != "." && name != ".." {
                        *count += 1;
                        if attrs & 0x10 != 0 {
                            subs.push(p.join(&name));
                        }
                    }
                    if next == 0 {
                        break;
                    }
                    off += next;
                    if off >= buf.len() {
                        break;
                    }
                }
            }
        }
        unsafe { CloseHandle(h) };
        for s in subs {
            walk(&s, count, buf);
        }
    }
    let mut c = 0u64;
    walk(root, &mut c, &mut buf);
    c
}

// ───────────────────────────── 主流程 ─────────────────────────────

fn report(name: &str, files: u64, secs: f64) {
    println!(
        "{:<28} {:>8.3} s   {:>10.0} files/s   {:>7.1} us/file",
        name,
        secs,
        files as f64 / secs,
        secs * 1e6 / files as f64
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 6 || args[1] != "run" {
        eprintln!("usage: dbench run <root> <dirs> <files_per_dir> <file_size>");
        return;
    }
    let root = PathBuf::from(&args[2]);
    let dirs: usize = args[3].parse().unwrap();
    let per: usize = args[4].parse().unwrap();
    let size: usize = args[5].parse().unwrap();
    let total = (dirs * per) as u64;

    println!("### dbench  root={}  dirs={} files/dir={} size={}B total={}",
             root.display(), dirs, per, size, total);

    // 0. 建树并预热确认
    let t = Instant::now();
    build_tree(&root, dirs, per, size);
    println!("[create] {:.2} s", t.elapsed().as_secs_f64());

    // 1. std::fs::remove_dir_all 基线（Rust 标准库自身优化过的实现）
    let t = Instant::now();
    let _ = std::fs::remove_dir_all(&root);
    report("std::remove_dir_all", total, t.elapsed().as_secs_f64());

    // 2. Win32 DeleteFileW 串行（最朴素写法，绝大多数工具的实现）
    build_tree(&root, dirs, per, size);
    let tree = collect_tree(&root);
    let files: Vec<PathBuf> = tree
        .iter()
        .flat_map(|(d, ns)| ns.iter().map(move |n| d.join(n)))
        .collect();
    let t = Instant::now();
    let mut ok = 0u64;
    for f in &files {
        if win32_delete_path(f) != 0 {
            ok += 1;
        }
    }
    report("DeleteFileW serial", total, t.elapsed().as_secs_f64());
    println!("           (failed={})", total - ok);

    // 3. NtSetInformationFile(POSIX) 串行 · 全路径
    build_tree(&root, dirs, per, size);
    let t = Instant::now();
    let mut fails = 0u64;
    for f in &files {
        if posix_delete_path(f) != STATUS_SUCCESS {
            fails += 1;
        }
    }
    report("NtSetInformationFile serial", total, t.elapsed().as_secs_f64());
    println!("           (fails={})", fails);

    // 4. NtSetInformationFile(POSIX) 并行，不同线程数
    for th in [2usize, 4, 8, 16] {
        build_tree(&root, dirs, per, size);
        let t = Instant::now();
        let errs = Arc::new(AtomicU64::new(0));
        let e2 = errs.clone();
        run_parallel(&files, th, &move |f| {
            let st = posix_delete_path(f);
            if st != STATUS_SUCCESS && st != STATUS_OBJECT_NAME_NOT_FOUND {
                e2.fetch_add(1, Ordering::Relaxed);
            }
            st == STATUS_SUCCESS
        });
        report(
            &format!("NtSetInformationFile T={}", th),
            total,
            t.elapsed().as_secs_f64(),
        );
        println!("           (errs={})", errs.load(Ordering::Relaxed));
    }

    // 5. 目录句柄 + 相对名删除（省完整路径解析）
    build_tree(&root, dirs, per, size);
    let t = Instant::now();
    let mut fails = 0u64;
    for (d, names) in &tree {
        let h = open_dir_handle(d);
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        for n in names {
            if posix_delete_relative(h, n) != STATUS_SUCCESS {
                fails += 1;
            }
        }
        unsafe { CloseHandle(h) };
    }
    report("dirhandle+relative serial", total, t.elapsed().as_secs_f64());
    println!("           (fails={})", fails);

    for th in [4usize, 8] {
        build_tree(&root, dirs, per, size);
        let t = Instant::now();
        let errs = Arc::new(AtomicU64::new(0));
        let e2 = errs.clone();
        run_parallel(&tree, th, &move |(d, names)| {
            let h = open_dir_handle(d);
            if h == INVALID_HANDLE_VALUE {
                return false;
            }
            for n in names {
                let st = posix_delete_relative(h, n);
                if st != STATUS_SUCCESS && st != STATUS_OBJECT_NAME_NOT_FOUND {
                    e2.fetch_add(1, Ordering::Relaxed);
                }
            }
            unsafe { CloseHandle(h) };
            true
        });
        report(
            &format!("dirhandle+relative T={}", th),
            total,
            t.elapsed().as_secs_f64(),
        );
        println!("           (errs={})", errs.load(Ordering::Relaxed));
    }

    // 6. 纯枚举成本：FindFirstFileW vs GetFileInformationByHandleEx(FileIdBothDirectoryInfo)
    build_tree(&root, dirs, per, size);
    let t = Instant::now();
    let c1 = enum_findfirst(&root);
    report("enum FindFirstFileW", c1, t.elapsed().as_secs_f64());

    let t = Instant::now();
    let c2 = enum_both_dir(&root);
    report("enum FileIdBothDirectoryInfo", c2, t.elapsed().as_secs_f64());
    println!("### entries: findfirst={} bothdir={}", c1, c2);

    let _ = std::fs::remove_dir_all(&root);
    println!("### done");
}