//! Structured data routes. Tree formats (JSON, YAML, TOML, XML) convert through
//! a JSON data model; tabular formats (CSV, TSV, JSON Lines) map rows to objects.
//!
//! XML mapping convention (documented in docs/FORMATS.md): an element becomes
//! an object; attributes are keys prefixed with `@`; text content is `#text`
//! (or the plain value when an element has only text); repeated child
//! elements become arrays.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use serde_json::{Map, Value};

const TREE: &[&str] = &["json", "yaml", "toml", "xml"];
const TABULAR: &[&str] = &["csv", "tsv"];
const RECORDS: &[&str] = &["json", "jsonl", "yaml"];

pub fn register(routes: &mut Vec<Route>) {
    for &from in TREE {
        for &to in TREE {
            if from == to {
                continue;
            }
            let (fid, note) = match (from, to) {
                ("xml", _) => (
                    Fidelity::Partial,
                    " Comments, processing instructions and the order of mixed text are not kept; see the XML mapping convention in docs/FORMATS.md.",
                ),
                (_, "xml") => (
                    Fidelity::Lossless,
                    " Keys become element names (invalid characters replaced); `@key` becomes an attribute; arrays repeat the element.",
                ),
                (_, "toml") => (
                    Fidelity::Lossless,
                    " The document root must be an object, and null values cannot be stored in TOML (the conversion fails rather than dropping them).",
                ),
                ("toml", _) => (Fidelity::Lossless, " TOML dates and times become strings."),
                _ => (Fidelity::Lossless, ""),
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert_tree)
                    .describe(format!(
                        "Parses the {from} document and writes the same data as {to}.{note}"
                    ))
                    .fidelity(fid)
                    .options(output_opts(to))
                    .validate(Validation::DataParse)
                    .fixture(from)
                    .cost(3)
                    .build(),
            );
        }
    }
    for &from in TABULAR {
        for &to in RECORDS {
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert_table_to_records)
                    .describe(format!("Reads the {from} table (first row = column names) and writes one object per row as {to}. Values stay strings unless type inference is enabled."))
                    .fidelity(Fidelity::Lossless)
                    .options({
                        let mut o = vec![
                            OptionSpec::boolean("header", "First row is a header", true, "Use the first row as column names"),
                            OptionSpec::boolean("infer_types", "Infer numbers and booleans", false, "Convert numeric and true/false cells").advanced(),
                        ];
                        o.extend(output_opts(to));
                        o
                    })
                    .validate(Validation::DataParse)
                    .fixture(from)
                    .cost(3)
                    .build(),
            );
            routes.push(
                RouteBuilder::new(to, from, EngineKind::Builtin, convert_records_to_table)
                    .describe(format!("Writes an array of objects from {to} as a {from} table. Columns are the union of keys in first-seen order; nested values are written as JSON text."))
                    .fidelity(Fidelity::Lossless)
                    .validate(Validation::DataParse)
                    .fixture(to)
                    .cost(3)
                    .build(),
            );
        }
    }
    routes.push(
        RouteBuilder::new("csv", "tsv", EngineKind::Builtin, convert_delimited)
            .describe("Rewrites comma-separated values as tab-separated values. Cell contents are unchanged.")
            .validate(Validation::DataParse)
            .fixture("csv")
            .cost(2)
            .build(),
    );
    routes.push(
        RouteBuilder::new("tsv", "csv", EngineKind::Builtin, convert_delimited)
            .describe("Rewrites tab-separated values as comma-separated values (RFC 4180 quoting). Cell contents are unchanged.")
            .validate(Validation::DataParse)
            .fixture("tsv")
            .cost(2)
            .build(),
    );
    routes.push(
        RouteBuilder::new("json", "jsonl", EngineKind::Builtin, convert_tree)
            .describe("Writes each element of a top-level JSON array as one line of JSON Lines (a non-array becomes a single line).")
            .validate(Validation::DataParse)
            .fixture("json")
            .cost(2)
            .build(),
    );
    routes.push(
        RouteBuilder::new("jsonl", "json", EngineKind::Builtin, convert_tree)
            .describe("Collects every JSON Lines record into one JSON array.")
            .options(output_opts("json"))
            .validate(Validation::DataParse)
            .fixture("jsonl")
            .cost(2)
            .build(),
    );
}

