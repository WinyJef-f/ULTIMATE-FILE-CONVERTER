//! Job execution: planning, isolated scratch space, bounded concurrency,
//! cancellation, validation and atomic output commit.

use crate::config::{Collision, Config};
use crate::convert::Ctx;
use crate::detect::{self, Confidence};
use crate::engines::Engines;
use crate::error::{ErrorKind, Result, UfcError};
use crate::format;
use crate::planner::{Plan, Planner};
use crate::route::Registry;
use crate::validate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Planning,
    Running,
    Validating,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobState::Completed | JobState::Skipped | JobState::Failed | JobState::Cancelled
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobSpec {
    pub input: PathBuf,
    /// Target format ID (e.g. `webp`).
    pub target: String,
    /// Force a specific route (advanced mode / explicit experimental choice).
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// Explicit request for experimental routes (only honoured if the master switch is on).
    #[serde(default)]
    pub experimental: bool,
    /// Overrides the configured output directory.
    #[serde(default)]
    pub output_dir: Option<PathBuf>,
    #[serde(default)]
    pub collision: Option<Collision>,
    /// Plan and resolve the output path, but do not convert.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobEvent {
    pub job: u64,
    pub state: JobState,
    /// 0..1 when the engine reports progress, otherwise `None` (indeterminate).
    pub progress: Option<f32>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobResult {
    pub job: u64,
    pub input: PathBuf,
    pub state: JobState,
    pub detected: Option<String>,
    pub plan: Option<Plan>,
    pub output: Option<PathBuf>,
    pub error: Option<UfcError>,
    pub input_bytes: u64,
    pub output_bytes: Option<u64>,
    pub duration_ms: u64,
    pub warnings: Vec<String>,
}

/// The engine facade used by every front end.
pub struct Converter {
    pub registry: Arc<Registry>,
    pub config: Config,
    pub engines: Arc<Engines>,
}

/// Unique, safe output path. Never returns the input path.
pub fn resolve_output(
    input: &Path,
    out_dir: &Path,
    ext: &str,
    collision: Collision,
) -> Result<Option<PathBuf>> {
    let stem = input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| UfcError::invalid("input has no file name"))?;
    // Strip the detected or apparent extension (handles .tar.gz).
    let stem = match format::by_file_name(&stem) {
        Some(f) => {
            let lower = stem.to_ascii_lowercase();
            let ext_len = f
                .extensions
                .iter()
                .filter(|e| lower.ends_with(&format!(".{e}")))
                .map(|e| e.len() + 1)
                .max()
                .unwrap_or(0);
            stem[..stem.len() - ext_len].to_string()
        }
        None => match stem.rfind('.') {
            Some(i) if i > 0 => stem[..i].to_string(),
            _ => stem,
        },
    };
    let stem = sanitize_file_stem(&stem);
    let input_canon = input.canonicalize().ok();
    let candidate = out_dir.join(format!("{stem}.{ext}"));
    let same_as_input = |p: &Path| {
        input_canon
            .as_deref()
            .is_some_and(|ic| p.canonicalize().ok().as_deref() == Some(ic))
    };
    if !candidate.exists() && candidate.symlink_metadata().is_err() {
        return Ok(Some(candidate));
    }
    match collision {
        Collision::Skip => Ok(None),
        Collision::Overwrite
            if !same_as_input(&candidate)
                && candidate.symlink_metadata().is_ok_and(|m| m.is_file()) =>
        {
            Ok(Some(candidate))
        }
        _ => {
            for n in 1..10_000 {
                let c = out_dir.join(format!("{stem} ({n}).{ext}"));
                if c.symlink_metadata().is_err() {
                    return Ok(Some(c));
                }
            }
            Err(UfcError::invalid("could not find a free output file name"))
        }
    }
}

