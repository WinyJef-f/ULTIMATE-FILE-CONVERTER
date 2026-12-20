//! Route registry: every directed conversion the engine can perform, with its
//! engine, semantics, options schema, fixtures and validation method. The GUI,
//! the CLI help and the generated support matrix all read this one table.

use crate::convert::ConvertFn;
use crate::engines::EngineKind;
use crate::format::{self, Category, Format};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteClass {
    Standard,
    Experimental,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fidelity {
    /// The content is preserved exactly (pixels, samples, data model, bytes).
    Lossless,
    /// A lossy codec or format conversion (quality setting applies).
    Lossy,
    /// Only part of the content is carried over (e.g. the first page, text only, one frame).
    Partial,
    /// A representation of the input rather than a conversion of it (experimental).
    Representation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Validation {
    ImageDecode,
    AudioDecode,
    MediaProbe,
    PdfParse,
    ZipContainer,
    ArchiveList,
    TextUtf8,
    DataParse,
    FontParse,
    SubtitleParse,
    /// Decoded back and compared byte-for-byte with the source.
    RoundTrip,
    /// Content detection must identify the output as the target format.
    Signature,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OptionKind {
    Int { min: i64, max: i64 },
    Float { min: f64, max: f64 },
    Bool,
    Choice { values: Vec<&'static str> },
}

#[derive(Debug, Clone, Serialize)]
pub struct OptionSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    #[serde(flatten)]
    pub kind: OptionKind,
    pub default: String,
    /// Shown only in advanced mode.
    pub advanced: bool,
}

impl OptionSpec {
    pub fn int(
        key: &'static str,
        label: &'static str,
        min: i64,
        max: i64,
        default: i64,
        help: &'static str,
    ) -> Self {
        Self {
            key,
            label,
            help,
            kind: OptionKind::Int { min, max },
            default: default.to_string(),
            advanced: false,
        }
    }
    pub fn float(
        key: &'static str,
        label: &'static str,
        min: f64,
        max: f64,
        default: f64,
        help: &'static str,
    ) -> Self {
        Self {
            key,
            label,
            help,
            kind: OptionKind::Float { min, max },
            default: default.to_string(),
            advanced: false,
        }
    }
    pub fn boolean(
        key: &'static str,
        label: &'static str,
        default: bool,
        help: &'static str,
    ) -> Self {
        Self {
            key,
            label,
            help,
            kind: OptionKind::Bool,
            default: default.to_string(),
            advanced: false,
        }
    }
    pub fn choice(
        key: &'static str,
        label: &'static str,
        values: &[&'static str],
        default: &'static str,
        help: &'static str,
    ) -> Self {
        Self {
            key,
            label,
            help,
            kind: OptionKind::Choice {
                values: values.to_vec(),
            },
            default: default.into(),
            advanced: false,
        }
    }
    pub fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    /// Validate and normalise a user-supplied value.
    pub fn check(&self, raw: &str) -> Result<String, String> {
        let raw = raw.trim();
        match &self.kind {
            OptionKind::Int { min, max } => {
                let v: i64 = raw
                    .parse()
                    .map_err(|_| format!("{} must be an integer", self.key))?;
                if v < *min || v > *max {
                    return Err(format!("{} must be between {min} and {max}", self.key));
                }
                Ok(v.to_string())
            }
            OptionKind::Float { min, max } => {
                let v: f64 = raw
                    .parse()
                    .map_err(|_| format!("{} must be a number", self.key))?;
                if !v.is_finite() || v < *min || v > *max {
                    return Err(format!("{} must be between {min} and {max}", self.key));
                }
                Ok(v.to_string())
            }
            OptionKind::Bool => match raw.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Ok("true".into()),
                "false" | "0" | "no" | "off" => Ok("false".into()),
                _ => Err(format!("{} must be true or false", self.key)),
            },
            OptionKind::Choice { values } => {
                let lower = raw.to_ascii_lowercase();
                values
                    .iter()
                    .find(|v| **v == lower)
                    .map(|v| v.to_string())
                    .ok_or_else(|| format!("{} must be one of: {}", self.key, values.join(", ")))
            }
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Route {
    /// Stable identifier, e.g. `png-to-webp` or `exp-txt-to-png`.
    pub id: String,
    pub from: &'static str,
    pub to: &'static str,
    pub engine: EngineKind,
    pub class: RouteClass,
    pub fidelity: Fidelity,
    pub reversible: bool,
    /// What the conversion actually does, in user-facing language.
    pub description: String,
    pub options: Vec<OptionSpec>,
    pub validation: Validation,
    /// Fixture IDs (see `fixtures`) exercised by the route test-suite.
    pub fixtures: Vec<&'static str>,
    /// Relative cost estimate for planning (1 = trivial).
    pub cost: u32,
    #[serde(skip)]
    pub convert: ConvertFn,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Route").field("id", &self.id).finish()
    }
}

impl Route {
    pub fn from_format(&self) -> &'static Format {
        format::by_id(self.from).expect("registry uses known formats")
    }
    pub fn to_format(&self) -> &'static Format {
        format::by_id(self.to).expect("registry uses known formats")
    }
    pub fn category(&self) -> Category {
        self.from_format().category
    }
    pub fn option(&self, key: &str) -> Option<&OptionSpec> {
        self.options.iter().find(|o| o.key == key)
    }
    /// Validate user options against the schema and fill defaults.
    pub fn resolve_options(
        &self,
        given: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        for k in given.keys() {
            if self.option(k).is_none() {
                let known: Vec<_> = self.options.iter().map(|o| o.key).collect();
                return Err(if known.is_empty() {
                    format!("route {} takes no options (got '{k}')", self.id)
                } else {
                    format!(
                        "unknown option '{k}' for route {} (known: {})",
                        self.id,
                        known.join(", ")
                    )
                });
            }
        }
        let mut out = BTreeMap::new();
        for o in &self.options {
            let v = match given.get(o.key) {
                Some(raw) => o.check(raw)?,
                None => o.default.clone(),
            };
            out.insert(o.key.to_string(), v);
        }
        Ok(out)
    }
}

/// Builder used by engine modules to declare their routes.
pub struct RouteBuilder {
    route: Route,
}

impl RouteBuilder {
    pub fn new(
        from: &'static str,
        to: &'static str,
        engine: EngineKind,
        convert: ConvertFn,
    ) -> Self {
        assert!(format::by_id(from).is_some(), "unknown format {from}");
        assert!(format::by_id(to).is_some(), "unknown format {to}");
        Self {
            route: Route {
                id: format!("{from}-to-{to}"),
                from,
                to,
                engine,
                class: RouteClass::Standard,
                fidelity: Fidelity::Lossless,
                reversible: false,
                description: String::new(),
                options: Vec::new(),
                validation: Validation::TextUtf8,
                fixtures: Vec::new(),
                cost: 10,
                convert,
            },
        }
    }
    pub fn experimental(mut self, slug: &str) -> Self {
        self.route.class = RouteClass::Experimental;
        self.route.id = format!("exp-{slug}");
        self
    }
    pub fn fidelity(mut self, f: Fidelity) -> Self {
        self.route.fidelity = f;
        self
    }
    pub fn reversible(mut self) -> Self {
        self.route.reversible = true;
        self
    }
    pub fn describe(mut self, d: impl Into<String>) -> Self {
        self.route.description = d.into();
        self
    }
    pub fn options(mut self, o: Vec<OptionSpec>) -> Self {
        self.route.options = o;
        self
    }
    pub fn validate(mut self, v: Validation) -> Self {
        self.route.validation = v;
        self
    }
    pub fn fixture(mut self, f: &'static str) -> Self {
        self.route.fixtures.push(f);
        self
    }
    pub fn cost(mut self, c: u32) -> Self {
        self.route.cost = c;
        self
    }
    pub fn build(self) -> Route {
        assert!(
            !self.route.description.is_empty(),
            "route {} needs a description",
            self.route.id
        );
        self.route
    }
}

/// The complete registry.
pub struct Registry {
    routes: Vec<Route>,
}

impl Registry {
    pub fn new() -> Self {
        let mut routes = Vec::new();
        crate::convert::register_all(&mut routes);
        // Fail fast on duplicate IDs: route IDs are a stable public contract.
        let mut seen = std::collections::HashSet::new();
        for r in &routes {
            assert!(seen.insert(r.id.clone()), "duplicate route id {}", r.id);
            assert!(
                r.from != r.to || r.class == RouteClass::Experimental,
                "identity route {}",
                r.id
            );
        }
        routes.sort_by(|a, b| a.id.cmp(&b.id));
        Self { routes }
    }
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }
    /// Test hook: replace one route's converter.
    #[cfg(test)]
    pub(crate) fn replace_convert(&mut self, id: &str, f: crate::convert::ConvertFn) {
        let r = self.routes.iter_mut().find(|r| r.id == id).expect("route");
        r.convert = f;
    }
    pub fn get(&self, id: &str) -> Option<&Route> {
        self.routes.iter().find(|r| r.id == id)
    }
    pub fn from_format<'a>(&'a self, from: &'a str) -> impl Iterator<Item = &'a Route> + 'a {
        self.routes.iter().filter(move |r| r.from == from)
    }
    pub fn readable(&self, id: &str) -> bool {
        self.routes.iter().any(|r| r.from == id && r.from != "bin")
    }
    pub fn writable(&self, id: &str) -> bool {
        self.routes.iter().any(|r| r.to == id)
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}
