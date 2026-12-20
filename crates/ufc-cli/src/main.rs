//! `ufc`: command-line front end. Uses the same engine, registry, policy and
//! configuration file as the desktop app.

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use ufc_core::config::{Collision, Config};
use ufc_core::engines::{EngineSearch, Engines};
use ufc_core::format::{self, Category};
use ufc_core::history::History;
use ufc_core::{CancelToken, Converter, JobSpec, JobState, Registry};

mod docs;

#[derive(Parser)]
#[command(name = "ufc", version, about = "Ultimate File Converter — offline file conversion", long_about = None)]
struct Cli {
    /// Use this configuration file instead of the default (also: UFC_CONFIG).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List formats and whether they can be read and written.
    Formats {
        #[arg(long)]
        json: bool,
        /// Only this category (image, audio, video, document, office, pdf, data, text, archive, font, subtitle, vector).
        #[arg(long)]
        category: Option<String>,
    },
    /// List conversion routes and their current policy state.
    Routes {
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        /// Include experimental routes.
        #[arg(long)]
        experimental: bool,
        #[arg(long)]
        json: bool,
    },
    /// Detect file formats from content.
    Detect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Show the targets one input can be converted to.
    Targets {
        file: PathBuf,
        #[arg(long)]
        experimental: bool,
        #[arg(long)]
        json: bool,
    },
    /// Convert files.
    Convert(ConvertArgs),
    /// Read or change configuration (route switches, experimental master, defaults).
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// Report engine availability and environment diagnostics.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Show or clear conversion history.
    History {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        json: bool,
    },
    /// File tools: PDF merge/split, metadata removal, resizing, extraction, checksums.
    Tool {
        #[command(subcommand)]
        tool: ToolCmd,
        /// Print a machine-readable result.
        #[arg(long, global = true)]
        json: bool,
    },
    /// Generate documentation from the registry (support matrix).
    #[command(hide = true)]
    GenDocs {
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum ToolCmd {
    /// Merge PDFs, in the order given, into one file.
    PdfMerge {
        #[arg(required = true, num_args = 2..)]
        inputs: Vec<PathBuf>,
        /// Output file (must not exist).
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Split a PDF into single pages, or into the given ranges (e.g. 1-3,5,8-).
    PdfSplit {
        input: PathBuf,
        #[arg(long)]
        pages: Option<String>,
        #[arg(short = 'o', long = "output-dir")]
        output_dir: Option<PathBuf>,
    },
    /// Remove EXIF/XMP/IPTC/comments from JPEG, PNG or WebP without re-encoding.
    StripMetadata {
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Also remove ICC colour profiles (changes how colours display).
        #[arg(long)]
        remove_icc: bool,
        #[arg(short = 'o', long = "output-dir")]
        output_dir: Option<PathBuf>,
    },
    /// Shrink images to fit a maximum size, keeping format and aspect ratio.
    Resize {
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 0)]
        max_width: u32,
        #[arg(long, default_value_t = 0)]
        max_height: u32,
        #[arg(short = 'o', long = "output-dir")]
        output_dir: Option<PathBuf>,
    },
    /// Extract ZIP, TAR (any compression) or 7z archives into a new folder.
    Extract {
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        #[arg(short = 'o', long = "output-dir")]
        output_dir: Option<PathBuf>,
    },
    /// Print SHA-256 checksums.
    Checksum {
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum CollisionArg {
    Rename,
    Overwrite,
    Skip,
}

#[derive(clap::Args)]
struct ConvertArgs {
    /// Input files or directories.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Target format ID (see `ufc formats`).
    #[arg(long)]
    to: String,
    /// Output directory (default: configured directory, else next to each input).
    #[arg(long, short = 'o')]
    output_dir: Option<PathBuf>,
    /// Use this exact route ID.
    #[arg(long)]
    route: Option<String>,
    /// Request experimental routes for this job (requires the master switch to be on).
    #[arg(long)]
    experimental: bool,
    /// Route option, repeatable: --option quality=80
    #[arg(long = "option", value_name = "KEY=VALUE")]
    options: Vec<String>,
    /// What to do when the output file already exists.
    #[arg(long, value_enum)]
    collision: Option<CollisionArg>,
    /// Recurse into directories.
    #[arg(long, short = 'r')]
    recursive: bool,
    /// Plan and print output paths without converting.
    #[arg(long)]
    dry_run: bool,
    /// Parallel jobs (default: configured concurrency).
    #[arg(long)]
    jobs: Option<u32>,
    /// Machine-readable JSON result on stdout.
    #[arg(long)]
    json: bool,
    /// No progress output on stderr.
    #[arg(long, short = 'q')]
    quiet: bool,
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Print the configuration file path.
    Path,
    /// Print the effective configuration.
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Turn the experimental master switch on or off.
    Experimental { state: OnOff },
    /// Enable, disable or reset routes.
    Routes {
        #[command(subcommand)]
        action: RoutesCmd,
    },
    /// Set a value: output-dir, collision, concurrency, history, theme, advanced, update-check, system-engines.
    Set { key: String, value: String },
}

#[derive(Subcommand)]
enum RoutesCmd {
    Enable {
        ids: Vec<String>,
    },
    Disable {
        ids: Vec<String>,
    },
    /// Re-enable all routes and turn the experimental master switch off.
    Reset,
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

struct App {
    config_path: PathBuf,
    config: Config,
    registry: Arc<Registry>,
}

impl App {
    fn engines(&self) -> Arc<Engines> {
        let search = EngineSearch::standard(
            self.config.engine_dir.clone(),
            self.config.allow_system_engines,
        );
        Arc::new(Engines::discover(&search))
    }
    fn save(&self) -> Result<()> {
        self.config
            .save(&self.config_path)
            .map_err(|e| anyhow!(e.message))
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ufc: error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let config_path = match cli.config {
        Some(p) => p,
        None => Config::default_path().map_err(|e| anyhow!(e.message))?,
    };
    let config = Config::load_or_default(&config_path)
        .map_err(|e| anyhow!("{}: {}", config_path.display(), e.message))?;
    let app = App {
        config_path,
        config,
        registry: Arc::new(Registry::new()),
    };
    match cli.cmd {
        Cmd::Formats { json, category } => cmd_formats(&app, json, category),
        Cmd::Routes {
            from,
            to,
            experimental,
            json,
        } => cmd_routes(&app, from, to, experimental, json),
        Cmd::Detect { files, json } => cmd_detect(files, json),
        Cmd::Targets {
            file,
            experimental,
            json,
        } => cmd_targets(&app, file, experimental, json),
        Cmd::Convert(args) => cmd_convert(app, args),
        Cmd::Config { action } => cmd_config(app, action),
        Cmd::Doctor { json } => cmd_doctor(&app, json),
        Cmd::History { limit, clear, json } => cmd_history(&app, limit, clear, json),
        Cmd::Tool { tool, json } => cmd_tool(&app, tool, json),
        Cmd::GenDocs { out } => {
            docs::generate(&app.registry, &out)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn cmd_formats(app: &App, json: bool, category: Option<String>) -> Result<ExitCode> {
    let reg = &app.registry;
    let list: Vec<_> = format::FORMATS
        .iter()
        .filter(|f| f.category != Category::Opaque)
        .filter(|f| category.as_deref().is_none_or(|c| f.category.as_str() == c))
        .map(|f| {
            json!({
                "id": f.id, "name": f.name, "category": f.category, "extensions": f.extensions,
                "mime": f.mime, "read": reg.readable(f.id), "write": reg.writable(f.id),
            })
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        println!(
            "{:<8} {:<34} {:<9} {:<5} {:<5} EXTENSIONS",
            "ID", "NAME", "CATEGORY", "READ", "WRITE"
        );
        for f in &list {
            println!(
                "{:<8} {:<34} {:<9} {:<5} {:<5} {}",
                f["id"].as_str().unwrap(),
                f["name"].as_str().unwrap(),
                f["category"].as_str().unwrap(),
                yn(f["read"].as_bool().unwrap()),
                yn(f["write"].as_bool().unwrap()),
                f["extensions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn yn(b: bool) -> &'static str {
    if b { "yes" } else { "-" }
}

fn cmd_routes(
    app: &App,
    from: Option<String>,
    to: Option<String>,
    experimental: bool,
    json: bool,
) -> Result<ExitCode> {
    let engines = app.engines();
    let norm =
        |s: Option<String>| s.map(|s| format::by_id(&s).map(|f| f.id.to_string()).unwrap_or(s));
    let (from, to) = (norm(from), norm(to));
    let rows: Vec<_> = app
        .registry
        .routes()
        .iter()
        .filter(|r| {
            from.as_deref()
                .is_none_or(|f| r.from == f || (experimental && r.from == "bin"))
        })
        .filter(|r| to.as_deref().is_none_or(|t| r.to == t))
        .filter(|r| experimental || r.class == ufc_core::route::RouteClass::Standard)
        .map(|r| {
            let state = app.config.route_state(r);
            json!({
                "id": r.id, "from": r.from, "to": r.to, "class": r.class, "engine": r.engine,
                "engine_available": engines.available(r.engine), "state": state,
                "fidelity": r.fidelity, "reversible": r.reversible, "description": r.description,
                "options": r.options, "validation": r.validation,
            })
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        if rows.is_empty() {
            eprintln!("no matching routes");
        }
        for r in &rows {
            let avail = if r["engine_available"].as_bool().unwrap() {
                ""
            } else {
                " [engine missing]"
            };
            println!(
                "{:<26} {:<12} {:<12} {:<11} {}{}",
                r["id"].as_str().unwrap(),
                r["class"].as_str().unwrap(),
                r["state"].as_str().unwrap(),
                r["engine"].as_str().unwrap(),
                r["fidelity"].as_str().unwrap(),
                avail
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_detect(files: Vec<PathBuf>, json: bool) -> Result<ExitCode> {
    let mut out = Vec::new();
    let mut failed = false;
    for f in files {
        match ufc_core::detect::detect_path(&f) {
            Ok(d) => out.push(json!({
                "path": f, "format": d.format.map(|f| f.id), "name": d.format.map(|f| f.name),
                "confidence": d.confidence, "note": d.note,
            })),
            Err(e) => {
                failed = true;
                out.push(json!({"path": f, "error": e.to_string()}))
            }
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        for d in &out {
            if let Some(e) = d.get("error") {
                println!(
                    "{}: error: {}",
                    d["path"].as_str().unwrap_or("?"),
                    e.as_str().unwrap_or("")
                );
            } else {
                println!(
                    "{}: {} ({}){}",
                    d["path"].as_str().unwrap_or("?"),
                    d["name"].as_str().unwrap_or("unknown"),
                    d["confidence"].as_str().unwrap_or(""),
                    d["note"]
                        .as_str()
                        .map(|n| format!(" — {n}"))
                        .unwrap_or_default()
                );
            }
        }
    }
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_targets(app: &App, file: PathBuf, experimental: bool, json: bool) -> Result<ExitCode> {
    let det = ufc_core::detect::detect_path(&file)
        .with_context(|| format!("reading {}", file.display()))?;
    let from = match det.format {
        Some(f) => f.id,
        None if experimental => "bin",
        None => {
            return Err(anyhow!(
                "unrecognised format{}",
                det.note.map(|n| format!(": {n}")).unwrap_or_default()
            ));
        }
    };
    let engines = app.engines();
    let conv = Converter::new(app.registry.clone(), app.config.clone(), engines);
    let targets = conv.planner().targets(from, experimental);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"detected": from, "targets": targets}))?
        );
    } else {
        println!("{} detected as {from}", file.display());
        for t in targets.iter().filter(|t| experimental || !t.experimental) {
            let state = match t.blocked {
                None => "available".to_string(),
                Some(b) => format!("{b:?}").to_lowercase(),
            };
            println!(
                "  {:<8} {:<34} {:<14} via {}",
                t.format,
                t.name,
                state,
                t.route_ids.join(" → ")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn expand_inputs(inputs: &[PathBuf], recursive: bool) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for p in inputs {
        let meta = std::fs::metadata(p).with_context(|| format!("cannot read {}", p.display()))?;
        if meta.is_dir() {
            if !recursive {
                return Err(anyhow!(
                    "{} is a directory; pass --recursive to convert its contents",
                    p.display()
                ));
            }
            walk(p, &mut out)?;
        } else {
            out.push(p.clone());
        }
    }
    Ok(out)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let ft = e.file_type()?;
        // Symlinks are not followed while walking (no loops, no escapes).
        if ft.is_dir() {
            walk(&e.path(), out)?;
        } else if ft.is_file() && !e.file_name().to_string_lossy().starts_with(".ufc-partial-") {
            out.push(e.path());
        }
    }
    Ok(())
}

fn parse_options(raw: &[String]) -> Result<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    for o in raw {
        let (k, v) = o
            .split_once('=')
            .ok_or_else(|| anyhow!("option '{o}' must be KEY=VALUE"))?;
        m.insert(k.trim().to_string(), v.to_string());
    }
    Ok(m)
}

fn cmd_convert(mut app: App, a: ConvertArgs) -> Result<ExitCode> {
    let target = format::by_id(&a.to)
        .ok_or_else(|| anyhow!("unknown target format '{}' (see `ufc formats`)", a.to))?;
    let options = parse_options(&a.options)?;
    let inputs = expand_inputs(&a.inputs, a.recursive)?;
    if inputs.is_empty() {
        return Err(anyhow!("no input files"));
    }
    if let Some(j) = a.jobs {
        app.config.concurrency = j.max(1);
    }
    let collision = a.collision.map(|c| match c {
        CollisionArg::Rename => Collision::Rename,
        CollisionArg::Overwrite => Collision::Overwrite,
        CollisionArg::Skip => Collision::Skip,
    });
    let engines = app.engines();
    let history = if app.config.history_enabled && !a.dry_run {
        History::open_default().ok()
    } else {
        None
    };
    if let Some(h) = &history {
        let _ = h.recover_interrupted();
    }
    let conv = Converter::new(app.registry.clone(), app.config.clone(), engines);
    let all = CancelToken::new();
    {
        let all = all.clone();
        let _ = ctrlc::set_handler(move || {
            eprintln!("\nufc: cancelling…");
            all.cancel();
        });
    }
    let specs: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                i as u64,
                JobSpec {
                    input: p.clone(),
                    target: target.id.to_string(),
                    route: a.route.clone(),
                    options: options.clone(),
                    experimental: a.experimental,
                    output_dir: a.output_dir.clone(),
                    collision,
                    dry_run: a.dry_run,
                },
                CancelToken::new(),
            )
        })
        .collect();
    let total = specs.len();
    let quiet = a.quiet || a.json;
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let last_pct = std::sync::Mutex::new(std::collections::HashMap::<u64, i32>::new());
    let names: Vec<String> = inputs.iter().map(|p| p.display().to_string()).collect();
    let emit = |ev: ufc_core::JobEvent| {
        if quiet {
            return;
        }
        if !tty {
            return;
        }
        if ev.state == JobState::Running
            && let Some(p) = ev.progress
        {
            let pct = (p * 100.0) as i32;
            let mut seen = last_pct.lock().unwrap();
            if seen.insert(ev.job, pct) != Some(pct) {
                eprint!(
                    "\r\x1b[2K[{}/{}] {} {:>3}%",
                    ev.job + 1,
                    total,
                    names[ev.job as usize],
                    pct
                );
            }
        }
    };
    if let Some(h) = &history {
        for (id, spec, _) in &specs {
            let _ = h.record_start(*id, spec);
        }
    }
    let results = conv.run_batch(specs, &all, &emit);
    if let Some(h) = &history {
        for r in &results {
            let _ = h.record_result(r);
        }
    }
    let failed: Vec<_> = results
        .iter()
        .filter(|r| matches!(r.state, JobState::Failed | JobState::Cancelled))
        .collect();
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "results": results }))?
        );
    } else {
        if !quiet && tty {
            eprint!("\r\x1b[2K");
        }
        for r in &results {
            match r.state {
                JobState::Completed => println!(
                    "{} {} → {}{}",
                    if a.dry_run { "plan" } else { "ok  " },
                    r.input.display(),
                    r.output
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    r.plan
                        .as_ref()
                        .filter(|p| p.route_ids.len() > 1 || a.dry_run)
                        .map(|p| format!("  [{}]", p.route_ids.join(" → ")))
                        .unwrap_or_default()
                ),
                JobState::Skipped => println!("skip {} (output exists)", r.input.display()),
                _ => {
                    let e = r.error.as_ref();
                    eprintln!(
                        "fail {}: {} ({})",
                        r.input.display(),
                        e.map(|e| e.message.as_str()).unwrap_or("unknown error"),
                        e.map(|e| e.kind.as_str()).unwrap_or("")
                    );
                }
            }
            for w in &r.warnings {
                eprintln!("     warning: {w}");
            }
        }
    }
    Ok(exit_for(&results, &failed))
}

fn exit_for(results: &[ufc_core::JobResult], failed: &[&ufc_core::JobResult]) -> ExitCode {
    if failed.is_empty() {
        return ExitCode::SUCCESS;
    }
    if failed.iter().any(|r| r.state == JobState::Cancelled) {
        return ExitCode::from(130);
    }
    let kinds: std::collections::BTreeSet<_> = failed
        .iter()
        .filter_map(|r| r.error.as_ref().map(|e| e.kind.exit_code()))
        .collect();
    if results.len() == 1 || kinds.len() == 1 {
        return ExitCode::from(*kinds.iter().next().unwrap_or(&1) as u8);
    }
    ExitCode::from(1)
}

fn cmd_config(mut app: App, action: ConfigCmd) -> Result<ExitCode> {
    match action {
        ConfigCmd::Path => println!("{}", app.config_path.display()),
        ConfigCmd::Show { json } => {
            if json {
                println!("{}", serde_json::to_string_pretty(&app.config)?);
            } else {
                print!("{}", toml::to_string_pretty(&app.config)?);
            }
        }
        ConfigCmd::Experimental { state } => {
            app.config.experimental_enabled = matches!(state, OnOff::On);
            app.save()?;
            println!(
                "experimental routes: {}",
                if app.config.experimental_enabled {
                    "on"
                } else {
                    "off"
                }
            );
        }
        ConfigCmd::Routes { action } => match action {
            RoutesCmd::Enable { ids } | RoutesCmd::Disable { ids } if ids.is_empty() => {
                return Err(anyhow!("give at least one route ID"));
            }
            RoutesCmd::Enable { ids } => {
                for id in &ids {
                    known_route(&app, id)?;
                    app.config.set_route_enabled(id, true);
                }
                app.save()?;
                println!("enabled: {}", ids.join(", "));
            }
            RoutesCmd::Disable { ids } => {
                for id in &ids {
                    known_route(&app, id)?;
                    app.config.set_route_enabled(id, false);
                }
                app.save()?;
                println!("disabled: {}", ids.join(", "));
            }
            RoutesCmd::Reset => {
                app.config.reset_routes();
                app.save()?;
                println!("all routes enabled; experimental routes off");
            }
        },
        ConfigCmd::Set { key, value } => {
            let c = &mut app.config;
            let b = |v: &str| -> Result<bool> {
                match v {
                    "on" | "true" | "yes" | "1" => Ok(true),
                    "off" | "false" | "no" | "0" => Ok(false),
                    _ => Err(anyhow!("expected on/off")),
                }
            };
            match key.as_str() {
                "output-dir" => {
                    c.output_dir = if value.is_empty() || value == "none" {
                        None
                    } else {
                        Some(PathBuf::from(&value))
                    }
                }
                "collision" => {
                    c.collision = match value.as_str() {
                        "rename" => Collision::Rename,
                        "overwrite" => Collision::Overwrite,
                        "skip" => Collision::Skip,
                        _ => return Err(anyhow!("collision must be rename, overwrite or skip")),
                    }
                }
                "concurrency" => {
                    c.concurrency = value.parse().context("concurrency must be a number")?
                }
                "history" => c.history_enabled = b(&value)?,
                "advanced" => c.advanced_mode = b(&value)?,
                "update-check" => c.update_check_enabled = b(&value)?,
                "system-engines" => c.allow_system_engines = b(&value)?,
                "theme" => {
                    c.theme = match value.as_str() {
                        "system" => ufc_core::config::Theme::System,
                        "light" => ufc_core::config::Theme::Light,
                        "dark" => ufc_core::config::Theme::Dark,
                        _ => return Err(anyhow!("theme must be system, light or dark")),
                    }
                }
                _ => return Err(anyhow!("unknown key '{key}'")),
            }
            app.save()?;
            println!("{key} = {value}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn known_route(app: &App, id: &str) -> Result<()> {
    if app.registry.get(id).is_none() {
        return Err(anyhow!("unknown route '{id}' (see `ufc routes`)"));
    }
    Ok(())
}

fn cmd_doctor(app: &App, json: bool) -> Result<ExitCode> {
    let engines = app.engines();
    let reg = &app.registry;
    let total = reg.routes().len();
    let usable = reg
        .routes()
        .iter()
        .filter(|r| {
            engines.available(r.engine)
                && app.config.route_state(r) == ufc_core::config::RouteState::Enabled
        })
        .count();
    let report = json!({
        "version": ufc_core::VERSION,
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "config_path": app.config_path,
        "data_dir": ufc_core::config::data_dir().ok(),
        "experimental_enabled": app.config.experimental_enabled,
        "engines": engines.statuses(),
        "routes_total": total,
        "routes_usable": usable,
        "routes_disabled": app.config.disabled_routes.len(),
        "network": "not used for conversion",
    });
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Ultimate File Converter {} ({}/{})",
            ufc_core::VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        println!("config: {}", app.config_path.display());
        println!(
            "experimental routes: {}",
            if app.config.experimental_enabled {
                "on"
            } else {
                "off"
            }
        );
        println!("routes: {usable} usable of {total}");
        for s in engines.statuses() {
            println!(
                "  {:<12} {:<10} {}{}",
                s.engine.label(),
                if s.available { "available" } else { "missing" },
                s.version.clone().unwrap_or_default(),
                s.source
                    .map(|src| format!(
                        "  [{src:?}{}]",
                        s.path
                            .as_ref()
                            .map(|p| format!(" {}", p.display()))
                            .unwrap_or_default()
                    ))
                    .unwrap_or_default()
            );
            if let Some(d) = &s.detail
                && !s.available
            {
                println!("               {d}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_history(app: &App, limit: usize, clear: bool, json: bool) -> Result<ExitCode> {
    let h = History::open_default().map_err(|e| anyhow!(e.message))?;
    if clear {
        h.clear().map_err(|e| anyhow!(e.message))?;
        println!("history cleared");
        return Ok(ExitCode::SUCCESS);
    }
    let rows = h.recent(limit).map_err(|e| anyhow!(e.message))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        if !app.config.history_enabled {
            eprintln!("(history recording is disabled)");
        }
        for r in rows {
            println!(
                "{} {:<9} {} → {}",
                r.finished_at.as_deref().unwrap_or(&r.started_at),
                r.state,
                r.input,
                r.output.unwrap_or_default()
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn tool_out_dir(app: &App, explicit: Option<PathBuf>, input: &Path) -> PathBuf {
    explicit
        .or_else(|| app.config.output_dir.clone())
        .unwrap_or_else(|| {
            input
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        })
}

fn cmd_tool(app: &App, tool: ToolCmd, json: bool) -> Result<ExitCode> {
    use ufc_core::tools;
    let cancel = CancelToken::new();
    {
        let c = cancel.clone();
        let _ = ctrlc::set_handler(move || c.cancel());
    }
    let limits = &app.config.limits;
    let collision = app.config.collision;
    let mut results = Vec::new();
    let mut failures: Vec<ufc_core::ErrorKind> = Vec::new();
    let mut record =
        |input: &Path, r: std::result::Result<serde_json::Value, ufc_core::UfcError>| match r {
            Ok(v) => {
                if !json {
                    println!(
                        "ok   {} → {}",
                        input.display(),
                        v["summary"].as_str().unwrap_or("")
                    );
                }
                results.push(json!({"input": input, "ok": true, "result": v}));
            }
            Err(e) => {
                if !json {
                    eprintln!(
                        "fail {}: {} ({})",
                        input.display(),
                        e.message,
                        e.kind.as_str()
                    );
                }
                failures.push(e.kind);
                results.push(json!({"input": input, "ok": false, "error": {"kind": e.kind.as_str(), "message": e.message}}));
            }
        };
    match tool {
        ToolCmd::PdfMerge { inputs, output } => {
            let r = tools::pdf_merge(&inputs, &output, limits, &cancel)
                .map(|n| json!({"output": output, "pages": n, "summary": format!("{} ({n} pages)", output.display())}));
            record(&inputs[0], r);
        }
        ToolCmd::PdfSplit {
            input,
            pages,
            output_dir,
        } => {
            let dir = tool_out_dir(app, output_dir, &input);
            let r = tools::pdf_split(&input, &dir, pages.as_deref(), collision, limits, &cancel)
                .map(|o| json!({"outputs": o, "summary": format!("{} file(s) in {}", o.len(), dir.display())}));
            record(&input, r);
        }
        ToolCmd::StripMetadata {
            inputs,
            remove_icc,
            output_dir,
        } => {
            for input in inputs {
                let dir = tool_out_dir(app, output_dir.clone(), &input);
                let r = tools::strip_metadata(&input, &dir, !remove_icc, collision, limits).map(|rep| {
                    let what = if rep.removed.is_empty() { "nothing to remove".to_string() } else { format!("removed {}", rep.removed.join(", ")) };
                    json!({"output": rep.output, "removed": rep.removed, "summary": format!("{} ({what})", rep.output.display())})
                });
                record(&input, r);
            }
        }
        ToolCmd::Resize {
            inputs,
            max_width,
            max_height,
            output_dir,
        } => {
            for input in inputs {
                let dir = tool_out_dir(app, output_dir.clone(), &input);
                let r = tools::resize_image(&input, &dir, max_width, max_height, collision, limits)
                    .map(|o| json!({"output": o, "summary": o.display().to_string()}));
                record(&input, r);
            }
        }
        ToolCmd::Extract { inputs, output_dir } => {
            for input in inputs {
                let dir = tool_out_dir(app, output_dir.clone(), &input);
                let r = tools::extract_archive(&input, &dir, limits, &cancel).map(|(d, n, skipped)| {
                    for s in &skipped {
                        if !json {
                            eprintln!("     skipped {s}");
                        }
                    }
                    json!({"output": d, "files": n, "skipped": skipped, "summary": format!("{} ({n} files)", d.display())})
                });
                record(&input, r);
            }
        }
        ToolCmd::Checksum { inputs } => {
            for input in inputs {
                match tools::sha256(&input, &cancel) {
                    Ok(h) => {
                        if !json {
                            println!("{h}  {}", input.display());
                        }
                        results.push(json!({"input": input, "ok": true, "result": {"sha256": h}}));
                    }
                    Err(e) => {
                        eprintln!("fail {}: {}", input.display(), e.message);
                        failures.push(e.kind);
                        results.push(json!({"input": input, "ok": false, "error": {"kind": e.kind.as_str(), "message": e.message}}));
                    }
                }
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "results": results }))?
        );
    }
    Ok(match failures.as_slice() {
        [] => ExitCode::SUCCESS,
        [first, rest @ ..] if rest.iter().all(|k| k == first) => {
            ExitCode::from(first.exit_code() as u8)
        }
        _ => ExitCode::from(1),
    })
}
