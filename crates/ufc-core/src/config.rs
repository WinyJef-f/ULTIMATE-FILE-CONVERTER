//! Persistent user configuration shared by the GUI, the CLI and the shell
//! adapters, plus the route policy that all of them must obey.
//!
//! Policy rules (PRODUCT.md):
//! * Standard mode is the default; the experimental master switch is OFF by default.
//! * Every route has a per-route switch. A disabled route cannot be used anywhere.
//! * The experimental master switch being OFF overrides individual experimental enables.
//! * Migrations never re-enable a disabled route. Unknown route IDs are preserved.

use crate::error::{Result, UfcError};
use crate::route::{Route, RouteClass};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Collision {
    /// Choose a new unique name (`name (1).ext`). Default.
    #[default]
    Rename,
    /// Replace an existing output file (never the source). Requires confirmation in the GUI.
    Overwrite,
    /// Leave the existing file and skip the job.
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Limits {
    /// Maximum decoded image size in pixels.
    pub max_image_pixels: u64,
    /// Maximum bytes a single in-memory decode may allocate.
    pub max_alloc_bytes: u64,
    /// Inputs larger than this are refused by routes that must load the whole file into memory.
    pub max_in_memory_input_bytes: u64,
    /// Maximum number of archive entries processed.
    pub max_archive_entries: u64,
    /// Maximum total uncompressed bytes extracted from an archive.
    pub max_archive_expanded_bytes: u64,
    /// Maximum expansion ratio (uncompressed/compressed) before an archive is treated as a bomb.
    pub max_compression_ratio: u64,
    /// Maximum pages produced by text rendering.
    pub max_render_pages: u32,
    /// Reserve at least this much free space on the output volume.
    pub min_free_disk_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_image_pixels: 16_384 * 16_384,
            max_alloc_bytes: 4 * 1024 * 1024 * 1024,
            max_in_memory_input_bytes: 512 * 1024 * 1024,
            max_archive_entries: 200_000,
            max_archive_expanded_bytes: 64 * 1024 * 1024 * 1024,
            max_compression_ratio: 2_000,
            max_render_pages: 5_000,
            min_free_disk_bytes: 64 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Preset {
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    /// Experimental master switch. OFF by default.
    pub experimental_enabled: bool,
    /// Routes switched off by the user (standard or experimental).
    pub disabled_routes: BTreeSet<String>,
    /// Default output directory; `None` means next to each source file.
    pub output_dir: Option<PathBuf>,
    pub collision: Collision,
    /// Maximum concurrent jobs; 0 means "number of CPUs, capped at 4".
    pub concurrency: u32,
    pub history_enabled: bool,
    pub theme: Theme,
    /// Simple mode hides advanced options.
    pub advanced_mode: bool,
    /// Optional update check against GitHub releases. OFF by default (no network otherwise).
    pub update_check_enabled: bool,
    pub shell_integration_enabled: bool,
    /// Allow engines found on the system PATH when no bundled engine exists.
    pub allow_system_engines: bool,
    pub engine_dir: Option<PathBuf>,
    pub limits: Limits,
    pub presets: Vec<Preset>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            experimental_enabled: false,
            disabled_routes: BTreeSet::new(),
            output_dir: None,
            collision: Collision::Rename,
            concurrency: 0,
            history_enabled: true,
            theme: Theme::System,
            advanced_mode: false,
            update_check_enabled: false,
            shell_integration_enabled: false,
            allow_system_engines: true,
            engine_dir: None,
            limits: Limits::default(),
            presets: Vec::new(),
        }
    }
}

/// Why a route can or cannot be used right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    Enabled,
    /// Switched off by the user.
    Disabled,
    /// Experimental route while the master switch is off.
    ExperimentalOff,
}

impl Config {
    pub fn route_state(&self, route: &Route) -> RouteState {
        if self.disabled_routes.contains(&route.id) {
            RouteState::Disabled
        } else if route.class == RouteClass::Experimental && !self.experimental_enabled {
            RouteState::ExperimentalOff
        } else {
            RouteState::Enabled
        }
    }

    pub fn effective_concurrency(&self) -> usize {
        if self.concurrency > 0 {
            self.concurrency as usize
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .min(4)
        }
    }