/// Remove path separators, control characters and names reserved on Windows.
pub fn sanitize_file_stem(stem: &str) -> String {
    let mut s: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() || s == "." || s == ".." {
        s = "converted".into();
    }
    let upper = s.to_ascii_uppercase();
    let base = upper.split('.').next().unwrap_or("");
    let reserved = matches!(base, "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    s
}

impl Converter {
    pub fn new(registry: Arc<Registry>, config: Config, engines: Arc<Engines>) -> Self {
        Self {
            registry,
            config,
            engines,
        }
    }

    pub fn planner(&self) -> Planner<'_> {
        Planner {
            registry: &self.registry,
            config: &self.config,
            engines: &self.engines,
        }
    }

    /// Detect, plan and run one job. Never panics across the boundary; every
    /// failure is a typed error in the result.
    pub fn run_job(
        &self,
        job: u64,
        spec: &JobSpec,
        cancel: &CancelToken,
        emit: &(dyn Fn(JobEvent) + Sync),
    ) -> JobResult {
        let start = Instant::now();
        let mut res = JobResult {
            job,
            input: spec.input.clone(),
            state: JobState::Failed,
            detected: None,
            plan: None,
            output: None,
            error: None,
            input_bytes: 0,
            output_bytes: None,
            duration_ms: 0,
            warnings: vec![],
        };
        // Engines run inside the isolated job directory, so every path handed
        // to them must be absolute; relative CLI arguments are resolved here.
        let mut abs = spec.clone();
        if let Ok(p) = std::path::absolute(&spec.input) {
            abs.input = p;
        }
        if let Some(d) = &spec.output_dir
            && let Ok(p) = std::path::absolute(d)
        {
            abs.output_dir = Some(p);
        }
        // A panic in a decoder must fail this job, not take down the batch
        // worker (which would leave the job "running" forever in the app).
        // Partial outputs are temp files and are cleaned up by their guards.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_inner(job, &abs, cancel, emit, &mut res)
        }))
        .unwrap_or_else(|p| {
            let msg = p
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied())
                .unwrap_or("unknown cause");
            Err(UfcError::internal(format!("conversion crashed: {msg}")))
        });
        res.duration_ms = start.elapsed().as_millis() as u64;
        match outcome {
            Ok(state) => res.state = state,
            Err(e) => {
                res.state = if e.kind == ErrorKind::Cancelled {
                    JobState::Cancelled
                } else {
                    JobState::Failed
                };
                res.output = None;
                res.error = Some(e);
            }
        }
        emit(JobEvent {
            job,
            state: res.state,
            progress: (res.state == JobState::Completed).then_some(1.0),
            message: res.error.as_ref().map(|e| e.message.clone()),
        });
        res
    }

    fn run_inner(
        &self,
        job: u64,
        spec: &JobSpec,
        cancel: &CancelToken,
        emit: &(dyn Fn(JobEvent) + Sync),
        res: &mut JobResult,
    ) -> Result<JobState> {
        emit(JobEvent {
            job,
            state: JobState::Planning,
            progress: None,
            message: None,
        });
        let input = &spec.input;
        let meta = std::fs::metadata(input).map_err(|e| UfcError::io_at(input, e))?;
        if !meta.is_file() {
            return Err(UfcError::invalid(format!(
                "{} is not a regular file (directories, devices and pipes are not converted)",
                input.display()
            )));
        }
        res.input_bytes = meta.len();
        let det = detect::detect_path(input).map_err(|e| UfcError::io_at(input, e))?;
        if let Some(n) = &det.note {
            res.warnings.push(n.clone());
        }
        let from = match det.format {
            Some(f) => f.id,
            None if spec.experimental
                || spec.route.as_deref().is_some_and(|r| r.starts_with("exp-")) =>
            {
                "bin"
            }
            None => {
                return Err(UfcError::invalid(match det.note {
                    Some(n) => n,
                    None => {
                        "unrecognised file format (content does not match any supported format)"
                            .into()
                    }
                }));
            }
        };
        if det.confidence == Confidence::Extension {
            res.warnings
                .push(format!("format identified by extension only ({from})"));
        }
        res.detected = Some(from.to_string());
        let plan =
            self.planner()
                .plan(from, &spec.target, spec.experimental, spec.route.as_deref())?;
        res.plan = Some(plan.clone());
        let routes: Vec<_> = plan
            .route_ids
            .iter()
            .map(|id| self.registry.get(id).expect("planned route exists"))
            .collect();

        // Options: every user key must belong to some step; each step gets its own keys.
        let mut per_step = Vec::new();
        for k in spec.options.keys() {
            if !routes.iter().any(|r| r.option(k).is_some()) {
                return Err(UfcError::invalid(format!(
                    "option '{k}' does not apply to route {}",
                    plan.route_ids.join(" → ")
                )));
            }
        }
        for r in &routes {
            let given: BTreeMap<String, String> = spec
                .options
                .iter()
                .filter(|(k, _)| r.option(k).is_some())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            per_step.push(r.resolve_options(&given).map_err(UfcError::invalid)?);
        }

        let target = format::by_id(&spec.target).expect("planner validated target");
        let out_dir = match spec
            .output_dir
            .clone()
            .or_else(|| self.config.output_dir.clone())
        {
            Some(d) => d,
            None => input
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        let out_dir = if out_dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            out_dir
        };
        if !spec.dry_run {
            std::fs::create_dir_all(&out_dir).map_err(|e| UfcError::io_at(&out_dir, e))?;
        }
        let collision = spec.collision.unwrap_or(self.config.collision);
        let ext = target.default_extension();
        let Some(final_path) = resolve_output(input, &out_dir, ext, collision)? else {
            res.warnings.push("output exists; skipped".into());
            return Ok(JobState::Skipped);
        };
        res.output = Some(final_path.clone());
        if spec.dry_run {
            return Ok(JobState::Completed);
        }
        check_free_space(&out_dir, self.config.limits.min_free_disk_bytes, meta.len())?;

        // Isolated scratch directory for intermediates, removed on drop.
        let work = tempfile::Builder::new()
            .prefix("ufc-job-")
            .tempdir()
            .map_err(|e| UfcError::io_at(Path::new("temp"), e))?;
        // The final step writes beside the destination so the commit is an atomic rename.
        let prefix = crate::history::partial_prefix();
        let suffix = format!(".{ext}");
        let mut builder = tempfile::Builder::new();
        builder.prefix(&prefix).suffix(&suffix);
        #[cfg(unix)]
        {
            // Normal file permissions (subject to umask), not tempfile's private 0600.
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let partial = builder
            .tempfile_in(&out_dir)
            .map_err(|e| UfcError::io_at(&out_dir, e))?;

        let n = routes.len();
        let warnings = std::sync::Mutex::new(Vec::new());
        let mut current_input = input.clone();
        for (i, (route, opts)) in routes.iter().zip(&per_step).enumerate() {
            cancel_check(cancel)?;
            let step_out = if i + 1 == n {
                partial.path().to_path_buf()
            } else {
                work.path()
                    .join(format!("step{i}.{}", route.to_format().default_extension()))
            };
            emit(JobEvent {
                job,
                state: JobState::Running,
                progress: Some(i as f32 / n as f32),
                message: Some(route.id.clone()),
            });
            let progress = |p: Option<f32>| {
                emit(JobEvent {
                    job,
                    state: JobState::Running,
                    progress: p.map(|p| (i as f32 + p.clamp(0.0, 1.0)) / n as f32),
                    message: None,
                })
            };
            let ctx = Ctx {
                input: &current_input,
                output: &step_out,
                route,
                options: opts,
                cancel,
                limits: &self.config.limits,
                engines: &self.engines,
                work_dir: work.path(),
                progress: &progress,
                warnings: &warnings,
            };
            let r = (route.convert)(&ctx);
            res.warnings.extend(
                warnings
                    .lock()
                    .map(|mut w| std::mem::take(&mut *w))
                    .unwrap_or_default(),
            );
            r?;
            cancel_check(cancel)?;
            let len = std::fs::metadata(&step_out).map(|m| m.len()).unwrap_or(0);
            if len == 0 && route.to != "txt" {
                return Err(UfcError::validation(format!(
                    "{} produced an empty file",
                    route.id
                )));
            }
            current_input = step_out;
        }
        emit(JobEvent {
            job,
            state: JobState::Validating,
            progress: None,
            message: None,
        });
        let last = routes.last().unwrap();
        validate::validate(
            last.validation,
            target.id,
            partial.path(),
            input,
            &self.engines,
            &self.config.limits,
        )?;
        cancel_check(cancel)?;
        let committed = commit(partial, &final_path, collision, input)?;
        res.output_bytes = std::fs::metadata(&committed).ok().map(|m| m.len());
        res.output = Some(committed);
        Ok(JobState::Completed)
    }

    /// Run a batch with bounded concurrency. Each spec gets its own token so a
    /// GUI can cancel single jobs; cancelling `all` stops the whole batch.
    pub fn run_batch(
        &self,
        specs: Vec<(u64, JobSpec, CancelToken)>,
        all: &CancelToken,
        emit: &(dyn Fn(JobEvent) + Sync),
    ) -> Vec<JobResult> {
        let workers = self
            .config
            .effective_concurrency()
            .max(1)
            .min(specs.len().max(1));
        let queue = Mutex::new(specs.into_iter().collect::<VecDeque<_>>());
        let results = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    loop {
                        let next = queue.lock().unwrap().pop_front();
                        let Some((id, spec, token)) = next else { break };
                        if all.is_cancelled() {
                            token.cancel();
                        }
                        let combined = token.clone();
                        // Propagate batch cancellation to this job while it runs.
                        let watcher_stop = CancelToken::new();
                        let r = std::thread::scope(|s2| {
                            s2.spawn(|| {
                                while !watcher_stop.is_cancelled() {
                                    if all.is_cancelled() {
                                        combined.cancel();
                                        break;
                                    }
                                    std::thread::sleep(std::time::Duration::from_millis(30));
                                }
                            });
                            let r = self.run_job(id, &spec, &token, emit);
                            watcher_stop.cancel();
                            r
                        });
                        results.lock().unwrap().push(r);
                    }
                });
            }
        });
        let mut v = results.into_inner().unwrap();
        v.sort_by_key(|r| r.job);
        v
    }
}