fn output_opts(to: &str) -> Vec<OptionSpec> {
    match to {
        "json" => vec![OptionSpec::boolean(
            "pretty",
            "Pretty-print",
            true,
            "Indent the JSON output",
        )],
        _ => vec![],
    }
}

pub fn parse_tree(fmt: &str, text: &str) -> Result<Value> {
    let bad = |e: String| UfcError::invalid(format!("invalid {fmt}: {e}"));
    match fmt {
        "json" => serde_json::from_str(text).map_err(|e| bad(e.to_string())),
        "jsonl" => {
            let mut arr = Vec::new();
            for (i, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                arr.push(
                    serde_json::from_str(line).map_err(|e| bad(format!("line {}: {e}", i + 1)))?,
                );
            }
            Ok(Value::Array(arr))
        }
        "yaml" => {
            let v: serde_yaml_ng::Value =
                serde_yaml_ng::from_str(text).map_err(|e| bad(e.to_string()))?;
            yaml_to_json(v)
        }
        "toml" => {
            let t: toml::Table = text
                .parse()
                .map_err(|e: toml::de::Error| bad(e.to_string()))?;
            Ok(toml_to_json(toml::Value::Table(t)))
        }
        "xml" => xml_to_json(text),
        _ => Err(UfcError::unsupported(format!("{fmt} is not a tree format"))),
    }
}

fn yaml_to_json(v: serde_yaml_ng::Value) -> Result<Value> {
    use serde_yaml_ng::Value as Y;
    Ok(match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::from(i)
            } else if let Some(u) = n.as_u64() {
                Value::from(u)
            } else {
                let f = n.as_f64().unwrap_or(f64::NAN);
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .ok_or_else(|| {
                        UfcError::invalid("YAML contains NaN or infinity, which JSON cannot store")
                    })?
            }
        }
        Y::String(s) => Value::String(s),
        Y::Sequence(s) => Value::Array(s.into_iter().map(yaml_to_json).collect::<Result<_>>()?),
        Y::Mapping(m) => {
            let mut o = Map::new();
            for (k, v) in m {
                let key = match k {
                    Y::String(s) => s,
                    Y::Number(n) => n.to_string(),
                    Y::Bool(b) => b.to_string(),
                    Y::Null => "null".into(),
                    _ => return Err(UfcError::invalid("YAML mapping keys must be scalars")),
                };
                o.insert(key, yaml_to_json(v)?);
            }
            Value::Object(o)
        }
        Y::Tagged(t) => yaml_to_json(t.value)?,
    })
}

fn toml_to_json(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s),
        toml::Value::Integer(i) => Value::from(i),
        toml::Value::Float(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.into_iter().map(toml_to_json).collect()),
        toml::Value::Table(t) => {
            Value::Object(t.into_iter().map(|(k, v)| (k, toml_to_json(v))).collect())
        }
    }
}

