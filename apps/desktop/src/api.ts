import { invoke, Channel } from "@tauri-apps/api/core";
import type { ProxyConfigDto } from "./domain/proxySettings";
import type { FilterSpecDto } from "./domain/filterProfile";

export type TargetDto = { path: string; kind: string; blocked: string | null };

export type PlanDto = {
  /** 后端计划缓存编号：删除时回传给 start_delete，复用本次扫描结果 */
  planId: number;
  files: number;
  dirs: number;
  bytes: number;
  isNtfs: boolean;
  targets: TargetDto[];
  risks: string[];
  scanErrors: string[];
  blocked: boolean;
  /** 是否启用了过滤条件 */
  filtered: boolean;
  /** 被过滤条件跳过的条目数 */
  filteredOut: number;
  /** 被过滤条件跳过的文件字节数 */
  filteredOutBytes: number;
};

export type ProgressDto = {
  percent: number;
  filesDeleted: number;
  filesTotal: number;
  bytesDeleted: number;
  bytesTotal: number;
  dirsDeleted: number;
  dirsTotal: number;
  current: string;
  elapsedMs: number;
};

export type FailureDto = { path: string; code: number; message: string };

export type ReportDto = {
  files: number;
  dirs: number;
  bytes: number;
  elapsedMs: number;
  throughput: number;
  cancelled: boolean;
  methods: number[];
  failures: FailureDto[];
};

export type StartDeleteDto = {
  mode: "background" | "foreground";
  jobId: number;
  stagedCount: number;
  stagedMs: number;
  filesTotal: number;
  dirsTotal: number;
  bytesTotal: number;
  report: ReportDto | null;
};

export type BgProgressDto = {
  jobId: number;
  percent: number;
  filesDeleted: number;
  filesTotal: number;
  bytesDeleted: number;
  bytesTotal: number;
  dirsDeleted: number;
  dirsTotal: number;
  throughput: number;
  elapsedMs: number;
};

export type BgDoneDto = {
  jobId: number;
  stagedMs: number;
  report: ReportDto;
};

export type ScanProgress = { files: number; dirs: number; bytes: number; elapsedMs: number };

export type RecycleReportDto = {
  requested: number;
  aborted: boolean;
  skipped: string[];
};

export type MenuResultDto = { class: string; ok: boolean; message: string };

export type AppMetaDto = {
  version: string;
  repoUrl: string;
  issuesUrl: string;
  releasesUrl: string;
};

export type SystemInfoDto = {
  appVersion: string;
  osVersion: string;
  arch: string;
  webview2Version: string;
  contextMenuEnabled: boolean;
};

export type UpdateInfo = {
  currentVersion: string;
  latestVersion: string;
  available: boolean;
  notes: string;
  publishedAt: string;
  assetName: string | null;
  assetSize: number | null;
  downloadUrl: string | null;
  htmlUrl: string;
  notReleased: boolean;
};

export type DownloadProgressDto = { downloaded: number; total: number; percent: number };

export const api = {
  plan: (
    paths: string[],
    threads: number,
    filter: FilterSpecDto | null,
    onScan: (p: ScanProgress) => void,
  ) => {
    const channel = new Channel<ScanProgress>();
    channel.onmessage = onScan;
    return invoke<PlanDto>("plan_targets", { paths, threads, filter, onScan: channel });
  },
  startDelete: (
    planId: number | null,
    paths: string[],
    threads: number,
    filter: FilterSpecDto | null,
    onProgress: (p: ProgressDto) => void,
  ) => {
    const channel = new Channel<ProgressDto>();
    channel.onmessage = onProgress;
    return invoke<StartDeleteDto>("start_delete", {
      planId,
      paths,
      threads,
      filter,
      onEvent: channel,
    });
  },
  recycle: (paths: string[], filter: FilterSpecDto | null) =>
    invoke<RecycleReportDto>("recycle_paths", { paths, filter }),
  cancel: () => invoke<void>("cancel_delete"),
  cancelBgDelete: (jobId: number) => invoke<void>("cancel_bg_delete", { jobId }),
  menuStatus: () => invoke<boolean>("menu_status"),
  registerMenu: () => invoke<MenuResultDto[]>("register_menu"),
  unregisterMenu: () => invoke<MenuResultDto[]>("unregister_menu"),
  takeQueued: () => invoke<string[]>("take_queued"),
  /** 前端挂载自证 + 取走启动期暂存路径 */
  uiReady: () => invoke<string[]>("ui_ready"),
  appMeta: () => invoke<AppMetaDto>("app_meta"),
  systemInfo: () => invoke<SystemInfoDto>("system_info"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  checkUpdate: (proxy: ProxyConfigDto) => invoke<UpdateInfo>("check_update", { proxy }),
  downloadUpdate: (
    url: string,
    fileName: string,
    proxy: ProxyConfigDto,
    onProgress: (p: DownloadProgressDto) => void,
  ) => {
    const channel = new Channel<DownloadProgressDto>();
    channel.onmessage = onProgress;
    return invoke<string>("download_update", {
      url,
      fileName,
      proxy,
      onProgress: channel,
    });
  },
  installUpdate: (installerPath: string) =>
    invoke<void>("install_update", { installerPath }),
};

export function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

export function baseName(p: string): string {
  const s = p.replace(/[\\/]+$/, "");
  const i = Math.max(s.lastIndexOf("\\"), s.lastIndexOf("/"));
  return i >= 0 ? s.slice(i + 1) : s;
}
