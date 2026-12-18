//! fd-sys — Win32 / NT 原生文件系统原语
//!
//! 设计要点（见 docs/技术方案-快速文件删除工具.md）：
//! - 删除走 `NtSetInformationFile(FileDispositionInformationEx)`，flags 0x13 → 0x03 → 0x01 阶梯降级
//! - 全程 `\\?\` 前缀，绕开 MAX_PATH
//! - 共享模式给全（READ|WRITE|DELETE），避免被占用即失败
//! - 零第三方依赖，手写 FFI

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::fmt;
use std::path::Path;

pub type HANDLE = isize;
pub type NTSTATUS = i32;

pub const INVALID_HANDLE_VALUE: HANDLE = -1;

// ── 访问权限与打开标志 ────────────────────────────────────
pub const DELETE: u32 = 0x0001_0000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
pub const FILE_SHARE_ALL: u32 = 0x0000_0007;
pub const OPEN_EXISTING: u32 = 3;
/// Win32 CreateFileW 标志（不可传给 NtCreateFile/NtOpenFile）
pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// Win32 CreateFileW 标志：打开重解析点本身而非其目标
pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
pub const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
/// NT OpenOptions：打开目录/备份语义（等价于 Win32 FILE_FLAG_BACKUP_SEMANTICS）
pub const FILE_OPEN_FOR_BACKUP_INTENT: u32 = 0x0000_4000;
/// NT OpenOptions：打开重解析点本身，绝不跟随符号链接或 junction
pub const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
pub const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;

// ── 文件属性 ──────────────────────────────────────────────
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

// ── NT 信息类与处置/重命名标志 ────────────────────────────
/// FILE_INFORMATION_CLASS::FileDispositionInformationEx
pub const FILE_DISPOSITION_INFORMATION_EX_CLASS: u32 = 64;
/// FILE_INFORMATION_CLASS::FileRenameInformationEx
pub const FILE_RENAME_INFORMATION_EX_CLASS: u32 = 65;
pub const FLAG_DELETE: u32 = 0x01;
pub const FLAG_POSIX_SEMANTICS: u32 = 0x02;
pub const FLAG_IGNORE_READONLY: u32 = 0x10;

pub const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x01;
pub const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x02;

/// 首选：立即 unlink + 忽略只读
pub const FLAGS_FULL: u32 = FLAG_DELETE | FLAG_POSIX_SEMANTICS | FLAG_IGNORE_READONLY; // 0x13
/// 降级：卷/版本不支持忽略只读
pub const FLAGS_POSIX: u32 = FLAG_DELETE | FLAG_POSIX_SEMANTICS; // 0x03
/// 再降级：传统 delete-on-close 语义
pub const FLAGS_LEGACY: u32 = FLAG_DELETE; // 0x01

// ── NTSTATUS ──────────────────────────────────────────────
pub const FN_STATUS_SUCCESS: NTSTATUS = 0;
pub const STATUS_OBJECT_NAME_NOT_FOUND: NTSTATUS = 0xC000_0034u32 as i32;
pub const STATUS_OBJECT_PATH_NOT_FOUND: NTSTATUS = 0xC000_003Au32 as i32;
pub const STATUS_ACCESS_DENIED: NTSTATUS = 0xC000_0022u32 as i32;
pub const STATUS_SHARING_VIOLATION: NTSTATUS = 0xC000_0043u32 as i32;
pub const STATUS_DIRECTORY_NOT_EMPTY: NTSTATUS = 0xC000_0101u32 as i32;

// ── 结构体 ────────────────────────────────────────────────

#[repr(C)]
#[derive(Default)]
pub struct IoStatusBlock {
    pub status: NTSTATUS,
    pub information: usize,
}

#[repr(C)]
pub struct UnicodeString {
    pub length: u16,
    pub maximum_length: u16,
    pub buffer: *mut u16,
}

#[repr(C)]
pub struct ObjectAttributes {
    pub length: u32,
    pub root_directory: HANDLE,
    pub object_name: *mut UnicodeString,
    pub attributes: u32,
    pub security_descriptor: *mut c_void,
    pub security_quality_of_service: *mut c_void,
}

#[repr(C)]
struct FileDispositionInfoEx {
    flags: u32,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtOpenFile(
        file_handle: *mut HANDLE,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
        io_status_block: *mut IoStatusBlock,
        share_access: u32,
        open_options: u32,
    ) -> NTSTATUS;