fn json_to_toml(v: &Value, path: &str) -> Result<toml::Value> {
    Ok(match v {
        Value::Null => {
            return Err(UfcError::invalid(format!(
                "TOML cannot store null (at {})",
                if path.is_empty() { "root" } else { path }
            )));
        }
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else {
                toml::Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => toml::Value::String(s.clone()),
        Value::Array(a) => toml::Value::Array(
            a.iter()
                .enumerate()
                .map(|(i, x)| json_to_toml(x, &format!("{path}[{i}]")))
                .collect::<Result<_>>()?,
        ),
        Value::Object(o) => {
            let mut t = toml::Table::new();
            for (k, x) in o {
                t.insert(k.clone(), json_to_toml(x, &format!("{path}.{k}"))?);
            }
            toml::Value::Table(t)
        }
    })
}

pub fn write_tree(fmt: &str, v: &Value, pretty: bool) -> Result<String> {
    match fmt {
        "json" => {
            let mut s = if pretty {
                serde_json::to_string_pretty(v)
            } else {
                serde_json::to_string(v)
            }
            .map_err(|e| UfcError::internal(e.to_string()))?;
            s.push('\n');
            Ok(s)
        }
        "jsonl" => {
            let mut s = String::new();
            let items: Vec<&Value> = match v {
                Value::Array(a) => a.iter().collect(),
                other => vec![other],
            };
            for it in items {
                s.push_str(
                    &serde_json::to_string(it).map_err(|e| UfcError::internal(e.to_string()))?,
                );
                s.push('\n');
            }
            Ok(s)
        }
        "yaml" => serde_yaml_ng::to_string(v).map_err(|e| UfcError::internal(e.to_string())),
        "toml" => {
            let Value::Object(_) = v else {
                return Err(UfcError::invalid(
                    "TOML documents must have an object (table) at the root; this data's root is not an object",
                ));
            };
            let t = json_to_toml(v, "")?;
            toml::to_string_pretty(&t)
                .map_err(|e| UfcError::invalid(format!("cannot express as TOML: {e}")))
        }
        "xml" => json_to_xml(v),
        _ => Err(UfcError::unsupported(format!("cannot write {fmt}"))),
    }
}

fn convert_tree(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let v = parse_tree(ctx.route.from, &text)?;
    ctx.check_cancel()?;
    let pretty = ctx.route.option("pretty").is_none() || ctx.opt_bool("pretty");
    let out = write_tree(ctx.route.to, &v, pretty)?;
    ctx.write_output(out.as_bytes())
}

fn delimiter(fmt: &str) -> u8 {
    if fmt == "tsv" { b'\t' } else { b',' }
}

fn convert_delimited(ctx: &Ctx) -> Result<()> {
    let f = std::fs::File::open(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter(ctx.route.from))
        .has_headers(false)
        .flexible(true)
        .from_reader(f);
    let out = std::fs::File::create(ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
    let mut w = csv::WriterBuilder::new()
        .delimiter(delimiter(ctx.route.to))
        .flexible(true)
        .from_writer(out);
    for (i, rec) in rdr.byte_records().enumerate() {
        if i % 4096 == 0 {
            ctx.check_cancel()?;
        }
        let rec = rec.map_err(|e| UfcError::invalid(format!("row {}: {e}", i + 1)))?;
        if ctx.route.to == "tsv" && rec.iter().any(|c| c.contains(&b'\t') || c.contains(&b'\n')) {
            return Err(UfcError::invalid(format!(
                "row {} contains a tab or line break inside a cell, which TSV cannot represent",
                i + 1
            )));
        }
        w.write_byte_record(&rec)
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    w.flush().map_err(|e| UfcError::io_at(ctx.output, e))?;
    Ok(())
}

fn infer(cell: &str) -> Value {
    if let Ok(i) = cell.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(f) = cell.parse::<f64>()
        && f.is_finite()
        && cell.chars().any(|c| c.is_ascii_digit())
    {
        return serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(cell.into()));
    }
    match cell {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "" => Value::Null,
        _ => Value::String(cell.into()),
    }
}

pub fn read_table(path: &std::path::Path, delim: u8) -> Result<Vec<Vec<String>>> {
    let f = std::fs::File::open(path).map_err(|e| UfcError::io_at(path, e))?;
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .flexible(true)
        .from_reader(f);
    let mut rows = Vec::new();
    for (i, rec) in rdr.records().enumerate() {
        let rec = rec.map_err(|e| UfcError::invalid(format!("row {}: {e}", i + 1)))?;
        rows.push(rec.iter().map(str::to_owned).collect());
    }
    Ok(rows)
}

fn convert_table_to_records(ctx: &Ctx) -> Result<()> {
    let meta = std::fs::metadata(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    if meta.len() > ctx.limits.max_in_memory_input_bytes {
        return Err(UfcError::resource(
            "table is larger than the in-memory limit",
        ));
    }
    let rows = read_table(ctx.input, delimiter(ctx.route.from))?;
    let header = ctx.opt_bool("header");
    let infer_types = ctx.opt_bool("infer_types");
    let mut it = rows.into_iter();
    let cols: Vec<String> = if header {
        let mut h = it.next().unwrap_or_default();
        // Disambiguate duplicate/empty column names so no data is overwritten.
        let mut seen = std::collections::HashMap::new();
        for (i, c) in h.iter_mut().enumerate() {
            if c.is_empty() {
                *c = format!("column{}", i + 1);
            }
            let n = seen.entry(c.clone()).or_insert(0);
            *n += 1;
            if *n > 1 {
                *c = format!("{c}_{n}");
            }
        }
        h
    } else {
        vec![]
    };
    let mut out = Vec::new();
    for row in it {
        let mut o = Map::new();
        for (i, cell) in row.into_iter().enumerate() {
            let key = cols
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("column{}", i + 1));
            o.insert(
                key,
                if infer_types {
                    infer(&cell)
                } else {
                    Value::String(cell)
                },
            );
        }
        out.push(Value::Object(o));
    }
    let pretty = ctx.route.option("pretty").is_none() || ctx.opt_bool("pretty");
    let text = write_tree(ctx.route.to, &Value::Array(out), pretty)?;
    ctx.write_output(text.as_bytes())
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn records_to_rows(v: &Value) -> Result<(Vec<String>, Vec<Vec<String>>)> {
    let items = match v {
        Value::Array(a) => a.as_slice(),
        Value::Object(_) => std::slice::from_ref(v),
        _ => return Err(UfcError::invalid("expected an array of objects (rows)")),
    };
    let mut cols: Vec<String> = Vec::new();
    for it in items {
        match it {
            Value::Object(o) => {
                for k in o.keys() {
                    if !cols.contains(k) {
                        cols.push(k.clone());
                    }
                }
            }
            Value::Array(_) => {}
            _ => return Err(UfcError::invalid("every row must be an object or an array")),
        }
    }
    let mut rows = Vec::new();
    for it in items {
        rows.push(match it {
            Value::Object(o) => cols
                .iter()
                .map(|c| o.get(c).map(cell_text).unwrap_or_default())
                .collect(),
            Value::Array(a) => a.iter().map(cell_text).collect(),
            _ => unreachable!(),
        });
    }
    Ok((cols, rows))
}

fn convert_records_to_table(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let v = parse_tree(ctx.route.from, &text)?;
    let (cols, rows) = records_to_rows(&v)?;
    let out = std::fs::File::create(ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
    let mut w = csv::WriterBuilder::new()
        .delimiter(delimiter(ctx.route.to))
        .flexible(true)
        .from_writer(out);
    if !cols.is_empty() {
        w.write_record(&cols)
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    for r in rows {
        w.write_record(&r)
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    w.flush().map_err(|e| UfcError::io_at(ctx.output, e))?;
    Ok(())
}

// ---------------------------------------------------------------- XML mapping

fn xml_to_json(text: &str) -> Result<Value> {
    // roxmltree never loads external entities; DTDs are rejected outright.
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 50_000_000,
            ..Default::default()
        },
    )
    .map_err(|e| UfcError::invalid(format!("invalid XML: {e}")))?;
    let root = doc.root_element();
    let mut m = Map::new();
    m.insert(qname(root), element_to_json(root, 0)?);
    Ok(Value::Object(m))
}

fn qname(n: roxmltree::Node) -> String {
    let tag = n.tag_name();
    match tag
        .namespace()
        .and_then(|ns| n.lookup_prefix(ns))
        .filter(|p| !p.is_empty())
    {
        Some(p) => format!("{p}:{}", tag.name()),
        None => tag.name().to_string(),
    }
}

fn element_to_json(n: roxmltree::Node, depth: usize) -> Result<Value> {
    if depth > 512 {
        return Err(UfcError::resource("XML nesting deeper than 512 levels"));
    }
    let mut obj = Map::new();
    for a in n.attributes() {
        let key = match a
            .namespace()
            .and_then(|ns| n.lookup_prefix(ns))
            .filter(|p| !p.is_empty())
        {
            Some(p) => format!("@{p}:{}", a.name()),
            None => format!("@{}", a.name()),
        };
        obj.insert(key, Value::String(a.value().to_string()));
    }
    let mut text = String::new();
    let mut stack: Vec<(String, Map<String, Value>, String)> =
        vec![(String::new(), obj, String::new())];
    for c in n.children() {
        if c.is_element() {
            let v = element_to_json(c, depth + 1)?;
            attach(&mut stack, &mut None, qname(c), v);
        } else if c.is_text() {
            text.push_str(c.text().unwrap_or("").trim());
        }
    }
    let (_, obj, _) = stack.pop().unwrap();
    Ok(if obj.is_empty() {
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text)
        }
    } else {
        let mut obj = obj;
        if !text.is_empty() {
            obj.insert("#text".into(), Value::String(text));
        }
        Value::Object(obj)
    })
}

fn attach(
    stack: &mut [(String, Map<String, Value>, String)],
    root: &mut Option<(String, Value)>,
    name: String,
    val: Value,
) {
    match stack.last_mut() {
        Some((_, parent, _)) => match parent.get_mut(&name) {
            Some(Value::Array(a)) if !name.starts_with('@') => a.push(val),
            Some(existing) => {
                let prev = existing.take();
                *existing = Value::Array(vec![prev, val]);
            }
            None => {
                parent.insert(name, val);
            }
        },
        None => *root = Some((name, val)),
    }
}

fn xml_name(k: &str) -> String {
    let mut s: String = k
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty()
        || !s
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
    {
        s.insert(0, '_');
    }
    s
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\t' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

fn json_to_xml(v: &Value) -> Result<String> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    match v {
        Value::Object(o) if o.len() == 1 && !o.keys().next().unwrap().starts_with('@') => {
            let (k, val) = o.iter().next().unwrap();
            write_el(&mut out, &xml_name(k), val, 0);
        }
        other => write_el(&mut out, "root", other, 0),
    }
    Ok(out)
}

fn write_el(out: &mut String, name: &str, v: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    match v {
        Value::Array(a) => {
            for x in a {
                write_el(out, name, x, depth);
            }
        }
        Value::Object(o) => {
            out.push_str(&format!("{pad}<{name}"));
            for (k, x) in o.iter().filter(|(k, _)| k.starts_with('@')) {
                out.push_str(&format!(
                    " {}=\"{}\"",
                    xml_name(&k[1..]),
                    esc(&cell_text(x))
                ));
            }
            let children: Vec<_> = o.iter().filter(|(k, _)| !k.starts_with('@')).collect();
            if children.is_empty() {
                out.push_str("/>\n");
                return;
            }
            if children.len() == 1 && children[0].0 == "#text" {
                out.push_str(&format!(">{}</{name}>\n", esc(&cell_text(children[0].1))));
                return;
            }
            out.push_str(">\n");
            for (k, x) in children {
                if k == "#text" {
                    out.push_str(&format!("{pad}  {}\n", esc(&cell_text(x))));
                } else {
                    write_el(out, &xml_name(k), x, depth + 1);
                }
            }
            out.push_str(&format!("{pad}</{name}>\n"));
        }
        Value::Null => out.push_str(&format!("{pad}<{name}/>\n")),
        other => out.push_str(&format!(
            "{pad}<{name}>{}</{name}>\n",
            esc(&cell_text(other))
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_roundtrip_structure() {
        let x = r#"<?xml version="1.0"?><lib a="1"><book id="x">One</book><book id="y">Two &amp; more</book><empty/></lib>"#;
        let v = xml_to_json(x).unwrap();
        assert_eq!(v["lib"]["@a"], "1");
        assert_eq!(v["lib"]["book"][1]["#text"], "Two & more");
        let back = json_to_xml(&v).unwrap();
        let v2 = xml_to_json(&back).unwrap();
        assert_eq!(v, v2);
    }

    #[test]
    fn toml_rejects_null_and_array_root() {
        assert!(write_tree("toml", &serde_json::json!([1, 2]), true).is_err());
        assert!(write_tree("toml", &serde_json::json!({"a": null}), true).is_err());
        assert!(write_tree("toml", &serde_json::json!({"a": 1, "b": {"c": "d"}}), true).is_ok());
    }

    #[test]
    fn yaml_json_equivalence() {
        let y = "a: 1\nb: [x, y]\nc: {d: true}\n";
        let v = parse_tree("yaml", y).unwrap();
        let j = write_tree("json", &v, false).unwrap();
        assert_eq!(parse_tree("json", &j).unwrap(), v);
    }

    #[test]
    fn records_union_columns() {
        let v = serde_json::json!([{"a": 1}, {"b": "x", "a": 2}]);
        let (cols, rows) = records_to_rows(&v).unwrap();
        assert_eq!(cols, vec!["a", "b"]);
        assert_eq!(rows[0], vec!["1", ""]);
    }
}
