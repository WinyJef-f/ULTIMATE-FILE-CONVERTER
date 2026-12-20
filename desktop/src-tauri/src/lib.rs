//! Desktop shell: thin Tauri commands over `ufc_core`. All conversion logic,
//! policy and validation live in the core; this file only adapts it to IPC.
//! Commands accept paths chosen by the user (drop, dialog or shell
//! integration); the webview has no direct file-system access.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter, Manager, State};
use ufc_core::config::{Collision, Config, Theme};
use ufc_core::engines::{EngineSearch, Engines};
use ufc_core::history::History;
use ufc_core::{CancelToken, Converter, JobSpec, Registry, UfcError, tools};

mod shell;

struct AppState {
    config_path: PathBuf,
    config: RwLock<Config>,
    registry: Arc<Registry>,
    engines: RwLock<Arc<Engines>>,
    /// Cancel tokens of running jobs, by job id.
    jobs: Mutex<HashMap<u64, CancelToken>>,
    next_job: Mutex<u64>,
    /// Files passed on the command line / by a second instance, not yet consumed by the UI.
    pending_files: Mutex<Vec<PathBuf>>,
}

#[derive(Serialize)]
struct CmdError {
    kind: &'static str,
    message: String,
}

impl From<UfcError> for CmdError {
    fn from(e: UfcError) -> Self {
        CmdError {
            kind: e.kind.as_str(),
            message: e.message,
        }
    }
}

type CmdResult<T> = Result<T, CmdError>;

fn internal(msg: impl Into<String>) -> CmdError {
    CmdError {
        kind: "internal",
        message: msg.into(),
    }
}

impl AppState {
    fn converter(&self) -> Converter {
        Converter::new(
            self.registry.clone(),
            self.config.read().unwrap().clone(),
            self.engines.read().unwrap().clone(),
        )
    }
    fn save(&self) -> CmdResult<()> {
        self.config.read().unwrap().save(&self.config_path)?;
        Ok(())
    }
    fn history(&self) -> Option<History> {
        if !self.config.read().unwrap().history_enabled {
            return None;
        }
        History::open_default().ok()
    }
}

/// `<resource dir>/engines` of the installed bundle (deb, AppImage, MSI/NSIS,
/// .app), resolved by Tauri; set once at startup.
static BUNDLED_ENGINES: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

fn discover(config: &Config) -> Arc<Engines> {
    let mut search = EngineSearch::standard(config.engine_dir.clone(), config.allow_system_engines);
    if let Some(Some(dir)) = BUNDLED_ENGINES.get() {
        search.bundled_dirs.insert(0, dir.clone());
    }
    Arc::new(Engines::discover(&search))
}

// ------------------------------------------------------------ info & settings

