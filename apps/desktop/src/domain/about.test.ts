import { describe, expect, it } from "vitest";
import {
  ABOUT_LINKS,
  LICENSE_URL,
  NOTICES_URL,
  REPO_URL,
  buildDiagnosticsText,
} from "./about";

describe("关于弹窗数据", () => {
  it("所有外链都落在仓库白名单前缀下", () => {
    for (const link of ABOUT_LINKS) {
      expect(link.url.startsWith(REPO_URL)).toBe(true);
    }
    expect(LICENSE_URL.startsWith(REPO_URL)).toBe(true);
    expect(NOTICES_URL.startsWith(REPO_URL)).toBe(true);
  });

  it("诊断信息包含版本与开关，且不含用户路径", () => {
    const text = buildDiagnosticsText({
      appVersion: "0.1.0",
      osVersion: "Windows 11 Pro (Build 26300)",
      arch: "x86_64",
      webview2Version: "131.0.2903.86",
      contextMenuEnabled: true,
      proxyMode: "system",
    });
    expect(text).toContain("v0.1.0");
    expect(text).toContain("Windows 11 Pro (Build 26300)");
    expect(text).toContain("右键菜单：已启用");
    expect(text).toContain("更新代理：system");
    expect(text).not.toMatch(/C:\\|Users\\/i);
  });
});
