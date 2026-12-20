//! Serializable views shared by the CLI and the desktop app, so both front
//! ends report the same formats, routes, availability and policy state.

use crate::config::{Config, RouteState};
use crate::engines::Engines;
use crate::format::{self, Category};
use crate::route::{Registry, RouteClass};
use serde_json::{Value, json};

pub fn formats(reg: &Registry, category: Option<&str>) -> Vec<Value> {
    format::FORMATS
        .iter()
        .filter(|f| f.category != Category::Opaque)
        .filter(|f| category.is_none_or(|c| f.category.as_str() == c))
        .map(|f| {
            json!({
                "id": f.id, "name": f.name, "category": f.category, "extensions": f.extensions,
                "mime": f.mime, "read": reg.readable(f.id), "write": reg.writable(f.id),
            })
        })
        .collect()
}

/// Routes filtered by source/target. With `experimental`, generic byte routes
/// (`bin` → …) are listed for any source, as they can be chosen explicitly.
pub fn routes(
    reg: &Registry,
    config: &Config,
    engines: &Engines,
    from: Option<&str>,
    to: Option<&str>,
    experimental: bool,
) -> Vec<Value> {
    let norm = |s: Option<&str>| {
        s.map(|s| {
            format::by_id(s)
                .map(|f| f.id.to_string())
                .unwrap_or_else(|| s.to_string())
        })
    };
    let (from, to) = (norm(from), norm(to));
    reg.routes()
        .iter()
        .filter(|r| {
            from.as_deref()
                .is_none_or(|f| r.from == f || (experimental && r.from == "bin"))
        })
        .filter(|r| to.as_deref().is_none_or(|t| r.to == t))
        .filter(|r| experimental || r.class == RouteClass::Standard)
        .map(|r| {
            json!({
                "id": r.id, "from": r.from, "to": r.to, "class": r.class, "engine": r.engine,
                "engine_label": r.engine.label(),
                "engine_available": engines.available(r.engine), "state": config.route_state(r),
                "fidelity": r.fidelity, "reversible": r.reversible, "description": r.description,
                "options": r.options, "validation": r.validation,
            })
        })
        .collect()
}

pub fn doctor(
    reg: &Registry,
    config: &Config,
    engines: &Engines,
    config_path: &std::path::Path,
) -> Value {
    let usable = reg
        .routes()
        .iter()
        .filter(|r| engines.available(r.engine) && config.route_state(r) == RouteState::Enabled)
        .count();
    json!({
        "version": crate::VERSION,
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "config_path": config_path,
        "data_dir": crate::config::data_dir().ok(),
        "experimental_enabled": config.experimental_enabled,
        "engines": engines.statuses(),
        "routes_total": reg.routes().len(),
        "routes_usable": usable,
        "routes_disabled": config.disabled_routes.len(),
        "network": "not used for conversion",
    })
}
