<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/banner-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="./docs/assets/banner-light.svg" />
  <img alt="FastDelete — Windows 原生快速批量删除" src="./docs/assets/banner-light.svg" width="100%" />
</picture>

<br />
<br />

**面向 Windows 的快速批量删除工具：React + Tauri 2 + Rust 直调 NT 原生 API**  
删除 4 万个小文件，串行就比朴素 `DeleteFileW` 循环快 24%，按目录分片并行快 2.3 倍；数据来自本机真机基准，测量程序随仓库提供。

<p>
  <a href="https://github.com/ws1993/FastDelete/actions/workflows/ci.yml">
    <img src="https://github.com/ws1993/FastDelete/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" />
  </a>
  <a href="https://github.com/ws1993/FastDelete/actions/workflows/release.yml">
    <img src="https://github.com/ws1993/FastDelete/actions/workflows/release.yml/badge.svg" alt="Release" />
  </a>
  <a href="https://github.com/ws1993/FastDelete/stargazers">
    <img src="https://img.shields.io/github/stars/ws1993/FastDelete" alt="Stars" />
  </a>
  <a href="https://github.com/ws1993/FastDelete/releases">
    <img src="https://img.shields.io/github/downloads/ws1993/FastDelete/total" alt="Downloads" />
  </a>
  <a href="https://github.com/ws1993/FastDelete/releases">
    <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4" alt="Platform" />
  </a>
  <a href="https://github.com/ws1993/FastDelete/blob/main/LICENSE">
    <img src="https://img.shields.io/badge/license-MIT-blue" alt="License" />
  </a>
</p>

<p>
  <a href="https://github.com/ws1993/FastDelete/releases"><b>下载安装包 (Releases)</b></a>
  &nbsp;·&nbsp;
  <a href="#核心亮点">核心亮点</a>
  &nbsp;·&nbsp;
  <a href="#界面导览">界面导览</a>
  &nbsp;·&nbsp;
  <a href="#支持能力矩阵">支持能力矩阵</a>
  &nbsp;·&nbsp;
  <a href="#重要限制">重要限制</a>
  &nbsp;·&nbsp;
  <a href="#开发构建">开发构建</a>
</p>

<br />

<img src="./docs/screenshots/main-workspace.png" alt="FastDelete 主界面" width="96%" />

</div>

---

## 核心亮点

- **NT 原生删除原语（分片并行 2.32x）**：删除走 `NtSetInformationFile(FileDispositionInformationEx)`，flags `0x13`（`DELETE | POSIX_SEMANTICS | IGNORE_READONLY`）一次完成删除与只读处理；同一目录的项交给同一 worker。失败按 `0x13 → 0x03 → 0x01 → Win32` 阶梯降级，覆盖 FAT32 等卷；默认线程取 `可用核数 / 2` 并夹在 2~8 之间。
- **先枚举后统一删除**：动态工作队列并行扫描整棵目录树生成完整计划，再按父目录分片执行；扫描阶段不改动磁盘。边遍历边删会让目录索引收缩、可能漏项，所以不做。
- **默认回收站与两级确认**：默认走回收站，由 `IFileOperation` 在专用 STA 线程一次批量提交；直接删除必须显式选择、勾选「我已了解不可恢复」且按钮延迟 500 ms 才可点，CLI 缺 `--yes` 直接拒绝。
- **目录直接删除先移出原路径**：含目录的直接删除先同卷原子移出原路径（毫秒级解锁界面），空间释放交给顶部「后台清理」状态条继续；可单独停止，关闭窗口时自动等待清理完成。
- **危险目标拦截与链接安全**：盘符根、`C:\Windows\System32`、`$Recycle.Bin`、`System Volume Information`、用户主目录、`Program Files` 等目标直接拒绝，不进入确认流程；符号链接 / junction 只删链接本身，递归绝不进入。
- **应用内更新与可信外链**：启动约 800 ms 静默检查 GitHub Latest Release（semver 比较）；安装器经 PowerShell Helper + `/UPDATE` 脱离当前进程树；外链走静态前缀白名单，拒绝 `file://`、`javascript:` 与相似域名。
- **系统集成与隐私**：右键菜单只写 `HKCU`，免管理员；多选聚合用单实例 + 本地暂存队列，右键选 N 项只弹一次确认。不采集遥测；诊断信息不含用户名、路径与凭据；自定义代理密码只保存在会话内存。

