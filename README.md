# FastDelete · 快速文件删除

Windows 上的快速批量删除工具：**React + Tauri 2 + Rust 直调 NT 原生 API**。
删除 4 万个小文件，串行就比朴素 `DeleteFileW` 循环快 24%，配上按目录分片并行快 2.3 倍。
数据来自本机真机基准，测量程序随仓库提供，可自行复现。

---

## 功能

| 功能 | 状态 |
| :--- | :--- |
| 右键菜单「快速删除」（文件 / 文件夹 / 目录空白处 / 驱动器） | ✅ HKCU 注册，免管理员 |
| 多选聚合：右键选 N 项只弹一次确认 | ✅ 单实例 + 参数暂存队列 |
| 窗口内拖放文件/文件夹 | ✅ Tauri 原生拖放事件（拿得到真实路径） |
| 二次确认（目标摘要 + 风险清单） | ✅ |
| 「移入回收站」与「直接删除」二选一 | ✅ 默认回收站 |
| 直接删除的红色警示（勾选 + 按钮延迟 500ms） | ✅ |
| 进度、取消、失败分组汇总 | ✅ 进度节流 100 ms |
| 保护目标拦截（盘符根 / 系统目录 / 回收站 / 用户主目录） | ✅ |
| 应用内自动检查更新（启动静默检查 + 手动检查 + 浏览器下载降级） | ✅ GitHub Release + semver 比较 + 流式下载 |
| 更新代理设置（跟随系统 / 直连 / 自定义） | ✅ 仅作用于更新检查与安装包下载 |
| 「关于」弹窗（版本、仓库入口、一键复制脱敏诊断信息、声明） | ✅ 外链走白名单校验 |
| 安装包与卸载清理（NSIS） | ✅ 卸载自动移除 HKCU 右键菜单与本地暂存队列 |
| 品牌图标（窗口 / 任务栏 / 安装器） | ✅ 矢量源图 `assets/app-icon.svg` |

## 实测性能

测试环境：Windows 11 Build 26300、Core i5-9500、SATA 机械盘的 NTFS 卷、Defender 实时保护关闭。
负载：200 个目录 × 200 个 1 KB 文件 = **40,000 个文件**。

| 策略 | 耗时 | 相对基线 |
| :--- | ---: | ---: |
| `DeleteFileW` 串行（朴素写法） | 39.16 s | 1.00x |
| `NtSetInformationFile`（POSIX 语义）串行 | 31.61 s | 1.24x |
| 同上 · 16 线程 | **16.88 s** | **2.32x** |
| 目录句柄 + 相对名 · 8 线程 | 17.35 s | 2.26x |

补充观察：
- **4 线程即接近饱和**，8 → 16 线程只再多 7%（NVMe 上有类似形状）。默认按 `可用核数/2` 并夹在 2~8 之间。
- 枚举 4 万条目约 30 ms —— **枚举从来不是瓶颈**，删除才是。
- 纯枚举/纯删除的完整对比见 `docs/技术方案-快速文件删除工具.md`，测量程序见 `docs/bench/dbench/`。

## 结构

```
crates/
  fd-sys/       Win32/NT 原生原语（零依赖，手写 FFI）：路径前缀、句柄、删除阶梯
  fd-scan/      批量目录枚举（FileIdBothDirectoryInfo）+ 后序遍历
  fd-core/      删除引擎：规划 → 执行（分片并行 / 进度 / 取消 / 失败汇总）+ 保护规则
  fd-recycle/   回收站（IFileOperation，专用 STA 线程，一次批量提交）
  fd-cli/       命令行 + 系统集成（右键菜单注册、多选参数暂存、基准建树）
apps/desktop/
  src/
    App.tsx             主界面与删除流程编排
    api.ts              Tauri 命令封装
    domain/             纯函数领域逻辑（代理设置、版本比较、关于与诊断）
    components/         AppLogo、ConfirmDialog、ui/（Select / TextField / TextArea）
    features/           settings（设置）、about（关于）、update（更新检查与弹窗）
    tokens.css          主题颜色唯一真源；styles.css 仅引用 var(--*)
  src-tauri/
    src/main.rs         Tauri 命令层（窗口、单实例、拖放、IPC）
    src/update.rs       更新检查 / 流式下载 / 脱离进程树安装
    src/external.rs     外链白名单与系统浏览器打开
    src/diagnostics.rs  脱敏系统诊断信息
    installer-hooks.nsh NSIS 卸载清理钩子
    icons/              tauri icon 生成的全平台图标
assets/app-icon.svg     品牌矢量源图
scripts/                更新日志校验、发版说明提取、Git hooks 安装
.agents/skills/release-version/  发版与打 Tag 流程
CHANGELOG.md            更新日志（Release 说明与更新弹窗唯一真源）
THIRD-PARTY-NOTICES.md  第三方组件声明
docs/                   技术调研报告 + 基准测量程序
```

