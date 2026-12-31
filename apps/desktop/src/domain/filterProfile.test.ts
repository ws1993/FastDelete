import { describe, expect, it } from "vitest";
import {
  ACTIVE_FILTER_STORAGE_KEY,
  EMPTY_RULES,
  MB,
  PROFILES_STORAGE_KEY,
  exportProfilesJson,
  formatExtensions,
  importProfilesJson,
  isRulesActive,
  loadActiveFilter,
  loadProfiles,
  mergeProfiles,
  parseExtensionsInput,
  parseProfile,
  parseRules,
  resolveFilter,
  saveActiveFilter,
  saveProfiles,
  summarizeRules,
  validateRules,
  type FilterProfile,
  type FilterRules,
} from "./filterProfile";

function memStorage() {
  const m = new Map<string, string>();
  return {
    map: m,
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
  };
}

const BASE_RULES: FilterRules = {
  minSizeMB: 500,
  maxSizeMB: null,
  time: null,
  extensions: ["txt", "md"],
};

describe("过滤规则：后缀解析与归一化", () => {
  it("支持逗号、空格、顿号、分号混合分隔并去点转小写去重", () => {
    expect(parseExtensionsInput(".TXT, md； .TXT  日志、log;MD")).toEqual([
      "txt",
      "md",
      "日志",
      "log",
    ]);
  });

  it("空输入返回空数组，formatExtensions 反向拼接", () => {
    expect(parseExtensionsInput("   ")).toEqual([]);
    expect(formatExtensions(["txt", "md"])).toBe("txt, md");
  });

  it("空规则视为未启用", () => {
    expect(isRulesActive(EMPTY_RULES)).toBe(false);
    expect(isRulesActive(BASE_RULES)).toBe(true);
  });
});

describe("规则校验", () => {
  it("合法规则返回 null", () => {
    expect(validateRules(BASE_RULES)).toBeNull();
    expect(
      validateRules({
        minSizeMB: null,
        maxSizeMB: null,
        time: { kind: "relative", days: 7 },
        extensions: [],
      }),
    ).toBeNull();
    expect(
      validateRules({
        minSizeMB: null,
        maxSizeMB: null,
        time: { kind: "absolute", before: "2025-12-20T08:00" },
        extensions: [],
      }),
    ).toBeNull();
  });

  it("最小大小大于最大大小报错", () => {
    expect(validateRules({ ...EMPTY_RULES, minSizeMB: 10, maxSizeMB: 5 })).toContain("最小大小");
  });

  it("相对时间必须 ≥ 1 天，绝对时间必须合法", () => {
    expect(
      validateRules({ ...EMPTY_RULES, time: { kind: "relative", days: 0 } }),
    ).toContain("相对时间");
    expect(
      validateRules({ ...EMPTY_RULES, time: { kind: "relative", days: Number.NaN } }),
    ).toContain("相对时间");
    expect(
      validateRules({ ...EMPTY_RULES, time: { kind: "absolute", before: "" } }),
    ).toContain("截止时间");
    expect(
      validateRules({ ...EMPTY_RULES, time: { kind: "absolute", before: "not-a-date" } }),
    ).toContain("截止时间");
  });
});

describe("resolveFilter：规则 → 后端 FilterSpec", () => {
  it("无生效条件返回 null", () => {
    expect(resolveFilter(EMPTY_RULES)).toBeNull();
  });

  it("大小换算为字节，后缀原样传递", () => {
    expect(resolveFilter(BASE_RULES)).toEqual({
      minSize: 500 * MB,
      extensions: ["txt", "md"],
    });
  });

  it("相对时间以 now 为基准换算为毫秒截止时间戳", () => {
    const now = 1_700_000_000_000;
    const spec = resolveFilter(
      { ...EMPTY_RULES, time: { kind: "relative", days: 7 } },
      now,
    );
    expect(spec).toEqual({ modifiedBeforeMs: now - 7 * 86_400_000 });
  });

  it("绝对时间解析为本地时间戳", () => {
    const spec = resolveFilter({
      ...EMPTY_RULES,
      time: { kind: "absolute", before: "2025-12-20T08:00" },
    });
    expect(spec?.modifiedBeforeMs).toBe(new Date("2025-12-20T08:00").getTime());
  });
});

describe("summarizeRules：中文摘要", () => {
  it("大小 / 时间 / 后缀组合", () => {
    expect(summarizeRules(BASE_RULES)).toBe("大小 ≥ 500 MB · 后缀 txt / md");
    expect(
      summarizeRules({
        minSizeMB: 0.5,
        maxSizeMB: 2048,
        time: { kind: "relative", days: 15 },
        extensions: ["txt", "md", "log", "tmp"],
      }),
    ).toBe("大小 0.5 MB ~ 2 GB · 早于 15 天前 · 后缀 txt / md / log 等 4 种");
  });

  it("空规则给出占位文案", () => {
    expect(summarizeRules(EMPTY_RULES)).toBe("未设置条件");
  });
});

