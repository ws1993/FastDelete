//! fd-recycle — 回收站（`IFileOperation` 批量提交）
//!
//! 见 docs/技术方案-快速文件删除工具.md §5：
//! - 唯一官方通路是 `IFileOperation`；`SHFileOperationW` 已废弃，不手写 `$Recycle.Bin` 格式
//! - shell 非线程安全，必须在 **STA** 线程执行，本模块内部自带专用线程
//! - 批量登记 + 一次 `PerformOperations`，比每文件一次快一个数量级
//! - `FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_ADDUNDORECORD`

use std::path::PathBuf;

use windows::core::PCWSTR;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOFX_ADDUNDORECORD,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
};

#[derive(Debug, Clone)]
pub struct RecycleError {
    pub message: String,
}

impl std::fmt::Display for RecycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RecycleError {}

impl RecycleError {
    fn new(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RecycleReport {
    /// 已提交给 shell 的条目数
    pub requested: usize,
    /// shell 报告操作被中止
    pub aborted: bool,
    /// 提交前被跳过的路径（含原因）
    pub skipped: Vec<(PathBuf, String)>,
}

fn wide(path: &std::path::Path) -> Vec<u16> {
    path.to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

/// 批量移入回收站。
///
/// 内部起一个专用 STA 线程执行：调用方无需关心 COM 单元模型。
pub fn recycle_batch(paths: &[PathBuf]) -> Result<RecycleReport, RecycleError> {
    if paths.is_empty() {
        return Ok(RecycleReport::default());
    }
    let mut report = RecycleReport::default();

    // 过滤掉不存在的路径，其余交给 shell（一次批量提交）
    let mut queued: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for p in paths {
        if p.exists() {
            queued.push(p.clone());
        } else {
            report.skipped.push((p.clone(), "路径不存在".to_string()));
        }
    }
    if queued.is_empty() {
        return Ok(report);
    }

    let aborted = std::thread::scope(|s| -> Result<bool, RecycleError> {
        s.spawn(|| -> Result<bool, RecycleError> {
            unsafe {
                // STA：shell 扩展要求单线程套间
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let initialized = hr.is_ok();
                if !initialized {
                    // RPC_E_CHANGED_MODE：本线程已被初始化为其它套间模式，无法降级
                    let code = hr.0 as u32;
                    if code == 0x8001_0106 {
                        return Err(RecycleError::new(
                            "当前线程已初始化为 MTA，回收站需要在 STA 专用线程执行",
                        ));
                    }
                }

                let result = (|| -> Result<bool, RecycleError> {
                    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
                        .map_err(|e| RecycleError::new(format!("创建 IFileOperation 失败：{e}")))?;

                    op.SetOperationFlags(
                        FOF_ALLOWUNDO
                            | FOF_NOCONFIRMATION
                            | FOF_SILENT
                            | FOF_NOERRORUI
                            | FOFX_ADDUNDORECORD,
                    )
                    .map_err(|e| RecycleError::new(format!("设置操作标志失败：{e}")))?;

                    for p in &queued {
                        let w = wide(p);
                        let item: IShellItem =
                            SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).map_err(|e| {
                                RecycleError::new(format!(
                                    "构造 shell 项目失败 {}：{e}",
                                    p.display()
                                ))
                            })?;
                        op.DeleteItem(&item, None).map_err(|e| {
                            RecycleError::new(format!("登记删除失败 {}：{e}", p.display()))
                        })?;
                    }

                    // 一次执行：批量提交是本模块的核心
                    op.PerformOperations()
                        .map_err(|e| RecycleError::new(format!("执行回收站操作失败：{e}")))?;

                    let aborted = op.GetAnyOperationsAborted().unwrap_or_default().as_bool();
                    Ok(aborted)
                })();

                if initialized {
                    CoUninitialize();
                }
                result
            }
        })
        .join()
        .map_err(|_| RecycleError::new("回收站线程异常终止"))?
    })?;

    report.requested = queued.len();
    report.aborted = aborted;
    Ok(report)
}

/// 单个路径的便捷入口
pub fn recycle_one(path: &std::path::Path) -> Result<RecycleReport, RecycleError> {
    recycle_batch(&[path.to_path_buf()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    use std::fs;

    #[test]
    fn recycles_a_file_without_error() {
        let dir = std::env::temp_dir().join(format!("fd-recycle-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("to-recycle.txt");
        fs::write(&f, b"recycle me").unwrap();

        let report = recycle_batch(std::slice::from_ref(&f)).expect("recycle should succeed");
        assert_eq!(report.requested, 1);
        assert!(report.skipped.is_empty());
        assert!(!f.exists(), "文件应已移入回收站");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mising_paths_are_skipped() {
        let ghost = std::env::temp_dir().join("fd-recycle-does-not-exist-xyz");
        let report = recycle_batch(&[ghost]).unwrap();
        assert_eq!(report.requested, 0);
        assert_eq!(report.skipped.len(), 1);
    }

    #[test]
    fn empty_input_is_noop() {
        let report = recycle_batch(&[]).unwrap();
        assert_eq!(report.requested, 0);
        assert!(!report.aborted);
    }

    #[test]
    fn interface_trait_is_in_scope() {
        // 保证 Interface 导入被使用（编译期约束），运行期无副作用
        fn assert_iface<T: Interface>() {}
        assert_iface::<IShellItem>();
    }
}
