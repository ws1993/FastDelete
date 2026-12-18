# 第三方组件声明

FastDelete 自身按仓库根目录 [`LICENSE`](./LICENSE)（MIT）许可发布，并在构建与运行时使用下列第三方组件。各组件的版权与许可归各自作者所有，清单按直接依赖整理，实际版本以 `apps/desktop/package.json`、`apps/desktop/src-tauri/Cargo.toml` 及锁文件为准。

## 前端运行时

| 组件 | 许可 | 用途 |
| :--- | :--- | :--- |
| [React](https://github.com/facebook/react) | MIT | 界面渲染 |
| [lucide-react](https://github.com/lucide-icons/lucide) | ISC | 矢量图标（全应用唯一主图标库） |
| [@tauri-apps/api](https://github.com/tauri-apps/tauri) | Apache-2.0 OR MIT | 前端调用原生命令与事件 |

## 构建与测试工具

| 组件 | 许可 | 用途 |
| :--- | :--- | :--- |
| [Vite](https://github.com/vitejs/vite) | MIT | 前端构建与开发服务器 |
| [TypeScript](https://github.com/microsoft/TypeScript) | Apache-2.0 | 静态类型检查 |
| [Vitest](https://github.com/vitest-dev/vitest) | MIT | 单元测试 |

## 原生运行时（Rust）

| 组件 | 许可 | 用途 |
| :--- | :--- | :--- |
| [Tauri](https://github.com/tauri-apps/tauri) 及其官方插件 | Apache-2.0 OR MIT | 桌面壳、窗口、事件与单实例 |
| [Serde / serde_json](https://github.com/serde-rs/serde) | Apache-2.0 OR MIT | 前后端数据序列化 |
| [Reqwest](https://github.com/seanmonstar/reqwest) | Apache-2.0 OR MIT | 检查更新、代理与下载安装包 |
| [SemVer](https://github.com/dtolnay/semver) | MIT OR Apache-2.0 | 语义化版本比较 |

## 说明

- 本清单仅列直接依赖；间接依赖的许可信息以各自包元数据及锁文件为准。
- 每次新增或替换直接依赖后，须同步维护本文件。
