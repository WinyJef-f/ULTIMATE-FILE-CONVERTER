//! Engine discovery and safe child-process execution.
//!
//! Built-in routes run in-process. External engines (FFmpeg, Pandoc,
//! LibreOffice) are bundled sidecar executables, resolved in this order:
//! 1. the explicit engine directory (`UFC_ENGINE_DIR` or config `engine_dir`),
//! 2. the application's bundled `engines/` directory,
//! 3. the system `PATH`, if `allow_system_engines` is enabled.
//!
//! `ufc doctor` reports which source was used. Arguments are always an explicit
//! argv: no shell is involved anywhere.

pub mod process;

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    /// In-process Rust code in this binary.
    Builtin,
    Ffmpeg,
    Pandoc,
    LibreOffice,
}

impl EngineKind {
    pub const EXTERNAL: [EngineKind; 3] = [
        EngineKind::Ffmpeg,
        EngineKind::Pandoc,
        EngineKind::LibreOffice,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            EngineKind::Builtin => "builtin",
            EngineKind::Ffmpeg => "ffmpeg",
            EngineKind::Pandoc => "pandoc",
            EngineKind::LibreOffice => "libreoffice",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            EngineKind::Builtin => "Built-in (Rust)",
            EngineKind::Ffmpeg => "FFmpeg",
            EngineKind::Pandoc => "Pandoc",
            EngineKind::LibreOffice => "LibreOffice",
        }
    }
    fn binary_names(self) -> &'static [&'static str] {
        match self {
            EngineKind::Builtin => &[],
            EngineKind::Ffmpeg => &["ffmpeg"],
            EngineKind::Pandoc => &["pandoc"],
            EngineKind::LibreOffice => &["soffice", "libreoffice"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineSource {
    Builtin,
    Override,
    Bundled,
    System,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineStatus {
    pub engine: EngineKind,
    pub available: bool,
    pub source: Option<EngineSource>,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Engines {
    statuses: Vec<EngineStatus>,
    ffmpeg_encoders: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct EngineSearch {
    pub override_dir: Option<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub allow_system: bool,
}

impl EngineSearch {
    /// Standard search locations relative to the running executable.
    pub fn standard(override_dir: Option<PathBuf>, allow_system: bool) -> Self {
        let mut bundled_dirs = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            bundled_dirs.push(dir.join("engines"));
            bundled_dirs.push(dir.join("../lib/ultimate-file-converter/engines"));
            bundled_dirs.push(dir.join("../Resources/engines"));
            bundled_dirs.push(dir.join("resources/engines"));
        }
        let env_dir = std::env::var_os("UFC_ENGINE_DIR").map(PathBuf::from);
        Self {
            override_dir: env_dir.or(override_dir),
            bundled_dirs,
            allow_system,
        }
    }
}

impl Engines {
    pub fn discover(search: &EngineSearch) -> Self {
        let mut statuses = vec![EngineStatus {
            engine: EngineKind::Builtin,
            available: true,
            source: Some(EngineSource::Builtin),
            path: None,
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
            detail: None,
        }];
        let mut ffmpeg_encoders = Vec::new();
        for kind in EngineKind::EXTERNAL {
            let found = locate(kind, search);
            let mut st = EngineStatus {
                engine: kind,
                available: false,
                source: None,
                path: None,
                version: None,
                detail: None,
            };
            match found {
                Some((path, source)) => match probe_version(kind, &path) {
                    Ok(v) => {
                        st.available = true;
                        st.version = Some(v);
                        st.source = Some(source);
                        if kind == EngineKind::Ffmpeg {
                            ffmpeg_encoders = list_ffmpeg_encoders(&path);
                        }
                        st.path = Some(path);
                    }
                    Err(e) => {
                        st.detail = Some(format!(
                            "found at {} but failed to run: {e}",
                            path.display()
                        ));
                        st.path = Some(path);
                    }
                },
                None => st.detail = Some("not found in bundled engine directory".into()),
            }
            statuses.push(st);
        }
        Self {
            statuses,
            ffmpeg_encoders,
        }
    }

    /// Discovered once per process with the standard search and config.
    pub fn global(search: &EngineSearch) -> &'static Engines {
        static CELL: OnceLock<Engines> = OnceLock::new();
        CELL.get_or_init(|| Engines::discover(search))
    }

    /// Engines with only the built-in engine available (for tests and safe mode).
    pub fn builtin_only() -> Self {
        Self::discover(&EngineSearch {
            override_dir: None,
            bundled_dirs: vec![],
            allow_system: false,
        })
    }

    /// Pretend exactly these external engines are installed (planner tests).
    #[cfg(test)]
    pub(crate) fn fake(available: &[EngineKind]) -> Self {
        let mut statuses = vec![EngineStatus {
            engine: EngineKind::Builtin,
            available: true,
            source: Some(EngineSource::Builtin),
            path: None,
            version: None,
            detail: None,
        }];
        for kind in EngineKind::EXTERNAL {
            statuses.push(EngineStatus {
                engine: kind,
                available: available.contains(&kind),
                source: None,
                path: Some(PathBuf::from(kind.binary_names()[0])),
                version: None,
                detail: None,
            });
        }
        Self {
            statuses,
            ffmpeg_encoders: Vec::new(),
        }
    }

    pub fn statuses(&self) -> &[EngineStatus] {
        &self.statuses
    }
    pub fn status(&self, kind: EngineKind) -> &EngineStatus {
        self.statuses
            .iter()
            .find(|s| s.engine == kind)
            .expect("all engines listed")
    }
    pub fn available(&self, kind: EngineKind) -> bool {
        self.status(kind).available
    }
    pub fn path(&self, kind: EngineKind) -> Option<&Path> {
        let s = self.status(kind);
        if s.available { s.path.as_deref() } else { None }
    }
    pub fn has_ffmpeg_encoder(&self, name: &str) -> bool {
        self.ffmpeg_encoders.iter().any(|e| e == name)
    }
    /// Hides encoders, to test fallbacks for FFmpeg builds that lack them
    /// (e.g. the Windows ARM64 build has no libvpx).
    #[doc(hidden)]
    pub fn without_ffmpeg_encoders(mut self, names: &[&str]) -> Self {
        self.ffmpeg_encoders
            .retain(|e| !names.contains(&e.as_str()));
        self
    }
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn locate(kind: EngineKind, search: &EngineSearch) -> Option<(PathBuf, EngineSource)> {
    let check = |dir: &Path| -> Option<PathBuf> {
        for b in kind.binary_names() {
            let p = dir.join(exe_name(b));
            if p.is_file() {
                return Some(p);
            }
            // LibreOffice ships as a directory tree; allow engines/libreoffice/program/soffice.
            let nested = dir.join("libreoffice").join("program").join(exe_name(b));
            if nested.is_file() {
                return Some(nested);
            }
        }
        None
    };
    if let Some(d) = &search.override_dir
        && let Some(p) = check(d)
    {
        return Some((p, EngineSource::Override));
    }
    for d in &search.bundled_dirs {
        if let Some(p) = check(d) {
            return Some((p.canonicalize().unwrap_or(p), EngineSource::Bundled));
        }
    }
    if search.allow_system
        && let Some(path) = std::env::var_os("PATH")
    {
        for d in std::env::split_paths(&path) {
            if let Some(p) = check(&d) {
                return Some((p, EngineSource::System));
            }
        }
        #[cfg(target_os = "macos")]
        if kind == EngineKind::LibreOffice {
            let p = PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS/soffice");
            if p.is_file() {
                return Some((p, EngineSource::System));
            }
        }
        #[cfg(windows)]
        if kind == EngineKind::LibreOffice {
            for base in [
                std::env::var_os("ProgramFiles"),
                std::env::var_os("ProgramFiles(x86)"),
            ]
            .into_iter()
            .flatten()
            {
                let p = PathBuf::from(base)
                    .join("LibreOffice")
                    .join("program")
                    .join("soffice.exe");
                if p.is_file() {
                    return Some((p, EngineSource::System));
                }
            }
        }
    }
    None
}

fn probe_version(kind: EngineKind, path: &Path) -> Result<String, String> {
    let arg = match kind {
        EngineKind::Ffmpeg => "-version",
        _ => "--version",
    };
    let out = process::run_simple(path, &[arg.into()], std::time::Duration::from_secs(20))?;
    let first = String::from_utf8_lossy(&out)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if first.is_empty() {
        return Err("empty version output".into());
    }
    Ok(first)
}

fn list_ffmpeg_encoders(path: &Path) -> Vec<String> {
    let Ok(out) = process::run_simple(
        path,
        &["-hide_banner".into(), "-encoders".into()],
        std::time::Duration::from_secs(20),
    ) else {
        return vec![];
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let mut parts = l.split_whitespace();
            let flags = parts.next()?;
            let name = parts.next()?;
            (flags.len() == 6
                && flags.chars().next().is_some_and(|c| "VAS".contains(c))
                && name != "=")
                .then(|| name.to_string())
        })
        .collect()
}
