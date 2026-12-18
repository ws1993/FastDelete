; NSIS 安装/卸载钩子（由 tauri.conf.json bundle.windows.nsis.installerHooks 引用）
;
; 卸载前清理本应用写入用户态（HKCU）的右键菜单注册表项与本地暂存队列，
; 避免卸载后资源管理器残留失效的「快速删除」菜单。
; Tauri NSIS 钩子宏名固定：NSIS_HOOK_PREUNINSTALL / NSIS_HOOK_POSTUNINSTALL 等。

!macro NSIS_HOOK_PREUNINSTALL
  ; 右键菜单：4 个 Classes 子键（与 fd-cli::VERB_KEYS 保持一致）
  DeleteRegKey HKCU "Software\Classes\*\shell\FastDelete"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\FastDelete"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\FastDelete"
  DeleteRegKey HKCU "Software\Classes\Drive\shell\FastDelete"
  ; 本地暂存队列（%LOCALAPPDATA%\FastDelete）
  RMDir /r "$LOCALAPPDATA\FastDelete"
!macroend