    fn NtSetInformationFile(
        file_handle: HANDLE,
        io_status_block: *mut IoStatusBlock,
        file_information: *const c_void,
        length: u32,
        file_information_class: u32,
    ) -> NTSTATUS;

    fn NtClose(handle: HANDLE) -> NTSTATUS;

    fn RtlNtStatusToDosError(status: NTSTATUS) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: HANDLE,
    ) -> HANDLE;

    fn DeleteFileW(path: *const u16) -> i32;
    fn RemoveDirectoryW(path: *const u16) -> i32;
    fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    fn GetFileAttributesW(path: *const u16) -> u32;
    fn SetFileAttributesW(path: *const u16, attrs: u32) -> i32;
    fn GetFileInformationByHandleEx(h: HANDLE, class: i32, buf: *mut c_void, size: u32) -> i32;
    fn GetVolumePathNameW(path: *const u16, out: *mut u16, len: u32) -> i32;
    fn GetVolumeInformationW(
        root: *const u16,
        volume_name: *mut u16,
        volume_name_len: u32,
        serial: *mut u32,
        max_component: *mut u32,
        flags: *mut u32,
        fs_name: *mut u16,
        fs_name_len: u32,
    ) -> i32;
}

pub const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;

// ── 路径处理 ──────────────────────────────────────────────

/// 转成 NT 长路径（`\\?\` 前缀）并补 NUL。已带前缀则原样保留。
pub fn to_nt_path(path: &Path) -> Vec<u16> {
    let raw = path.to_string_lossy();
    let s = raw.as_ref();

    let mut out = String::with_capacity(s.len() + 8);
    if s.starts_with(r"\\?\") {
        out.push_str(s);
    } else if let Some(rest) = s.strip_prefix(r"\\") {
        out.push_str(r"\\?\UNC\");
        out.push_str(rest);
    } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
        out.push_str(r"\\?\");
        out.push_str(s);
    } else {
        // 相对路径：先取绝对路径再加前缀
        let abs = std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf());
        let abs_s = abs.to_string_lossy();
        if abs_s.starts_with(r"\\?\") {
            out.push_str(&abs_s);
        } else if let Some(rest) = abs_s.strip_prefix(r"\\") {
            out.push_str(r"\\?\UNC\");
            out.push_str(rest);
        } else {
            out.push_str(r"\\?\");
            out.push_str(&abs_s);
        }
    }

    // 去掉尾随反斜杠，但保留根（`\\?\C:\`、`\\?\UNC\server\share`）
    while out.len() > 4 && out.ends_with('\\') && !out.ends_with(":\\") {
        out.pop();
    }

    let mut v: Vec<u16> = out.encode_utf16().collect();
    v.push(0);
    v
}

/// 用于展示：去掉 `\\?\` / `\\?\UNC\` 前缀
pub fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

// ── 句柄 ──────────────────────────────────────────────────

pub struct FileHandle(HANDLE);

impl FileHandle {
    pub fn raw(&self) -> HANDLE {
        self.0
    }

    pub fn is_valid(&self) -> bool {
        self.0 != INVALID_HANDLE_VALUE && self.0 != 0
    }
}

impl Drop for FileHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            unsafe {
                NtClose(self.0);
            }
        }
    }
}

// ── 错误 ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct DeleteError {
    /// Win32 错误码（NTSTATUS 已转换）
    pub code: u32,
    pub message: String,
}

impl DeleteError {
    pub fn new(code: u32) -> Self {
        Self {
            code,
            message: win32_message(code),
        }
    }
}

impl fmt::Display for DeleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}（0x{:08X}）", self.message, self.code)
    }
}

impl std::error::Error for DeleteError {}

/// 常见错误码的中文说明，其余回落到系统消息或错误码
pub fn win32_message(code: u32) -> String {
    let s = match code {
        2 => "找不到指定的文件",
        3 => "找不到指定的路径",
        5 => "拒绝访问",
        19 => "介质写保护",
        32 => "文件正被另一个进程使用",
        33 => "文件的一部分被锁定，无法访问",
        145 => "目录不是空的",
        4390 => "文件或目录不是重解析点",
        0x1 => "功能错误",
        _ => "",
    };
    if !s.is_empty() {
        return s.to_string();
    }
    match code {
        0 => "成功".to_string(),
        _ => format!("系统错误 {code}"),
    }
}