## 构建

前置：Rust（MSVC 工具链）、Node 18+、WebView2 运行时（Win11 自带）。

```powershell
# 1. 命令行工具
cargo build --release -p fd-cli

# 2. 桌面端（必须走 tauri build：cargo build 不会嵌入前端资源，会得到白窗口）
cd apps/desktop
npm install
npm run tauri:build        # 产出安装包 target\release\bundle\nsis\*_x64-setup.exe
# 只需要可执行文件时：npx tauri build --no-bundle
cd ..\..
```

产物：`target\release\fd-cli.exe`、`target\release\FastDelete.exe`、`target\release\bundle\nsis\*_x64-setup.exe`。

开发模式（前端热更新）：

```powershell
cd apps/desktop
npm run tauri dev
```

常用校验：

```powershell
cd apps/desktop
npm run lint     # tsc --noEmit + UI 规则机检（emoji 图标 / 裸原生控件 / 硬编码颜色）
npm test         # vitest 领域逻辑单元测试
npm run build    # 前端生产构建
cd ..\..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node scripts/changelog-policy.mjs check
```

## 用法

### 图形界面

启动 `FastDelete.exe`：

1. 打开 `FastDelete.exe`，把要删除的文件/文件夹拖进窗口；或者直接右键任意文件/文件夹 →「快速删除」。
2. 界面显示目标摘要（文件数 / 目录数 / 总大小）。
3. 点「删除所选项…」→ 选「移入回收站」或「直接删除」。
4. 选直接删除时必须勾选「我已了解不可恢复」，且按钮延迟 500 ms 才可点。

顶栏包含：线程数、右键菜单开关、检查更新、设置、关于。

- **设置**：更新代理三模式（跟随系统代理 / 直连 / 自定义 http·https·socks4·socks5，支持用户名密码；密码仅保存在本次会话内存中，不落盘、不进日志）。代理只用于检查更新与下载安装包，不影响本地删除。
- **关于**：版本号、GitHub 仓库 / 问题反馈 / 版本发布入口、一键复制脱敏诊断信息（应用版本、系统版本、WebView2 版本、右键菜单与代理状态，不含用户名与路径）、本地与联网声明、MIT 许可与第三方组件声明。
- **检查更新**：启动后约 800ms 静默检查 GitHub Release（有新版本才弹窗）；手动检查必有回执。新版本弹窗展示版本号、安装包体积与更新说明，支持流式下载与「立即重启并安装」（PowerShell Helper + `/UPDATE`，脱离当前进程树），失败可降级为浏览器下载。

### 命令行

```powershell
fd-cli plan   <path>...                          # 只打印删除计划（JSON），不动文件
fd-cli delete <path>...                          # 默认移入回收站
fd-cli delete <path>... --permanent --yes        # 直接删除（缺 --yes 会拒绝执行）
fd-cli delete <path>... --permanent --yes --threads 8
fd-cli bench  <空目录> --dirs 40 --per 50 --threads 1,2,4,8
fd-cli register | unregister | status            # 右键菜单注册/注销/查看
fd-cli enqueue <path>... | drain                 # 多选参数暂存（供界面聚合）
```

退出码：`0` 成功 / `1` 有失败项 / `2` 目标被拦截 / `3` 缺少 `--yes` / `64` 用法错误。

## 更新与发版

