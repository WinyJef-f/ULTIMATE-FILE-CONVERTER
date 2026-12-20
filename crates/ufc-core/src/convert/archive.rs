use crate::route::Route;
use crate::error::Result;
use std::path::Path;
pub fn register(_routes: &mut Vec<Route>) {}
pub fn validate_archive(_f: &str, _p: &Path, _l: &crate::config::Limits) -> Result<()> { Ok(()) }
