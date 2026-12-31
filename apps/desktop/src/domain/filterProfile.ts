/**
 * 文件过滤与方案领域模型（纯函数，无 UI 依赖）。
 *
 * 语义：多个条件之间为 AND（同时满足）；只作用于普通文件。
 * 启用过滤后仅删除匹配的文件，目录结构与未匹配文件保留。
 * 大小单位为 MB（1 MB = 1024 × 1024 字节），时间为「修改时间早于」某个截止时刻。
 */

export const MB = 1024 * 1024;
const DAY_MS = 24 * 60 * 60 * 1000;

/** 时间条件：相对（早于 N 天前，每次应用重新计算）或绝对（早于某个本地时间点） */
export type TimeRule =
  | { kind: "relative"; days: number }
  | { kind: "absolute"; before: string };

export type FilterRules = {
  /** 最小大小（MB，≥），null = 不限 */
  minSizeMB: number | null;
  /** 最大大小（MB，≤），null = 不限 */
  maxSizeMB: number | null;
  time: TimeRule | null;
  /** 允许删除的后缀（小写、不含点），空数组 = 不限 */
  extensions: string[];
};

export type FilterProfile = {
  id: string;
  name: string;
  rules: FilterRules;
  updatedAt: number;
};

/** 当前生效的过滤：规则快照 + 来源方案（可来自未保存的草稿） */
export type ActiveFilter = {
  rules: FilterRules;
  profileId: string | null;
  profileName: string | null;
};

/** 传给后端的过滤条件（与 Rust `FilterSpec` 的 camelCase 字段对齐） */
export type FilterSpecDto = {
  minSize?: number;
  maxSize?: number;
  modifiedBeforeMs?: number;
  extensions?: string[];
};

export const EMPTY_RULES: FilterRules = {
  minSizeMB: null,
  maxSizeMB: null,
  time: null,
  extensions: [],
};

export const PROFILES_STORAGE_KEY = "fastdelete.filterProfiles.v1";
export const ACTIVE_FILTER_STORAGE_KEY = "fastdelete.activeFilter.v1";

/** 把逗号 / 空格 / 分号 / 顿号分隔的后缀文本拆成归一化后缀数组 */
export function parseExtensionsInput(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/[\s,，;；、]+/)) {
    const ext = raw.trim().replace(/^\.+/, "").toLowerCase();
    if (ext && !out.includes(ext)) out.push(ext);
  }
  return out;
}

export function formatExtensions(extensions: string[]): string {
  return extensions.join(", ");
}

export function isRulesActive(rules: FilterRules): boolean {
  return (
    rules.minSizeMB !== null ||
    rules.maxSizeMB !== null ||
    rules.time !== null ||
    rules.extensions.length > 0
  );
}

/** 校验规则，返回中文错误提示；合法返回 null */
export function validateRules(rules: FilterRules): string | null {
  if (rules.minSizeMB !== null && (!Number.isFinite(rules.minSizeMB) || rules.minSizeMB < 0)) {
    return "最小大小必须是不小于 0 的数字";
  }
  if (rules.maxSizeMB !== null && (!Number.isFinite(rules.maxSizeMB) || rules.maxSizeMB < 0)) {
    return "最大大小必须是不小于 0 的数字";
  }
  if (
    rules.minSizeMB !== null &&
    rules.maxSizeMB !== null &&
    rules.minSizeMB > rules.maxSizeMB
  ) {
    return "最小大小不能大于最大大小";
  }
  if (rules.time?.kind === "relative") {
    if (!Number.isFinite(rules.time.days) || rules.time.days < 1) {
      return "相对时间必须是不小于 1 的天数";
    }
  }
  if (rules.time?.kind === "absolute") {
    const ms = Date.parse(rules.time.before);
    if (!rules.time.before || Number.isNaN(ms)) {
      return "请填写有效的截止时间";
    }
  }
  return null;
}

/** 规则 → 后端过滤条件。无生效条件返回 null */
export function resolveFilter(rules: FilterRules, now = Date.now()): FilterSpecDto | null {
  if (!isRulesActive(rules)) return null;
  const spec: FilterSpecDto = {};
  if (rules.minSizeMB !== null) spec.minSize = Math.round(rules.minSizeMB * MB);
  if (rules.maxSizeMB !== null) spec.maxSize = Math.round(rules.maxSizeMB * MB);
  if (rules.time) {
    const ms =
      rules.time.kind === "relative"
        ? now - rules.time.days * DAY_MS
        : Date.parse(rules.time.before);
    if (Number.isFinite(ms)) spec.modifiedBeforeMs = ms;
  }
  if (rules.extensions.length > 0) spec.extensions = [...rules.extensions];
  return spec;
}