pub fn ntstatus_to_win32(status: NTSTATUS) -> u32 {
    if status == FN_STATUS_SUCCESS {
        return 0;
    }
    unsafe { RtlNtStatusToDosError(status) }
}

// ── 打开 / 处置 ───────────────────────────────────────────

/// 打开目录句柄（用于相对名操作）
pub fn open_dir(path: &Path) -> Result<FileHandle, u32> {
    let w = to_nt_path(path);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_ALL,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            0,
        )
    };
    let fh = FileHandle(h);
    if fh.is_valid() {
        Ok(fh)
    } else {
        Err(errno())
    }
}

fn errno() -> u32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
}

/// 每 worker 复用的 UTF-16 缓冲，避免相对名删除热路径逐文件堆分配。
#[derive(Default)]
pub struct DeleteScratch {
    name_w: Vec<u16>,
}

impl DeleteScratch {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            name_w: Vec::with_capacity(cap),
        }
    }
}

/// 相对父目录句柄打开待删除对象（复用 UTF-16 缓冲，零堆分配）。
///
/// 使用 `NtOpenFile` + NT 原生 `FILE_OPEN_FOR_BACKUP_INTENT | FILE_OPEN_REPARSE_POINT`，
/// 避免把 Win32 标志误传进 NT 系统调用，并保证绝不跟随重解析点。
fn open_relative(
    parent: &FileHandle,
    name: &str,
    scratch: &mut DeleteScratch,
) -> Result<FileHandle, NTSTATUS> {
    if !parent.is_valid() || name.is_empty() {
        return Err(0xC000_000Du32 as i32); // STATUS_INVALID_PARAMETER
    }
    scratch.name_w.clear();
    scratch.name_w.extend(name.encode_utf16());
    let byte_len = scratch.name_w.len().saturating_mul(2);
    if byte_len == 0 || byte_len > u16::MAX as usize {
        return Err(0xC000_000Du32 as i32);
    }

    let mut us = UnicodeString {
        length: byte_len as u16,
        maximum_length: byte_len as u16,
        buffer: scratch.name_w.as_mut_ptr(),
    };
    let mut oa = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: parent.raw(),
        object_name: &mut us,
        attributes: OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut iosb = IoStatusBlock::default();
    let mut h: HANDLE = INVALID_HANDLE_VALUE;
    let st = unsafe {
        NtOpenFile(
            &mut h,
            DELETE,
            &mut oa,
            &mut iosb,
            FILE_SHARE_ALL,
            FILE_OPEN_FOR_BACKUP_INTENT | FILE_OPEN_REPARSE_POINT,
        )
    };
    if st == FN_STATUS_SUCCESS {
        Ok(FileHandle(h))
    } else {
        Err(st)
    }
}

fn open_by_full_path(full: &Path) -> Result<FileHandle, u32> {
    let w = to_nt_path(full);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            DELETE,
            FILE_SHARE_ALL,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            0,
        )
    };
    let fh = FileHandle(h);
    if fh.is_valid() {
        Ok(fh)
    } else {
        Err(errno())
    }
}

fn set_disposition(handle: &FileHandle, flags: u32) -> NTSTATUS {
    let mut iosb = IoStatusBlock::default();
    let info = FileDispositionInfoEx { flags };
    unsafe {
        NtSetInformationFile(
            handle.raw(),
            &mut iosb,
            &info as *const _ as *const c_void,
            std::mem::size_of::<FileDispositionInfoEx>() as u32,
            FILE_DISPOSITION_INFORMATION_EX_CLASS,
        )
    }
}

/// 实际生效的删除路径（用于统计与诊断）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteMethod {
    /// flags 0x13：POSIX 语义 + 忽略只读
    PosixFull,
    /// flags 0x03：POSIX 语义
    Posix,
    /// flags 0x01：传统 delete-on-close
    Legacy,
    /// DeleteFileW / RemoveDirectoryW 兜底
    Win32Fallback,
}

impl DeleteMethod {
    pub fn label(&self) -> &'static str {
        match self {
            DeleteMethod::PosixFull => "posix-ex(0x13)",
            DeleteMethod::Posix => "posix-ex(0x03)",
            DeleteMethod::Legacy => "posix-ex(0x01)",
            DeleteMethod::Win32Fallback => "win32",
        }
    }
}

