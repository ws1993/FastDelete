import { useCallback, useEffect, useState } from "react";
import { Bug, Check, Copy, FileText, RefreshCw, Scale, X } from "lucide-react";
import AppLogo from "../../components/AppLogo";
import TextArea from "../../components/ui/TextArea";
import { api, type AppMetaDto } from "../../api";
import {
  ABOUT_LINKS,
  APP_NAME,
  APP_TAGLINE,
  LICENSE_URL,
  NEW_ISSUE_URL,
  NOTICES_URL,
  buildDiagnosticsText,
} from "../../domain/about";

type Props = {
  open: boolean;
  meta: AppMetaDto | null;
  proxyMode: string;
  onClose: () => void;
  onCheckUpdate: () => void;
};

/** 「关于」弹窗：品牌 Hero、项目入口、脱敏诊断复制、本地与联网声明、许可与第三方组件。 */
export default function AboutModal({ open, meta, proxyMode, onClose, onCheckUpdate }: Props) {
  const [diag, setDiag] = useState<string>("");
  const [diagLoading, setDiagLoading] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  useEffect(() => {
    if (!open) {
      setToast(null);
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  const openLink = useCallback(async (url: string) => {
    try {
      await api.openExternalUrl(url);
    } catch (e) {
      setToast(`无法打开链接：${String(e)}`);
    }
  }, []);

  const collectDiagnostics = useCallback(async (): Promise<string> => {
    const info = await api.systemInfo();
    return buildDiagnosticsText({
      appVersion: info.appVersion,
      osVersion: info.osVersion,
      arch: info.arch,
      webview2Version: info.webview2Version,
      contextMenuEnabled: info.contextMenuEnabled,
      proxyMode,
    });
  }, [proxyMode]);

  const copyDiagnostics = useCallback(async () => {
    setDiagLoading(true);
    setToast(null);
    try {
      const text = await collectDiagnostics();
      setDiag(text);
      try {
        await navigator.clipboard.writeText(text);
        setToast("诊断信息已复制到剪贴板");
      } catch {
        // 剪贴板不可用：回退为只读文本框供手动复制
        setToast("剪贴板不可用，已显示在下方文本框中，请手动复制");
      }
    } catch (e) {
      setToast(`收集诊断信息失败：${String(e)}`);
    } finally {
      setDiagLoading(false);
    }
  }, [collectDiagnostics]);

  if (!open) return null;

  const version = meta?.version ?? __APP_VERSION__;

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="关于">
      <div className="dialog">
        <div className="dialog-head">
          <h2>关于</h2>
          <button className="btn ghost icon" aria-label="关闭" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="about-hero">
          <AppLogo size={46} />
          <div>
            <h2>{APP_NAME}</h2>
            <div className="about-version">
              <span className="badge">v{version}</span>
              <span>{APP_TAGLINE}</span>
            </div>
          </div>
        </div>

        <div className="link-row">
          <button className="btn small" onClick={() => void onCheckUpdate()}>
            <RefreshCw size={13} aria-hidden="true" />
            检查更新
          </button>
          <button className="btn small" onClick={() => void openLink(ABOUT_LINKS[2].url)}>
            <FileText size={13} aria-hidden="true" />
            更新日志
          </button>
        </div>

        <div className="section">
          <h3 className="section-title">项目与反馈</h3>
          <div className="link-row">
            {ABOUT_LINKS.map((link) => (
              <button
                key={link.label}
                className="btn small"
                onClick={() => void openLink(link.url)}
              >
                {link.label}
              </button>
            ))}
            <button className="btn small" onClick={() => void openLink(NEW_ISSUE_URL)}>
              <Bug size={13} aria-hidden="true" />
              新建 Issue
            </button>
            <button
              className="btn small"
              disabled={diagLoading}
              onClick={() => void copyDiagnostics()}
            >
              {diag ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
              {diagLoading ? "正在收集…" : "一键复制诊断信息"}
            </button>
          </div>
          {toast && <div className="field-hint">{toast}</div>}
          {diag && (
            <TextArea
              value={diag}
              readOnly
              ariaLabel="诊断信息"
              onFocus={(e) => e.currentTarget.select()}
            />
          )}
        </div>

        <div className="section">
          <h3 className="section-title">本地与联网声明</h3>
          <p className="section-sub" style={{ marginBottom: 0 }}>
            本软件不采集任何遥测数据。设置保存在本地浏览器存储中，删除队列暂存于
            %LOCALAPPDATA%\FastDelete\queue。唯一的联网行为是检查更新与下载安装包（可在设置中配置代理），
            删除操作完全在本机完成。
          </p>
        </div>

        <div className="section">
          <h3 className="section-title">许可与版权</h3>
          <p className="section-sub">
            {APP_NAME} 以 MIT 许可开源发布，版权归各贡献者所有。
          </p>
          <button className="btn small" onClick={() => void openLink(LICENSE_URL)}>
            <Scale size={13} aria-hidden="true" />
            查看 MIT 许可全文
          </button>
        </div>

        <div className="section">
          <h3 className="section-title">第三方组件与致谢</h3>
          <p className="section-sub">
            基于 Tauri 2、React、Rust 与 lucide 图标构建，完整清单见仓库根目录的第三方组件声明。
          </p>
          <button className="btn small" onClick={() => void openLink(NOTICES_URL)}>
            查看第三方组件声明
          </button>
        </div>
      </div>
    </div>
  );
}
