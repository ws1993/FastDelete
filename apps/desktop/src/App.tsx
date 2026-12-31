import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  AlertTriangle,
  CheckCircle2,
  File,
  Filter,
  Folder,
  FolderDown,
  Info,
  Loader2,
  MousePointerClick,
  RefreshCw,
  Settings,
  Trash2,
  X,
} from "lucide-react";
import {
  api,
  baseName,
  fmtBytes,
  type AppMetaDto,
  type BgDoneDto,
  type BgProgressDto,
  type PlanDto,
  type ProgressDto,
  type RecycleReportDto,
  type ReportDto,
  type ScanProgress,
} from "./api";
import AppLogo from "./components/AppLogo";
import ConfirmDialog, { type DeleteMode } from "./components/ConfirmDialog";
import Select from "./components/ui/Select";
import AboutModal from "./features/about/AboutModal";
import SettingsModal from "./features/settings/SettingsModal";
import UpdateModal from "./features/update/UpdateModal";
import { useUpdateChecker } from "./features/update/useUpdateChecker";
import {
  loadProxySettings,
  saveProxySettings,
  toProxyConfig,
  type ProxySettings,
} from "./domain/proxySettings";
import FilterModal from "./features/filter/FilterModal";
import {
  EMPTY_RULES,
  exportProfilesJson,
  importProfilesJson,
  isRulesActive,
  loadActiveFilter,
  loadProfiles,
  mergeProfiles,
  newId,
  resolveFilter,
  saveActiveFilter,
  saveProfiles,
  summarizeRules,
  type ActiveFilter,
  type FilterProfile,
  type FilterRules,
  type FilterSpecDto,
} from "./domain/filterProfile";

type Phase = "idle" | "confirm" | "running" | "done";

type Selected = { path: string; name: string; isDir: boolean };

type BgJob = {
  jobId: number;
  stagedCount: number;
  stagedMs: number;
  filesTotal: number;
  dirsTotal: number;
  bytesTotal: number;
  progress: BgProgressDto | null;
  report: ReportDto | null;
};

/** 后台清理成功通知自动清除倒计时（毫秒） */
const BG_NOTICE_AUTO_CLOSE_MS = 15000;

const THREAD_OPTIONS = [
  { value: 0, label: "自动" },
  { value: 2, label: "2" },
  { value: 4, label: "4" },
  { value: 8, label: "8" },
  { value: 16, label: "16" },
];