fn dispose_handle<F>(
    handle: FileHandle,
    is_dir: bool,
    full_path: F,
) -> Result<DeleteMethod, DeleteError>
where
    F: FnOnce() -> std::path::PathBuf,
{
    let mut last = 0;
    for (flags, method) in [
        (FLAGS_FULL, DeleteMethod::PosixFull),
        (FLAGS_POSIX, DeleteMethod::Posix),
        (FLAGS_LEGACY, DeleteMethod::Legacy),
    ] {
        let st = set_disposition(&handle, flags);
        if st == FN_STATUS_SUCCESS {
            return Ok(method);
        }
        // 名字已经不存在，按幂等成功处理
        if st == STATUS_OBJECT_NAME_NOT_FOUND {
            return Ok(method);
        }
        last = st;
        // 只有"参数不被支持"类错误才值得换标志重试
        let code = ntstatus_to_win32(st);
        if code != 87 && code != 1 {
            break;
        }
    }
    drop(handle);

    // Win32 兜底（仅在 NT 路径失败时才惰性构造完整路径）
    let full = full_path();
    match win32_fallback(&full, is_dir) {
        Ok(()) => Ok(DeleteMethod::Win32Fallback),
        Err(e) => {
            // 若 POSIX 路径给出的错误更有信息量（如目录非空），优先上报它
            if last != 0 && last != STATUS_DIRECTORY_NOT_EMPTY {
                Err(DeleteError::new(ntstatus_to_win32(last)))
            } else if last == STATUS_DIRECTORY_NOT_EMPTY {
                Err(DeleteError::new(145))
            } else {
                Err(e)
            }
        }
    }
}

/// 高性能相对名删除：复用 `scratch` UTF-16 缓冲，热路径零堆分配；
/// 仅在相对打开异常或需要 Win32 兜底时才调用 `full_path` 构造完整路径。
pub fn delete_relative<F>(
    dir: &FileHandle,
    name: &str,
    is_dir: bool,
    scratch: &mut DeleteScratch,
    full_path: F,
) -> Result<DeleteMethod, DeleteError>
where
    F: FnOnce() -> std::path::PathBuf,
{
    match open_relative(dir, name, scratch) {
        Ok(handle) => dispose_handle(handle, is_dir, full_path),
        Err(st) => {
            if st == STATUS_OBJECT_NAME_NOT_FOUND || st == STATUS_OBJECT_PATH_NOT_FOUND {
                return Ok(DeleteMethod::PosixFull);
            }
            // 明确的权限/占用错误无需再做一次注定失败的全路径 CreateFileW
            if st == STATUS_ACCESS_DENIED || st == STATUS_SHARING_VIOLATION {
                return Err(DeleteError::new(ntstatus_to_win32(st)));
            }
            // 极少数第三方/网络文件系统不支持相对句柄打开时，回落到全路径
            let full = full_path();
            match open_by_full_path(&full) {
                Ok(handle) => dispose_handle(handle, is_dir, move || full),
                Err(code) => {
                    if code == 2 || code == 3 {
                        Ok(DeleteMethod::Win32Fallback)
                    } else {
                        Err(DeleteError::new(code))
                    }
                }
            }
        }
    }
}

/// 删除单个对象：按 0x13 → 0x03 → 0x01 → Win32 阶梯降级。
///
/// - `dir`：父目录句柄（可选，给了就按相对名打开）
/// - `name`：相对名（`dir` 为 Some 时必需）
/// - `full`：完整路径（兜底用）
/// - `is_dir`：是否目录（目录非空时返回 STATUS_DIRECTORY_NOT_EMPTY）
pub fn delete_one(
    dir: Option<&FileHandle>,
    name: &str,
    full: &Path,
    is_dir: bool,
) -> Result<DeleteMethod, DeleteError> {
    if let Some(parent) = dir {
        let mut scratch = DeleteScratch::default();
        return delete_relative(parent, name, is_dir, &mut scratch, || full.to_path_buf());
    }

    let handle = match open_by_full_path(full) {
        Ok(h) => h,
        Err(code) => {
            if code == 2 || code == 3 {
                return Ok(DeleteMethod::Win32Fallback);
            }
            return Err(DeleteError::new(code));
        }
    };
    dispose_handle(handle, is_dir, || full.to_path_buf())
}

