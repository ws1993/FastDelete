#!/usr/bin/env python3
"""Bump FastDelete version across metadata files and finalize CHANGELOG.md.

仓库结构：应用位于 apps/desktop/，Cargo workspace 锁文件位于仓库根 Cargo.lock。
应用版本真源：apps/desktop/src-tauri/Cargo.toml 通过 `version.workspace = true` 继承
根 Cargo.toml 的 `[workspace.package] version`；若该表改成字面量 `version = "..."`，
脚本也会自动识别并就地更新。无论哪种写法，`env!("CARGO_PKG_VERSION")` 都会拿到新版本。

所有改动先在内存中算好并校验通过，再统一写盘：任一文件校验失败时不会留下半改状态。
仅更新应用版本字段（绝不改动依赖版本或 rust-version）。

Usage:
  python bump_version.py 1.0.0
  python bump_version.py v1.0.0
"""

from __future__ import annotations

import argparse
import datetime
import re
from pathlib import Path

SEMVER_PATTERN = re.compile(r"^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.\-]+)?$")
FIRST_JSON_VERSION_PATTERN = re.compile(r'("version"\s*:\s*")[^"]*(")')
PACKAGES_EMPTY_VERSION_PATTERN = re.compile(
    r'("packages"\s*:\s*\{\s*""\s*:\s*\{[^}]*?"version"\s*:\s*")[^"]*(")',
    re.DOTALL,
)
CARGO_TOML_PACKAGE_NAME_PATTERN = re.compile(
    r'(?ms)^\[package\]\s*(?:(?!^\[).)*?^name\s*=\s*"([^"]+)"'
)
CARGO_TOML_PACKAGE_VERSION_PATTERN = re.compile(
    r'(?ms)(^\[package\]\s*(?:(?!^\[).)*?^version\s*=\s*")[^"]*(")'
)
CARGO_TOML_VERSION_INHERITED_PATTERN = re.compile(
    r"(?ms)^\[package\]\s*(?:(?!^\[).)*?^version\.workspace\s*=\s*true\b"
)
CARGO_TOML_WORKSPACE_VERSION_PATTERN = re.compile(
    r'(?ms)(^\[workspace\.package\]\s*(?:(?!^\[).)*?^version\s*=\s*")[^"]*(")'
)


def normalize_version(raw_version: str) -> str:
    version = raw_version.strip()
    if version.startswith(("v", "V")):
        version = version[1:]
    if not SEMVER_PATTERN.match(version):
        raise SystemExit(f"Invalid version '{raw_version}'. Expected semver like 1.0.0")
    return version


def plan_replace_first_json_version(path: Path, new_version: str) -> str:
    text = path.read_text(encoding="utf-8")
    updated, count = FIRST_JSON_VERSION_PATTERN.subn(rf"\g<1>{new_version}\g<2>", text, count=1)
    if count != 1:
        raise SystemExit(f"No version field found in {path}")
    return updated


def plan_update_package_lock(path: Path, new_version: str) -> str:
    text = path.read_text(encoding="utf-8")
    updated, root_count = FIRST_JSON_VERSION_PATTERN.subn(
        rf"\g<1>{new_version}\g<2>", text, count=1
    )
    if root_count != 1:
        raise SystemExit(f"No root version field found in {path}")

    updated, packages_count = PACKAGES_EMPTY_VERSION_PATTERN.subn(
        rf"\g<1>{new_version}\g<2>", updated, count=1
    )
    if packages_count != 1:
        raise SystemExit(f'Could not find packages[""].version in {path}')
    return updated


def plan_update_cargo_toml(path: Path, root: Path, new_version: str) -> tuple[str, list[tuple[Path, str, str]]]:
    """返回 (crate_name, [(目标文件, 新文本, 相对仓库根的展示路径)])。

    - `version.workspace = true`：更新根 Cargo.toml 的 `[workspace.package] version`；
    - 字面量 `version = "..."`：更新本文件 `[package] version`。
    """
    text = path.read_text(encoding="utf-8")
    name_match = CARGO_TOML_PACKAGE_NAME_PATTERN.search(text)
    if not name_match:
        raise SystemExit(f"Could not find [package] name in {path}")
    crate_name = name_match.group(1)

    if CARGO_TOML_VERSION_INHERITED_PATTERN.search(text):
        workspace_toml = root / "Cargo.toml"
        if not workspace_toml.is_file():
            raise SystemExit(f"Missing workspace Cargo.toml: {workspace_toml}")
        workspace_text = workspace_toml.read_text(encoding="utf-8")
        updated, count = CARGO_TOML_WORKSPACE_VERSION_PATTERN.subn(
            rf"\g<1>{new_version}\g<2>", workspace_text, count=1
        )
        if count != 1:
            raise SystemExit(f"Could not find [workspace.package] version in {workspace_toml}")
        return crate_name, [(workspace_toml, updated, "Cargo.toml")]

    updated, count = CARGO_TOML_PACKAGE_VERSION_PATTERN.subn(
        rf"\g<1>{new_version}\g<2>", text, count=1
    )
    if count != 1:
        raise SystemExit(f"Could not find [package] version in {path}")
    return crate_name, [(path, updated, "apps/desktop/src-tauri/Cargo.toml")]


def plan_update_cargo_lock(path: Path, crate_names: list[str], new_version: str) -> str:
    """把 Cargo.lock 中所有继承 workspace 版本的成员包同步到 new_version。"""
    text = path.read_text(encoding="utf-8")
    uses_crlf = "\r\n" in text
    normalized = text.replace("\r\n", "\n")
    for crate_name in crate_names:
        pattern = re.compile(rf'(name = "{re.escape(crate_name)}"\n)version = "[^"]*"')
        normalized, count = pattern.subn(rf'\g<1>version = "{new_version}"', normalized, count=1)
        if count != 1:
            raise SystemExit(f"Could not find package '{crate_name}' version in {path}")
    if uses_crlf:
        normalized = normalized.replace("\n", "\r\n")
    return normalized


