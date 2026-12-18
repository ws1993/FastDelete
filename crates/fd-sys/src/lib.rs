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

// ── 访问权限 ──────────────────────────────────────────────
pub const DELETE: u32 = 0x0001_0000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
pub const FILE_SHARE_ALL: u32 = 0x0000_0007;
pub const OPEN_EXISTING: u32 = 3;
pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
pub const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
pub const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;

// ── 文件属性 ──────────────────────────────────────────────
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

// ── NT 信息类与处置标志 ───────────────────────────────────
/// FILE_INFORMATION_CLASS::FileDispositionInformationEx
pub const FILE_DISPOSITION_INFORMATION_EX_CLASS: u32 = 64;
pub const FLAG_DELETE: u32 = 0x01;
pub const FLAG_POSIX_SEMANTICS: u32 = 0x02;
pub const FLAG_IGNORE_READONLY: u32 = 0x10;

/// 首选：立即 unlink + 忽略只读
pub const FLAGS_FULL: u32 = FLAG_DELETE | FLAG_POSIX_SEMANTICS | FLAG_IGNORE_READONLY; // 0x13
/// 降级：卷/版本不支持忽略只读
pub const FLAGS_POSIX: u32 = FLAG_DELETE | FLAG_POSIX_SEMANTICS; // 0x03
/// 再降级：传统 delete-on-close 语义
pub const FLAGS_LEGACY: u32 = FLAG_DELETE; // 0x01

// ── NTSTATUS ──────────────────────────────────────────────
pub const FN_STATUS_SUCCESS: NTSTATUS = 0;
pub const STATUS_OBJECT_NAME_NOT_FOUND: NTSTATUS = 0xC000_0034u32 as i32;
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
    fn NtCreateFile(
        file_handle: *mut HANDLE,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
        io_status_block: *mut IoStatusBlock,
        allocation_size: *mut i64,
        file_attributes: u32,
        share_access: u32,
        create_disposition: u32,
        create_options: u32,
        ea_buffer: *mut c_void,
        ea_length: u32,
    ) -> NTSTATUS;

    fn NtSetInformationFile(
        file_handle: HANDLE,
        io_status_block: *mut IoStatusBlock,
        file_information: *const c_void,
        length: u32,
        file_information_class: u32,
    ) -> NTSTATUS;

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

    fn CloseHandle(h: HANDLE) -> i32;
    fn DeleteFileW(path: *const u16) -> i32;
    fn RemoveDirectoryW(path: *const u16) -> i32;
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
                CloseHandle(self.0);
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

/// 打开待删除对象：给了父目录句柄就走相对名（少一次完整路径解析）
fn open_for_dispose(dir: Option<&FileHandle>, name: &str, full: &Path) -> Result<FileHandle, u32> {
    let mut iosb = IoStatusBlock::default();
    let mut h: HANDLE = INVALID_HANDLE_VALUE;

    let status = match dir {
        Some(parent) if parent.is_valid() => {
            let mut name_w: Vec<u16> = name.encode_utf16().collect();
            let mut us = UnicodeString {
                length: (name_w.len() * 2) as u16,
                maximum_length: (name_w.len() * 2) as u16,
                buffer: name_w.as_mut_ptr(),
            };
            let mut oa = ObjectAttributes {
                length: std::mem::size_of::<ObjectAttributes>() as u32,
                root_directory: parent.raw(),
                object_name: &mut us,
                attributes: OBJ_CASE_INSENSITIVE,
                security_descriptor: std::ptr::null_mut(),
                security_quality_of_service: std::ptr::null_mut(),
            };
            let st = unsafe {
                NtCreateFile(
                    &mut h,
                    DELETE | SYNCHRONIZE,
                    &mut oa,
                    &mut iosb,
                    std::ptr::null_mut(),
                    0,
                    FILE_SHARE_ALL,
                    OPEN_EXISTING,
                    FILE_SYNCHRONOUS_IO_NONALERT | FILE_FLAG_BACKUP_SEMANTICS,
                    std::ptr::null_mut(),
                    0,
                )
            };
            // 相对名失败（极少数情况）时回落到全路径
            if st == FN_STATUS_SUCCESS {
                st
            } else {
                return open_by_full_path(full);
            }
        }
        _ => return open_by_full_path(full),
    };

    if status != FN_STATUS_SUCCESS {
        return Err(ntstatus_to_win32(status));
    }
    Ok(FileHandle(h))
}

fn open_by_full_path(full: &Path) -> Result<FileHandle, u32> {
    let w = to_nt_path(full);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            DELETE | SYNCHRONIZE,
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
    let handle = match open_for_dispose(dir, name, full) {
        Ok(h) => h,
        Err(code) => {
            // 打开就失败：
            // - 找不到 = 已经不存在，视为成功幂等
            // - 只读文件用 Win32 兜底（先清属性）
            if code == 2 || code == 3 {
                return Ok(DeleteMethod::Win32Fallback);
            }
            return Err(DeleteError::new(code));
        }
    };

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

    // Win32 兜底
    match win32_fallback(full, is_dir) {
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

/// 批量枚举目录项（`FileIdBothDirectoryInfo`）：一次系统调用拿回整批
pub fn list_dir_raw(dir: &FileHandle, buf: &mut [u8]) -> Result<Vec<RawEntry>, u32> {
    let mut out = Vec::new();
    let mut class = FILE_ID_BOTH_DIR_RESTART_INFO;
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
            if code == 18 && !out.is_empty() || code == 18 {
                return Ok(out);
            }
            if out.is_empty() {
                return Err(code);
            }
            return Ok(out);
        }
        class = FILE_ID_BOTH_DIR_INFO;

        let mut off = 0usize;
        loop {
            let base = unsafe { buf.as_ptr().add(off) };
            let next = unsafe { *(base as *const u32) } as usize;
            let last_write = unsafe { *(base.add(24) as *const i64) };
            let end_of_file = unsafe { *(base.add(40) as *const i64) };
            let attrs = unsafe { *(base.add(56) as *const u32) };
            let name_len = unsafe { *(base.add(60) as *const u32) } as usize;
            let file_id = unsafe { *(base.add(96) as *const i64) };
            let name_ptr = unsafe { base.add(104) as *const u16 };
            let name = String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(name_ptr, name_len / 2)
            });

            if name != "." && name != ".." {
                out.push(RawEntry {
                    name,
                    attributes: attrs,
                    size: end_of_file.max(0) as u64,
                    last_write,
                    file_id: file_id as u64,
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
}
