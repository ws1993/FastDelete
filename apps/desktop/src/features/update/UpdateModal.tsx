import { AlertTriangle, CheckCircle2, Download, ExternalLink, Loader2, X } from "lucide-react";
import { fmtBytes } from "../../api";
import type { UpdateChecker } from "./useUpdateChecker";

type Props = {
  checker: UpdateChecker;
};

/** 更新弹窗：版本号、体积、更新说明、流式下载进度与浏览器降级。 */
export default function UpdateModal({ checker }: Props) {
  const { status, info, progress, error, modalOpen, closeModal, check, download, install, openInBrowser } = checker;
  if (!modalOpen) return null;

  const downloading = status === "downloading";
  const installing = status === "installing";
  const locked = downloading || installing;

  const percent =
    progress && progress.total > 0
      ? progress.percent
      : status === "downloaded" || installing
        ? 100
        : 0;

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="软件更新">
      <div className="dialog narrow">
        <div className="dialog-head">
          <h2>软件更新</h2>
          <button
            className="btn ghost icon"
            aria-label="关闭"
            disabled={locked}
            title={locked ? "下载进行中，无法关闭" : "关闭"}
            onClick={closeModal}
          >
            <X size={16} />
          </button>
        </div>

        {status === "checking" && (
          <div className="row muted">
            <Loader2 size={16} className="spin" aria-hidden="true" />
            正在检查更新…
          </div>
        )}

        {status === "latest" && (
          <div className="row">
            <CheckCircle2 size={16} aria-hidden="true" />
            当前已是最新版本（v{info?.currentVersion ?? __APP_VERSION__}）。
          </div>
        )}

        {status === "not-released" && (
          <div className="row muted">
            <AlertTriangle size={16} aria-hidden="true" />
            项目尚未发布任何 Release，暂无可更新的版本。
          </div>
        )}

        {(status === "available" || downloading || status === "downloaded" || installing || (status === "error" && info)) &&
          info && (
            <>
              <div className="row between">
                <strong>{info.latestVersion ? `v${info.latestVersion}` : "新版本"}</strong>
                <span className="badge">
                  {info.assetSize ? fmtBytes(info.assetSize) : "体积未知"}
                </span>
              </div>
              <div className="muted" style={{ margin: "6px 0 10px" }}>
                当前版本 v{info.currentVersion}
                {info.assetName ? ` · ${info.assetName}` : ""}
              </div>

              {info.notes.trim() ? (
                <div className="notes">{info.notes}</div>
              ) : (
                <div className="notes muted">本次更新暂无说明。</div>
              )}

              {(downloading || installing || status === "downloaded") && (
                <>
                  <div className="progress" style={{ marginTop: 14 }}>
                    <div className="progress-fill" style={{ width: `${percent}%` }} />
                  </div>
                  <div className="progress-meta">
                    <span>
                      {progress
                        ? `${fmtBytes(progress.downloaded)} / ${progress.total ? fmtBytes(progress.total) : "未知"}`
                        : ""}
                    </span>
                    <span className="muted">
                      {installing ? "正在启动安装程序…" : status === "downloaded" ? "下载完成" : `${percent.toFixed(1)}%`}
                    </span>
                  </div>
                </>
              )}
            </>
          )}

        {status === "error" && (
          <div className="alert small" role="alert" style={{ marginTop: 10 }}>
            <span>{error ?? "检查更新失败"}</span>
          </div>
        )}

        <footer className="dialog-actions">
          {status === "available" && info?.downloadUrl && (
            <button className="btn primary" onClick={() => void download()}>
              <Download size={14} aria-hidden="true" />
              立即更新
            </button>
          )}
          {status === "downloaded" && (
            <button className="btn primary" onClick={() => void install()}>
              立即重启并安装
            </button>
          )}
          {(status === "available" || status === "error" || status === "latest" || status === "not-released") && (
            <button className="btn" onClick={() => void openInBrowser()}>
              <ExternalLink size={14} aria-hidden="true" />
              从浏览器打开
            </button>
          )}
          {status === "error" && (
            <button className="btn" onClick={() => void check()}>
              重试检查
            </button>
          )}
          {!locked && status !== "available" && status !== "downloaded" && (
            <button className="btn" onClick={closeModal}>
              关闭
            </button>
          )}
          {status === "downloaded" && (
            <button className="btn" onClick={closeModal}>
              稍后安装
            </button>
          )}
        </footer>
      </div>
    </div>
  );
}