fn cancel_check(c: &CancelToken) -> Result<()> {
    if c.is_cancelled() {
        Err(UfcError::cancelled())
    } else {
        Ok(())
    }
}

fn commit(
    partial: tempfile::NamedTempFile,
    dest: &Path,
    collision: Collision,
    input: &Path,
) -> Result<PathBuf> {
    partial
        .as_file()
        .sync_all()
        .map_err(|e| UfcError::io_at(dest, e))?;
    if collision == Collision::Overwrite && dest.exists() {
        if dest.canonicalize().ok() == input.canonicalize().ok() {
            return Err(UfcError::invalid("refusing to overwrite the source file"));
        }
        partial
            .persist(dest)
            .map_err(|e| UfcError::io_at(dest, e.error))?;
        return Ok(dest.to_path_buf());
    }
    match partial.persist_noclobber(dest) {
        Ok(_) => Ok(dest.to_path_buf()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            // Lost a race with another writer: pick the next free name.
            let dir = dest.parent().unwrap_or(Path::new("."));
            let ext = dest
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default();
            let next = resolve_output(dest, dir, &ext, Collision::Rename)?
                .ok_or_else(|| UfcError::internal("no name"))?;
            e.file
                .persist_noclobber(&next)
                .map_err(|e| UfcError::io_at(&next, e.error))?;
            Ok(next)
        }
        Err(e) => Err(UfcError::io_at(dest, e.error)),
    }
}