#[tauri::command]
fn app_info(state: State<'_, AppState>) -> Value {
    let cfg = state.config.read().unwrap();
    let engines = state.engines.read().unwrap();
    ufc_core::view::doctor(&state.registry, &cfg, &engines, &state.config_path)
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> Config {
    state.config.read().unwrap().clone()
}

/// Settings the UI may change. Unknown or absent fields are left alone.
#[derive(Deserialize, Default)]
struct ConfigPatch {
    experimental_enabled: Option<bool>,
    output_dir: Option<Option<PathBuf>>,
    collision: Option<Collision>,
    concurrency: Option<u32>,
    history_enabled: Option<bool>,
    theme: Option<Theme>,
    advanced_mode: Option<bool>,
    allow_system_engines: Option<bool>,
    shell_integration_enabled: Option<bool>,
}

#[tauri::command]
fn set_config(state: State<'_, AppState>, patch: ConfigPatch) -> CmdResult<Config> {
    let rediscover;
    {
        let mut c = state.config.write().unwrap();
        if let Some(v) = patch.experimental_enabled {
            c.experimental_enabled = v;
        }
        if let Some(v) = patch.output_dir {
            c.output_dir = v;
        }
        if let Some(v) = patch.collision {
            c.collision = v;
        }
        if let Some(v) = patch.concurrency {
            c.concurrency = v.min(64);
        }
        if let Some(v) = patch.history_enabled {
            c.history_enabled = v;
        }
        if let Some(v) = patch.theme {
            c.theme = v;
        }
        if let Some(v) = patch.advanced_mode {
            c.advanced_mode = v;
        }
        if let Some(v) = patch.shell_integration_enabled {
            c.shell_integration_enabled = v;
        }
        rediscover = patch
            .allow_system_engines
            .is_some_and(|v| v != c.allow_system_engines);
        if let Some(v) = patch.allow_system_engines {
            c.allow_system_engines = v;
        }
    }
    if rediscover {
        *state.engines.write().unwrap() = discover(&state.config.read().unwrap());
    }
    state.save()?;
    Ok(state.config.read().unwrap().clone())
}

#[tauri::command]
fn set_route_enabled(state: State<'_, AppState>, route: String, enabled: bool) -> CmdResult<()> {
    if state.registry.get(&route).is_none() {
        return Err(internal(format!("unknown route {route}")));
    }
    state
        .config
        .write()
        .unwrap()
        .set_route_enabled(&route, enabled);
    state.save()
}

#[tauri::command]
fn reset_routes(state: State<'_, AppState>) -> CmdResult<()> {
    state.config.write().unwrap().reset_routes();
    state.save()
}

#[tauri::command]
fn list_formats(state: State<'_, AppState>) -> Vec<Value> {
    ufc_core::view::formats(&state.registry, None)
}

#[tauri::command]
fn list_routes(state: State<'_, AppState>, from: Option<String>, to: Option<String>) -> Vec<Value> {
    let cfg = state.config.read().unwrap();
    let engines = state.engines.read().unwrap();
    ufc_core::view::routes(
        &state.registry,
        &cfg,
        &engines,
        from.as_deref(),
        to.as_deref(),
        true,
    )
}

// ------------------------------------------------------------ inputs

#[derive(Serialize)]
struct InputInfo {
    path: PathBuf,
    name: String,
    size: u64,
    detected: Option<&'static str>,
    detected_name: Option<&'static str>,
    confidence: String,
    note: Option<String>,
    error: Option<String>,
}

#[tauri::command]
fn inspect_inputs(paths: Vec<PathBuf>) -> Vec<InputInfo> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = paths;
    stack.reverse();
    while let Some(p) = stack.pop() {
        if out.len() >= 10_000 {
            break;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Folders dropped on the window are expanded (not following symlinks).
        if let Ok(meta) = std::fs::symlink_metadata(&p) {
            if meta.is_dir() {
                if let Ok(rd) = std::fs::read_dir(&p) {
                    let mut kids: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                    kids.sort();
                    kids.reverse();
                    stack.extend(kids);
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
        }
        match ufc_core::detect::detect_path(&p) {
            Ok(d) => out.push(InputInfo {
                size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                path: p,
                name,
                detected: d.format.map(|f| f.id),
                detected_name: d.format.map(|f| f.name),
                confidence: format!("{:?}", d.confidence).to_lowercase(),
                note: d.note,
                error: None,
            }),
            Err(e) => out.push(InputInfo {
                path: p,
                name,
                size: 0,
                detected: None,
                detected_name: None,
                confidence: "unknown".into(),
                note: None,
                error: Some(e.to_string()),
            }),
        }
    }
    out
}

/// Targets offered for a set of source formats: those every input can reach
/// (a file already in the target format is skipped, so it does not veto it).
/// When inputs differ, the strictest status wins: experimental if any input
/// needs an experimental route, blocked if any input is blocked.
#[tauri::command]
fn targets(state: State<'_, AppState>, formats: Vec<String>, experimental: bool) -> Vec<Value> {
    let conv = state.converter();
    let planner = conv.planner();
    let per_input: Vec<(
        Option<&'static str>,
        BTreeMap<&'static str, ufc_core::planner::TargetOption>,
    )> = formats
        .iter()
        .map(|f| if f.is_empty() { "bin" } else { f.as_str() })
        .map(|f| {
            (
                ufc_core::format::by_id(f).map(|x| x.id),
                planner
                    .targets(f, experimental)
                    .into_iter()
                    .map(|t| (t.format, t))
                    .collect(),
            )
        })
        .collect();
    let mut all: BTreeMap<&'static str, ufc_core::planner::TargetOption> = BTreeMap::new();
    for (_, m) in &per_input {
        for (k, t) in m {
            all.entry(k).or_insert_with(|| t.clone());
        }
    }
    let mut out = Vec::new();
    'target: for (k, mut merged) in all {
        let mut contributors = 0;
        for (own, m) in &per_input {
            match m.get(k) {
                Some(t) => {
                    contributors += 1;
                    merged.experimental |= t.experimental;
                    if merged.blocked.is_none() {
                        merged.blocked = t.blocked;
                    }
                    if t.fidelity > merged.fidelity {
                        merged.fidelity = t.fidelity;
                    }
                }
                None if *own == Some(k) => {}
                None => continue 'target,
            }
        }
        if contributors > 0 {
            out.push(serde_json::to_value(&merged).unwrap_or(Value::Null));
        }
    }
    out
}

// ------------------------------------------------------------ jobs

#[derive(Deserialize)]
struct JobRequest {
    input: PathBuf,
    target: String,
    route: Option<String>,
    #[serde(default)]
    options: BTreeMap<String, String>,
    #[serde(default)]
    experimental: bool,
    output_dir: Option<PathBuf>,
}

/// Queues jobs and returns their ids immediately. Progress arrives as
/// `job-event` and completion as `job-result` events.
#[tauri::command]
fn start_jobs(
    app: AppHandle,
    state: State<'_, AppState>,
    jobs: Vec<JobRequest>,
) -> CmdResult<Vec<u64>> {
    let mut specs = Vec::new();
    {
        let mut next = state.next_job.lock().unwrap();
        let mut running = state.jobs.lock().unwrap();
        for j in jobs {
            *next += 1;
            let token = CancelToken::new();
            running.insert(*next, token.clone());
            let spec = JobSpec {
                input: j.input,
                target: j.target,
                route: j.route,
                options: j.options,
                experimental: j.experimental,
                output_dir: j.output_dir,
                ..Default::default()
            };
            specs.push((*next, spec, token));
        }
    }
    let ids = specs.iter().map(|(id, ..)| *id).collect();
    let conv = state.converter();
    let history = state.history();
    if let Some(h) = &history {
        for (id, spec, _) in &specs {
            let _ = h.record_start(*id, spec);
        }
    }
    std::thread::spawn(move || {
        let emit_app = app.clone();
        let emit = move |e: ufc_core::JobEvent| {
            let _ = emit_app.emit("job-event", &e);
        };
        let results = conv.run_batch(specs, &CancelToken::new(), &emit);
        let state = app.state::<AppState>();
        for r in results {
            state.jobs.lock().unwrap().remove(&r.job);
            if let Some(h) = &history {
                let _ = h.record_result(&r);
            }
            let _ = app.emit("job-result", &r);
        }
    });
    Ok(ids)
}

#[tauri::command]
fn cancel_jobs(state: State<'_, AppState>, ids: Option<Vec<u64>>) {
    let jobs = state.jobs.lock().unwrap();
    match ids {
        Some(ids) => ids
            .iter()
            .filter_map(|i| jobs.get(i))
            .for_each(CancelToken::cancel),
        None => jobs.values().for_each(CancelToken::cancel),
    }
}

// ------------------------------------------------------------ history

#[tauri::command]
fn history_list(limit: Option<usize>) -> CmdResult<Value> {
    let h = History::open_default()?;
    Ok(json!({ "entries": h.recent(limit.unwrap_or(200))?, "stats": h.stats()? }))
}

#[tauri::command]
fn history_delete(id: i64) -> CmdResult<bool> {
    Ok(History::open_default()?.delete(id)?)
}

#[tauri::command]
fn history_clear() -> CmdResult<()> {
    Ok(History::open_default()?.clear()?)
}

// ------------------------------------------------------------ file tools

#[derive(Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
enum ToolRequest {
    PdfMerge {
        inputs: Vec<PathBuf>,
        output: PathBuf,
    },
    PdfSplit {
        input: PathBuf,
        pages: Option<String>,
        output_dir: PathBuf,
    },
    PdfImages {
        input: PathBuf,
        pages: Option<String>,
        format: String,
        dpi: u32,
        output_dir: PathBuf,
    },
    StripMetadata {
        inputs: Vec<PathBuf>,
        keep_icc: bool,
        output_dir: PathBuf,
    },
    Resize {
        inputs: Vec<PathBuf>,
        max_width: u32,
        max_height: u32,
        output_dir: PathBuf,
    },
    Extract {
        inputs: Vec<PathBuf>,
        output_dir: PathBuf,
    },
    Checksum {
        inputs: Vec<PathBuf>,
    },
}

fn tool_result(input: &Path, r: Result<Value, UfcError>) -> Value {
    match r {
        Ok(v) => json!({"input": input, "ok": true, "result": v}),
        Err(e) => {
            json!({"input": input, "ok": false, "error": {"kind": e.kind.as_str(), "message": e.message}})
        }
    }
}

/// Runs a File Tool on a worker thread (they can take a while on big files).
#[tauri::command]
async fn run_tool(state: State<'_, AppState>, request: ToolRequest) -> CmdResult<Vec<Value>> {
    let cfg = state.config.read().unwrap().clone();
    let cancel = CancelToken::new();
    tauri::async_runtime::spawn_blocking(move || {
        let l = &cfg.limits;
        let col = cfg.collision;
        let mut out = Vec::new();
        match request {
            ToolRequest::PdfMerge { inputs, output } => {
                let r = tools::pdf_merge(&inputs, &output, l, &cancel)
                    .map(|n| json!({"output": output, "pages": n}));
                out.push(tool_result(
                    inputs
                        .first()
                        .map(PathBuf::as_path)
                        .unwrap_or(Path::new("")),
                    r,
                ));
            }
            ToolRequest::PdfSplit {
                input,
                pages,
                output_dir,
            } => {
                let r = tools::pdf_split(&input, &output_dir, pages.as_deref(), col, l, &cancel)
                    .map(|o| json!({"outputs": o}));
                out.push(tool_result(&input, r));
            }
            ToolRequest::PdfImages {
                input,
                pages,
                format,
                dpi,
                output_dir,
            } => {
                let r = tools::pdf_to_images(
                    &input,
                    &output_dir,
                    &tools::PageImages {
                        format: &format,
                        dpi,
                        pages: pages.as_deref(),
                    },
                    col,
                    l,
                    &cancel,
                )
                .map(|o| json!({"outputs": o}));
                out.push(tool_result(&input, r));
            }
            ToolRequest::StripMetadata {
                inputs,
                keep_icc,
                output_dir,
            } => {
                for i in inputs {
                    let r = tools::strip_metadata(&i, &output_dir, keep_icc, col, l)
                        .map(|rep| json!({"output": rep.output, "removed": rep.removed}));
                    out.push(tool_result(&i, r));
                }
            }
            ToolRequest::Resize {
                inputs,
                max_width,
                max_height,
                output_dir,
            } => {
                for i in inputs {
                    let r = tools::resize_image(&i, &output_dir, max_width, max_height, col, l)
                        .map(|o| json!({"output": o}));
                    out.push(tool_result(&i, r));
                }
            }
            ToolRequest::Extract { inputs, output_dir } => {
                for i in inputs {
                    let r = tools::extract_archive(&i, &output_dir, l, &cancel)
                        .map(|(d, n, s)| json!({"output": d, "files": n, "skipped": s}));
                    out.push(tool_result(&i, r));
                }
            }
            ToolRequest::Checksum { inputs } => {
                for i in inputs {
                    let r = tools::sha256(&i, &cancel).map(|h| json!({"sha256": h}));
                    out.push(tool_result(&i, r));
                }
            }
        }
        out
    })
    .await
    .map_err(|e| internal(e.to_string()))
}

// ------------------------------------------------------------ shell integration

#[tauri::command]
fn take_pending_files(state: State<'_, AppState>) -> Vec<PathBuf> {
    std::mem::take(&mut *state.pending_files.lock().unwrap())
}

/// Files given as arguments (`ufc-desktop [--convert] FILE…`), as sent by
/// the context-menu integration. Flags are ignored; nothing is executed.
fn files_from_args(args: &[String], cwd: &Path) -> Vec<PathBuf> {
    args.iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .map(|a| {
            let p = PathBuf::from(a);
            if p.is_absolute() { p } else { cwd.join(p) }
        })
        .filter(|p| p.exists())
        .collect()
}

#[tauri::command]
fn shell_integration_status() -> Vec<shell::Integration> {
    shell::status()
}

#[tauri::command]
fn shell_integration_set(enabled: bool) -> CmdResult<Vec<shell::Integration>> {
    let r = if enabled {
        shell::install()
    } else {
        shell::uninstall()
    };
    r.map_err(|e| CmdError {
        kind: "io",
        message: format!("shell integration: {e}"),
    })?;
    Ok(shell::status())
}

/// Installer / maintenance flags handled before any window is created.
/// Returns an exit code when the process should end here.
fn maintenance_flags(args: &[String]) -> Option<i32> {
    const FLAGS: [&str; 4] = [
        "--install-shell-integration",
        "--uninstall-shell-integration",
        "--shell-integration-status",
        "--doctor",
    ];
    if !args.iter().any(|a| FLAGS.contains(&a.as_str())) {
        return None;
    }
    // Release builds use the Windows GUI subsystem: borrow the console of the
    // shell or installer that started us so the output is visible.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
    let report = |r: std::io::Result<Vec<PathBuf>>, verb: &str| match r {
        Ok(paths) => {
            for p in paths {
                println!("{verb} {}", p.display());
            }
            0
        }
        Err(e) => {
            eprintln!("shell integration failed: {e}");
            10
        }
    };
    if args.iter().any(|a| a == "--install-shell-integration") {
        return Some(report(shell::install(), "registered"));
    }
    if args.iter().any(|a| a == "--uninstall-shell-integration") {
        return Some(report(shell::uninstall(), "removed"));
    }
    if args.iter().any(|a| a == "--doctor") {
        // Same report as `ufc doctor --json`, from the installed app's own
        // engine search (used by packaging smoke tests).
        let path = Config::default_path().unwrap_or_else(|_| PathBuf::from("ufc-config.toml"));
        let config = Config::load_or_default(&path).unwrap_or_default();
        let report = ufc_core::view::doctor(&Registry::new(), &config, &discover(&config), &path);
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Some(0);
    }
    if args.iter().any(|a| a == "--shell-integration-status") {
        println!(
            "{}",
            serde_json::to_string_pretty(&shell::status()).unwrap_or_default()
        );
        return Some(0);
    }
    None
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial: Vec<String> = std::env::args().collect();
    let context = tauri::generate_context!();
    let _ = BUNDLED_ENGINES.set(
        tauri::utils::platform::resource_dir(context.package_info(), &tauri::Env::default())
            .ok()
            .map(|d| d.join("engines")),
    );
    if let Some(code) = maintenance_flags(&initial) {
        std::process::exit(code);
    }
    let config_path = Config::default_path().unwrap_or_else(|_| PathBuf::from("ufc-config.toml"));
    let config = Config::load_or_default(&config_path).unwrap_or_default();
    if let Ok(h) = History::open_default() {
        let _ = h.recover_interrupted();
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let state = AppState {
        engines: RwLock::new(discover(&config)),
        config_path,
        config: RwLock::new(config),
        registry: Arc::new(Registry::new()),
        jobs: Mutex::new(HashMap::new()),
        next_job: Mutex::new(0),
        pending_files: Mutex::new(files_from_args(&initial, &cwd)),
    };
    let mut builder = tauri::Builder::default();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            // A second launch (e.g. from the context menu) hands its files to
            // the running window instead of starting another app.
            let files = files_from_args(&args, Path::new(&cwd));
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            if !files.is_empty() {
                app.state::<AppState>()
                    .pending_files
                    .lock()
                    .unwrap()
                    .extend(files);
                let _ = app.emit("files-opened", ());
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_config,
            set_config,
            set_route_enabled,
            reset_routes,
            list_formats,
            list_routes,
            inspect_inputs,
            targets,
            start_jobs,
            cancel_jobs,
            history_list,
            history_delete,
            history_clear,
            run_tool,
            take_pending_files,
            shell_integration_status,
            shell_integration_set,
        ])
        .build(context)
        .expect("error while starting Ultimate File Converter")
        .run(|_app, _event| {
            // macOS delivers Finder "Open With", drag onto the Dock icon and
            // the Quick Action (`open -a`) as an open-documents event, not argv.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                let files: Vec<PathBuf> = urls
                    .iter()
                    .filter_map(|u| u.to_file_path().ok())
                    .filter(|p| p.exists())
                    .collect();
                if !files.is_empty() {
                    _app.state::<AppState>()
                        .pending_files
                        .lock()
                        .unwrap()
                        .extend(files);
                    let _ = _app.emit("files-opened", ());
                }
            }
        });
}