- 更新检查请求 `https://api.github.com/repos/<OWNER>/<repo>/releases/latest`，按目标平台挑选 `*-setup.exe` 安装包；
  **仓库坐标目前是占位符 `OWNER/fastdelete`**，正式仓库确定后需同步修改三处：`apps/desktop/src-tauri/src/update.rs`、
  `apps/desktop/src/domain/about.ts`、本 README。
- 版本号五处同源（`apps/desktop/package.json`、`package-lock.json`、`apps/desktop/src-tauri/Cargo.toml`、`Cargo.lock`、
  `apps/desktop/src-tauri/tauri.conf.json`），由 `.agents/skills/release-version/scripts/bump_version.py` 统一同步，
  并固化 `CHANGELOG.md` 的 `## [未发布]` 段落。
- 推送 `v*` Tag 触发 `.github/workflows/release.yml`：构建 NSIS 安装包并抽取 `CHANGELOG.md` 对应版本段落作为 Release 正文。
- Git hooks（`core.hooksPath=.githooks`）：提交时校验 `CHANGELOG.md` 同步与 Rust 排版（`npm install` 会自动启用）。

## 为什么快

1. **换删除原语**：`NtSetInformationFile(FileDispositionInformationEx)`，flags `0x13`
   = `DELETE | POSIX_SEMANTICS | IGNORE_READONLY`。
   - POSIX 语义立即 unlink，不必等最后一个句柄关闭；
   - 一个 flag 就解决只读文件，省掉「先清属性再删」的第二次系统调用；
   - 失败按 `0x13 → 0x03 → 0x01 → Win32` 阶梯降级（FAT32 等卷需要）。
2. **先枚举完再统一删**：边遍历边删会让目录索引收缩、可能漏项。
3. **按父目录分片并行**：同一目录的项交给同一 worker，减少目录索引锁争用。
4. **目录句柄 + 相对名**：父目录句柄开一次，子项只传文件名，省掉每项的完整路径解析。
5. **进度节流**：每 100 ms 推一次聚合值，绝不每文件一次 IPC。

## 安全设计

- **默认走回收站**，直接删除是显式选择，且必须 `--yes`（CLI）或勾选确认（GUI）。
- **保护目标拦截**：盘符根、`C:\Windows\System32`、`$Recycle.Bin`、`System Volume Information`、用户主目录、`Program Files` 等直接拒绝，不进入确认流程。
- **链接只删链接本身**：识别 `FILE_ATTRIBUTE_REPARSE_POINT`，递归绝不进入 junction / symlink。
- **manifest 保持 `asInvoker`**：提权进程收不到 Explorer 拖放（UIPI），所以不做全程提权。
- **失败必报**：失败项按 Win32 错误码分组汇总，不静默漏删。
- **更新链路约束**：仅允许 HTTPS 下载；安装包文件名做字符白名单与目录穿越过滤；只允许启动更新临时目录内的 `.exe`；外链打开走静态前缀白名单（防 `file://`、`javascript:` 与相似域名）。
- **隐私**：不采集遥测；诊断信息不含用户名、路径与凭据；自定义代理密码仅存会话内存。

## 已知限制 / 路线

- 右键菜单在 Win11 落在「显示更多选项」里。要进新版主菜单需要**已签名**的稀疏 MSIX 包，对刚起步的开源项目分发摩擦太大，暂不做。
- 回收站路径走 `IFileOperation`，比直接删除慢（要写 `$I` 元数据并搬运数据），跨卷时更慢。
- 不做内置目录浏览，入口只有窗口拖放与右键菜单；未做全卷 MFT/USN 索引（Everything 式搜索）。
- 自动更新的 GitHub 仓库坐标目前为占位符，首次正式发布前需替换为真实仓库；本地/浏览器下载等降级路径仍可用。
- 目前只在 Windows 11 x64 上实测；ARM64 未验证。
- 尚未做代码签名，首次运行会有 SmartScreen 提示。

## 许可

[MIT](./LICENSE)。第三方组件见 [THIRD-PARTY-NOTICES.md](./THIRD-PARTY-NOTICES.md)。
