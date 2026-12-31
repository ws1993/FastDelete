---
name: release-version
description: >-
  同步 FastDelete 五处版本号（apps/desktop/package.json、apps/desktop/package-lock.json、
  apps/desktop/src-tauri/Cargo.toml、Cargo.lock、apps/desktop/src-tauri/tauri.conf.json），
  固化 CHANGELOG.md，并提交、创建附注 Tag vX.Y.Z 且推送触发 GitHub Release。
  触发词：更新版本、发版、打 tag、发布新版本、bump version、release version。
  不用于普通业务开发或修改依赖版本。
---

# FastDelete 发版与打 Tag（release-version）

> 由 desktop-tool-delivery 模板装配并适配本仓库目录结构（应用位于 `apps/desktop/`）。

## 1. 版本真源与同步范围

应用内更新检查以 `apps/desktop/src-tauri/Cargo.toml` 的 `env!("CARGO_PKG_VERSION")` 为当前版本，
并与 GitHub Release `vX.Y.Z` 对比。该 Cargo.toml 通过 `version.workspace = true` 继承仓库根
`Cargo.toml` 的 `[workspace.package] version`，因此应用版本的书写位置是根 `Cargo.toml`。
以下 5 处版本号与 `CHANGELOG.md` 必须同次提交保持一致：

| 文件 | 同步字段 |
|---|---|
| `apps/desktop/package.json` | 顶层 `"version"` |
| `apps/desktop/package-lock.json` | 顶层 `"version"` 与 `packages[""].version`（文件存在时同步） |
| `Cargo.toml`（仓库根，workspace 版本真源） | `[workspace.package]` 下 `version`（应用 Cargo.toml 以 `version.workspace = true` 继承；严禁改动依赖版本、edition 等其它字段） |
| `Cargo.lock`（仓库根，workspace 锁文件） | 同步仓库内所有以 `version.workspace = true` 继承版本的成员包（`fastdelete-desktop` 与 `fd-*` crates，共 6 个）的 `version` |
| `apps/desktop/src-tauri/tauri.conf.json` | 顶层 `"version"` |

> 若 `apps/desktop/src-tauri/Cargo.toml` 改成字面量 `version = "..."`，脚本会自动改为就地更新该文件，并在输出中列出实际改动的文件。

## 2. 前置闸门（任一不满足立即停止）

1. 工作区无未提交的无关业务改动（严禁将业务代码混入发版提交）。
2. 目标版本号符合合法 SemVer（`MAJOR.MINOR.PATCH`，去除前导 `v`）；用户未指定版本号时先询问，严禁自行编造。
3. Tag `vX.Y.Z` 在本地与 `origin` 均不存在（`git rev-parse --verify vX.Y.Z` 与 `git ls-remote --tags origin refs/tags/vX.Y.Z`）。
4. `CHANGELOG.md` 顶部 `## [未发布]` 段落非空；若为空，先补全面向用户的变更说明并确认后再发版。

## 3. 执行步骤

1. **前置检查**：
   ```bash
   git status -sb
   git rev-parse --verify "v$VERSION"
   git ls-remote --tags origin "refs/tags/v$VERSION"
   ```
2. **同步版本号并固化更新日志**：
   ```bash
   python .agents/skills/release-version/scripts/bump_version.py "$VERSION"
   ```
   脚本先在内存中完成全部校验再统一写盘，任一步失败都不会留下半改状态；输出会逐行列出实际改动的文件。
   以该清单核查 5 处版本号均已更新为 `$VERSION`，且 `CHANGELOG.md` 已生成 `## [X.Y.Z] - YYYY-MM-DD` 与新的空 `## [未发布]` 段落。
3. **提交发版变更**：
   ```bash
   git add apps/desktop/package.json apps/desktop/package-lock.json \
     Cargo.toml Cargo.lock \
     apps/desktop/src-tauri/tauri.conf.json CHANGELOG.md
  # 若脚本输出显示更新的是 apps/desktop/src-tauri/Cargo.toml（字面量 version 模式），改 add 该文件
   git commit -m "chore(release): bump version to $VERSION"
   ```
   > 必须保留 `chore(release):` 前缀，使 `.github/workflows/ci.yml` 跳过主分支重复构建，仅由 tag 触发 `release.yml`。
4. **创建附注 Tag**：
   ```bash
   git tag -a "v$VERSION" -m "Release v$VERSION"
   ```
5. **推送分支**：
   推送分支与 Tag 将触发外部 GitHub Release 发布，执行前**必须确认用户当次已明确要求完整发版**（或暂停确认）：
   ```bash
   git push origin HEAD
   ```
   因提交前缀为 `chore(release):`，`ci.yml` 会被跳过，本次推送不预热缓存。先确认 main 最近一次真正跑过的 CI 为 success：
   ```bash
   gh run list --workflow=ci.yml --branch=main --limit 5
   ```
6. **核对 tag 目标并推送 Tag**：
   ```bash
   git rev-parse "v$VERSION^{commit}" origin/main   # 两个哈希必须相同
   git push origin "v$VERSION"
   ```
   `release.yml` 的「校验 tag 指向 main 最新提交」步骤会再校验一次，不一致直接失败。若 main 已前进，删除本地 tag 后重打。
7. **汇报结果**：输出旧版本 → 新版本、提交哈希、Tag 名、推送状态，并附仓库 Releases 与 Actions 链接
   （`https://github.com/<OWNER>/fastdelete/releases`）。

## 4. 部分模式支持

| 用户指令 | 执行动作 |
|---|---|
| 更新版本 / 发版 / release 到 X.Y.Z | 完整流程（同步 → 提交 → 打附注 Tag → 推送） |
| 只改版本号 | 仅运行 `bump_version.py`，不提交、不打 Tag |
| 打 tag 但不 push | 同步 → 提交 → 打附注 Tag，不推送 |
| 只 push 已有 tag | 仅推送分支与指定 Tag，不修改文件 |

## 5. 禁令

- 严禁改动依赖版本或 `rust-version`；
- 严禁打轻量 tag（必须 `git tag -a`）；
- 严禁在 `CHANGELOG.md` 未发布段为空时强行发版；
- 严禁 `--amend`、`-f` 强推或 `--no-verify` 跳过钩子（除非用户显式要求）。