fn win32_fallback(full: &Path, is_dir: bool) -> Result<(), DeleteError> {
    let w = to_nt_path(full);
    unsafe {
        // 只读属性会让 DeleteFileW 失败，先清掉
        let attrs = GetFileAttributesW(w.as_ptr());
        if attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_READONLY != 0 {
            let _ = SetFileAttributesW(w.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY);
        }
        let ok = if is_dir {
            RemoveDirectoryW(w.as_ptr())
        } else {
            DeleteFileW(w.as_ptr())
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(DeleteError::new(errno()))
        }
    }
}

/// 读取属性（不做错误处理，失败返回 INVALID_FILE_ATTRIBUTES）
pub fn file_attributes(path: &Path) -> u32 {
    let w = to_nt_path(path);
    unsafe { GetFileAttributesW(w.as_ptr()) }
}

/// 给文件或目录打上隐藏属性（用于暂存目录在资源管理器中默认不可见）
pub fn set_hidden(path: &Path) -> bool {
    let w = to_nt_path(path);
    unsafe {
        let attrs = GetFileAttributesW(w.as_ptr());
        if attrs == INVALID_FILE_ATTRIBUTES {
            return false;
        }
        SetFileAttributesW(w.as_ptr(), attrs | FILE_ATTRIBUTE_HIDDEN) != 0
    }
}

