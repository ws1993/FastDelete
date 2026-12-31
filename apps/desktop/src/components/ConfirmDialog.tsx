import { useEffect, useState } from "react";
import { fmtBytes, type PlanDto } from "../api";

export type DeleteMode = "recycle" | "permanent";

type Props = {
  plan: PlanDto;
  /** 是否启用过滤条件（启用时只能直接删除，且目录与未匹配文件保留） */
  filtered?: boolean;
  /** 过滤条件摘要 */
  filterSummary?: string | null;
  onCancel: () => void;
  onConfirm: (mode: DeleteMode) => void;
};

/**
 * 两级确认（见 docs/技术方案-快速文件删除工具.md §4）：
 * - 一级：展示目标摘要 + 选择「移入回收站」（默认焦点）或「直接删除」
 * - 二级（仅永久删除）：红底警示 + 必须勾选 + 危险按钮延迟 500ms 才能点
 */
export default function ConfirmDialog({
  plan,
  filtered = false,
  filterSummary = null,
  onCancel,
  onConfirm,
}: Props) {
  const [mode, setMode] = useState<DeleteMode>(filtered ? "permanent" : "recycle");
  const [ack, setAck] = useState(false);
  const [armed, setArmed] = useState(false);

  // 启用过滤时回收站不可用，强制切到直接删除
  useEffect(() => {
    if (filtered) setMode("permanent");
  }, [filtered]);

  useEffect(() => {
    setAck(false);
    setArmed(false);
    if (mode !== "permanent") return;
    // 危险按钮延迟启用，防手滑双击穿透
    const t = window.setTimeout(() => setArmed(true), 500);
    return () => window.clearTimeout(t);
  }, [mode]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  const permanent = mode === "permanent";
  const canConfirm = !plan.blocked && (!permanent || (ack && armed));

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="删除确认">
      <div className="dialog">
        <h2>确认删除</h2>

        <div className="summary">
          <div className="summary-main">
            <strong>{plan.files.toLocaleString()}</strong> 个文件 ·{" "}
            <strong>{plan.dirs.toLocaleString()}</strong> 个目录 ·{" "}
            <strong>{fmtBytes(plan.bytes)}</strong>
          </div>
          <ul className="targets">
            {plan.targets.slice(0, 6).map((t) => (
              <li key={t.path} className={t.blocked ? "blocked" : ""}>
                <span className="kind">{t.kind}</span>
                <span className="mono ellipsis" title={t.path}>
                  {t.path}
                </span>
                {t.blocked && <span className="reason">被拦截：{t.blocked}</span>}
              </li>
            ))}
            {plan.targets.length > 6 && <li className="muted">… 另有 {plan.targets.length - 6} 项</li>}
          </ul>
          {plan.risks.length > 0 && (
            <ul className="risks">
              {plan.risks.map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
          )}
          {plan.scanErrors.length > 0 && (
            <ul className="risks">
              {plan.scanErrors.map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
          )}
        </div>

        {filtered && (
          <div className="filter-confirm-note">
            已启用过滤条件{filterSummary ? `：${filterSummary}` : ""}
            。仅删除匹配的文件，目录结构与未匹配文件保留。
          </div>
        )}

        <div className="modes">
          <label className={`mode ${filtered ? "disabled" : mode === "recycle" ? "active" : ""}`}>
            <input
              className="choice-input"
              type="radio"
              name="mode"
              checked={mode === "recycle"}
              disabled={filtered}
              onChange={() => setMode("recycle")}
              autoFocus={!filtered}
            />
            <div>
              <strong>移入回收站</strong>
              <p className="muted">
                {filtered
                  ? "启用过滤条件时不支持：回收站无法按文件选择性回收"
                  : "可随时从回收站还原。跨卷时较慢。"}
              </p>
            </div>
          </label>
          <label className={`mode ${permanent ? "active danger" : ""}`}>
            <input
              className="choice-input"
              type="radio"
              name="mode"
              checked={permanent}
              onChange={() => setMode("permanent")}
            />
            <div>
              <strong>直接删除</strong>
              <p className="muted">
                {filtered
                  ? "不经过回收站，无法恢复。仅删除匹配的文件，目录与未匹配文件保留。"
                  : "不经过回收站，无法恢复。目录将先毫秒级移出原路径再后台清理。"}
              </p>
            </div>
          </label>
        </div>

        {permanent && (
          <div className="danger-box">
            <div className="danger-title">此操作将永久删除，无法从回收站恢复</div>
            <label className="ack">
              <input
                className="choice-input"
                type="checkbox"
                checked={ack}
                onChange={(e) => setAck(e.target.checked)}
              />
              我已了解不可恢复
            </label>
          </div>
        )}

        <footer className="dialog-actions">
          <button className="btn" onClick={onCancel}>
            取消
          </button>
          <button
            className={`btn ${permanent ? "danger" : "primary"}`}
            disabled={!canConfirm}
            onClick={() => onConfirm(mode)}
          >
            {permanent ? "永久删除" : "移入回收站"}
          </button>
        </footer>
      </div>
    </div>
  );
}