function fmtMB(mb: number): string {
  if (mb >= 1024) return `${(mb / 1024).toFixed(mb % 1024 === 0 ? 0 : 1)} GB`;
  return `${mb} MB`;
}

function fmtLocalTime(value: string): string {
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** 规则的中文摘要（用于主页提示条与方案列表） */
export function summarizeRules(rules: FilterRules): string {
  const parts: string[] = [];
  if (rules.minSizeMB !== null && rules.maxSizeMB !== null) {
    parts.push(`大小 ${fmtMB(rules.minSizeMB)} ~ ${fmtMB(rules.maxSizeMB)}`);
  } else if (rules.minSizeMB !== null) {
    parts.push(`大小 ≥ ${fmtMB(rules.minSizeMB)}`);
  } else if (rules.maxSizeMB !== null) {
    parts.push(`大小 ≤ ${fmtMB(rules.maxSizeMB)}`);
  }
  if (rules.time) {
    parts.push(
      rules.time.kind === "relative"
        ? `早于 ${rules.time.days} 天前`
        : `早于 ${fmtLocalTime(rules.time.before)}`,
    );
  }
  if (rules.extensions.length > 0) {
    const shown = rules.extensions.slice(0, 3).join(" / ");
    const more = rules.extensions.length > 3 ? ` 等 ${rules.extensions.length} 种` : "";
    parts.push(`后缀 ${shown}${more}`);
  }
  return parts.length > 0 ? parts.join(" · ") : "未设置条件";
}

// ─────────────────────────── 校验与序列化 ───────────────────────────

function toNumberOrNull(v: unknown): number | null | undefined {
  if (v === null || v === undefined) return null;
  if (typeof v === "number" && Number.isFinite(v)) return v;
  if (typeof v === "string") {
    const t = v.trim();
    if (t === "") return null;
    const n = Number(t);
    return Number.isFinite(n) ? n : undefined;
  }
  return undefined;
}

/** 从不可信输入解析 FilterRules；非法返回 null */
export function parseRules(raw: unknown): FilterRules | null {
  if (typeof raw !== "object" || raw === null) return null;
  const r = raw as Record<string, unknown>;

  const minSizeMB = toNumberOrNull(r.minSizeMB);
  const maxSizeMB = toNumberOrNull(r.maxSizeMB);
  if (minSizeMB === undefined || maxSizeMB === undefined) return null;

  let time: TimeRule | null = null;
  if (r.time !== null && r.time !== undefined) {
    if (typeof r.time !== "object") return null;
    const t = r.time as Record<string, unknown>;
    if (t.kind === "relative") {
      const days = toNumberOrNull(t.days);
      if (days === null || days === undefined) return null;
      time = { kind: "relative", days };
    } else if (t.kind === "absolute") {
      if (typeof t.before !== "string" || !t.before) return null;
      time = { kind: "absolute", before: t.before };
    } else {
      return null;
    }
  }

  let extensions: string[] = [];
  if (r.extensions !== undefined && r.extensions !== null) {
    if (!Array.isArray(r.extensions)) return null;
    const parts: string[] = [];
    for (const item of r.extensions) {
      if (typeof item !== "string") return null;
      parts.push(item);
    }
    extensions = parseExtensionsInput(parts.join(" "));
  }

  const rules: FilterRules = { minSizeMB, maxSizeMB, time, extensions };
  return validateRules(rules) === null ? rules : null;
}

export function newId(): string {
  const c = globalThis.crypto as Crypto | undefined;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `fp-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

/** 从不可信输入解析方案；非法返回 null */
export function parseProfile(raw: unknown): FilterProfile | null {
  if (typeof raw !== "object" || raw === null) return null;
  const p = raw as Record<string, unknown>;
  const name = typeof p.name === "string" ? p.name.trim() : "";
  if (!name) return null;
  const rules = parseRules(p.rules);
  if (!rules) return null;
  return {
    id: typeof p.id === "string" && p.id ? p.id : newId(),
    name,
    rules,
    updatedAt: typeof p.updatedAt === "number" && Number.isFinite(p.updatedAt) ? p.updatedAt : Date.now(),
  };
}

// ─────────────────────────── 本地存储 ───────────────────────────

export function loadProfiles(storage: Pick<Storage, "getItem">): FilterProfile[] {
  try {
    const raw = storage.getItem(PROFILES_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: FilterProfile[] = [];
    for (const item of parsed) {
      const p = parseProfile(item);
      if (p && !out.some((x) => x.id === p.id)) out.push(p);
    }
    return out;
  } catch {
    return [];
  }
}

export function saveProfiles(storage: Pick<Storage, "setItem">, profiles: FilterProfile[]): void {
  try {
    storage.setItem(PROFILES_STORAGE_KEY, JSON.stringify(profiles));
  } catch {
    /* 存储不可用时忽略 */
  }
}

export function loadActiveFilter(storage: Pick<Storage, "getItem">): ActiveFilter | null {
  try {
    const raw = storage.getItem(ACTIVE_FILTER_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (typeof parsed !== "object" || parsed === null) return null;
    const rules = parseRules(parsed.rules);
    if (!rules || !isRulesActive(rules)) return null;
    return {
      rules,
      profileId: typeof parsed.profileId === "string" ? parsed.profileId : null,
      profileName: typeof parsed.profileName === "string" ? parsed.profileName : null,
    };
  } catch {
    return null;
  }
}

export function saveActiveFilter(
  storage: Pick<Storage, "setItem" | "removeItem">,
  active: ActiveFilter | null,
): void {
  try {
    if (!active) {
      storage.removeItem(ACTIVE_FILTER_STORAGE_KEY);
      return;
    }
    storage.setItem(ACTIVE_FILTER_STORAGE_KEY, JSON.stringify(active));
  } catch {
    /* 忽略 */
  }
}

// ─────────────────────────── 方案导入导出 ───────────────────────────

export type ProfilesExport = {
  app: "FastDelete";
  kind: "filter-profiles";
  version: 1;
  exportedAt: string;
  profiles: FilterProfile[];
};

export function exportProfilesJson(profiles: FilterProfile[], now = new Date()): string {
  const payload: ProfilesExport = {
    app: "FastDelete",
    kind: "filter-profiles",
    version: 1,
    exportedAt: now.toISOString(),
    profiles,
  };
  return JSON.stringify(payload, null, 2);
}

export type ImportResult =
  | { ok: true; profiles: FilterProfile[] }
  | { ok: false; error: string };

/** 解析导入文本：支持导出格式，也兼容裸方案数组 */
export function importProfilesJson(text: string): ImportResult {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { ok: false, error: "文件不是有效的 JSON" };
  }

  let list: unknown;
  if (Array.isArray(parsed)) {
    list = parsed;
  } else if (typeof parsed === "object" && parsed !== null) {
    const obj = parsed as Record<string, unknown>;
    if (obj.kind !== undefined && obj.kind !== "filter-profiles") {
      return { ok: false, error: "不是 FastDelete 过滤方案文件" };
    }
    list = obj.profiles;
  }

  if (!Array.isArray(list)) {
    return { ok: false, error: "文件中没有找到方案列表" };
  }

  const profiles: FilterProfile[] = [];
  for (const item of list) {
    const p = parseProfile(item);
    if (p && !profiles.some((x) => x.id === p.id)) profiles.push(p);
  }
  if (profiles.length === 0) {
    return { ok: false, error: "文件中没有可用的过滤方案" };
  }
  return { ok: true, profiles };
}

/** 合并方案：同名覆盖（保留已有 id），其余追加 */
export function mergeProfiles(
  existing: FilterProfile[],
  incoming: FilterProfile[],
  now = Date.now(),
): { profiles: FilterProfile[]; added: number; updated: number } {
  const next = existing.map((p) => ({ ...p, rules: { ...p.rules, extensions: [...p.rules.extensions] } }));
  let added = 0;
  let updated = 0;
  for (const inc of incoming) {
    const idx = next.findIndex((p) => p.name === inc.name);
    if (idx >= 0) {
      next[idx] = {
        ...inc,
        id: next[idx].id,
        updatedAt: now,
      };
      updated += 1;
    } else {
      next.push({ ...inc, id: newId(), updatedAt: now });
      added += 1;
    }
  }
  return { profiles: next, added, updated };
}
