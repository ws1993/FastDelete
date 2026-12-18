import { useCallback, useEffect, useRef, useState } from "react";
import { api, type DownloadProgressDto, type UpdateInfo } from "../../api";
import type { ProxyConfigDto } from "../../domain/proxySettings";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "latest"
  | "not-released"
  | "error"
  | "downloading"
  | "downloaded"
  | "installing";

export type UpdateChecker = {
  status: UpdateStatus;
  info: UpdateInfo | null;
  progress: DownloadProgressDto | null;
  error: string | null;
  downloadedPath: string | null;
  modalOpen: boolean;
  openModal: () => void;
  closeModal: () => void;
  check: (options?: { silent?: boolean }) => Promise<void>;
  download: () => Promise<void>;
  install: () => Promise<void>;
  openInBrowser: () => Promise<void>;
};

const AUTO_CHECK_DELAY_MS = 800;

/**
 * 更新检查器：
 * - 启动延迟 800ms 静默检查（有新版本才弹窗，无新版本/网络失败不打扰）；
 * - 手动检查必有回执（最新 / 已发布 / 错误原因）；
 * - 下载中不允许关闭弹窗。
 */
export function useUpdateChecker(getProxy: () => ProxyConfigDto): UpdateChecker {
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [progress, setProgress] = useState<DownloadProgressDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [downloadedPath, setDownloadedPath] = useState<string | null>(null);
  const [modalOpen, setModalOpen] = useState(false);

  const aliveRef = useRef(true);
  const busyRef = useRef(false);
  useEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
    };
  }, []);

  const check = useCallback(
    async (options?: { silent?: boolean }) => {
      const silent = options?.silent ?? false;
      if (busyRef.current) return;
      busyRef.current = true;
      if (!silent) setModalOpen(true);
      setStatus("checking");
      setError(null);
      setProgress(null);
      setDownloadedPath(null);
      try {
        const result = await api.checkUpdate(getProxy());
        if (!aliveRef.current) return;
        setInfo(result);
        if (result.available) {
          setStatus("available");
          setModalOpen(true);
        } else if (result.notReleased) {
          setStatus("not-released");
        } else {
          setStatus("latest");
        }
      } catch (e) {
        if (!aliveRef.current) return;
        setError(String(e));
        setStatus("error");
        // 静默检查失败不打扰用户
        if (!silent) setModalOpen(true);
      } finally {
        busyRef.current = false;
      }
    },
    [getProxy],
  );

  // 启动延迟静默检查一次
  const autoRanRef = useRef(false);
  useEffect(() => {
    if (autoRanRef.current) return;
    autoRanRef.current = true;
    const timer = window.setTimeout(() => {
      void check({ silent: true });
    }, AUTO_CHECK_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [check]);

  const download = useCallback(async () => {
    if (!info?.downloadUrl || !info.assetName || busyRef.current) return;
    busyRef.current = true;
    setStatus("downloading");
    setError(null);
    setProgress({ downloaded: 0, total: info.assetSize ?? 0, percent: 0 });
    try {
      const path = await api.downloadUpdate(
        info.downloadUrl,
        info.assetName,
        getProxy(),
        (p) => {
          if (aliveRef.current) setProgress(p);
        },
      );
      if (!aliveRef.current) return;
      setDownloadedPath(path);
      setStatus("downloaded");
    } catch (e) {
      if (!aliveRef.current) return;
      setError(String(e));
      setStatus("error");
    } finally {
      busyRef.current = false;
    }
  }, [getProxy, info]);

  const install = useCallback(async () => {
    if (!downloadedPath || busyRef.current) return;
    busyRef.current = true;
    setStatus("installing");
    setError(null);
    try {
      await api.installUpdate(downloadedPath);
    } catch (e) {
      if (!aliveRef.current) return;
      setError(String(e));
      setStatus("error");
      busyRef.current = false;
    }
  }, [downloadedPath]);

  const openInBrowser = useCallback(async () => {
    const url = info?.htmlUrl;
    if (!url) return;
    try {
      await api.openExternalUrl(url);
    } catch (e) {
      setError(String(e));
    }
  }, [info]);

  const openModal = useCallback(() => setModalOpen(true), []);
  const closeModal = useCallback(() => {
    if (status === "downloading" || status === "installing") return;
    setModalOpen(false);
  }, [status]);

  return {
    status,
    info,
    progress,
    error,
    downloadedPath,
    modalOpen,
    openModal,
    closeModal,
    check,
    download,
    install,
    openInBrowser,
  };
}