---

## 快速上手

1. 前往 [Releases](https://github.com/ws1993/FastDelete/releases) 下载 `*_x64-setup.exe` 并安装（NSIS，当前用户安装；未签名版本首次运行会有 SmartScreen 提示）。
2. 启动 FastDelete：把要删除的文件或文件夹拖进窗口；或点顶栏「启用右键菜单」后，在资源管理器右键目标 →「快速删除」。
3. 点「删除所选项…」查看统计摘要与风险清单，再选「移入回收站」（默认）或「直接删除」。

---

## 界面导览

主界面自上而下为顶栏、后台清理状态条与待删除清单；模态弹窗承载删除确认、设置、关于与软件更新。

### 1. 主界面

<img src="./docs/screenshots/main-workspace.png" alt="FastDelete 主界面" width="96%" />

- **顶栏**：`线程` 选择、「右键菜单：已启用 / 启用右键菜单」、「检查更新」、「设置」、「关于」。
- **待删除清单**：`继续拖入文件或文件夹可追加`；每项可单独移除，`清空` 移除全部；添加阶段不扫描，摘要栏显示 `N 项已选 · 删除前再统计`。
- **删除入口**：`删除所选项…` 点击后才统计一次，统计中显示已扫描文件 / 目录 / 已用时，结果同时作为确认摘要与执行计划。
- **后台清理状态**：直接删除含目录目标后出现，显示文件 / 字节进度、速率与 `停止` 按钮。

### 2. 删除确认弹窗

<img src="./docs/screenshots/confirm-dialog.png" alt="删除确认弹窗" width="96%" />

- 展示目标摘要（文件数 / 目录数 / 总大小）与风险清单，在「移入回收站」（默认焦点）与「直接删除」之间二选一。
- 选择直接删除后进入二级警示：勾选 `我已了解不可恢复`，且危险按钮延迟 500 ms 才可点。

### 3. 设置与关于

<table>
  <tr>
    <td width="50%" valign="top">
      <p align="center"><b>设置</b></p>
      <img src="./docs/screenshots/settings-panel.png" alt="设置弹窗" width="100%" />
      <ul>
        <li>更新代理三模式：跟随系统 / 直连 / 自定义</li>
        <li>自定义支持 http · https · socks4 · socks5 与用户名密码</li>
        <li>代理只作用于更新检查与安装包下载；密码仅保存在会话内存</li>
      </ul>
    </td>
    <td width="50%" valign="top">
      <p align="center"><b>关于</b></p>
      <img src="./docs/screenshots/about-panel.png" alt="关于弹窗" width="100%" />
      <ul>
        <li>版本号、GitHub 仓库 / 问题反馈 / 版本发布入口</li>
        <li>一键复制脱敏诊断信息（不含用户名与路径）</li>
        <li>本地与联网声明、MIT 许可与第三方组件声明</li>
      </ul>
    </td>
  </tr>
</table>

软件更新弹窗由顶栏「检查更新」或启动静默检查触发：以图标 + 标题 + 版本号与安装包体积徽章呈现，更新说明按标题 / 列表 / 链接结构化渲染，支持流式下载、「立即重启并安装」与浏览器下载降级（从浏览器下载 / 前往下载 / 从浏览器打开）。

---

## 支持能力矩阵

| 类型 | 支持范围 | 支持 | 实现与说明 |
| :--- | :--- | :---: | :--- |
| **NTFS 卷 · 直接删除** | 文件 / 目录 / 只读文件 | ✅ | `NtSetInformationFile(0x13)` 直接 unlink；只读由 `IGNORE_READONLY` 一次解决 |
| **NTFS 卷 · 回收站** | 文件 / 目录 | ✅ | `IFileOperation` 批量提交，专用 STA 线程；由系统回收站执行与还原 |
| **FAT32 / exFAT 等卷** | 直接删除 | ✅ | `0x13` 失败时按 `0x03 → 0x01 → Win32` 阶梯降级 |
| **符号链接 / junction** | 链接本身 | ✅ | 识别 `FILE_ATTRIBUTE_REPARSE_POINT`，只删链接，不进入递归 |
| **右键菜单** | 文件 / 文件夹 / 目录空白处 / 驱动器 | ✅ | `HKCU` 注册，免管理员；Windows 11 位于「显示更多选项」 |
| **窗口拖放** | 文件 / 文件夹 | ✅ | Tauri 原生拖放事件，取得真实磁盘路径 |
| **命令行 `fd-cli`** | `plan` / `delete` / `bench` / `register` 等 | ✅ | 退出码 `0` 成功 / `1` 有失败项 / `2` 目标被拦截 / `3` 缺少 `--yes` / `64` 用法错误 |
| **应用内更新** | 检查 / 流式下载 / `/UPDATE` 安装 | ✅ | GitHub Latest Release + semver；失败可降级浏览器下载 |
| **ARM64** | — | ❌ | 仅在 Windows 11 x64 实测，ARM64 未验证 |
| **代码签名** | — | ❌ | 尚未签名，首次运行会出现 SmartScreen 提示 |
| **Win11 新版主菜单** | — | ❌ | 需要已签名稀疏 MSIX 包，暂不做；使用「显示更多选项」 |
| **内置目录浏览 / 全卷索引** | — | ❌ | 不提供；入口只有窗口拖放与右键菜单 |

<details>
<summary><b>展开查看：完整功能模块清单</b></summary>

<br />

| 模块 | 能力 |
| :--- | :--- |
| **桌面端界面** | 拖放 / 右键入列、待删除清单（单项移除、清空）、线程数选择、删除前统计一次摘要、二级确认、进度（文件 / 目录 / 字节 / 速率）、取消、失败分组汇总、后台清理状态条、直接删除警示（勾选 + 500 ms 延迟） |
| **右键菜单** | `HKCU` 注册 / 注销 / 状态查看；文件、文件夹、目录空白处、驱动器四类入口；多选聚合（单实例 + 参数暂存队列） |
| **回收站** | `IFileOperation` 批量提交，专用 STA 线程；由系统回收站执行与还原 |
| **命令行 `fd-cli`** | `plan`、`delete`（`--permanent --yes --threads N`）、`bench`（`--dirs --per --size --threads`）、`register` / `unregister` / `status`、`enqueue` / `drain` |
| **更新** | 启动约 800 ms 静默检查、手动检查必有回执、semver 比较、版本号 / 体积 / 更新说明弹窗、流式下载、PowerShell Helper + `/UPDATE`、浏览器下载降级 |
| **更新代理设置** | 三模式：跟随系统 / 直连 / 自定义（http · https · socks4 · socks5，支持用户名密码）；仅作用于更新检查与安装包下载 |
| **关于弹窗** | 版本号、GitHub 仓库 / 问题反馈 / 版本发布入口、一键复制脱敏诊断信息、本地与联网声明、MIT 许可与第三方组件声明 |
| **隐私** | 不采集遥测；诊断信息不含用户名、路径与凭据；自定义代理密码仅保存在本次会话内存，不落盘、不进日志 |
| **安装与卸载** | NSIS 安装包；卸载自动移除 HKCU 右键菜单与本地暂存队列 |
| **品牌资产** | 矢量源图 `assets/app-icon.svg`；`tauri icon` 生成窗口 / 任务栏 / 安装器图标 |

</details>

---

## 重要限制

> [!NOTE]
> 以下为当前版本的已知边界与行为约定，使用前请留意：

1. **Win11 右键菜单位置**：菜单注册在传统上下文菜单中，位于「显示更多选项」里。要进入新版主菜单需要已签名的稀疏 MSIX 包，暂不做。
2. **回收站比直接删除慢**：回收站路径由 `IFileOperation` 执行，要写 `$I` 元数据并搬运数据，跨卷更慢；执行期间无法逐项报告进度。需要速度时改选「直接删除」并完成确认。
3. **平台范围**：仅在 Windows 11 x64 实测，ARM64 未验证。
4. **无代码签名**：首次运行会出现 SmartScreen 提示；确认来源后选「仍要运行」。
5. **不做目录浏览与全卷索引**：入口只有窗口拖放与右键菜单；未实现 Everything 式 MFT/USN 搜索。
6. **保护规则只拦目标自身**：只拦截盘符根、`C:\Windows\System32`、`$Recycle.Bin`、`System Volume Information`、用户主目录、`Program Files` 等目标本身，不拦其下子项。
7. **提权进程收不到拖放**：manifest 保持 `asInvoker`，右键菜单依赖 HKCU 注册；需要管理员权限时请用 `fd-cli`。
8. **链接只删链接本身**：符号链接与 junction 不会递归进入。
9. **更新链路约束**：安装包仅允许 HTTPS 下载；自定义代理只作用于更新检查与安装包下载，不影响本地删除；更新检查需要能访问 GitHub API。

---

## 开发构建

React + Tauri 2 + Rust 直调 NT 原生 API。设计与性能分析见 [`docs/技术方案-快速文件删除工具.md`](./docs/技术方案-快速文件删除工具.md)，基准测量程序见 [`docs/bench/dbench/`](./docs/bench/dbench/)。

### 环境与命令

工具链要求：**Rust（MSVC 工具链）** / **Node 18+** / **WebView2 运行时**（Windows 11 自带）。

```powershell
# 1. 命令行工具
cargo build --release -p fd-cli

# 2. 桌面端（必须走 tauri build：cargo build 不会嵌入前端资源，会得到白窗口）
cd apps/desktop
npm install                  # 同时通过 prepare 启用 Git hooks（core.hooksPath=.githooks）
npm run tauri dev            # 开发模式：前端热更新
npm run tauri:build          # 产出安装包 target\release\bundle\nsis\*_x64-setup.exe
npx tauri build --no-bundle  # 只需要可执行文件时

# 3. 校验与测试
npm run lint                 # tsc --noEmit + UI 规则机检（emoji 图标 / 裸原生控件 / 硬编码颜色）
npm test                     # vitest 领域逻辑单元测试
npm run build                # 前端生产构建
cd ..\..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node scripts/changelog-policy.mjs check
```

产物：`target\release\fd-cli.exe`、`target\release\FastDelete.exe`、`target\release\bundle\nsis\*_x64-setup.exe`。

<details>
<summary><b>开发者参考：目录结构</b></summary>

<br />

```
crates/
  fd-sys/       Win32/NT 原生原语（零依赖，手写 FFI）：路径前缀、句柄、删除阶梯
  fd-scan/      批量目录枚举（FileIdBothDirectoryInfo）+ 动态工作队列并行 + 后序遍历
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
  scripts/              check-ui-rules.mjs（UI 规则机检）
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
docs/                   技术调研报告 + 基准测量程序 + banner 与界面截图
```

</details>

<details>
<summary><b>开发者参考：实测性能与设计依据</b></summary>

<br />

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

**为什么快**：

1. **换删除原语**：`NtSetInformationFile(FileDispositionInformationEx)`，flags `0x13` = `DELETE | POSIX_SEMANTICS | IGNORE_READONLY`。POSIX 语义立即 unlink，不必等最后一个句柄关闭；一个 flag 就解决只读文件，省掉「先清属性再删」的第二次系统调用；失败按 `0x13 → 0x03 → 0x01 → Win32` 阶梯降级（FAT32 等卷需要）。
2. **先枚举完再统一删**：边遍历边删会让目录索引收缩、可能漏项。
3. **按父目录分片并行**：同一目录的项交给同一 worker，减少目录索引锁争用。
4. **目录句柄 + 相对名**：父目录句柄开一次，子项只传文件名，省掉每项的完整路径解析。
5. **进度节流**：每 100 ms 推一次聚合值，绝不每文件一次 IPC。

**安全设计**：

- **默认走回收站**，直接删除是显式选择，且必须 `--yes`（CLI）或勾选确认（GUI）。
- **保护目标拦截**：盘符根、`C:\Windows\System32`、`$Recycle.Bin`、`System Volume Information`、用户主目录、`Program Files` 等直接拒绝，不进入确认流程。
- **链接只删链接本身**：识别 `FILE_ATTRIBUTE_REPARSE_POINT`，递归绝不进入 junction / symlink。
- **manifest 保持 `asInvoker`**：提权进程收不到 Explorer 拖放（UIPI），所以不做全程提权。
- **失败必报**：失败项按 Win32 错误码分组汇总，不静默漏删。
- **更新链路约束**：仅允许 HTTPS 下载；安装包文件名做字符白名单与目录穿越过滤；只允许启动更新临时目录内的 `.exe`；外链打开走静态前缀白名单。
- **隐私**：不采集遥测；诊断信息不含用户名、路径与凭据；自定义代理密码仅存会话内存。

</details>

<details>
<summary><b>开发者参考：更新与发版</b></summary>

<br />

- 更新检查请求 GitHub 仓库 `ws1993/FastDelete` 的 Latest Release，按目标平台挑选 `*-setup.exe` 安装包；仓库坐标在 `apps/desktop/src-tauri/src/update.rs`、`apps/desktop/src/domain/about.ts`、`apps/desktop/src-tauri/src/external.rs`（白名单测试断言）与根 `Cargo.toml`（`repository`）中维护，更换仓库需同步修改。
- 版本号五处同源（`apps/desktop/package.json`、`package-lock.json`、`apps/desktop/src-tauri/Cargo.toml`、`Cargo.lock`、`apps/desktop/src-tauri/tauri.conf.json`），由 `.agents/skills/release-version/scripts/bump_version.py` 统一同步，并固化 `CHANGELOG.md` 的 `## [未发布]` 段落。
- 推送 `v*` Tag 触发 `.github/workflows/release.yml`：构建 NSIS 安装包并抽取 `CHANGELOG.md` 对应版本段落作为 Release 正文。
- Git hooks（`core.hooksPath=.githooks`）：提交时校验 `CHANGELOG.md` 同步与 Rust 排版（`npm install` 会自动启用）。

</details>

<details>
<summary><b>文档维护约束（强制，面向所有提交者）</b></summary>

<br />

README 是本项目的功能契约。**功能与文档必须同源**，以下规则对任何提交者生效：

1. **同提交同步**：任何面向用户的功能变更——新增、修改或移除界面元素与交互、可用参数、支持的输入格式、状态与行为、更新机制、系统集成入口——必须在**同一次提交**内更新 README 的对应章节。功能完成而 README 未同步的提交视为未完成。
2. **截图同步**：涉及界面变化时，必须同步更新 `docs/screenshots/` 下的对应截图。要求来自**真实运行窗口**，不得用原型图或设计稿冒充；文件名保持 kebab-case 语义命名，并在 README 中就近引用。
3. **失效即改写**：功能被移除或行为改变时，README 中描述该功能的段落与「重要限制」条目必须改写或删除；限制被解除时同步删除对应条目，而不是留着「以后会做」。
4. **能力描述不得超前**：README 只写已实现且可复现的能力；规划中的能力写在 issues 或设计文档，不进入 README 的功能描述。
5. **版本号不硬编码**：README 不写具体版本号，版本以 `apps/desktop/package.json`、`apps/desktop/src-tauri/tauri.conf.json` 与 `Cargo.toml` 为准，避免版本漂移。
6. **提交前自检**：① 变更是否改变用户可见行为？② 若是，README 对应章节是否已更新？③ 涉及界面是否已替换截图？④ 面向用户的变更是否已在 `CHANGELOG.md` 的「未发布」段落记录？四问答「否/未更新」即不得合入。
7. **更新日志同步**：面向用户的新增 / 修复 / 优化 / 调整必须在同一次提交内写入 `CHANGELOG.md` 顶部「## [未发布]」段落的对应分类，从用户视角描述并做取舍：只写主体更新，细节不写，成批同类改动合并为一条总述。发布时固化为 `## [x.y.z] - 日期`，Release 正文据其生成。

</details>

---

## 许可证

**MIT** — 允许自由使用、复制、修改、合并、发布、分发、再许可与销售。完整条款见仓库根目录 [`LICENSE`](./LICENSE)。

- **允许**：商业与非商业使用、修改、再分发，需保留版权声明与许可声明。
- **禁止**：无担保；作者不对使用造成的损失负责（软件按「现状」提供）。
- **其他**：第三方组件声明见 [`THIRD-PARTY-NOTICES.md`](./THIRD-PARTY-NOTICES.md)。

---

## Star 历史

[![Star History Chart](https://api.star-history.com/svg?repos=ws1993/FastDelete&type=Date&theme=light)](https://star-history.com/#ws1993/FastDelete&Date)

---

## 友链

- [Linux.do](https://linux.do/) — 开发者与极客技术交流社区。