    pub fn set_route_enabled(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.disabled_routes.remove(id);
        } else {
            self.disabled_routes.insert(id.to_string());
        }
    }

    /// Re-enable every route and turn the experimental master switch off.
    pub fn reset_routes(&mut self) {
        self.disabled_routes.clear();
        self.experimental_enabled = false;
    }

    pub fn default_path() -> Result<PathBuf> {
        if let Some(p) = std::env::var_os("UFC_CONFIG") {
            return Ok(PathBuf::from(p));
        }
        let dirs = project_dirs()?;
        Ok(dirs.config_dir().join("config.toml"))
    }

    pub fn load_or_default(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(UfcError::io_at(path, e)),
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        let raw: toml::Table = toml::from_str(s)
            .map_err(|e| UfcError::invalid(format!("config is not valid TOML: {e}")))?;
        let version = raw.get("version").and_then(|v| v.as_integer()).unwrap_or(0);
        if version > CONFIG_VERSION as i64 {
            return Err(UfcError::invalid(format!(
                "config version {version} is newer than this build supports ({CONFIG_VERSION}); refusing to overwrite it"
            )));
        }
        let migrated = migrate(raw)?;
        let mut cfg: Config = migrated.try_into().map_err(|e: toml::de::Error| {
            UfcError::invalid(format!("config has invalid values: {e}"))
        })?;
        cfg.version = CONFIG_VERSION;
        Ok(cfg)
    }

    /// Write atomically (temp file + rename) so a crash never leaves a truncated config.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| UfcError::internal("config path has no parent"))?;
        std::fs::create_dir_all(dir).map_err(|e| UfcError::io_at(dir, e))?;
        let text = toml::to_string_pretty(self).map_err(|e| UfcError::internal(e.to_string()))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| UfcError::io_at(dir, e))?;
        std::io::Write::write_all(&mut tmp, text.as_bytes())
            .map_err(|e| UfcError::io_at(path, e))?;
        tmp.as_file()
            .sync_all()
            .map_err(|e| UfcError::io_at(path, e))?;
        tmp.persist(path)
            .map_err(|e| UfcError::io_at(path, e.error))?;
        Ok(())
    }
}

/// Upgrade older config layouts. Version 0 (pre-release drafts) used
/// `[routes] disabled = [...]`; it is carried over verbatim so nothing that was
/// disabled is ever re-enabled.
fn migrate(mut raw: toml::Table) -> Result<toml::Table> {
    let version = raw.get("version").and_then(|v| v.as_integer()).unwrap_or(0);
    if version == 0 {
        if let Some(toml::Value::Table(routes)) = raw.remove("routes")
            && let Some(toml::Value::Array(list)) = routes.get("disabled")
        {
            let mut set: Vec<toml::Value> = match raw.remove("disabled_routes") {
                Some(toml::Value::Array(a)) => a,
                _ => vec![],
            };
            set.extend(list.iter().cloned());
            raw.insert("disabled_routes".into(), toml::Value::Array(set));
        }
        raw.insert("version".into(), toml::Value::Integer(1));
    }
    Ok(raw)
}

pub fn project_dirs() -> Result<directories::ProjectDirs> {
    directories::ProjectDirs::from("io.github", "WinyJef-f", "UltimateFileConverter")
        .ok_or_else(|| UfcError::internal("could not determine the user's home directory"))
}

pub fn data_dir() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("UFC_DATA_DIR") {
        return Ok(PathBuf::from(p));
    }
    Ok(project_dirs()?.data_dir().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let c = Config::default();
        assert!(!c.experimental_enabled);
        assert!(!c.update_check_enabled);
        assert_eq!(c.collision, Collision::Rename);
    }

    #[test]
    fn roundtrip_and_unknown_routes_preserved() {
        let mut c = Config::default();
        c.set_route_enabled("png-to-jpeg", false);
        c.set_route_enabled("future-route-from-newer-build", false);
        let s = toml::to_string_pretty(&c).unwrap();
        let back = Config::parse(&s).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn v0_migration_keeps_disabled_routes() {
        let v0 = "experimental_enabled = true\n[routes]\ndisabled = [\"wav-to-flac\"]\n";
        let c = Config::parse(v0).unwrap();
        assert!(c.disabled_routes.contains("wav-to-flac"));
        assert!(c.experimental_enabled);
        assert_eq!(c.version, CONFIG_VERSION);
    }

    #[test]
    fn newer_version_is_refused() {
        assert!(Config::parse("version = 99\n").is_err());
    }
}