export default function App() {
  const [phase, setPhase] = useState<Phase>("idle");
  const [selected, setSelected] = useState<Selected[]>([]);
  const [plan, setPlan] = useState<PlanDto | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  const [progress, setProgress] = useState<ProgressDto | null>(null);
  const [scan, setScan] = useState<ScanProgress | null>(null);
  const [runMode, setRunMode] = useState<DeleteMode | null>(null);
  const [report, setReport] = useState<ReportDto | null>(null);
  const [recycled, setRecycled] = useState<RecycleReportDto | null>(null);
  const [bgJobs, setBgJobs] = useState<BgJob[]>([]);
  // 成功通知的自动清除时间戳（jobId -> closeAt），失败/已取消的通知不进此表
  const [autoCloseAt, setAutoCloseAt] = useState<Record<number, number>>({});
  const [, setAutoCloseTick] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [threads, setThreads] = useState(0);
  const [menuOn, setMenuOn] = useState(false);
  const [dragOver, setDragOver] = useState(false);

  // 基座状态：应用元信息、设置弹窗、关于弹窗、代理设置（密码仅会话内存持有）
  const [meta, setMeta] = useState<AppMetaDto | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [proxySettings, setProxySettings] = useState<ProxySettings>(() =>
    loadProxySettings(window.localStorage),
  );
  const [proxyPassword, setProxyPassword] = useState("");

  // 过滤条件：当前生效过滤 + 本地保存的方案 + 弹窗开关
  const [activeFilter, setActiveFilter] = useState<ActiveFilter | null>(() =>
    loadActiveFilter(window.localStorage),
  );
  const [profiles, setProfiles] = useState<FilterProfile[]>(() =>
    loadProfiles(window.localStorage),
  );
  const [filterOpen, setFilterOpen] = useState(false);

  const proxyRef = useRef({ settings: proxySettings, password: proxyPassword });
  proxyRef.current = { settings: proxySettings, password: proxyPassword };
  const getProxy = useCallback(
    () => toProxyConfig(proxyRef.current.settings, proxyRef.current.password),
    [],
  );
  const checker = useUpdateChecker(getProxy);

  const selectedRef = useRef(selected);
  selectedRef.current = selected;

  const activeFilterRef = useRef(activeFilter);
  activeFilterRef.current = activeFilter;
  // 本次计划对应的过滤条件快照：start_delete 复用同一份条件
  const planFilterRef = useRef<FilterSpecDto | null>(null);

  const addPaths = useCallback((paths: string[]) => {
    if (paths.length === 0) return;
    setSelected((prev) => {
      const seen = new Set(prev.map((p) => p.path.toLowerCase()));
      const next = [...prev];
      for (const p of paths) {
        if (!seen.has(p.toLowerCase())) {
          seen.add(p.toLowerCase());
          next.push({ path: p, name: baseName(p), isDir: !/\.[^\\/]+$/.test(p) });
        }
      }
      return next;
    });
    setError(null);
  }, []);

  // 初次加载：右键菜单状态 + 暂存队列（右键菜单投递进来的路径）+ 应用元信息
  useEffect(() => {
    void (async () => {
      try {
        const [m, queued, appMeta] = await Promise.all([
          api.menuStatus(),
          api.uiReady(),
          api.appMeta(),
        ]);
        setMenuOn(m);
        setMeta(appMeta);
        addPaths(queued);
      } catch (e) {
        setError(`初始化失败：${String(e)}`);
      }
    })();
  }, [addPaths]);

  // 拖放：Tauri 的原生事件才能拿到真实磁盘路径（HTML5 dnd 拿不到）
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        unlisten = await getCurrentWebview().onDragDropEvent((event) => {
          const p = event.payload;
          if (p.type === "over" || p.type === "enter") setDragOver(true);
          else if (p.type === "drop") {
            setDragOver(false);
            addPaths(p.paths);
          } else setDragOver(false);
        });
      } catch {
        /* 浏览器预览环境没有原生拖放，忽略 */
      }
    })();
    return () => unlisten?.();
  }, [addPaths]);

  // 单实例：第二个进程投递了新的 --enqueue 时刷新队列
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        unlisten = await listen<string[]>("queue-paths", (event) => {
          addPaths(event.payload ?? []);
        });
      } catch {
        /* 忽略 */
      }
    })();
    return () => unlisten?.();
  }, [addPaths]);

  // 后台清理任务进度与完成事件（与 startDelete 返回顺序解耦，先到先占位、后到合并）
  useEffect(() => {
    let unlistenProg: (() => void) | undefined;
    let unlistenDone: (() => void) | undefined;
    void (async () => {
      try {
        unlistenProg = await listen<BgProgressDto>("bg-delete-progress", (event) => {
          const p = event.payload;
          setBgJobs((prev) => {
            const idx = prev.findIndex((j) => j.jobId === p.jobId);
            if (idx === -1) {
              return [
                ...prev,
                {
                  jobId: p.jobId,
                  stagedCount: 1,
                  stagedMs: 0,
                  filesTotal: p.filesTotal,
                  dirsTotal: p.dirsTotal,
                  bytesTotal: p.bytesTotal,
                  progress: p,
                  report: null,
                },
              ];
            }
            const next = [...prev];
            next[idx] = { ...next[idx], progress: p };
            return next;
          });
        });
        unlistenDone = await listen<BgDoneDto>("bg-delete-done", (event) => {
          const d = event.payload;
          setBgJobs((prev) => {
            const idx = prev.findIndex((j) => j.jobId === d.jobId);
            if (idx === -1) {
              return [
                ...prev,
                {
                  jobId: d.jobId,
                  stagedCount: 1,
                  stagedMs: d.stagedMs,
                  filesTotal: d.report.files,
                  dirsTotal: d.report.dirs,
                  bytesTotal: d.report.bytes,
                  progress: null,
                  report: d.report,
                },
              ];
            }
            const next = [...prev];
            next[idx] = { ...next[idx], stagedMs: d.stagedMs, report: d.report };
            return next;
          });
        });
      } catch {
        /* 浏览器预览环境无 Tauri 事件，忽略 */
      }
    })();
    return () => {
      unlistenProg?.();
      unlistenDone?.();
    };
  }, []);

  // 成功的后台清理通知：开始 15s 倒计时；失败或已取消的通知保留，等人工关闭
  useEffect(() => {
    const now = Date.now();
    setAutoCloseAt((prev) => {
      const next: Record<number, number> = {};
      let changed = false;
      for (const job of bgJobs) {
        const report = job.report;
        const ok = report !== null && !report.cancelled && report.failures.length === 0;
        if (!ok) continue;
        if (prev[job.jobId] !== undefined) {
          next[job.jobId] = prev[job.jobId];
        } else {
          next[job.jobId] = now + BG_NOTICE_AUTO_CLOSE_MS;
          changed = true;
        }
      }
      if (Object.keys(next).length !== Object.keys(prev).length) changed = true;
      return changed ? next : prev;
    });
  }, [bgJobs]);

  // 倒计时到点即移除对应通知，并驱动剩余秒数刷新
  useEffect(() => {
    if (Object.keys(autoCloseAt).length === 0) return;
    const timer = window.setInterval(() => {
      const now = Date.now();
      const expired = Object.entries(autoCloseAt)
        .filter(([, at]) => at <= now)
        .map(([id]) => Number(id));
      if (expired.length > 0) {
        setBgJobs((prev) => prev.filter((j) => !expired.includes(j.jobId)));
        setAutoCloseAt((prev) => {
          const next = { ...prev };
          for (const id of expired) delete next[id];
          return next;
        });
      } else {
        setAutoCloseTick((n) => n + 1);
      }
    }, 250);
    return () => window.clearInterval(timer);
  }, [autoCloseAt]);

  // 添加阶段只入清单、不扫描：大目录全树遍历挪到点击删除时，
  // 那一次扫描同时产出确认摘要与执行计划（后端按 planId 复用，不再二次扫描）
  useEffect(() => {
    setPlan(null);
    setScan(null);
    setPlanLoading(false);
  }, [selected, activeFilter]);

  // 点击「删除所选项…」：统计一次 → 进入确认弹窗
  const prepareDelete = useCallback(async () => {
    const paths = selectedRef.current.map((s) => s.path);
    if (paths.length === 0 || planLoading) return;
    const activeAtRequest = activeFilterRef.current;
    const filter = resolveFilter(activeAtRequest?.rules ?? EMPTY_RULES);
    // 已有未拦截的统计结果（如从确认弹窗取消后再次点击）：直接复用，不重扫
    if (plan && !plan.blocked) {
      planFilterRef.current = filter;
      setPhase("confirm");
      return;
    }
    setPlanLoading(true);
    setScan(null);
    setError(null);
    planFilterRef.current = filter;
    try {
      const p = await api.plan(paths, 8, filter, (sp) => setScan(sp));
      // 统计期间清单或过滤条件若被改动（追加/移除/清空/改过滤），丢弃这次结果，避免拿旧计划去删
      const now = selectedRef.current.map((s) => s.path);
      if (
        activeAtRequest !== activeFilterRef.current ||
        now.length !== paths.length ||
        now.some((v, i) => v !== paths[i])
      ) {
        return;
      }
      setPlan(p);
      if (!p.blocked) setPhase("confirm");
    } catch (e) {
      setError(`统计失败：${String(e)}`);
    } finally {
      setPlanLoading(false);
    }
  }, [plan, planLoading]);

  const totalFiles = plan?.files ?? 0;
  const totalBytes = plan?.bytes ?? 0;

  const runDelete = useCallback(
    async (mode: DeleteMode) => {
      setPhase("running");
      setRunMode(mode);
      setProgress(null);
      setReport(null);
      setRecycled(null);
      const paths = selectedRef.current.map((s) => s.path);
      try {
        if (mode === "recycle") {
          if (planFilterRef.current) {
            setError("启用过滤条件时仅支持直接删除，不能移入回收站");
            setPhase("idle");
            return;
          }
          const r = await api.recycle(paths, null);
          setRecycled(r);
          setSelected([]);
          setPlan(null);
          setPhase("done");
          return;
        }

        const res = await api.startDelete(
          plan?.planId ?? null,
          paths,
          threads,
          planFilterRef.current,
          (p) => setProgress(p),
        );

        if (res.mode === "background") {
          // 同卷 rename 已毫秒级移走原路径：立刻解锁界面，清理进度交给非阻塞后台状态条
          setBgJobs((prev) => {
            const idx = prev.findIndex((j) => j.jobId === res.jobId);
            if (idx === -1) {
              return [
                ...prev,
                {
                  jobId: res.jobId,
                  stagedCount: res.stagedCount,
                  stagedMs: res.stagedMs,
                  filesTotal: res.filesTotal,
                  dirsTotal: res.dirsTotal,
                  bytesTotal: res.bytesTotal,
                  progress: null,
                  report: null,
                },
              ];
            }
            const next = [...prev];
            next[idx] = {
              ...next[idx],
              stagedCount: res.stagedCount,
              stagedMs: res.stagedMs,
              filesTotal: res.filesTotal,
              dirsTotal: res.dirsTotal,
              bytesTotal: res.bytesTotal,
            };
            return next;
          });
          setSelected([]);
          setPlan(null);
          setProgress(null);
          setPhase("idle");
          return;
        }

        setReport(res.report);
        setSelected([]);
        setPlan(null);
        setPhase("done");
      } catch (e) {
        setError(String(e));
        setPhase("idle");
      }
    },
    [threads, plan],
  );

  const toggleMenu = useCallback(async () => {
    try {
      if (menuOn) {
        await api.unregisterMenu();
        setMenuOn(false);
      } else {
        await api.registerMenu();
        setMenuOn(true);
      }
    } catch (e) {
      setError(`右键菜单操作失败：${String(e)}`);
    }
  }, [menuOn]);

  const applyActiveFilter = useCallback((next: ActiveFilter | null) => {
    const normalized = next && isRulesActive(next.rules) ? next : null;
    setActiveFilter(normalized);
    saveActiveFilter(window.localStorage, normalized);
    setPlan(null);
    setScan(null);
    setPlanLoading(false);
  }, []);

  const saveProfile = useCallback(
    (name: string, rules: FilterRules) => {
      const now = Date.now();
      const idx = profiles.findIndex((p) => p.name === name);
      const next =
        idx >= 0
          ? profiles.map((p, i) => (i === idx ? { ...p, rules, updatedAt: now } : p))
          : [...profiles, { id: newId(), name, rules, updatedAt: now }];
      setProfiles(next);
      saveProfiles(window.localStorage, next);
    },
    [profiles],
  );

  const deleteProfile = useCallback(
    (id: string) => {
      const next = profiles.filter((p) => p.id !== id);
      setProfiles(next);
      saveProfiles(window.localStorage, next);
      // 被删方案若正在使用：解除方案引用，保留当前生效的规则
      if (activeFilterRef.current?.profileId === id) {
        applyActiveFilter({ ...activeFilterRef.current, profileId: null, profileName: null });
      }
    },
    [profiles, applyActiveFilter],
  );

  const importProfiles = useCallback(
    (text: string): { ok: boolean; message: string } => {
      const res = importProfilesJson(text);
      if (!res.ok) return { ok: false, message: res.error };
      const merged = mergeProfiles(profiles, res.profiles);
      setProfiles(merged.profiles);
      saveProfiles(window.localStorage, merged.profiles);
      return {
        ok: true,
        message: `导入成功：新增 ${merged.added} 个方案，更新 ${merged.updated} 个同名方案`,
      };
    },
    [profiles],
  );

  const exportProfiles = useCallback(() => {
    const json = exportProfilesJson(profiles);
    const blob = new Blob([json], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "fastdelete-filter-profiles.json";
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }, [profiles]);

  const saveProxy = useCallback((next: ProxySettings) => {
    setProxySettings(next);
    saveProxySettings(window.localStorage, next);
  }, []);

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <AppLogo size={30} />
          <div>
            <h1>快速删除</h1>
            <p className="muted">
              原生 POSIX 语义删除 · 按目录分片并行 · 默认走回收站
            </p>
          </div>
        </div>
        <div className="top-actions">
          <div className="inline">
            <span>线程</span>
            <Select
              value={threads}
              options={THREAD_OPTIONS}
              onChange={setThreads}
              ariaLabel="删除线程数"
            />
          </div>
          <button
            className={`btn ${activeFilter ? "primary" : ""}`}
            onClick={() => setFilterOpen(true)}
          >
            <Filter size={14} aria-hidden="true" />
            {activeFilter ? "过滤条件：已启用" : "过滤条件"}
          </button>
          <button
            className={`btn ${menuOn ? "primary" : ""}`}
            onClick={() => void toggleMenu()}
          >
            <MousePointerClick size={14} aria-hidden="true" />
            {menuOn ? "右键菜单：已启用" : "启用右键菜单"}
          </button>
          <button className="btn" onClick={() => void checker.check()}>
            <RefreshCw size={14} aria-hidden="true" />
            检查更新
          </button>
          <button className="btn" onClick={() => setSettingsOpen(true)}>
            <Settings size={14} aria-hidden="true" />
            设置
          </button>
          <button className="btn" onClick={() => setAboutOpen(true)}>
            <Info size={14} aria-hidden="true" />
            关于
          </button>
        </div>
      </header>

      {error && (
        <div className="alert" role="alert">
          {error}
          <button className="btn ghost small" onClick={() => setError(null)}>
            关闭
          </button>
        </div>
      )}

      {activeFilter && (
        <section className="filter-banner" aria-label="过滤条件提示">
          <div className="filter-banner-main">
            <Filter size={14} className="filter-banner-icon" aria-hidden="true" />
            <span className="ellipsis" title={summarizeRules(activeFilter.rules)}>
              已启用过滤条件
              {activeFilter.profileName ? `（${activeFilter.profileName}）` : ""}：
              {summarizeRules(activeFilter.rules)}
            </span>
          </div>
          <div className="filter-banner-actions">
            <button className="btn small" onClick={() => setFilterOpen(true)}>
              修改
            </button>
            <button className="btn ghost small" onClick={() => applyActiveFilter(null)}>
              关闭过滤
            </button>
          </div>
        </section>
      )}

      {bgJobs.length > 0 && (
        <section className="bg-jobs" aria-label="后台清理状态">
          {bgJobs.map((job) => {
            const done = job.report !== null;
            const hasFailures = (job.report?.failures.length ?? 0) > 0;
            const cancelled = job.report?.cancelled === true;
            const pct = done ? 100 : (job.progress?.percent ?? 0);
            const filesDone = done
              ? (job.report?.files ?? 0)
              : (job.progress?.filesDeleted ?? 0);
            const bytesDone = done
              ? (job.report?.bytes ?? 0)
              : (job.progress?.bytesDeleted ?? 0);
            const rate = done
              ? (job.report?.throughput ?? 0)
              : (job.progress?.throughput ?? 0);
            const cls = done
              ? hasFailures || cancelled
                ? "bg-bar warn"
                : "bg-bar done"
              : "bg-bar";

            return (
              <div key={job.jobId} className={cls}>
                <div className="bg-bar-head">
                  <div className="bg-bar-title">
                    {done ? (
                      hasFailures || cancelled ? (
                        <AlertTriangle size={14} className="bg-icon-warn" aria-hidden="true" />
                      ) : (
                        <CheckCircle2 size={14} className="bg-icon-ok" aria-hidden="true" />
                      )
                    ) : (
                      <Loader2 size={14} className="spin bg-icon-accent" aria-hidden="true" />
                    )}
                    {done ? (
                      <span>
                        {cancelled ? "后台清理已停止" : "后台清理完成"} ·{" "}
                        {job.report!.files.toLocaleString()} 文件 ·{" "}
                        {job.report!.dirs.toLocaleString()} 目录 ·{" "}
                        {fmtBytes(job.report!.bytes)}（原路径 {job.stagedMs}ms 移出，彻底清理{" "}
                        {(job.report!.elapsedMs / 1000).toFixed(2)}s · {rate.toFixed(0)} 文件/秒）
                        {hasFailures && ` · ${job.report!.failures.length} 项失败`}
                      </span>
                    ) : (
                      <span>
                        原路径已移除（{job.stagedMs}ms），后台释放空间中 ·{" "}
                        {filesDone.toLocaleString()} / {job.filesTotal.toLocaleString()} 文件 ·{" "}
                        {fmtBytes(bytesDone)} / {fmtBytes(job.bytesTotal)} · {pct.toFixed(1)}%
                        {rate > 0 && ` · ${rate.toFixed(0)} 文件/秒`}
                      </span>
                    )}
                  </div>
                  {done ? (
                    <div className="bg-bar-actions">
                      {autoCloseAt[job.jobId] !== undefined && (
                        <span className="muted bg-autoclose">
                          {Math.max(0, Math.ceil((autoCloseAt[job.jobId] - Date.now()) / 1000))}s
                          后自动关闭
                        </span>
                      )}
                      <button
                        className="btn ghost small"
                        onClick={() => {
                          setBgJobs((prev) => prev.filter((j) => j.jobId !== job.jobId));
                          setAutoCloseAt((prev) => {
                            const next = { ...prev };
                            delete next[job.jobId];
                            return next;
                          });
                        }}
                      >
                        关闭
                      </button>
                    </div>
                  ) : (
                    <button
                      className="btn ghost small"
                      onClick={() => void api.cancelBgDelete(job.jobId)}
                    >
                      停止
                    </button>
                  )}
                </div>
                {!done && (
                  <div className="progress slim">
                    <div className="progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                )}
                {done && hasFailures && (
                  <ul className="bg-failures">
                    {job.report!.failures.slice(0, 5).map((f) => (
                      <li key={f.path} className="mono ellipsis" title={`${f.path} → ${f.message}`}>
                        {f.path} → {f.message}（{f.code}）
                      </li>
                    ))}
                    {job.report!.failures.length > 5 && (
                      <li className="muted">… 其余 {job.report!.failures.length - 5} 项</li>
                    )}
                  </ul>
                )}
              </div>
            );
          })}
        </section>
      )}

      <main className={dragOver ? "main dragging" : "main"}>
        {selected.length === 0 ? (
          <div className="dropzone">
            <FolderDown size={40} className="dropzone-icon" aria-hidden="true" />
            <div className="dropzone-title">把文件或文件夹拖到这里</div>
            <div className="muted">
              也可以右键任意文件或文件夹 →「快速删除」
              {!menuOn && "（先在右上角启用右键菜单）"}
            </div>
          </div>
        ) : (
          <section className="panel">
            <header className="panel-head">
              <h2>待删除清单</h2>
              <button className="btn ghost small" onClick={() => setSelected([])}>
                清空
              </button>
            </header>

            <div className="drop-hint">继续拖入文件或文件夹可追加</div>

            <ul className="pick-list">
              {selected.map((s) => (
                <li key={s.path}>
                  <span className="pick-name mono ellipsis" title={s.path}>
                    {s.isDir ? (
                      <Folder size={14} aria-hidden="true" />
                    ) : (
                      <File size={14} aria-hidden="true" />
                    )}
                    {s.path}
                  </span>
                  <button
                    className="btn ghost small"
                    onClick={() => setSelected((prev) => prev.filter((p) => p !== s))}
                    aria-label={`移除 ${s.name}`}
                  >
                    <X size={13} aria-hidden="true" />
                  </button>
                </li>
              ))}
            </ul>

            <div className="summary-bar">
              {planLoading ? (
                <>
                  <div>
                    <div className="big">{(scan?.files ?? 0).toLocaleString()}</div>
                    <div className="muted">已扫描文件</div>
                  </div>
                  <div>
                    <div className="big">{(scan?.dirs ?? 0).toLocaleString()}</div>
                    <div className="muted">已扫描目录</div>
                  </div>
                  <div>
                    <div className="big">{((scan?.elapsedMs ?? 0) / 1000).toFixed(1)}s</div>
                    <div className="muted">已用时</div>
                  </div>
                </>
              ) : plan ? (
                <>
                  <div>
                    <div className="big">{totalFiles.toLocaleString()}</div>
                    <div className="muted">个文件</div>
                  </div>
                  <div>
                    <div className="big">{(plan?.dirs ?? 0).toLocaleString()}</div>
                    <div className="muted">个目录</div>
                  </div>
                  <div>
                    <div className="big">{fmtBytes(totalBytes)}</div>
                    <div className="muted">总大小</div>
                  </div>
                </>
              ) : (
                <div>
                  <div className="big">{selected.length.toLocaleString()}</div>
                  <div className="muted">项已选 · 删除前再统计</div>
                </div>
              )}
            </div>

            {plan && plan.filtered && (
              <div className="alert small info">
                {plan.files === 0
                  ? "没有符合过滤条件的文件，已禁用删除。"
                  : `已按过滤条件统计：将只删除匹配的 ${plan.files.toLocaleString()} 个文件，跳过 ${plan.filteredOut.toLocaleString()} 项（${fmtBytes(plan.filteredOutBytes)}）未匹配内容。`}
              </div>
            )}
            {plan && plan.blocked && (
              <div className="alert small">目标命中保护规则，已禁用删除</div>
            )}

            <button
              className="btn primary wide"
              disabled={
                selected.length === 0 ||
                planLoading ||
                plan?.blocked === true ||
                (plan?.filtered === true && plan.files === 0)
              }
              onClick={() => void prepareDelete()}
            >
              <Trash2 size={15} aria-hidden="true" />
              {planLoading ? "统计中…" : "删除所选项…"}
            </button>
          </section>
        )}

        {dragOver && <div className="drop-overlay">松手即加入删除清单</div>}
      </main>

      {phase === "confirm" && plan && (
        <ConfirmDialog
          plan={plan}
          filtered={plan.filtered}
          filterSummary={activeFilter ? summarizeRules(activeFilter.rules) : null}
          onCancel={() => setPhase("idle")}
          onConfirm={(mode) => void runDelete(mode)}
        />
      )}

      {phase === "running" && (
        <div className="overlay">
          <div className="dialog narrow">
            <h2>
              {runMode === "recycle"
                ? "正在移入回收站"
                : progress
                  ? "正在删除"
                  : "正在启动删除"}
            </h2>

            {runMode === "recycle" ? (
              <>
                {/* IFileOperation 由资源管理器执行，没有逐项回调：给不确定进度条 */}
                <div className="progress indeterminate">
                  <div className="progress-fill" />
                </div>
                <div className="progress-meta">
                  <span>由系统回收站执行，无法逐项报告进度</span>
                  <span className="muted">目标 {selected.length} 项，请等待…</span>
                </div>
              </>
            ) : (
              <>
                <div className="progress">
                  <div
                    className="progress-fill"
                    style={{ width: `${progress?.percent ?? 0}%` }}
                  />
                </div>
                <div className="progress-meta">
                  <span>
                    {(progress?.filesDeleted ?? 0).toLocaleString()} /{" "}
                    {(progress?.filesTotal ?? totalFiles).toLocaleString()} 文件
                  </span>
                  <span className="muted">
                    {(progress?.dirsDeleted ?? 0).toLocaleString()} /{" "}
                    {(progress?.dirsTotal ?? 0).toLocaleString()} 目录
                  </span>
                  <span className="muted">
                    {fmtBytes(progress?.bytesDeleted ?? 0)} /{" "}
                    {fmtBytes(progress?.bytesTotal ?? totalBytes)}
                  </span>
                  <span className="muted">{(progress?.percent ?? 0).toFixed(1)}%</span>
                </div>
                {progress?.current && (
                  <div className="mono ellipsis muted" title={progress.current}>
                    {progress.current}
                  </div>
                )}
              </>
            )}

            <footer className="dialog-actions">
              <button
                className="btn"
                disabled={runMode === "recycle"}
                onClick={() => void api.cancel()}
              >
                {runMode === "recycle" ? "请等待" : "取消"}
              </button>
            </footer>
          </div>
        </div>
      )}

      {phase === "done" && (
        <div className="overlay">
          <div className="dialog narrow">
            <h2>{recycled ? "已移入回收站" : "删除完成"}</h2>

            {recycled && (
              <div className="summary">
                <div className="summary-main">
                  {recycled.requested} 项已移入回收站，可从回收站还原
                </div>
                {recycled.skipped.length > 0 && (
                  <ul className="risks">
                    {recycled.skipped.map((s) => (
                      <li key={s}>{s}</li>
                    ))}
                  </ul>
                )}
              </div>
            )}

            {report && (
              <div className="summary">
                <div className="summary-main">
                  {report.files.toLocaleString()} 个文件 · {report.dirs.toLocaleString()} 个目录 ·{" "}
                  {fmtBytes(report.bytes)}
                </div>
                <div className="muted">
                  耗时 {(report.elapsedMs / 1000).toFixed(2)}s ·{" "}
                  {report.throughput.toFixed(0)} 文件/秒 · 走{" "}
                  {["posix(0x13)", "posix(0x03)", "posix(0x01)", "win32"][
                    report.methods.indexOf(Math.max(...report.methods))
                  ] ?? "—"}
                  {report.cancelled && " · 已取消"}
                </div>
                {report.failures.length > 0 && (
                  <ul className="risks">
                    {report.failures.slice(0, 12).map((f) => (
                      <li key={f.path}>
                        {f.path} → {f.message}（{f.code}）
                      </li>
                    ))}
                    {report.failures.length > 12 && (
                      <li className="muted">… 其余 {report.failures.length - 12} 项</li>
                    )}
                  </ul>
                )}
              </div>
            )}

            <footer className="dialog-actions">
              <button
                className="btn primary"
                onClick={() => {
                  setPhase("idle");
                  setReport(null);
                  setRecycled(null);
                  setProgress(null);
                }}
              >
                完成
              </button>
            </footer>
          </div>
        </div>
      )}

      <SettingsModal
        open={settingsOpen}
        settings={proxySettings}
        password={proxyPassword}
        onPasswordChange={setProxyPassword}
        onSave={saveProxy}
        onClose={() => setSettingsOpen(false)}
      />

      <FilterModal
        open={filterOpen}
        active={activeFilter}
        profiles={profiles}
        onApply={applyActiveFilter}
        onSaveProfile={saveProfile}
        onDeleteProfile={deleteProfile}
        onImport={importProfiles}
        onExport={exportProfiles}
        onClose={() => setFilterOpen(false)}
      />

      <AboutModal
        open={aboutOpen}
        meta={meta}
        proxyMode={proxySettings.mode}
        onClose={() => setAboutOpen(false)}
        onCheckUpdate={() => {
          setAboutOpen(false);
          void checker.check();
        }}
      />

      <UpdateModal checker={checker} />
    </div>
  );
}
