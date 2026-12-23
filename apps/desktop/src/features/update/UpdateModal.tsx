import {
  AlertCircle,
  AlertTriangle,
  ArrowDownToLine,
  CheckCircle2,
  Download,
  ExternalLink,
  Loader2,
  X,
} from "lucide-react";
import { api, fmtBytes } from "../../api";
import { RELEASES_URL } from "../../domain/about";
import { ReleaseNotes } from "./ReleaseNotes";
import type { UpdateChecker } from "./useUpdateChecker";

type Props = {
  checker: UpdateChecker;
};

/** 更新弹窗（版式参考 PrintAssist）：图标 + 标题 + 版本/体积徽章、更新说明卡片、流式下载进度与浏览器降级。 */
export default function UpdateModal({ checker }: Props) {
  const { status, info, progress, error, modalOpen, closeModal, download, install, openInBrowser } = checker;
  if (!modalOpen) return null;

  const failed = status === "error";
  const downloading = status === "downloading";
  const installing = status === "installing";
  const downloaded = status === "downloaded";
  const locked = downloading || installing;
  const hasInfo = Boolean(
    info && (status === "available" || downloading || downloaded || installing || failed),
  );
  const hasDownloadUrl = Boolean(info?.downloadUrl && info?.assetName);
  const notes = info?.notes.trim() ?? "";
  const showNotes = status === "available" && notes !== "";

  const percent =
    progress && progress.total > 0
      ? Math.min(100, Math.max(0, progress.percent))
      : downloaded || installing
        ? 100
        : 0;

  const openBrowser = () => {
    if (info?.htmlUrl) {
      void openInBrowser();
      return;
    }
    void api.openExternalUrl(RELEASES_URL).catch(() => undefined);
  };

  const headTitle = failed ? "更新失败" : hasInfo ? "发现新版本" : "软件更新";
  const secondaryLabel = failed
    ? "取消"
    : downloaded
      ? "稍后安装"
      : hasInfo
        ? "稍后再说"
        : "关闭";
  const hintText = downloading
    ? "下载完成后可点击「立即重启并安装」，安装前会自动退出应用"
    : "安装前会自动退出应用，随后弹出安装向导";

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="软件更新">
      <div className="dialog narrow update-dialog">
        <button
          type="button"
          className="update-modal-close"
          aria-label="关闭"
          disabled={locked}
          title={locked ? "下载进行中，无法关闭" : "关闭"}
          onClick={closeModal}
        >
          <X size={16} />
        </button>

        <div className="update-modal-header">
          <div className={`update-modal-icon ${failed ? "error" : ""}`}>
            {failed ? <AlertCircle size={22} aria-hidden="true" /> : <Download size={22} aria-hidden="true" />}
          </div>
          <div className="update-modal-title-group">
            <strong className="update-modal-title">{headTitle}</strong>
            {hasInfo && info?.latestVersion && (
              <span className="update-modal-version-badge">v{info.latestVersion}</span>
            )}
            {hasInfo && info?.assetSize ? (
              <span className="update-modal-size-badge">{fmtBytes(info.assetSize)}</span>
            ) : null}
          </div>
        </div>

        {status === "checking" && (
          <div className="update-modal-status">
            <Loader2 size={16} className="spin" aria-hidden="true" />
            正在检查更新…
          </div>
        )}

        {status === "latest" && (
          <div className="update-modal-status">
            <CheckCircle2 size={16} aria-hidden="true" />
            当前已是最新版本（v{info?.currentVersion ?? __APP_VERSION__}）。
          </div>
        )}

        {status === "not-released" && (
          <div className="update-modal-status">
            <AlertTriangle size={16} aria-hidden="true" />
            项目尚未发布任何 Release，暂无可更新的版本。
          </div>
        )}

        {showNotes && (
          <div className="update-modal-notes" aria-label="版本更新说明">
            <div className="update-modal-notes-title">本次更新内容</div>
            <ReleaseNotes markdown={notes} onOpenLink={openBrowser} />
          </div>
        )}

        {(downloading || installing || downloaded) && (
          <div className="update-modal-progress">
            <div className="progress">
              <div className="progress-fill" style={{ width: `${percent}%` }} />
            </div>
            <div className="update-modal-progress-info">
              <span className="update-modal-progress-text">
                {installing ? "正在启动安装程序…" : downloaded ? "下载完成" : "正在下载更新..."}
              </span>
              <span className="update-modal-progress-size">
                {progress
                  ? `${fmtBytes(progress.downloaded)} / ${progress.total > 0 ? fmtBytes(progress.total) : "未知"}`
                  : ""}
              </span>
            </div>
          </div>
        )}

        {failed && (
          <div className="update-modal-error" role="alert">
            <span className="update-modal-error-message">{error ?? "检查更新失败"}</span>
            <span className="update-modal-error-hint">您可以尝试从浏览器手动下载安装</span>
          </div>
        )}

        <div className="update-modal-actions">
          <button
            type="button"
            className="btn update-modal-btn-secondary"
            disabled={locked}
            onClick={closeModal}
          >
            {secondaryLabel}
          </button>

          {downloaded ? (
            <button
              type="button"
              className="btn primary update-modal-btn-primary"
              onClick={() => void install()}
            >
              立即重启并安装
            </button>
          ) : failed ? (
            <button
              type="button"
              className="btn primary update-modal-btn-primary"
              onClick={openBrowser}
            >
              <ExternalLink size={15} aria-hidden="true" />
              从浏览器下载
            </button>
          ) : downloading ? (
            <button type="button" className="btn primary update-modal-btn-primary" disabled>
              <Loader2 size={15} className="spin" aria-hidden="true" />
              下载中...
            </button>
          ) : installing ? (
            <button type="button" className="btn primary update-modal-btn-primary" disabled>
              <Loader2 size={15} className="spin" aria-hidden="true" />
              安装中...
            </button>
          ) : hasInfo ? (
            hasDownloadUrl ? (
              <button
                type="button"
                className="btn primary update-modal-btn-primary"
                onClick={() => void download()}
              >
                <ArrowDownToLine size={15} aria-hidden="true" />
                下载并安装
              </button>
            ) : (
              <button
                type="button"
                className="btn primary update-modal-btn-primary"
                onClick={openBrowser}
              >
                <ExternalLink size={15} aria-hidden="true" />
                前往下载
              </button>
            )
          ) : (
            <button
              type="button"
              className="btn primary update-modal-btn-primary"
              disabled={status === "checking"}
              onClick={openBrowser}
            >
              <ExternalLink size={15} aria-hidden="true" />
              从浏览器打开
            </button>
          )}
        </div>

        {(status === "available" || downloading || downloaded || installing) && (
          <div className="update-modal-hint">{hintText}</div>
        )}
      </div>
    </div>
  );
}