def collect_version_inherited_members(root: Path) -> list[str]:
    """遍历仓库内所有 `version.workspace = true` 的包名（含 path 依赖隐式纳入的成员）。"""
    names: list[str] = []
    skip_dirs = {"target", "node_modules", ".git", "dist"}
    for manifest in sorted(root.rglob("Cargo.toml")):
        if any(part in skip_dirs for part in manifest.parts):
            continue
        try:
            text = manifest.read_text(encoding="utf-8")
        except OSError:
            continue
        name_match = CARGO_TOML_PACKAGE_NAME_PATTERN.search(text)
        if name_match and CARGO_TOML_VERSION_INHERITED_PATTERN.search(text):
            names.append(name_match.group(1))
    return names


def plan_finalize_changelog(root: Path, new_version: str) -> str:
    """Lock the [未发布] section to [new_version] and open a fresh unreleased section."""

    path = root / "CHANGELOG.md"
    if not path.is_file():
        raise SystemExit("Missing CHANGELOG.md. Add the unreleased section before releasing.")
    text = path.read_text(encoding="utf-8")
    lines = text.replace("\r\n", "\n").split("\n")

    unreleased_index = None
    for index, line in enumerate(lines):
        if re.match(r"^##\s+\[(未发布|Unreleased)\]", line):
            unreleased_index = index
            break
    if unreleased_index is None:
        raise SystemExit(
            "CHANGELOG.md has no [未发布] / [Unreleased] section; cannot build release notes."
        )

    section_end = len(lines)
    for index in range(unreleased_index + 1, len(lines)):
        if re.match(r"^##\s+\[", lines[index]):
            section_end = index
            break

    section_lines = lines[unreleased_index + 1 : section_end]
    while section_lines and not section_lines[0].strip():
        section_lines.pop(0)
    while section_lines and not section_lines[-1].strip():
        section_lines.pop()
    has_body = any(
        line.strip() and not re.match(r"^###\s+", line) for line in section_lines
    )
    if not has_body:
        raise SystemExit(
            "CHANGELOG.md unreleased section is empty; write the release notes first."
        )
    if re.search(rf"^##\s+\[{re.escape(new_version)}\]", text, flags=re.MULTILINE):
        raise SystemExit(f"CHANGELOG.md already has a section for {new_version}.")

    date = datetime.date.today().isoformat()
    fresh = ["## [未发布]", "", "### 新增", "", "### 修复", "", "### 优化", "", "### 调整", ""]
    updated_lines = (
        lines[:unreleased_index]
        + fresh
        + [f"## [{new_version}] - {date}", ""]
        + section_lines
        + [""]
        + lines[section_end:]
    )
    return "\n".join(updated_lines)


def repo_root_from_script() -> Path:
    """Walk up from script directory to locate repo root containing apps/desktop + CHANGELOG.md."""
    script_path = Path(__file__).resolve()
    for candidate in script_path.parents:
        if (candidate / "apps" / "desktop" / "package.json").is_file() and (
            candidate / "CHANGELOG.md"
        ).is_file():
            return candidate
    return script_path.parents[5]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Bump FastDelete app version across all metadata files.")
    parser.add_argument("version", help="Target semver, with or without leading v (e.g. 1.0.0 or v1.0.0)")
    args = parser.parse_args(argv)

    new_version = normalize_version(args.version)
    root = repo_root_from_script()
    desktop = root / "apps" / "desktop"

    package_json = desktop / "package.json"
    package_lock = desktop / "package-lock.json"
    cargo_toml = desktop / "src-tauri" / "Cargo.toml"
    cargo_lock = root / "Cargo.lock"
    tauri_conf = desktop / "src-tauri" / "tauri.conf.json"

    for required_path in (package_json, cargo_toml, tauri_conf):
        if not required_path.is_file():
            raise SystemExit(f"Missing required file: {required_path}")

    # 第一阶段：所有新内容先在内存中计算并校验，任何一步失败都不会落盘。
    planned: list[tuple[Path, str, str]] = []
    planned.append((root / "CHANGELOG.md", plan_finalize_changelog(root, new_version), "CHANGELOG.md"))

    planned.append(
        (package_json, plan_replace_first_json_version(package_json, new_version), "apps/desktop/package.json")
    )

    if package_lock.is_file():
        planned.append(
            (
                package_lock,
                plan_update_package_lock(package_lock, new_version),
                "apps/desktop/package-lock.json",
            )
        )

    crate_name, cargo_updates = plan_update_cargo_toml(cargo_toml, root, new_version)
    planned.extend(cargo_updates)

    if cargo_lock.is_file():
        lock_names = collect_version_inherited_members(root)
        if crate_name not in lock_names:
            lock_names.insert(0, crate_name)
        planned.append(
            (
                cargo_lock,
                plan_update_cargo_lock(cargo_lock, lock_names, new_version),
                "Cargo.lock（" + "、".join(lock_names) + "）",
            )
        )

    planned.append(
        (tauri_conf, plan_replace_first_json_version(tauri_conf, new_version), "apps/desktop/src-tauri/tauri.conf.json")
    )

    # 第二阶段：统一写盘。
    for path, text, _ in planned:
        path.write_text(text, encoding="utf-8", newline="\n")

    print(f"Bumped app version ({crate_name}) to {new_version} in:")
    for _, _, label in planned:
        print(f"  {label}")
    print(f"Finalized CHANGELOG.md: [{new_version}] section created")
    print(f"Tag should be: v{new_version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
