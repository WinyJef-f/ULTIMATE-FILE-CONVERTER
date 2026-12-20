//! Built-in text routes: Markdown → HTML/text (pulldown-cmark), HTML → text
//! (html2text), text → HTML. Richer document conversions use Pandoc (docs.rs).

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};

pub fn register(routes: &mut Vec<Route>) {
    routes.push(
        RouteBuilder::new("md", "html", EngineKind::Builtin, md_to_html)
            .describe("Renders CommonMark/GitHub-flavoured Markdown (tables, task lists, strikethrough, footnotes) to HTML. Raw HTML in the source is kept as written.")
            .options(vec![OptionSpec::boolean("standalone", "Complete HTML page", true, "Wrap in <html> with a UTF-8 header and basic styles")])
            .validate(Validation::TextUtf8)
            .fixture("md")
            .cost(2)
            .build(),
    );
    routes.push(
        RouteBuilder::new("md", "txt", EngineKind::Builtin, md_to_txt)
            .describe(
                "Strips Markdown syntax and keeps the readable text, one paragraph per block.",
            )
            .fidelity(Fidelity::Partial)
            .validate(Validation::TextUtf8)
            .fixture("md")
            .cost(2)
            .build(),
    );
    routes.push(
        RouteBuilder::new("html", "txt", EngineKind::Builtin, html_to_txt)
            .describe("Renders the HTML as plain text (links shown as footnotes, tables laid out in columns). Scripts and styles are ignored.")
            .fidelity(Fidelity::Partial)
            .options(vec![OptionSpec::int("width", "Line width", 20, 1000, 100, "Wrap text at this many columns")])
            .validate(Validation::TextUtf8)
            .fixture("html")
            .cost(3)
            .build(),
    );
    routes.push(
        RouteBuilder::new("txt", "html", EngineKind::Builtin, txt_to_html)
            .describe(
                "Wraps the text in an HTML page as preformatted text, escaping special characters.",
            )
            .validate(Validation::TextUtf8)
            .fixture("txt")
            .cost(1)
            .build(),
    );
    routes.push(
        RouteBuilder::new("txt", "md", EngineKind::Builtin, txt_to_md)
            .describe("Copies the text into Markdown, escaping characters that Markdown would otherwise interpret.")
            .validate(Validation::TextUtf8)
            .fixture("txt")
            .cost(1)
            .build(),
    );
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>body{{font-family:system-ui,sans-serif;max-width:46rem;margin:2rem auto;padding:0 1rem;line-height:1.55}}pre,code{{font-family:ui-monospace,monospace}}pre{{white-space:pre-wrap}}table{{border-collapse:collapse}}td,th{{border:1px solid #9995;padding:.25rem .5rem}}</style>\n</head>\n<body>\n{}</body>\n</html>\n",
        escape_html(title),
        body
    )
}

fn title_of(ctx: &Ctx) -> String {
    ctx.input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn md_options() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
}

fn md_to_html(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let parser = pulldown_cmark::Parser::new_ext(&text, md_options());
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, parser);
    let out = if ctx.opt_bool("standalone") {
        page(&title_of(ctx), &body)
    } else {
        body
    };
    ctx.write_output(out.as_bytes())
}

fn md_to_txt(ctx: &Ctx) -> Result<()> {
    use pulldown_cmark::{Event, Tag, TagEnd};
    let text = ctx.read_input_text()?;
    let mut out = String::new();
    let mut list_depth = 0usize;
    for ev in pulldown_cmark::Parser::new_ext(&text, md_options()) {
        match ev {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Start(Tag::List(_)) => list_depth += 1,
            Event::End(TagEnd::List(_)) => {
                list_depth = list_depth.saturating_sub(1);
                if list_depth == 0 {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                out.push_str(&"  ".repeat(list_depth.saturating_sub(1)));
                out.push_str("- ");
            }
            Event::End(TagEnd::Item) => out.push('\n'),
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::BlockQuote(_),
            ) => out.push_str("\n\n"),
            Event::End(TagEnd::TableCell) => out.push('\t'),
            Event::End(TagEnd::TableRow | TagEnd::TableHead) => out.push('\n'),
            Event::TaskListMarker(done) => out.push_str(if done { "[x] " } else { "[ ] " }),
            Event::Rule => out.push_str("----\n\n"),
            _ => {}
        }
    }
    let trimmed = out.trim_end().to_string() + "\n";
    ctx.write_output(trimmed.as_bytes())
}

fn html_to_txt(ctx: &Ctx) -> Result<()> {
    let bytes = ctx.read_input()?;
    let width = ctx.opt_i64("width").clamp(20, 1000) as usize;
    let text = html2text::from_read(&bytes[..], width)
        .map_err(|e| UfcError::invalid(format!("could not render HTML: {e}")))?;
    ctx.write_output(text.as_bytes())
}

fn txt_to_html(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let body = format!("<pre>{}</pre>\n", escape_html(&text));
    ctx.write_output(page(&title_of(ctx), &body).as_bytes())
}

fn txt_to_md(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.lines() {
        let mut l = String::new();
        for c in line.chars() {
            if "\\`*_{}[]<>#+-.!|".contains(c) {
                l.push('\\');
            }
            l.push(c);
        }
        // Preserve single line breaks with a Markdown hard break.
        out.push_str(&l);
        out.push_str(if l.is_empty() { "\n" } else { "  \n" });
    }
    ctx.write_output(out.as_bytes())
}