describe("不可信输入解析", () => {
  it("parseRules 接受字符串数字与 null 字段", () => {
    expect(parseRules({ minSizeMB: "10", maxSizeMB: null, extensions: ["TXT"] })).toEqual({
      minSizeMB: 10,
      maxSizeMB: null,
      time: null,
      extensions: ["txt"],
    });
  });

  it("parseRules 拒绝非法结构", () => {
    expect(parseRules(null)).toBeNull();
    expect(parseRules({ minSizeMB: "abc" })).toBeNull();
    expect(parseRules({ minSizeMB: 10, maxSizeMB: 5 })).toBeNull();
    expect(parseRules({ minSizeMB: null, maxSizeMB: null, extensions: "txt" })).toBeNull();
    expect(parseRules({ minSizeMB: null, maxSizeMB: null, time: { kind: "nope" } })).toBeNull();
  });

  it("parseProfile 需要非空名称与合法规则", () => {
    const p = parseProfile({ name: "  大文件清理 ", rules: BASE_RULES });
    expect(p).not.toBeNull();
    expect(p!.name).toBe("大文件清理");
    expect(p!.id).toBeTruthy();
    expect(parseProfile({ name: "", rules: BASE_RULES })).toBeNull();
    expect(parseProfile({ name: "x", rules: { minSizeMB: "bad" } })).toBeNull();
  });
});

describe("方案本地存储与激活过滤", () => {
  it("保存后读取可还原", () => {
    const s = memStorage();
    const profiles: FilterProfile[] = [
      { id: "a", name: "方案A", rules: BASE_RULES, updatedAt: 1 },
      { id: "b", name: "方案B", rules: EMPTY_RULES, updatedAt: 2 },
    ];
    saveProfiles(s, profiles);
    expect(loadProfiles(s)).toEqual(profiles);
  });

  it("存储内容损坏时回退为空数组", () => {
    const s = memStorage();
    s.setItem(PROFILES_STORAGE_KEY, "{not json");
    expect(loadProfiles(s)).toEqual([]);
    s.setItem(PROFILES_STORAGE_KEY, JSON.stringify([{ name: "坏", rules: "x" }, null]));
    expect(loadProfiles(s)).toEqual([]);
  });

  it("激活过滤可保存与清除，未激活不会写回", () => {
    const s = memStorage();
    expect(loadActiveFilter(s)).toBeNull();
    saveActiveFilter(s, { rules: BASE_RULES, profileId: "a", profileName: "方案A" });
    expect(loadActiveFilter(s)).toEqual({
      rules: BASE_RULES,
      profileId: "a",
      profileName: "方案A",
    });
    saveActiveFilter(s, null);
    expect(s.map.has(ACTIVE_FILTER_STORAGE_KEY)).toBe(false);
    expect(loadActiveFilter(s)).toBeNull();

    // 空规则不视为激活
    saveActiveFilter(s, { rules: EMPTY_RULES, profileId: null, profileName: null });
    expect(loadActiveFilter(s)).toBeNull();
  });
});

describe("方案导入导出", () => {
  const profiles: FilterProfile[] = [
    { id: "a", name: "大文本", rules: BASE_RULES, updatedAt: 100 },
  ];

  it("导出 → 导入往返一致", () => {
    const json = exportProfilesJson(profiles, new Date("2025-01-01T00:00:00Z"));
    const res = importProfilesJson(json);
    expect(res.ok).toBe(true);
    if (res.ok) expect(res.profiles).toEqual(profiles);
  });

  it("兼容裸方案数组", () => {
    const res = importProfilesJson(JSON.stringify([{ name: "旧", rules: BASE_RULES }]));
    expect(res.ok).toBe(true);
    if (res.ok) expect(res.profiles[0].name).toBe("旧");
  });

  it("非法 JSON / 非本应用文件 / 空列表都返回明确错误", () => {
    expect(importProfilesJson("not json")).toEqual({ ok: false, error: "文件不是有效的 JSON" });
    expect(importProfilesJson('{"kind":"other","profiles":[]}')).toEqual({
      ok: false,
      error: "不是 FastDelete 过滤方案文件",
    });
    expect(importProfilesJson('{"kind":"filter-profiles","profiles":[]}')).toEqual({
      ok: false,
      error: "文件中没有可用的过滤方案",
    });
    expect(
      importProfilesJson(JSON.stringify([{ name: "坏", rules: { minSizeMB: "bad" } }])),
    ).toEqual({
      ok: false,
      error: "文件中没有可用的过滤方案",
    });
  });

  it("合并：同名覆盖并保留原 id，异名追加", () => {
    const existing: FilterProfile[] = [
      { id: "keep-id", name: "大文本", rules: EMPTY_RULES, updatedAt: 1 },
      { id: "other", name: "其他", rules: EMPTY_RULES, updatedAt: 1 },
    ];
    const res = mergeProfiles(
      existing,
      [
        { id: "incoming", name: "大文本", rules: BASE_RULES, updatedAt: 50 },
        { id: "new", name: "新方案", rules: BASE_RULES, updatedAt: 50 },
      ],
      999,
    );
    expect(res.added).toBe(1);
    expect(res.updated).toBe(1);
    expect(res.profiles.map((p) => p.name)).toEqual(["大文本", "其他", "新方案"]);
    const updated = res.profiles.find((p) => p.name === "大文本")!;
    expect(updated.id).toBe("keep-id");
    expect(updated.rules.extensions).toEqual(["txt", "md"]);
    expect(updated.updatedAt).toBe(999);
  });
});