/// 取路径所属卷的挂载根（如 `D:\`、`C:\mnt\data\`），用于同卷暂存定位。
pub fn volume_root(path: &Path) -> Option<std::path::PathBuf> {
    let w = to_nt_path(path);
    let mut root = [0u16; 512];
    let ok = unsafe { GetVolumePathNameW(w.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    if ok == 0 {
        return None;
    }
    let len = root.iter().position(|&c| c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&root[..len]);
    let clean = s.strip_prefix(r"\\?\").unwrap_or(&s);
    Some(std::path::PathBuf::from(clean))
}

/// 同卷原子重命名：`src` → `dst_dir\dst_name`（微秒级元数据写，绝不跨卷复制，绝不跟随重解析点）。
///
/// 优先走 `NtSetInformationFile(FileRenameInformationEx)` + `FILE_RENAME_FLAG_POSIX_SEMANTICS`，
/// 非 NTFS 卷降级到 `MoveFileExW(..., flags=0)`（不传 `MOVEFILE_COPY_ALLOWED`，确保绝不复制）。
pub fn rename_same_volume(src: &Path, dst_dir: &Path, dst_name: &str) -> Result<(), u32> {
    if dst_name.is_empty() || dst_name.contains('\\') || dst_name.contains('/') {
        return Err(87);
    }

    if let (Ok(src_h), Ok(dir_h)) = (open_by_full_path(src), open_dir(dst_dir)) {
        let name_w: Vec<u16> = dst_name.encode_utf16().collect();
        let name_bytes = name_w.len().saturating_mul(2);
        // FILE_RENAME_INFORMATION_EX 布局（64 位 Windows，见 MS-FSCC §2.4.43）：
        // offset 0..4: Flags (u32)
        // offset 4..8: Padding (u32, 0)
        // offset 8..16: RootDirectory (HANDLE / isize)
        // offset 16..20: FileNameLength (u32, bytes)
        // offset 20..: FileName ([u16]), 总长度至少 24 字节
        let header_len = std::mem::size_of::<usize>() * 2 + 4; // 64 位=20，32 位=12
        let total_len = (header_len + name_bytes).max(std::mem::size_of::<usize>() * 3);
        let mut buf = vec![0u8; total_len];
        let root_off = std::mem::size_of::<usize>();
        let len_off = root_off + std::mem::size_of::<usize>();
        let name_off = len_off + 4;

        buf[root_off..len_off].copy_from_slice(&dir_h.raw().to_ne_bytes());
        buf[len_off..name_off].copy_from_slice(&(name_bytes as u32).to_ne_bytes());
        for (i, ch) in name_w.iter().enumerate() {
            let o = name_off + i * 2;
            buf[o..o + 2].copy_from_slice(&ch.to_ne_bytes());
        }

        let mut last_st = 0;
        for flags in [
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS,
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS,
        ] {
            buf[0..4].copy_from_slice(&flags.to_ne_bytes());
            let mut iosb = IoStatusBlock::default();
            let st = unsafe {
                NtSetInformationFile(
                    src_h.raw(),
                    &mut iosb,
                    buf.as_ptr() as *const c_void,
                    buf.len() as u32,
                    FILE_RENAME_INFORMATION_EX_CLASS,
                )
            };
            if st == FN_STATUS_SUCCESS {
                return Ok(());
            }
            last_st = st;
            let code = ntstatus_to_win32(st);
            if code != 87 && code != 1 {
                break;
            }
        }
        let code = ntstatus_to_win32(last_st);
        // 明确权限/占用/跨卷错误无需再跑 MoveFileExW
        if code == 5 || code == 17 || code == 32 {
            return Err(code);
        }
    }

    // 兜底：非 NTFS（FAT32/exFAT）等不支持 FileRenameInformationEx 的卷
    let src_w = to_nt_path(src);
    let dst_w = to_nt_path(&dst_dir.join(dst_name));
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(errno())
    }
}

/// 判断卷是否为 NTFS（POSIX 语义仅 NTFS 支持）
pub fn volume_is_ntfs(path: &Path) -> bool {
    let w = to_nt_path(path);
    let mut root = [0u16; 260];
    unsafe {
        if GetVolumePathNameW(w.as_ptr(), root.as_mut_ptr(), root.len() as u32) == 0 {
            return false;
        }
        let mut fs = [0u16; 32];
        if GetVolumeInformationW(
            root.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        ) == 0
        {
            return false;
        }
        let len = fs.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&fs[..len]).eq_ignore_ascii_case("NTFS")
    }
}

pub const FILE_ID_BOTH_DIR_RESTART_INFO: i32 = 11;
pub const FILE_ID_BOTH_DIR_INFO: i32 = 10;
/// `FileFullDirectoryInfo`（68 字节头，省掉 8.3 短名与 FileId 查找）
pub const FILE_FULL_DIR_INFO: i32 = 14;
pub const FILE_FULL_DIR_RESTART_INFO: i32 = 15;

#[repr(C)]
pub struct Win32FindDataW {
    pub dw_file_attributes: u32,
    pub ft_creation_time: [u32; 2],
    pub ft_last_access_time: [u32; 2],
    pub ft_last_write_time: [u32; 2],
    pub n_file_size_high: u32,
    pub n_file_size_low: u32,
    pub dw_reserved0: u32,
    pub dw_reserved1: u32,
    pub c_file_name: [u16; 260],
    pub c_alternate_file_name: [u16; 14],
}

/// 批量枚举目录项（`FileFullDirectoryInfo`）：一次系统调用拿回整批，
/// 相比 `FileIdBothDirectoryInfo` 跳过 8.3 短名与 FileId 查询，单缓冲可装入约 +35% 条目。
pub fn list_dir_raw(dir: &FileHandle, buf: &mut [u8]) -> Result<Vec<RawEntry>, u32> {
    let mut out = Vec::new();
    let mut class = FILE_FULL_DIR_RESTART_INFO;
    loop {
        let ok = unsafe {
            GetFileInformationByHandleEx(
                dir.raw(),
                class,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
            )
        };
        if ok == 0 {
            let code = errno();
            // 枚举结束：ERROR_NO_MORE_FILES(18)
            if code == 18 {
                return Ok(out);
            }
            if out.is_empty() {
                return Err(code);
            }
            return Ok(out);
        }
        class = FILE_FULL_DIR_INFO;

        let mut off = 0usize;
        loop {
            let base = unsafe { buf.as_ptr().add(off) };
            let next = unsafe { *(base as *const u32) } as usize;
            let last_write = unsafe { *(base.add(24) as *const i64) };
            let end_of_file = unsafe { *(base.add(40) as *const i64) };
            let attrs = unsafe { *(base.add(56) as *const u32) };
            let name_len = unsafe { *(base.add(60) as *const u32) } as usize;
            let name_ptr = unsafe { base.add(68) as *const u16 };
            let name = String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(name_ptr, name_len / 2)
            });

            if name != "." && name != ".." {
                out.push(RawEntry {
                    name,
                    attributes: attrs,
                    size: end_of_file.max(0) as u64,
                    last_write,
                    file_id: 0,
                });
            }

            if next == 0 || off + next >= buf.len() {
                break;
            }
            off += next;
        }
    }
}

#[derive(Debug, Clone)]
pub struct RawEntry {
    pub name: String,
    pub attributes: u32,
    pub size: u64,
    /// FILETIME（100ns since 1601）
    pub last_write: i64,
    pub file_id: u64,
}

