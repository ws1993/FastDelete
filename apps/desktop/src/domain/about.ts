/** 关于弹窗的纯数据与诊断文本拼装（便于单测）。 */

export const APP_NAME = "快速删除";
export const APP_TAGLINE = "Windows 原生删除原语 · 按目录分片并行 · 默认走回收站";

/** 仓库坐标（与 src-tauri/src/update.rs 常量同源；换仓库改这两处 + README）。 */
export const REPO_URL = "https://github.com/ws1993/FastDelete";
export const ISSUES_URL = "https://github.com/ws1993/FastDelete/issues";
export const RELEASES_URL = "https://github.com/ws1993/FastDelete/releases";
export const NEW_ISSUE_URL = "https://github.com/ws1993/FastDelete/issues/new";
export const LICENSE_URL = "https://github.com/ws1993/FastDelete/blob/main/LICENSE";
export const NOTICES_URL =
  "https://github.com/ws1993/FastDelete/blob/main/THIRD-PARTY-NOTICES.md";

export type AboutLink = { label: string; url: string };

export const ABOUT_LINKS: AboutLink[] = [
  { label: "GitHub 仓库", url: REPO_URL },
  { label: "问题反馈", url: ISSUES_URL },
  { label: "版本发布", url: RELEASES_URL },
];

export type DiagnosticsInput = {
  appVersion: string;
  osVersion: string;
  arch: string;
  webview2Version: string;
  contextMenuEnabled: boolean;
  proxyMode: string;
};

/** 生成可直接粘贴到 Issue 的脱敏诊断信息（不含用户名、路径与凭据）。 */
export function buildDiagnosticsText(input: DiagnosticsInput): string {
  return [
    `应用：${APP_NAME} v${input.appVersion}`,
    `系统：${input.osVersion}（${input.arch}）`,
    `WebView2：${input.webview2Version}`,
    `右键菜单：${input.contextMenuEnabled ? "已启用" : "未启用"}`,
    `更新代理：${input.proxyMode}`,
  ].join("\n");
}
