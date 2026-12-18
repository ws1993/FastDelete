/** 代理设置领域模型：三模式（system / none / custom），仅供更新检查与安装包下载使用。 */

export type ProxyMode = "system" | "none" | "custom";

export type ProxySettings = {
  mode: ProxyMode;
  customUrl: string;
  customUsername: string;
};

export type ProxyConfigDto = {
  mode: ProxyMode;
  url: string;
  username: string;
  password: string;
};

export const PROXY_STORAGE_KEY = "fastdelete.proxy.v1";

export const DEFAULT_PROXY_SETTINGS: ProxySettings = {
  mode: "system",
  customUrl: "",
  customUsername: "",
};

const ALLOWED_PROTOCOLS = ["http:", "https:", "socks4:", "socks5:", "socks5h:"];
const VALID_MODES: ProxyMode[] = ["system", "none", "custom"];

/** 校验自定义代理地址，合法返回 null，否则返回中文错误提示。 */
export function validateProxyUrl(raw: string): string | null {
  const value = raw.trim();
  if (!value) return "请输入代理地址，例如 http://127.0.0.1:7890";
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    return "代理地址格式不合法，例如 http://127.0.0.1:7890";
  }
  if (!ALLOWED_PROTOCOLS.includes(parsed.protocol)) {
    return "仅支持 http / https / socks4 / socks5 代理";
  }
  if (!parsed.hostname) return "代理地址缺少主机名";
  return null;
}

export function loadProxySettings(storage: Pick<Storage, "getItem">): ProxySettings {
  try {
    const raw = storage.getItem(PROXY_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_PROXY_SETTINGS };
    const parsed = JSON.parse(raw) as Partial<ProxySettings>;
    const mode = VALID_MODES.includes(parsed.mode as ProxyMode)
      ? (parsed.mode as ProxyMode)
      : DEFAULT_PROXY_SETTINGS.mode;
    return {
      mode,
      customUrl: typeof parsed.customUrl === "string" ? parsed.customUrl : "",
      customUsername: typeof parsed.customUsername === "string" ? parsed.customUsername : "",
    };
  } catch {
    return { ...DEFAULT_PROXY_SETTINGS };
  }
}

export function saveProxySettings(storage: Pick<Storage, "setItem">, settings: ProxySettings): void {
  try {
    // 注意：密码不落盘（仅本次会话内存持有）
    storage.setItem(
      PROXY_STORAGE_KEY,
      JSON.stringify({
        mode: settings.mode,
        customUrl: settings.customUrl,
        customUsername: settings.customUsername,
      }),
    );
  } catch {
    /* 存储不可用时忽略，不影响本次会话使用 */
  }
}

export function toProxyConfig(settings: ProxySettings, password: string): ProxyConfigDto {
  return {
    mode: settings.mode,
    url: settings.mode === "custom" ? settings.customUrl.trim() : "",
    username: settings.mode === "custom" ? settings.customUsername : "",
    password: settings.mode === "custom" ? password : "",
  };
}
