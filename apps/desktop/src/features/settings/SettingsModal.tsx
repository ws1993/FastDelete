import { useEffect, useState } from "react";
import { X } from "lucide-react";
import TextField from "../../components/ui/TextField";
import {
  validateProxyUrl,
  type ProxyMode,
  type ProxySettings,
} from "../../domain/proxySettings";

type Props = {
  open: boolean;
  settings: ProxySettings;
  password: string;
  onPasswordChange: (password: string) => void;
  onSave: (settings: ProxySettings) => void;
  onClose: () => void;
};

const MODE_OPTIONS: { value: ProxyMode; label: string; hint: string }[] = [
  { value: "system", label: "跟随系统代理（默认）", hint: "使用操作系统已配置的代理" },
  { value: "none", label: "直连（不使用代理）", hint: "忽略系统代理，直接连接" },
  { value: "custom", label: "自定义代理", hint: "手动指定代理地址与认证信息" },
];

/** 设置弹窗：目前只承载「更新代理」三模式，界面明示作用域。 */
export default function SettingsModal({
  open,
  settings,
  password,
  onPasswordChange,
  onSave,
  onClose,
}: Props) {
  const [draft, setDraft] = useState<ProxySettings>(settings);
  const [urlError, setUrlError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setDraft(settings);
      setUrlError(null);
    }
  }, [open, settings]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  const handleSave = () => {
    if (draft.mode === "custom") {
      const err = validateProxyUrl(draft.customUrl);
      if (err) {
        setUrlError(err);
        return;
      }
    }
    onSave({
      ...draft,
      customUrl: draft.mode === "custom" ? draft.customUrl.trim() : draft.customUrl,
    });
    onClose();
  };

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="设置">
      <div className="dialog narrow">
        <div className="dialog-head">
          <h2>设置</h2>
          <button className="btn ghost icon" aria-label="关闭" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="section">
          <h3 className="section-title">更新代理</h3>
          <p className="section-sub">
            代理仅用于检查更新与下载安装包，不影响本地删除等核心功能。
          </p>

          {MODE_OPTIONS.map((opt) => (
            <label key={opt.value} className="radio-row">
              <input
                className="choice-input"
                type="radio"
                name="proxy-mode"
                checked={draft.mode === opt.value}
                onChange={() => {
                  setDraft((d) => ({ ...d, mode: opt.value }));
                  setUrlError(null);
                }}
              />
              <span>
                {opt.label}
                <span className="muted"> · {opt.hint}</span>
              </span>
            </label>
          ))}

          {draft.mode === "custom" && (
            <div style={{ marginTop: 10 }}>
              <TextField
                label="代理地址"
                name="proxy-url"
                value={draft.customUrl}
                onChange={(v) => {
                  setDraft((d) => ({ ...d, customUrl: v }));
                  setUrlError(validateProxyUrl(v) ?? null);
                }}
                placeholder="http://127.0.0.1:7890"
                error={urlError}
                hint="支持 http / https / socks4 / socks5，例如 http://127.0.0.1:7890"
              />
              <TextField
                label="用户名（可选）"
                name="proxy-username"
                value={draft.customUsername}
                onChange={(v) => setDraft((d) => ({ ...d, customUsername: v }))}
              />
              <TextField
                label="密码（可选）"
                name="proxy-password"
                type="password"
                value={password}
                onChange={onPasswordChange}
                hint="密码仅保存在本次会话内存中，不写入磁盘与日志"
              />
            </div>
          )}
        </div>

        <footer className="dialog-actions">
          <button className="btn" onClick={onClose}>
            取消
          </button>
          <button className="btn primary" onClick={handleSave}>
            保存
          </button>
        </footer>
      </div>
    </div>
  );
}
