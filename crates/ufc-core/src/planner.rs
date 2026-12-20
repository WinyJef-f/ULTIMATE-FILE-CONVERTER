//! Route planning. Verified direct routes are preferred. Bounded multi-hop
//! chains are allowed only through explicit pivot formats with compatible
//! semantics. Experimental routes are never chosen unless requested.

use crate::config::{Config, RouteState};
use crate::engines::Engines;
use crate::error::{ErrorKind, Result, UfcError};
use crate::format::{self, Category};
use crate::route::{Fidelity, Registry, Route, RouteClass};
use serde::Serialize;

/// Chain ranking key: (experimental steps, generic byte steps, worst fidelity, hops, cost).
type Score = (u32, u32, u32, usize, u32);

pub const MAX_HOPS: usize = 3;
/// Intermediate formats a chain may pass through. Each is a lossless,
/// universally readable representation of its family.
/// Intermediate formats a chain may pass through. `odt` lets Pandoc-readable
/// documents (Markdown, HTML, reST, …) reach LibreOffice's PDF/DOC/RTF export
/// with their formatting, instead of only through plain text.
const PIVOTS: &[&str] = &["wav", "png", "txt", "odt"];

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub route_ids: Vec<String>,
    pub experimental: bool,
    pub fidelity: Fidelity,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    Disabled,
    ExperimentalOff,
    NotRequested,
    DependencyUnavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetOption {
    pub format: &'static str,
    pub name: &'static str,
    pub category: Category,
    pub route_ids: Vec<String>,
    pub experimental: bool,
    pub fidelity: Fidelity,
    /// `None` means usable now (given the experimental request).
    pub blocked: Option<Blocked>,
    pub description: String,
}

pub struct Planner<'a> {
    pub registry: &'a Registry,
    pub config: &'a Config,
    pub engines: &'a Engines,
}

fn fidelity_rank(f: Fidelity) -> u32 {
    match f {
        Fidelity::Lossless => 0,
        Fidelity::Lossy => 1,
        Fidelity::Partial => 2,
        Fidelity::Representation => 3,
    }
}

fn combine(a: Fidelity, b: Fidelity) -> Fidelity {
    if fidelity_rank(a) >= fidelity_rank(b) {
        a
    } else {
        b
    }
}

impl<'a> Planner<'a> {
    fn blocked(&self, r: &Route, experimental: bool) -> Option<Blocked> {
        match self.config.route_state(r) {
            RouteState::Disabled => return Some(Blocked::Disabled),
            RouteState::ExperimentalOff => return Some(Blocked::ExperimentalOff),
            RouteState::Enabled => {}
        }
        if r.class == RouteClass::Experimental && !experimental {
            return Some(Blocked::NotRequested);
        }
        if !self.engines.available(r.engine) {
            return Some(Blocked::DependencyUnavailable);
        }
        None
    }

