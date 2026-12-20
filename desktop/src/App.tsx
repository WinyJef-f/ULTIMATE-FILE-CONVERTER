import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, onFilesOpened, onJobEvent, onJobResult, type AppInfo, type Config, type JobEvent, type JobRequest, type JobResult, type JobState } from "./api";
import { ConvertView } from "./views/Convert";
import { QueueView } from "./views/Queue";
import { ToolsView } from "./views/Tools";
import { HistoryView } from "./views/History";
import { FormatsView } from "./views/Formats";
import { SettingsView } from "./views/Settings";

export type ViewId = "convert" | "queue" | "tools" | "history" | "formats" | "settings";

export interface Job {
  id: number;
  request: JobRequest;
  state: JobState;
  progress: number | null;
  message: string | null;
  result: JobResult | null;
}

interface Store {
  config: Config | null;
  info: AppInfo | null;
  updateConfig: (patch: Partial<Config>) => Promise<void>;
  reloadConfig: () => Promise<void>;
  jobs: Job[];
  submit: (reqs: JobRequest[]) => Promise<void>;
  clearFinished: () => void;
  incoming: string[];
  takeIncoming: () => string[];
  go: (v: ViewId) => void;
  announce: (msg: string) => void;
}

const StoreCtx = createContext<Store | null>(null);
export const useStore = () => {
  const s = useContext(StoreCtx);
  if (!s) throw new Error("store missing");
  return s;
};

const NAV: { id: ViewId; label: string; key: string; icon: ReactNode }[] = [
  { id: "convert", label: "Convert", key: "1", icon: <path d="M4 7h12l-3-3M20 17H8l3 3" /> },
  { id: "queue", label: "Queue", key: "2", icon: <path d="M4 6h16M4 12h16M4 18h10" /> },
  { id: "tools", label: "File Tools", key: "3", icon: <path d="M14 6l4 4-8 8H6v-4zM13 7l4 4" /> },
  { id: "history", label: "History", key: "4", icon: <path d="M12 7v5l3 2M4 12a8 8 0 1 0 2.3-5.6M4 4v4h4" /> },
  { id: "formats", label: "Formats", key: "5", icon: <path d="M5 4h9l5 5v11H5zM14 4v5h5" /> },
  { id: "settings", label: "Settings", key: "6", icon: <path d="M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2" /> },
];

const TERMINAL: JobState[] = ["completed", "failed", "cancelled", "skipped"];

export default function App() {
  const [view, setView] = useState<ViewId>("convert");
  const [config, setConfig] = useState<Config | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [incoming, setIncoming] = useState<string[]>([]);
  const [liveMsg, setLiveMsg] = useState("");
  const incomingRef = useRef<string[]>([]);

  const reloadConfig = useCallback(async () => {
    const [c, i] = await Promise.all([api.getConfig(), api.appInfo()]);
    setConfig(c);
    setInfo(i);
  }, []);

  const updateConfig = useCallback(async (patch: Partial<Config>) => {
    const c = await api.setConfig(patch);
    setConfig(c);
    setInfo(await api.appInfo());
  }, []);

  const pullFiles = useCallback(async () => {
    const files = await api.takePendingFiles();
    if (files.length) {
      incomingRef.current = [...incomingRef.current, ...files];
      setIncoming(incomingRef.current);
      setView("convert");
    }
  }, []);

  useEffect(() => {
    reloadConfig();
    pullFiles();
    const subs = [
      onJobEvent((e: JobEvent) =>
        setJobs((js) => js.map((j) => (j.id === e.job && !TERMINAL.includes(j.state) ? { ...j, state: e.state, progress: e.progress, message: e.message } : j))),
      ),
      onJobResult((r: JobResult) => {
        setJobs((js) => js.map((j) => (j.id === r.job ? { ...j, state: r.state, progress: 1, result: r } : j)));
      }),
      onFilesOpened(() => pullFiles()),
    ];
    return () => {
      subs.forEach((p) => p.then((u) => u()));
    };
  }, [reloadConfig, pullFiles]);

  // Theme: follow the system unless the user picked one.
  useEffect(() => {
    const t = config?.theme ?? "system";
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = t === "system" ? (mq.matches ? "dark" : "light") : t;
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [config?.theme]);

  // Keyboard: Ctrl/Cmd + 1..6 switches sections.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const n = NAV.find((n) => n.key === e.key);
      if (n) {
        e.preventDefault();
        setView(n.id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const submit = useCallback(async (reqs: JobRequest[]) => {
    const ids = await api.startJobs(reqs);
    setJobs((js) => [
      ...js,
      ...ids.map((id, i) => ({ id, request: reqs[i], state: "queued" as JobState, progress: null, message: null, result: null })),
    ]);
    setLiveMsg(`${ids.length} conversion${ids.length === 1 ? "" : "s"} started`);
  }, []);

  const store: Store = useMemo(
    () => ({
      config,
      info,
      updateConfig,
      reloadConfig,
      jobs,
      submit,
      clearFinished: () => setJobs((js) => js.filter((j) => !TERMINAL.includes(j.state))),
      incoming,
      takeIncoming: () => {
        const f = incomingRef.current;
        incomingRef.current = [];
        setIncoming([]);
        return f;
      },
      go: setView,
      announce: setLiveMsg,
    }),
    [config, info, updateConfig, reloadConfig, jobs, submit, incoming],
  );

  const active = jobs.filter((j) => !TERMINAL.includes(j.state)).length;

  return (
    <StoreCtx.Provider value={store}>
      <div className="shell">
        <nav className="sidebar" aria-label="Sections">
          <div className="brand">
            <img src="/app-icon.svg" alt="" width={28} height={28} />
            <span>Ultimate File Converter</span>
          </div>
          <ul>
            {NAV.map((n) => (
              <li key={n.id}>
                <button
                  className={view === n.id ? "nav active" : "nav"}
                  aria-current={view === n.id ? "page" : undefined}
                  onClick={() => setView(n.id)}
                  title={`${n.label} (Ctrl+${n.key})`}
                >
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    {n.icon}
                  </svg>
                  <span>{n.label}</span>
                  {n.id === "queue" && active > 0 && (
                    <span className="badge" aria-label={`${active} active`}>
                      {active}
                    </span>
                  )}
                </button>
              </li>
            ))}
          </ul>
          <div className="sidebar-foot">
            {config?.experimental_enabled && <span className="tag exp">Experimental on</span>}
            <span className="muted small">v{info?.version ?? ""} · offline</span>
          </div>
        </nav>
        <main className="content">
          {view === "convert" && <ConvertView />}
          {view === "queue" && <QueueView />}
          {view === "tools" && <ToolsView />}
          {view === "history" && <HistoryView />}
          {view === "formats" && <FormatsView />}
          {view === "settings" && <SettingsView />}
        </main>
        <div className="sr-only" role="status" aria-live="polite">
          {liveMsg}
        </div>
      </div>
    </StoreCtx.Provider>
  );
}