fn check_free_space(dir: &Path, reserve: u64, input_len: u64) -> Result<()> {
    if let Ok(avail) = fs4::available_space(dir)
        && avail < reserve.saturating_add(input_len.min(reserve))
    {
        return Err(UfcError::resource(format!(
            "only {} MiB free on the output volume",
            avail >> 20
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_converter_fails_only_its_job() {
        fn boom(_: &crate::convert::Ctx) -> Result<()> {
            panic!("decoder bug");
        }
        let mut reg = Registry::new();
        reg.replace_convert("png-to-jpeg", boom);
        let conv = Converter::new(
            Arc::new(reg),
            Config {
                history_enabled: false,
                ..Config::default()
            },
            Arc::new(crate::engines::Engines::fake(&[])),
        );
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.png");
        image::RgbImage::new(4, 4).save(&input).unwrap();
        let spec = JobSpec {
            input: input.clone(),
            target: "jpeg".into(),
            output_dir: Some(d.path().join("out")),
            ..Default::default()
        };
        let r = conv.run_job(1, &spec, &CancelToken::new(), &|_| {});
        assert_eq!(r.state, JobState::Failed);
        let e = r.error.expect("error");
        assert_eq!(e.kind, ErrorKind::Internal);
        assert!(
            e.message.contains("conversion crashed: decoder bug"),
            "{}",
            e.message
        );
        // No output and no partial files; the converter still works afterwards.
        let left: Vec<_> = std::fs::read_dir(d.path().join("out"))
            .map(|rd| rd.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
        assert!(input.exists());
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_file_stem("a/b\\c:d"), "a_b_c_d");
        assert_eq!(sanitize_file_stem("CON"), "_CON");
        assert_eq!(sanitize_file_stem(".."), "converted");
        assert_eq!(sanitize_file_stem("héllo wörld"), "héllo wörld");
    }

    #[test]
    fn collision_rename_and_never_source() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("pic.png");
        std::fs::write(&input, b"x").unwrap();
        // Same extension as the input: must not return the input itself, even with Overwrite.
        let p = resolve_output(&input, d.path(), "png", Collision::Overwrite)
            .unwrap()
            .unwrap();
        assert_ne!(p, input);
        assert_eq!(p.file_name().unwrap(), "pic (1).png");
        let p = resolve_output(&input, d.path(), "jpg", Collision::Rename)
            .unwrap()
            .unwrap();
        assert_eq!(p.file_name().unwrap(), "pic.jpg");
        std::fs::write(&p, b"y").unwrap();
        assert!(
            resolve_output(&input, d.path(), "jpg", Collision::Skip)
                .unwrap()
                .is_none()
        );
        let p2 = resolve_output(&input, d.path(), "jpg", Collision::Overwrite)
            .unwrap()
            .unwrap();
        assert_eq!(p2, p);
    }

    #[test]
    fn compound_extension_stem() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("backup.tar.gz");
        std::fs::write(&input, b"x").unwrap();
        let p = resolve_output(&input, d.path(), "zip", Collision::Rename)
            .unwrap()
            .unwrap();
        assert_eq!(p.file_name().unwrap(), "backup.zip");
    }
}
