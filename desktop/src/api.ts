// Typed wrappers over the Tauri commands in src-tauri/src/lib.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Fidelity = "lossless" | "lossy" | "partial" | "representation";
export type RouteClass = "standard" | "experimental";
export type RouteState = "enabled" | "disabled" | "experimental_off";
export type Blocked = "disabled" | "experimental_off" | "not_requested" | "dependency_unavailable";
export type JobState = "queued" | "planning" | "running" | "validating" | "completed" | "failed" | "cancelled" | "skipped";
export type Theme = "system" | "light" | "dark";
export type Collision = "rename" | "overwrite" | "skip";

export interface OptionSpec {
  key: string;
  label: string;
  help: string;
  type: "int" | "float" | "bool" | "choice";
  min?: number;
  max?: number;
  values?: string[];
  default: string;
  advanced: boolean;
}

export interface FormatInfo {
  id: string;
  name: string;
  category: string;
  extensions: string[];
  mime: string;
  read: boolean;
  write: boolean;
}

export interface RouteInfo {
  id: string;
  from: string;
  to: string;
  class: RouteClass;
  engine: string;
  engine_label: string;
  engine_available: boolean;
  state: RouteState;
  fidelity: Fidelity;
  reversible: boolean;
  description: string;
  options: OptionSpec[];
  validation: string;
}

export interface TargetOption {
  format: string;
  name: string;
  category: string;
  route_ids: string[];
  experimental: boolean;
  fidelity: Fidelity;
  blocked: Blocked | null;
  description: string;
}

export interface InputInfo {
  path: string;
  name: string;
  size: number;
  detected: string | null;
  detected_name: string | null;
  confidence: string;
  note: string | null;
  error: string | null;
}

export interface UfcError {
  kind: string;
  message: string;
}

export interface Plan {
  route_ids: string[];
  experimental: boolean;
  fidelity: Fidelity;
  description: string;
}

export interface JobEvent {
  job: number;
  state: JobState;
  progress: number | null;
  message: string | null;
}

export interface JobResult {
  job: number;
  input: string;
  state: JobState;
  detected: string | null;
  plan: Plan | null;
  output: string | null;
  error: UfcError | null;
  input_bytes: number;
  output_bytes: number | null;
  duration_ms: number;
  warnings: string[];
}

export interface Config {
  version: number;
  experimental_enabled: boolean;
  disabled_routes: string[];
  output_dir: string | null;
  collision: Collision;
  concurrency: number;
  history_enabled: boolean;
  theme: Theme;
  advanced_mode: boolean;
  update_check_enabled: boolean;
  shell_integration_enabled: boolean;
  allow_system_engines: boolean;
  engine_dir: string | null;
}

export interface EngineStatus {
  engine: string;
  available: boolean;
  source: string | null;
  path: string | null;
  version: string | null;
  detail: string | null;
}

export interface AppInfo {
  version: string;
  os: string;
  arch: string;
  config_path: string;
  data_dir: string | null;
  experimental_enabled: boolean;
  engines: EngineStatus[];
  routes_total: number;
  routes_usable: number;
  routes_disabled: number;
}

export interface HistoryEntry {
  id: number;
  input: string;
  target: string;
  state: string;
  routes: string | null;
  output: string | null;
  error_kind: string | null;
  error: string | null;
  input_bytes: number | null;
  output_bytes: number | null;
  duration_ms: number | null;
  started_at: string;
  finished_at: string | null;
}

export interface HistoryStats {
  total: number;
  completed: number;
  failed: number;
  cancelled: number;
  input_bytes: number;
  output_bytes: number;
  by_target: [string, number][];
}

export interface JobRequest {
  input: string;
  target: string;
  route?: string | null;
  options?: Record<string, string>;
  experimental?: boolean;
  output_dir?: string | null;
}

