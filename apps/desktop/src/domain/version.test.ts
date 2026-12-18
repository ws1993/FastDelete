import { describe, expect, it } from "vitest";
import { compareVersions, isNewerVersion, normalizeVersion } from "./version";

describe("语义化版本比较", () => {
  it("按数值段比较而不是字符串比较", () => {
    expect(compareVersions("0.10.0", "0.9.0")).toBe(1);
    expect(compareVersions("1.0.0", "0.9.9")).toBe(1);
    expect(compareVersions("0.1.0", "0.1.0")).toBe(0);
    expect(compareVersions("0.1.0", "0.2.0")).toBe(-1);
  });

  it("支持 v 前缀与预发布版本", () => {
    expect(normalizeVersion("v1.2.3")).toBe("1.2.3");
    expect(compareVersions("1.0.0", "1.0.0-beta.1")).toBe(1);
    expect(compareVersions("1.0.0-beta.1", "1.0.0")).toBe(-1);
  });

  it("无法解析的版本不触发更新", () => {
    expect(isNewerVersion("not-a-version", "0.1.0")).toBe(false);
    expect(isNewerVersion("0.2.0", "0.1.0")).toBe(true);
    expect(isNewerVersion("0.1.0", "0.1.1")).toBe(false);
  });
});
