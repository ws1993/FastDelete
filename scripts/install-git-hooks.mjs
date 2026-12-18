#!/usr/bin/env node
// 启用仓库自带的 Git hooks（.githooks/commit-msg 与 .githooks/pre-commit）。
// 由 apps/desktop/package.json 的 prepare 脚本在 npm install 后自动执行。
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

if (!existsSync(resolve(repoRoot, '.git'))) {
  process.exit(0);
}

try {
  const current = execFileSync('git', ['config', '--get', 'core.hooksPath'], {
    cwd: repoRoot,
    encoding: 'utf8',
  }).trim();
  if (current === '.githooks') {
    process.exit(0);
  }
} catch {
  // core.hooksPath 尚未设置
}

execFileSync('git', ['config', 'core.hooksPath', '.githooks'], {
  cwd: repoRoot,
  stdio: 'inherit',
});
console.log(
  '已启用仓库 Git hooks（core.hooksPath = .githooks）：提交时校验 CHANGELOG.md 同步与 Rust 排版。',
);
