#!/usr/bin/env node
/**
 * 桌面端 UI 规则机检脚本（复制自 desktop-tool-delivery 模板并按本项目选型配置）。
 *
 * 用法：npm run ui:check   （或 node scripts/check-ui-rules.mjs）
 * 退出码：0 = 全部通过；1 = 存在违规。
 *
 * 规则清单：
 *   UI-001  禁止用系统彩色 Emoji 充当图标
 *   UI-002  禁止裸原生 <select> / <textarea> 与浏览器 alert/confirm/prompt
 *   UI-003  禁止无样式类名的裸原生 <input>（必须使用组件库或受控统一样式类）
 *   UI-005  图标库唯一性约束：全应用锁定唯一主图标库，禁止混用其它图标包
 *   UI-006  业务源码禁止硬编码颜色字面量（唯一颜色源为 Token 文件）
 */
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(ROOT, "src");

// ==================== 按项目实际选型配置 ====================
/** 选用的主组件库：'antd' | 'shadcn' | 'other'（本项目：轻量自研控件，位于 src/components/ui） */
const UI_LIBRARY = "other";

/** 唯一主图标包名 */
const PRIMARY_ICON_LIBRARY = "lucide-react";

/** 其余常见图标库（自动排除 PRIMARY_ICON_LIBRARY，防止同应用混用多套图标库） */
const KNOWN_ICON_LIBRARIES = [
  "lucide-react",
  "kubai-icons-react",
  "@phosphor-icons/react",
  "@tabler/icons-react",
  "@ant-design/icons",
  "react-icons",
  "@heroicons/react",
];

/** 允许出现颜色字面量的白名单（仅限主题 Token 真源与品牌矢量 Logo） */
const COLOR_ALLOWLIST = new Map([
  ["src/tokens.css", "主题 Token 真源（全应用唯一颜色定义处）"],
  ["src/components/AppLogo.tsx", "品牌矢量 Logo（SVG 品牌资产）"],
]);

/** 允许直接封装原生 <input>/<select>/<textarea> 的共享底层组件路径前缀 */
const RAW_INPUT_ALLOW_PREFIXES = ["src/components/ui/"];
// ============================================================

const FORBIDDEN_ICON_LIBRARIES = KNOWN_ICON_LIBRARIES.filter((pkg) => pkg !== PRIMARY_ICON_LIBRARY);
const findings = [];

const toPosix = (p) => p.split(sep).join("/");

function walk(dir) {
  const out = [];
  if (!existsSync(dir)) return out;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walk(full));
    } else if (/\.(tsx?|css)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function isTestFile(file) {
  return /\.(test|spec)\.tsx?$/.test(file);
}

function lineOf(text, index) {
  let line = 1;
  for (let i = 0; i < index && i < text.length; i += 1) {
    if (text[i] === "\n") line += 1;
  }
  return line;
}

function report(rule, file, text, index, message) {
  findings.push({
    rule,
    file: toPosix(relative(ROOT, file)),
    line: lineOf(text, index),
    message,
  });
}

function scanTag(text, start) {
  let quote = null;
  let depth = 0;
  for (let i = start + 1; i < text.length; i += 1) {
    const ch = text[i];
    if (quote) {
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
    } else if (ch === "{") {
      depth += 1;
    } else if (ch === "}") {
      depth = Math.max(0, depth - 1);
    } else if (ch === ">" && depth === 0) {
      return text.slice(start, i + 1);
    }
  }
  return text.slice(start);
}

const files = walk(SRC);
const sourceFiles = files.filter((f) => /\.tsx?$/.test(f) && !isTestFile(f));

// UI-001：禁止系统彩色 Emoji 充当图标
const EMOJI_RE = /\p{Emoji_Presentation}/gu;
for (const file of sourceFiles) {
  const text = readFileSync(file, "utf8");
  for (const m of text.matchAll(EMOJI_RE)) {
    report(
      "UI-001",
      file,
      text,
      m.index,
      `禁止使用 Emoji 充当图标（发现 "${m[0]}"），请改用主图标库 ${PRIMARY_ICON_LIBRARY}`,
    );
  }
}

// UI-002 / UI-003：禁止裸原生表单控件与浏览器原生弹窗
for (const file of sourceFiles.filter((f) => f.endsWith(".tsx"))) {
  const rel = toPosix(relative(ROOT, file));
  const text = readFileSync(file, "utf8");

  for (const m of text.matchAll(/\b(?:window\.)?(alert|confirm|prompt)\s*\(/g)) {
    report(
      "UI-002",
      file,
      text,
      m.index,
      `禁止调用浏览器原生 ${m[1]}()，请使用受控弹窗组件`,
    );
  }

  if (RAW_INPUT_ALLOW_PREFIXES.some((prefix) => rel.startsWith(prefix))) {
    continue;
  }

  for (const m of text.matchAll(/<(select|textarea)\b/g)) {
    report(
      "UI-002",
      file,
      text,
      m.index,
      `禁止在业务页面使用裸原生 <${m[1]}>，请使用 src/components/ui 下的统一封装组件`,
    );
  }

  for (const m of text.matchAll(/<input\b/g)) {
    const tag = scanTag(text, m.index);
    const typeMatch = tag.match(/\btype\s*=\s*["']([^"']+)["']/);
    const type = typeMatch ? typeMatch[1] : "text";
    if (type === "file" || type === "hidden") continue;
    if (!/\bclassName\s*=/.test(tag)) {
      report(
        "UI-003",
        file,
        text,
        m.index,
        "禁止无样式类名的裸原生 <input>，请使用 src/components/ui 下的统一封装组件或受控样式类",
      );
    }
  }
}

// UI-005：唯一图标库检查
for (const file of sourceFiles) {
  const text = readFileSync(file, "utf8");
  for (const m of text.matchAll(/from\s*['"]([^'"]+)['"]/g)) {
    const mod = m[1];
    const hit = FORBIDDEN_ICON_LIBRARIES.find((pkg) => mod === pkg || mod.startsWith(`${pkg}/`));
    if (hit) {
      report(
        "UI-005",
        file,
        text,
        m.index,
        `禁止混用图标库 ${mod}，本应用唯一主图标库已锁定为 ${PRIMARY_ICON_LIBRARY}`,
      );
    }
  }
}

// UI-006：业务源码禁止硬编码颜色字面量
const COLOR_RE = /(#[0-9a-fA-F]{3,8}\b|\brgba?\s*\()/g;
for (const file of sourceFiles) {
  const rel = toPosix(relative(ROOT, file));
  if (COLOR_ALLOWLIST.has(rel)) continue;
  const text = readFileSync(file, "utf8");
  for (const m of text.matchAll(COLOR_RE)) {
    report(
      "UI-006",
      file,
      text,
      m.index,
      `禁止硬编码颜色 "${m[0]}"，请改用样式 Token（var(--*)）`,
    );
  }
}

if (findings.length === 0) {
  console.log(
    `UI 规则检查通过：扫描 ${files.length} 个源文件（主组件库 ${UI_LIBRARY}，主图标库 ${PRIMARY_ICON_LIBRARY}，0 处违规）`,
  );
  process.exit(0);
}

console.error(`UI 规则检查失败：${findings.length} 处违规\n`);
for (const item of findings) {
  console.error(`  [${item.rule}] ${item.file}:${item.line}  ${item.message}`);
}
process.exit(1);
