//! Ultimate File Converter core: format registry, detection, planning, jobs,
//! policy, persistence and the conversion engines. Shared by the desktop app,
//! the CLI and the shell-integration adapters.

pub mod assets;
pub mod config;
pub mod convert;
pub mod detect;
pub mod engines;
pub mod error;
pub mod format;
pub mod history;
pub mod jobs;
pub mod planner;
pub mod route;
pub mod tools;
pub mod validate;
pub mod view;

pub use config::Config;
pub use error::{ErrorKind, Result, UfcError};
pub use jobs::{CancelToken, Converter, JobEvent, JobResult, JobSpec, JobState};
pub use route::Registry;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
