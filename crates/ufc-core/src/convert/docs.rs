//! Pandoc sidecar routes for structured documents. Pandoc always runs with
//! `--sandbox`: it cannot read other files or reach the network, so documents
//! cannot pull in external resources.

use super::Ctx;
use crate::engines::{EngineKind, process};
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, Route, RouteBuilder, Validation};
use std::ffi::OsString;

const READ: &[&str] = &["md", "html", "docx", "odt", "rtf", "epub", "latex", "rst"];
const WRITE: &[&str] = &[
    "md", "html", "docx", "odt", "rtf", "epub", "latex", "rst", "txt",
];

fn reader(f: &str) -> &'static str {
    match f {
        "md" => "markdown",
        "html" => "html",
        "docx" => "docx",
        "odt" => "odt",
        "rtf" => "rtf",
        "epub" => "epub",
        "latex" => "latex",
        "rst" => "rst",
        _ => "",
    }
}

fn writer(f: &str) -> &'static str {
    match f {
        "md" => "markdown",
        "html" => "html5",
        "docx" => "docx",
        "odt" => "odt",
        "rtf" => "rtf",
        "epub" => "epub3",
        "latex" => "latex",
        "rst" => "rst",
        "txt" => "plain",
        _ => "",
    }
}

fn is_builtin_pair(from: &str, to: &str) -> bool {
    matches!((from, to), ("md", "html") | ("md", "txt") | ("html", "txt"))
}

pub fn register(routes: &mut Vec<Route>) {
    for &from in READ {
        for &to in WRITE {
            if from == to || is_builtin_pair(from, to) {
                continue;
            }
            let fidelity = if to == "txt" {
                Fidelity::Partial
            } else {
                Fidelity::Lossy
            };
            let validation = match to {
                "docx" | "odt" | "epub" => Validation::ZipContainer,
                _ => Validation::TextUtf8,
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Pandoc, convert)
                    .describe(format!(
                        "Converts the document structure (headings, paragraphs, lists, tables, emphasis, links, embedded images) from {from} to {to} with Pandoc. Page layout, fonts and advanced formatting are not preserved."
                    ))
                    .fidelity(fidelity)
                    .validate(validation)
                    .fixture(from)
                    .cost(20)
                    .build(),
            );
        }
    }
}

fn convert(ctx: &Ctx) -> Result<()> {
    let pandoc = ctx
        .engines
        .path(EngineKind::Pandoc)
        .ok_or_else(|| UfcError::dependency("Pandoc is not available (see `ufc doctor`)"))?;
    let to = ctx.route.to;
    let mut args: Vec<OsString> = vec![
        "--sandbox".into(),
        "--from".into(),
        reader(ctx.route.from).into(),
        "--to".into(),
        writer(to).into(),
        "--output".into(),
        ctx.output.as_os_str().into(),
    ];
    if matches!(to, "html" | "latex" | "rtf") {
        args.push("--standalone".into());
        if to == "html" {
            let title = ctx
                .input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document".into());
            args.push("--metadata".into());
            args.push(format!("pagetitle={title}").into());
        }
    }
    if to == "epub" {
        let title = ctx
            .input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        args.push("--metadata".into());
        args.push(format!("title={title}").into());
    }
    args.push("--".into());
    args.push(ctx.input.as_os_str().into());
    (ctx.progress)(None);
    process::run_engine(pandoc, &args, ctx.work_dir, ctx.cancel, |_| {}, |_| {}).map(|_| ()).map_err(|e| {
        // Some distribution builds of Pandoc read their templates from disk,
        // which --sandbox forbids. UFC never runs Pandoc unsandboxed.
        if e.message.contains("Could not find data file") {
            UfcError::dependency(
                "this Pandoc build cannot write this format in sandboxed mode (its data files are not built in); use the Pandoc bundled with UFC or an official Pandoc release",
            )
        } else {
            e
        }
    })
}
