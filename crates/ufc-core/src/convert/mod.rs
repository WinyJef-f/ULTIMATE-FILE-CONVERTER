//! Converter implementations. Each submodule registers its routes and
//! provides the functions that perform them.

pub mod archive;
pub mod audio;
pub mod data;
pub mod docs;
pub mod experimental;
pub mod ffmpeg;
pub mod font;
pub mod image;
pub mod office;
pub mod pdf;
pub mod subtitle;
pub mod text;

use crate::config::Limits;
use crate::engines::Engines;
use crate::error::{Result, UfcError};
use crate::jobs::CancelToken;
use crate::route::Route;
use std::collections::BTreeMap;
use std::path::Path;

pub type ConvertFn = fn(&Ctx) -> Result<()>;

/// Everything a converter may use. Converters write only to `output`, may
/// create scratch files only inside `work_dir`, and must poll `check_cancel`.
pub struct Ctx<'a> {
    pub input: &'a Path,
    pub output: &'a Path,
    pub route: &'a Route,
    pub options: &'a BTreeMap<String, String>,
    pub cancel: &'a CancelToken,
    pub limits: &'a Limits,
    pub engines: &'a Engines,
    pub work_dir: &'a Path,
    pub progress: &'a (dyn Fn(Option<f32>) + Sync),
    /// Non-fatal notes shown with the result (e.g. skipped archive entries).
    pub warnings: &'a std::sync::Mutex<Vec<String>>,
}

impl Ctx<'_> {
    pub fn opt(&self, key: &str) -> &str {
        self.options
            .get(key)
            .map(String::as_str)
            .unwrap_or_else(|| {
                self.route
                    .option(key)
                    .map(|o| o.default.as_str())
                    .unwrap_or("")
            })
    }
    pub fn opt_i64(&self, key: &str) -> i64 {
        self.opt(key).parse().unwrap_or(0)
    }
    pub fn opt_f64(&self, key: &str) -> f64 {
        self.opt(key).parse().unwrap_or(0.0)
    }
    pub fn opt_bool(&self, key: &str) -> bool {
        self.opt(key) == "true"
    }
    pub fn warn(&self, msg: impl Into<String>) {
        if let Ok(mut w) = self.warnings.lock()
            && w.len() < 100
        {
            w.push(msg.into());
        }
    }
    pub fn check_cancel(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(UfcError::cancelled())
        } else {
            Ok(())
        }
    }
    /// Read a whole input file, refusing inputs above the in-memory limit.
    pub fn read_input(&self) -> Result<Vec<u8>> {
        let len = std::fs::metadata(self.input)
            .map_err(|e| UfcError::io_at(self.input, e))?
            .len();
        if len > self.limits.max_in_memory_input_bytes {
            return Err(UfcError::resource(format!(
                "input is {} MiB; this route loads the whole file and the limit is {} MiB (Settings → Limits)",
                len >> 20,
                self.limits.max_in_memory_input_bytes >> 20
            )));
        }
        std::fs::read(self.input).map_err(|e| UfcError::io_at(self.input, e))
    }
    pub fn read_input_text(&self) -> Result<String> {
        let bytes = self.read_input()?;
        let bytes = bytes
            .strip_prefix(b"\xEF\xBB\xBF")
            .map(<[u8]>::to_vec)
            .unwrap_or(bytes);
        String::from_utf8(bytes).map_err(|_| UfcError::invalid("input is not valid UTF-8 text"))
    }
    pub fn write_output(&self, bytes: &[u8]) -> Result<()> {
        std::fs::write(self.output, bytes).map_err(|e| UfcError::io_at(self.output, e))
    }
}

pub fn register_all(routes: &mut Vec<Route>) {
    image::register(routes);
    pdf::register(routes);
    audio::register(routes);
    ffmpeg::register(routes);
    data::register(routes);
    text::register(routes);
    docs::register(routes);
    office::register(routes);
    archive::register(routes);
    font::register(routes);
    subtitle::register(routes);
    experimental::register(routes);
}