export type ToolRequest =
  | { tool: "pdf_merge"; inputs: string[]; output: string }
  | { tool: "pdf_split"; input: string; pages: string | null; output_dir: string }
  | { tool: "pdf_images"; input: string; pages: string | null; format: "png" | "jpeg"; dpi: number; output_dir: string }
  | { tool: "strip_metadata"; inputs: string[]; keep_icc: boolean; output_dir: string }
  | { tool: "resize"; inputs: string[]; max_width: number; max_height: number; output_dir: string }
  | { tool: "extract"; inputs: string[]; output_dir: string }
  | { tool: "checksum"; inputs: string[] };

export interface ToolResult {
  input: string;
  ok: boolean;
  result?: Record<string, unknown>;
  error?: UfcError;
}

export interface ShellIntegration {
  id: string;
  name: string;
  detected: boolean;
  installed: boolean;
  location: string | null;
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  getConfig: () => invoke<Config>("get_config"),
  setConfig: (patch: Partial<Config>) => invoke<Config>("set_config", { patch }),
  setRouteEnabled: (route: string, enabled: boolean) => invoke<void>("set_route_enabled", { route, enabled }),
  resetRoutes: () => invoke<void>("reset_routes"),
  listFormats: () => invoke<FormatInfo[]>("list_formats"),
  listRoutes: (from?: string, to?: string) => invoke<RouteInfo[]>("list_routes", { from, to }),
  inspectInputs: (paths: string[]) => invoke<InputInfo[]>("inspect_inputs", { paths }),
  targets: (formats: string[], experimental: boolean) => invoke<TargetOption[]>("targets", { formats, experimental }),
  startJobs: (jobs: JobRequest[]) => invoke<number[]>("start_jobs", { jobs }),
  cancelJobs: (ids?: number[]) => invoke<void>("cancel_jobs", { ids }),
  historyList: (limit?: number) => invoke<{ entries: HistoryEntry[]; stats: HistoryStats }>("history_list", { limit }),
  historyDelete: (id: number) => invoke<boolean>("history_delete", { id }),
  historyClear: () => invoke<void>("history_clear"),
  runTool: (request: ToolRequest) => invoke<ToolResult[]>("run_tool", { request }),
  takePendingFiles: () => invoke<string[]>("take_pending_files"),
  shellStatus: () => invoke<ShellIntegration[]>("shell_integration_status"),
  shellSet: (enabled: boolean) => invoke<ShellIntegration[]>("shell_integration_set", { enabled }),
};

export function onJobEvent(f: (e: JobEvent) => void): Promise<UnlistenFn> {
  return listen<JobEvent>("job-event", (e) => f(e.payload));
}
export function onJobResult(f: (r: JobResult) => void): Promise<UnlistenFn> {
  return listen<JobResult>("job-result", (e) => f(e.payload));
}
export function onFilesOpened(f: () => void): Promise<UnlistenFn> {
  return listen("files-opened", () => f());
}

export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as UfcError).message);
  return String(e);
}

export function formatBytes(n: number | null | undefined): string {
  if (n == null) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return `${u === 0 ? v : v.toFixed(v < 10 ? 1 : 0)} ${units[u]}`;
}

export function baseName(p: string): string {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return i >= 0 ? p.slice(i + 1) : p;
}

export function dirName(p: string): string {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return i > 0 ? p.slice(0, i) : p;
}

export const FIDELITY_LABEL: Record<Fidelity, string> = {
  lossless: "Lossless",
  lossy: "Lossy",
  partial: "Partial (some content dropped)",
  representation: "Representation (new kind of content)",
};

export const BLOCKED_LABEL: Record<Blocked, string> = {
  disabled: "Turned off in Settings",
  experimental_off: "Experimental routes are off",
  not_requested: "Experimental — enable “Show experimental”",
  dependency_unavailable: "Required engine not installed",
};

export const CATEGORY_LABEL: Record<string, string> = {
  image: "Images",
  vector: "Vector",
  audio: "Audio",
  video: "Video",
  document: "Documents",
  office: "Office",
  pdf: "PDF",
  data: "Data",
  text: "Text",
  archive: "Archives",
  font: "Fonts",
  subtitle: "Subtitles",
  opaque: "Any file",
};