impl RawEntry {
    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    pub fn is_reparse_point(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    pub fn is_readonly(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_READONLY != 0
    }
}

/// FILETIME → Unix 秒
pub fn filetime_to_unix(ft: i64) -> i64 {
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000; // 1601→1970，单位 100ns
    (ft - EPOCH_DIFF) / 10_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nt_path_prefixes_drive_paths() {
        let p = to_nt_path(Path::new(r"C:\Windows"));
        let s = String::from_utf16_lossy(&p[..p.len() - 1]);
        assert_eq!(s, r"\\?\C:\Windows");
    }

    #[test]
    fn nt_path_keeps_existing_prefix() {
        let p = to_nt_path(Path::new(r"\\?\C:\Windows"));
        let s = String::from_utf16_lossy(&p[..p.len() - 1]);
        assert_eq!(s, r"\\?\C:\Windows");
    }

    #[test]
    fn nt_path_handles_unc() {
        let p = to_nt_path(Path::new(r"\\server\share\dir"));
        let s = String::from_utf16_lossy(&p[..p.len() - 1]);
        assert_eq!(s, r"\\?\UNC\server\share\dir");
    }

    #[test]
    fn nt_path_trims_trailing_slash_but_keeps_root() {
        let p = to_nt_path(Path::new(r"C:\Windows\"));
        let s = String::from_utf16_lossy(&p[..p.len() - 1]);
        assert_eq!(s, r"\\?\C:\Windows");

        let p = to_nt_path(Path::new(r"C:\"));
        let s = String::from_utf16_lossy(&p[..p.len() - 1]);
        assert_eq!(s, r"\\?\C:\");
    }

    #[test]
    fn display_path_strips_prefix() {
        assert_eq!(display_path(Path::new(r"\\?\C:\Windows")), r"C:\Windows");
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share")),
            r"\\server\share"
        );
    }

    #[test]
    fn error_messages_are_mapped() {
        assert_eq!(win32_message(32), "文件正被另一个进程使用");
        assert!(win32_message(9999).contains("9999"));
    }

    #[test]
    fn open_relative_succeeds_directly_without_fallback() {
        let dir = std::env::temp_dir().join(format!("fd-sys-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("示例-file.txt");
        std::fs::write(&file, b"hello").unwrap();

        let dh = open_dir(&dir).expect("open_dir should succeed");
        let mut scratch = DeleteScratch::with_capacity(64);
        // 直接验证 open_relative 成功（之前因误传 Win32 标志会 100% 返回 STATUS_INVALID_PARAMETER）
        let fh = open_relative(&dh, "示例-file.txt", &mut scratch)
            .expect("NtOpenFile relative open must succeed directly");
        assert!(fh.is_valid());
        drop(fh);

        let method = delete_relative(&dh, "示例-file.txt", false, &mut scratch, || {
            panic!("NTFS 正常相对删除不应触发 full_path 构造")
        })
        .expect("delete_relative should succeed");
        assert_eq!(method, DeleteMethod::PosixFull);
        assert!(!file.exists());

        drop(dh);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_junction_does_not_delete_target() {
        let base = std::env::temp_dir().join(format!("fd-sys-junc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let target = base.join("real_target");
        let link_parent = base.join("parent");
        let link = link_parent.join("my_junction");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&link_parent).unwrap();
        let payload = target.join("keep.txt");
        std::fs::write(&payload, b"must survive").unwrap();

        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .expect("mklink /J should run");
        assert!(status.success(), "mklink /J failed");

        let dh = open_dir(&link_parent).unwrap();
        let mut scratch = DeleteScratch::with_capacity(32);
        delete_relative(&dh, "my_junction", true, &mut scratch, || link.clone())
            .expect("deleting junction must succeed");
        drop(dh);

        assert!(!link.exists(), "junction itself must be removed");
        assert!(target.exists(), "junction target dir must survive");
        assert!(
            payload.exists(),
            "files inside junction target must survive"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rename_same_volume_moves_directory_atomically() {
        let base = std::env::temp_dir().join(format!("fd-sys-ren-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("orig_dir");
        let trash = base.join(".trash");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(src.join("sub").join("a.txt"), b"payload").unwrap();

        assert!(volume_root(&src).is_some());
        assert!(set_hidden(&trash));
        assert_ne!(file_attributes(&trash) & FILE_ATTRIBUTE_HIDDEN, 0);

        rename_same_volume(&src, &trash, "moved-01").expect("same-volume rename should succeed");
        assert!(!src.exists(), "original path should vanish immediately");
        assert!(trash.join("moved-01").join("sub").join("a.txt").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
