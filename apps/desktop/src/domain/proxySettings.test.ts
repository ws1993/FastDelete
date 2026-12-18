import { describe, expect, it } from "vitest";
import {
  DEFAULT_PROXY_SETTINGS,
  PROXY_STORAGE_KEY,
  loadProxySettings,
  saveProxySettings,
  toProxyConfig,
  validateProxyUrl,
} from "./proxySettings";

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => {
      data.set(key, value);
    },
    dump: () => Object.fromEntries(data),
  };
}

describe("validateProxyUrl 协议白名单", () => {
  it("接受 http/https/socks4/socks5", () => {
    expect(validateProxyUrl("http://127.0.0.1:7890")).toBeNull();
    expect(validateProxyUrl("https://proxy.example.com:443")).toBeNull();
    expect(validateProxyUrl("socks4://127.0.0.1:1080")).toBeNull();
    expect(validateProxyUrl("socks5://127.0.0.1:1080")).toBeNull();
  });

  it("拒绝危险协议与空值", () => {
    expect(validateProxyUrl("")).not.toBeNull();
    expect(validateProxyUrl("   ")).not.toBeNull();
    expect(validateProxyUrl("ftp://127.0.0.1:21")).not.toBeNull();
    expect(validateProxyUrl("file:///C:/Windows")).not.toBeNull();
    expect(validateProxyUrl("javascript:alert(1)")).not.toBeNull();
    expect(validateProxyUrl("127.0.0.1:7890")).not.toBeNull();
  });
});

describe("代理设置持久化", () => {
  it("无记录或损坏数据时回退默认值（system）", () => {
    expect(loadProxySettings(memoryStorage())).toEqual(DEFAULT_PROXY_SETTINGS);
    expect(
      loadProxySettings(memoryStorage({ [PROXY_STORAGE_KEY]: "{not json" })),
    ).toEqual(DEFAULT_PROXY_SETTINGS);
    expect(
      loadProxySettings(memoryStorage({ [PROXY_STORAGE_KEY]: '{"mode":"weird"}' })).mode,
    ).toBe("system");
  });

  it("保存时不写入密码字段", () => {
    const storage = memoryStorage();
    saveProxySettings(storage, {
      mode: "custom",
      customUrl: "http://127.0.0.1:7890",
      customUsername: "alice",
    });
    const raw = storage.dump()[PROXY_STORAGE_KEY];
    expect(raw).not.toContain("password");
    expect(JSON.parse(raw).mode).toBe("custom");
  });

  it("toProxyConfig 只在 custom 模式携带地址与凭据", () => {
    expect(
      toProxyConfig({ mode: "system", customUrl: "http://x:1", customUsername: "u" }, "p"),
    ).toEqual({ mode: "system", url: "", username: "", password: "" });
    expect(
      toProxyConfig({ mode: "custom", customUrl: " http://x:1 ", customUsername: "u" }, "p"),
    ).toEqual({ mode: "custom", url: "http://x:1", username: "u", password: "p" });
  });
});
