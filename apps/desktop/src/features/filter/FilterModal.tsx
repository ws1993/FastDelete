import { useEffect, useRef, useState } from "react";
import {
  BookMarked,
  Box,
  Clock,
  Download,
  FileText,
  Info,
  Plus,
  Save,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import Select, { type SelectOption } from "../../components/ui/Select";
import {
  EMPTY_RULES,
  formatExtensions,
  isRulesActive,
  parseExtensionsInput,
  summarizeRules,
  validateRules,
  type ActiveFilter,
  type FilterProfile,
  type FilterRules,
  type TimeRule,
} from "../../domain/filterProfile";

type Props = {
  open: boolean;
  active: ActiveFilter | null;
  profiles: FilterProfile[];
  onApply: (next: ActiveFilter | null) => void;
  onSaveProfile: (name: string, rules: FilterRules) => void;
  onDeleteProfile: (id: string) => void;
  onImport: (text: string) => { ok: boolean; message: string };
  onExport: () => void;
  onClose: () => void;
};

type DimKey = "size" | "time" | "ext";
type SizeOp = "gte" | "lte" | "between";
type TimeKind = "relative" | "absolute";

const DIM_META: Record<DimKey, { label: string }> = {
  size: { label: "文件大小" },
  time: { label: "修改时间" },
  ext: { label: "文件后缀" },
};

const DIM_ORDER: DimKey[] = ["size", "time", "ext"];

const SIZE_OP_OPTIONS: SelectOption<SizeOp>[] = [
  { value: "gte", label: "不小于 (≥)" },
  { value: "lte", label: "不大于 (≤)" },
  { value: "between", label: "介于区间" },
];

const TIME_KIND_OPTIONS: SelectOption<TimeKind>[] = [
  { value: "relative", label: "早于几天前" },
  { value: "absolute", label: "早于指定日期" },
];

function DimIcon({ dim }: { dim: DimKey }) {
  if (dim === "size") return <Box size={14} aria-hidden="true" />;
  if (dim === "time") return <Clock size={14} aria-hidden="true" />;
  return <FileText size={14} aria-hidden="true" />;
}

/**
 * 过滤条件与方案弹窗（句式构建器 + 右侧滑出方案抽屉）。
 * 未添加的维度不占画面；条件之间为 AND（同时满足）；方案仅存在本地，支持 JSON 导入导出。
 */
export default function FilterModal({
  open,
  active,
  profiles,
  onApply,
  onSaveProfile,
  onDeleteProfile,
  onImport,
  onExport,
  onClose,
}: Props) {
  const [clauses, setClauses] = useState<DimKey[]>([]);
  const [sizeOp, setSizeOp] = useState<SizeOp>("gte");
  const [minMB, setMinMB] = useState("");
  const [maxMB, setMaxMB] = useState("");
  const [timeKind, setTimeKind] = useState<TimeKind>("relative");
  const [days, setDays] = useState("7");
  const [absBefore, setAbsBefore] = useState("");
  const [extText, setExtText] = useState("");

  const [selectedProfileId, setSelectedProfileId] = useState<string | null>(null);
  const [saveBarOpen, setSaveBarOpen] = useState(false);
  const [profileName, setProfileName] = useState("");
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [infoOpen, setInfoOpen] = useState(false);

  const [error, setError] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const addMenuRef = useRef<HTMLDivElement>(null);
  const saveInputRef = useRef<HTMLInputElement>(null);

  const loadRulesIntoForm = (rules: FilterRules, profileId: string | null, name: string | null) => {
    const nextClauses: DimKey[] = [];
    if (rules.minSizeMB !== null || rules.maxSizeMB !== null) {
      nextClauses.push("size");
      if (rules.minSizeMB !== null && rules.maxSizeMB !== null) setSizeOp("between");
      else if (rules.maxSizeMB !== null) setSizeOp("lte");
      else setSizeOp("gte");
      setMinMB(rules.minSizeMB === null ? "" : String(rules.minSizeMB));
      setMaxMB(rules.maxSizeMB === null ? "" : String(rules.maxSizeMB));
    } else {
      setSizeOp("gte");
      setMinMB("");
      setMaxMB("");
    }

    if (rules.time?.kind === "relative") {
      nextClauses.push("time");
      setTimeKind("relative");
      setDays(String(rules.time.days));
      setAbsBefore("");
    } else if (rules.time?.kind === "absolute") {
      nextClauses.push("time");
      setTimeKind("absolute");
      setAbsBefore(rules.time.before);
      setDays("7");
    } else {
      setTimeKind("relative");
      setDays("7");
      setAbsBefore("");
    }

    if (rules.extensions.length > 0) {
      nextClauses.push("ext");
      setExtText(formatExtensions(rules.extensions));
    } else {
      setExtText("");
    }

    setClauses(nextClauses);
    setSelectedProfileId(profileId);
    setProfileName(name ?? "");
  };

  // 打开时从当前生效过滤回填编辑区
  useEffect(() => {
    if (!open) return;
    loadRulesIntoForm(
      active?.rules ?? EMPTY_RULES,
      active?.profileId ?? null,
      active?.profileName ?? null,
    );
    setSaveBarOpen(false);
    setDrawerOpen(false);
    setAddMenuOpen(false);
    setInfoOpen(false);
    setError(null);
    setImportError(null);
    setNotice(null);
  }, [open, active]);

  // 键盘 Escape 逐层关闭：菜单 / 抽屉 / 保存条 / 弹窗
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (addMenuOpen) {
        setAddMenuOpen(false);
      } else if (drawerOpen) {
        setDrawerOpen(false);
      } else if (saveBarOpen) {
        setSaveBarOpen(false);
      } else if (infoOpen) {
        setInfoOpen(false);
      } else {
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, addMenuOpen, drawerOpen, saveBarOpen, infoOpen, onClose]);

  // 点击外部收起「+ 添加条件」菜单
  useEffect(() => {
    if (!addMenuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (addMenuRef.current && !addMenuRef.current.contains(e.target as Node)) {
        setAddMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [addMenuOpen]);

  // 展开保存条时自动聚焦
  useEffect(() => {
    if (saveBarOpen) {
      saveInputRef.current?.focus();
    }
  }, [saveBarOpen]);

  if (!open) return null;

  const parseSize = (text: string): number | null => {
    const t = text.trim();
    return t === "" ? null : Number(t);
  };

  const buildRules = (): FilterRules => {
    const hasSize = clauses.includes("size");
    const hasTime = clauses.includes("time");
    const hasExt = clauses.includes("ext");

    let minSizeMB: number | null = null;
    let maxSizeMB: number | null = null;
    if (hasSize) {
      if (sizeOp === "gte") {
        minSizeMB = parseSize(minMB);
      } else if (sizeOp === "lte") {
        maxSizeMB = parseSize(maxMB);
      } else {
        minSizeMB = parseSize(minMB);
        maxSizeMB = parseSize(maxMB);
      }
    }

    const time: TimeRule | null = hasTime
      ? timeKind === "relative"
        ? { kind: "relative", days: Number(days) }
        : { kind: "absolute", before: absBefore }
      : null;

    return {
      minSizeMB,
      maxSizeMB,
      time,
      extensions: hasExt ? parseExtensionsInput(extText) : [],
    };
  };

  const markDirty = () => {
    setSelectedProfileId(null);
    setError(null);
    setNotice(null);
  };

  const handleAddClause = (dim: DimKey) => {
    if (!clauses.includes(dim)) {
      setClauses((prev) => [...prev, dim]);
      if (dim === "size" && minMB === "" && maxMB === "") {
        setSizeOp("gte");
        setMinMB("100");
      } else if (dim === "time" && days === "") {
        setTimeKind("relative");
        setDays("30");
      }
    }
    setAddMenuOpen(false);
    markDirty();
  };

  const handleRemoveClause = (dim: DimKey) => {
    setClauses((prev) => prev.filter((k) => k !== dim));
    if (dim === "size") {
      setMinMB("");
      setMaxMB("");
    } else if (dim === "time") {
      setTimeKind("relative");
      setDays("7");
      setAbsBefore("");
    } else if (dim === "ext") {
      setExtText("");
    }
    markDirty();
  };

  const handleApply = () => {
    const rules = buildRules();
    const err = validateRules(rules);
    if (err) {
      setError(err);
      return;
    }
    setError(null);
    if (!isRulesActive(rules)) {
      onApply(null);
    } else {
      const matched = selectedProfileId
        ? profiles.find((p) => p.id === selectedProfileId)
        : null;
      onApply({
        rules,
        profileId: matched?.id ?? null,
        profileName: matched?.name ?? null,
      });
    }
    onClose();
  };

  const handleSaveProfile = () => {
    const name = profileName.trim();
    if (!name) {
      setError("请填写方案名称");
      return;
    }
    const rules = buildRules();
    const err = validateRules(rules);
    if (err) {
      setError(err);
      return;
    }
    if (!isRulesActive(rules)) {
      setError("请先添加至少一个有效过滤条件再保存方案");
      return;
    }
    setError(null);
    onSaveProfile(name, rules);
    setSaveBarOpen(false);
    setNotice(`方案「${name}」已保存到本地`);
  };

  const handleClear = () => {
    loadRulesIntoForm(EMPTY_RULES, null, null);
    setError(null);
    setNotice(null);
  };

  const handleLoadProfilePreset = (p: FilterProfile) => {
    loadRulesIntoForm(p.rules, p.id, p.name);
    setError(null);
    setNotice(null);
  };

  const handleApplyProfileFromDrawer = (p: FilterProfile) => {
    onApply({ rules: p.rules, profileId: p.id, profileName: p.name });
    onClose();
  };

  const handleImportFile = async (file: File | undefined) => {
    if (!file) return;
    try {
      const text = await file.text();
      const res = onImport(text);
      if (res.ok) {
        setImportError(null);
        setNotice(res.message);
      } else {
        setNotice(null);
        setImportError(res.message);
      }
    } catch {
      setNotice(null);
      setImportError("读取文件失败");
    }
  };

  const availableDims = DIM_ORDER.filter((d) => !clauses.includes(d));

  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label="过滤条件">
      <div className="dialog filter-dialog">
        <div className="filter-head">
          <div className="filter-head-left">
            <h2>过滤条件</h2>
            <div
              className="filter-info-wrap"
              onMouseEnter={() => setInfoOpen(true)}
              onMouseLeave={() => setInfoOpen(false)}
            >
              <button
                type="button"
                className="btn ghost icon filter-info-btn"
                aria-label="规则说明"
                aria-expanded={infoOpen}
                onClick={() => setInfoOpen((v) => !v)}
              >
                <Info size={14} aria-hidden="true" />
              </button>
              {infoOpen && (
                <div className="filter-info-tip" role="tooltip">
                  所有条件之间为「同时满足（AND）」，未添加的维度不做限制。启用后保留目录结构与未匹配文件，且仅支持「直接删除」。方案保存在本机，导入同名方案会被覆盖。
                </div>
              )}
            </div>
          </div>
          <div className="filter-head-right">
            <button
              type="button"
              className={`btn small filter-drawer-trigger ${drawerOpen ? "active" : ""}`}
              aria-expanded={drawerOpen}
              onClick={() => setDrawerOpen((v) => !v)}
            >
              <BookMarked size={13} aria-hidden="true" />
              方案库 ({profiles.length})
            </button>
            <button
              type="button"
              className="btn ghost icon"
              aria-label="关闭"
              onClick={onClose}
            >
              <X size={16} aria-hidden="true" />
            </button>
          </div>
        </div>

        <div className="filter-builder-body">
          <div className="filter-sentence-lead">
            <span>
              只删除<strong>同时满足</strong>以下条件的普通文件：
            </span>
            <span className="muted filter-clause-count">
              {clauses.length > 0 ? `${clauses.length} 条规则` : "不限条件"}
            </span>
          </div>

          {clauses.length === 0 ? (
            <div className="filter-empty-clauses">
              当前未添加任何条件 · 点击下方「添加条件」或套用快捷方案
            </div>
          ) : (
            <div className="filter-clause-list">
              {clauses.map((dim, idx) => (
                <div key={dim} className="filter-clause-row">
                  <span className={`filter-clause-join ${idx === 0 ? "first" : ""}`}>
                    {idx === 0 ? "当" : "且"}
                  </span>
                  <span className="filter-clause-dim">
                    <DimIcon dim={dim} />
                    {DIM_META[dim].label}
                  </span>

                  <div className="filter-clause-expr">
                    {dim === "size" && (
                      <>
                        <div className="filter-clause-select">
                          <Select
                            value={sizeOp}
                            options={SIZE_OP_OPTIONS}
                            ariaLabel="文件大小条件"
                            onChange={(op) => {
                              setSizeOp(op);
                              markDirty();
                            }}
                          />
                        </div>
                        {sizeOp === "gte" && (
                          <input
                            className="input filter-input-num"
                            type="number"
                            min="0"
                            step="any"
                            value={minMB}
                            placeholder="如 500"
                            aria-label="最小文件大小（MB）"
                            onChange={(e) => {
                              setMinMB(e.target.value);
                              markDirty();
                            }}
                          />
                        )}
                        {sizeOp === "lte" && (
                          <input
                            className="input filter-input-num"
                            type="number"
                            min="0"
                            step="any"
                            value={maxMB}
                            placeholder="如 10"
                            aria-label="最大文件大小（MB）"
                            onChange={(e) => {
                              setMaxMB(e.target.value);
                              markDirty();
                            }}
                          />
                        )}
                        {sizeOp === "between" && (
                          <>
                            <input
                              className="input filter-input-num"
                              type="number"
                              min="0"
                              step="any"
                              value={minMB}
                              placeholder="最小"
                              aria-label="最小文件大小（MB）"
                              onChange={(e) => {
                                setMinMB(e.target.value);
                                markDirty();
                              }}
                            />
                            <span className="filter-unit">至</span>
                            <input
                              className="input filter-input-num"
                              type="number"
                              min="0"
                              step="any"
                              value={maxMB}
                              placeholder="最大"
                              aria-label="最大文件大小（MB）"
                              onChange={(e) => {
                                setMaxMB(e.target.value);
                                markDirty();
                              }}
                            />
                          </>
                        )}
                        <span className="filter-unit">MB</span>
                      </>
                    )}

                    {dim === "time" && (
                      <>
                        <div className="filter-clause-select">
                          <Select
                            value={timeKind}
                            options={TIME_KIND_OPTIONS}
                            ariaLabel="修改时间条件类型"
                            onChange={(tk) => {
                              setTimeKind(tk);
                              markDirty();
                            }}
                          />
                        </div>
                        {timeKind === "relative" ? (
                          <>
                            <input
                              className="input filter-input-num"
                              type="number"
                              min="1"
                              step="1"
                              value={days}
                              aria-label="早于天数"
                              onChange={(e) => {
                                setDays(e.target.value);
                                markDirty();
                              }}
                            />
                            <span className="filter-unit">天前</span>
                          </>
                        ) : (
                          <input
                            className="input filter-input-date"
                            type="datetime-local"
                            value={absBefore}
                            aria-label="截止本地时间"
                            onChange={(e) => {
                              setAbsBefore(e.target.value);
                              markDirty();
                            }}
                          />
                        )}
                      </>
                    )}

                    {dim === "ext" && (
                      <>
                        <span className="filter-unit">属于</span>
                        <input
                          className="input filter-input-ext"
                          type="text"
                          value={extText}
                          placeholder="log, tmp, dmp（逗号或空格分隔）"
                          spellCheck={false}
                          aria-label="文件后缀"
                          onChange={(e) => {
                            setExtText(e.target.value);
                            markDirty();
                          }}
                        />
                      </>
                    )}
                  </div>

                  <button
                    type="button"
                    className="btn ghost icon filter-clause-rm"
                    aria-label={`移除${DIM_META[dim].label}`}
                    onClick={() => handleRemoveClause(dim)}
                  >
                    <X size={14} aria-hidden="true" />
                  </button>
                </div>
              ))}
            </div>
          )}

          <div className="filter-add-wrap" ref={addMenuRef}>
            <button
              type="button"
              className="filter-add-btn"
              disabled={availableDims.length === 0}
              aria-haspopup="menu"
              aria-expanded={addMenuOpen}
              onClick={() => setAddMenuOpen((v) => !v)}
            >
              <Plus size={13} aria-hidden="true" />
              添加条件
            </button>
            {addMenuOpen && (
              <div className="filter-add-menu" role="menu">
                {availableDims.map((dim) => (
                  <button
                    key={dim}
                    type="button"
                    role="menuitem"
                    onClick={() => handleAddClause(dim)}
                  >
                    <DimIcon dim={dim} />
                    {DIM_META[dim].label}
                  </button>
                ))}
              </div>
            )}
          </div>

          {profiles.length > 0 && (
            <div className="filter-preset-strip" aria-label="快捷套用方案">
              <span className="muted filter-preset-label">快捷套用</span>
              {profiles.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={`filter-preset-pill ${p.id === selectedProfileId ? "active" : ""}`}
                  title={summarizeRules(p.rules)}
                  onClick={() => handleLoadProfilePreset(p)}
                >
                  {p.name}
                </button>
              ))}
            </div>
          )}
        </div>

        {error && (
          <div className="filter-error filter-msg-pad" role="alert">
            {error}
          </div>
        )}
        {!drawerOpen && notice && <div className="filter-notice-inline filter-msg-pad">{notice}</div>}

        {saveBarOpen && (
          <div className="filter-save-bar">
            <input
              ref={saveInputRef}
              className="input"
              type="text"
              placeholder="输入方案名称，例如：清理大体积日志"
              value={profileName}
              onChange={(e) => setProfileName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleSaveProfile();
              }}
            />
            <button type="button" className="btn small soft" onClick={handleSaveProfile}>
              保存
            </button>
            <button
              type="button"
              className="btn small ghost"
              onClick={() => setSaveBarOpen(false)}
            >
              取消
            </button>
          </div>
        )}

        <footer className="filter-foot">
          <div className="filter-foot-left">
            <button
              type="button"
              className="btn ghost small"
              onClick={() => {
                setSaveBarOpen((v) => !v);
                setError(null);
              }}
            >
              <Save size={13} aria-hidden="true" />
              保存为方案
            </button>
            <button type="button" className="btn ghost small" onClick={handleClear}>
              清空
            </button>
          </div>
          <div className="filter-foot-right">
            <button type="button" className="btn" onClick={onClose}>
              取消
            </button>
            <button type="button" className="btn primary" onClick={handleApply}>
              应用过滤
            </button>
          </div>
        </footer>

        {/* 右侧滑出方案抽屉 */}
        <div
          className={`filter-drawer-backdrop ${drawerOpen ? "open" : ""}`}
          aria-hidden="true"
          onClick={() => setDrawerOpen(false)}
        />
        <aside
          className={`filter-drawer ${drawerOpen ? "open" : ""}`}
          aria-label="我的方案库"
          aria-hidden={!drawerOpen}
        >
          <div className="filter-drawer-head">
            <h3>方案库</h3>
            <button
              type="button"
              className="btn ghost icon"
              aria-label="收起方案库"
              onClick={() => setDrawerOpen(false)}
            >
              <X size={15} aria-hidden="true" />
            </button>
          </div>
          <div className="filter-drawer-body">
            {profiles.length === 0 ? (
              <p className="filter-drawer-empty muted">还没有保存的方案。</p>
            ) : (
              profiles.map((p) => (
                <div key={p.id} className="filter-drawer-card">
                  <div className="filter-drawer-card-name">{p.name}</div>
                  <div className="filter-drawer-card-desc muted" title={summarizeRules(p.rules)}>
                    {summarizeRules(p.rules)}
                  </div>
                  <div className="filter-drawer-card-actions">
                    <button
                      type="button"
                      className="btn small soft"
                      onClick={() => handleApplyProfileFromDrawer(p)}
                    >
                      应用
                    </button>
                    <button
                      type="button"
                      className="btn ghost small icon"
                      aria-label={`删除方案 ${p.name}`}
                      onClick={() => onDeleteProfile(p.id)}
                    >
                      <Trash2 size={13} aria-hidden="true" />
                    </button>
                  </div>
                </div>
              ))
            )}
            {importError && (
              <div className="filter-error" role="alert">
                {importError}
              </div>
            )}
            {drawerOpen && notice && <div className="filter-notice-inline">{notice}</div>}
          </div>
          <div className="filter-drawer-foot">
            <label className="btn small">
              <Upload size={13} aria-hidden="true" />
              导入 JSON
              <input
                className="file-input-hidden"
                type="file"
                accept=".json,application/json"
                onChange={(e) => {
                  void handleImportFile(e.target.files?.[0]);
                  e.target.value = "";
                }}
              />
            </label>
            <button
              type="button"
              className="btn small"
              disabled={profiles.length === 0}
              onClick={onExport}
            >
              <Download size={13} aria-hidden="true" />
              导出 JSON
            </button>
          </div>
        </aside>
      </div>
    </div>
  );
}