    /// Outgoing routes from `from`. Generic byte routes (`bin` → …) are only
    /// planned for unrecognised input; for a recognised format they must be
    /// chosen explicitly by route ID, so disabling e.g. exp-txt-to-png never
    /// silently turns into packing the text's bytes into pixels.
    fn edges(&self, from: &str, _first_hop: bool) -> Vec<&'a Route> {
        let reg: &'a Registry = self.registry;
        reg.routes().iter().filter(|r| r.from == from).collect()
    }

    /// Enumerate simple chains up to MAX_HOPS from `from`, ignoring policy.
    fn chains(&self, from: &str) -> Vec<Vec<&'a Route>> {
        let mut out = Vec::new();
        let mut stack: Vec<(String, Vec<&Route>)> = vec![(from.to_string(), vec![])];
        while let Some((node, path)) = stack.pop() {
            for r in self.edges(&node, path.is_empty()) {
                if r.to == from || path.iter().any(|p| p.from == r.to || p.to == r.to) {
                    continue; // no cycles
                }
                let mut p = path.clone();
                p.push(r);
                if !chain_semantics_ok(&p) {
                    continue;
                }
                if p.len() < MAX_HOPS && PIVOTS.contains(&r.to) {
                    stack.push((r.to.to_string(), p.clone()));
                }
                out.push(p);
            }
        }
        out
    }

    fn score(chain: &[&Route], from: &str) -> Score {
        let exp = chain
            .iter()
            .filter(|r| r.class == RouteClass::Experimental)
            .count() as u32;
        // Generic byte routes applied to a recognised format rank after every
        // format-specific chain: a PNG converted "to WAV" should be sonified,
        // not packed as raw bytes, unless the byte route is chosen explicitly.
        let generic = chain
            .iter()
            .filter(|r| r.from == "bin" && from != "bin")
            .count() as u32;
        let fid = chain
            .iter()
            .map(|r| fidelity_rank(r.fidelity))
            .max()
            .unwrap_or(0);
        let cost = chain.iter().map(|r| r.cost).sum();
        (exp, generic, fid, chain.len(), cost)
    }

    fn chain_block(&self, chain: &[&Route], experimental: bool) -> Option<Blocked> {
        // Report the most actionable blocker in the chain.
        let mut worst: Option<Blocked> = None;
        for r in chain {
            if let Some(b) = self.blocked(r, experimental) {
                let rank = |b: Blocked| match b {
                    Blocked::Disabled => 4,
                    Blocked::ExperimentalOff => 3,
                    Blocked::NotRequested => 2,
                    Blocked::DependencyUnavailable => 1,
                };
                if worst.is_none_or(|w| rank(b) > rank(w)) {
                    worst = Some(b);
                }
            }
        }
        worst
    }

    /// All targets reachable from `from`, best chain per target.
    pub fn targets(&self, from: &str, experimental: bool) -> Vec<TargetOption> {
        let mut best: std::collections::BTreeMap<
            &'static str,
            (Option<Blocked>, Score, Vec<&Route>),
        > = Default::default();
        for chain in self.chains(from) {
            let to = chain.last().unwrap().to;
            if to == from {
                continue;
            }
            let blocked = self.chain_block(&chain, experimental);
            let score = Self::score(&chain, from);
            let better = match best.get(to) {
                None => true,
                Some((b, s, _)) => {
                    (blocked.is_none() && b.is_some())
                        || (blocked.is_some() == b.is_some() && score < *s)
                }
            };
            if better {
                best.insert(to, (blocked, score, chain));
            }
        }
        best.into_iter()
            .map(|(to, (blocked, _, chain))| {
                let f = format::by_id(to).unwrap();
                TargetOption {
                    format: f.id,
                    name: f.name,
                    category: f.category,
                    route_ids: chain.iter().map(|r| r.id.clone()).collect(),
                    experimental: chain.iter().any(|r| r.class == RouteClass::Experimental),
                    fidelity: chain
                        .iter()
                        .fold(Fidelity::Lossless, |a, r| combine(a, r.fidelity)),
                    blocked,
                    description: describe(&chain),
                }
            })
            .collect()
    }

    /// Plan a conversion. `route_id` forces a specific single route.
    pub fn plan(
        &self,
        from: &str,
        to: &str,
        experimental: bool,
        route_id: Option<&str>,
    ) -> Result<Plan> {
        if experimental && !self.config.experimental_enabled {
            return Err(UfcError::disabled(
                "experimental routes are turned off; enable the experimental master switch in Settings (or `ufc config experimental on`) first",
            ));
        }
        let target = format::by_id(to)
            .ok_or_else(|| UfcError::unsupported(format!("unknown target format '{to}'")))?;
        if let Some(id) = route_id {
            let r = self
                .registry
                .get(id)
                .ok_or_else(|| UfcError::unsupported(format!("unknown route '{id}'")))?;
            if r.to != target.id || !(r.from == from || r.from == "bin") {
                return Err(UfcError::invalid(format!(
                    "route {id} converts {} to {}, not {from} to {to}",
                    r.from, r.to
                )));
            }
            let experimental = experimental || r.class == RouteClass::Experimental;
            if let Some(b) = self.blocked(r, experimental) {
                return Err(blocked_error(b, &[r]));
            }
            return Ok(make_plan(&[r]));
        }
        let mut candidates: Vec<Vec<&Route>> = self
            .chains(from)
            .into_iter()
            .filter(|c| c.last().unwrap().to == target.id)
            .collect();
        if candidates.is_empty() {
            return Err(UfcError::unsupported(format!(
                "no conversion from {} to {} is available",
                format::by_id(from).map(|f| f.name).unwrap_or(from),
                target.name
            )));
        }
        candidates.sort_by_key(|c| Self::score(c, from));
        if let Some(ok) = candidates
            .iter()
            .find(|c| self.chain_block(c, experimental).is_none())
        {
            return Ok(make_plan(ok));
        }
        let first = &candidates[0];
        Err(blocked_error(
            self.chain_block(first, experimental).unwrap(),
            first,
        ))
    }
}

fn blocked_error(b: Blocked, chain: &[&Route]) -> UfcError {
    let ids: Vec<&str> = chain.iter().map(|r| r.id.as_str()).collect();
    let ids = ids.join(" → ");
    match b {
        Blocked::Disabled => UfcError::disabled(format!("route {ids} is disabled in settings")),
        Blocked::ExperimentalOff => UfcError::disabled(format!(
            "{ids} is an experimental route and the experimental master switch is off"
        )),
        Blocked::NotRequested => UfcError::new(
            ErrorKind::Disabled,
            format!("{ids} is experimental; request it explicitly (CLI: --experimental)"),
        ),
        Blocked::DependencyUnavailable => {
            let engines: Vec<&str> = chain.iter().map(|r| r.engine.label()).collect();
            UfcError::dependency(format!(
                "{ids} needs {} which is not available",
                engines.join(", ")
            ))
        }
    }
}

fn chain_semantics_ok(chain: &[&Route]) -> bool {
    if chain.len() <= 1 {
        return true;
    }
    // At most one step may discard content, and representations only start or end a chain.
    let partial = chain
        .iter()
        .filter(|r| r.fidelity == Fidelity::Partial)
        .count();
    let reps = chain
        .iter()
        .filter(|r| r.fidelity == Fidelity::Representation)
        .count();
    partial + reps <= 1 && chain.iter().skip(1).all(|r| r.from != "bin")
}

fn describe(chain: &[&Route]) -> String {
    chain
        .iter()
        .map(|r| r.description.as_str())
        .collect::<Vec<_>>()
        .join(" Then: ")
}

fn make_plan(chain: &[&Route]) -> Plan {
    Plan {
        route_ids: chain.iter().map(|r| r.id.clone()).collect(),
        experimental: chain.iter().any(|r| r.class == RouteClass::Experimental),
        fidelity: chain
            .iter()
            .fold(Fidelity::Lossless, |a, r| combine(a, r.fidelity)),
        description: describe(chain),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::EngineKind;

    fn plan_with(engines: &[EngineKind], from: &str, to: &str) -> Plan {
        let reg = Registry::new();
        let config = Config::default();
        let eng = Engines::fake(engines);
        let p = Planner {
            registry: &reg,
            config: &config,
            engines: &eng,
        };
        p.plan(from, to, false, None).unwrap()
    }

    #[test]
    fn markdown_to_pdf_keeps_formatting_when_libreoffice_is_present() {
        let p = plan_with(&[EngineKind::Pandoc, EngineKind::LibreOffice], "md", "pdf");
        assert_eq!(p.route_ids, ["md-to-odt", "odt-to-pdf"]);
        assert_eq!(p.fidelity, Fidelity::Lossy);
    }

    #[test]
    fn markdown_to_pdf_falls_back_to_text_without_libreoffice() {
        let p = plan_with(&[EngineKind::Pandoc], "md", "pdf");
        assert_eq!(p.route_ids, ["md-to-txt", "txt-to-pdf"]);
        assert_eq!(p.fidelity, Fidelity::Partial);
    }

    #[test]
    fn direct_routes_win_over_chains() {
        let all = [
            EngineKind::Ffmpeg,
            EngineKind::Pandoc,
            EngineKind::LibreOffice,
        ];
        assert_eq!(plan_with(&all, "docx", "pdf").route_ids, ["docx-to-pdf"]);
        assert_eq!(plan_with(&all, "png", "jpeg").route_ids, ["png-to-jpeg"]);
    }
}
