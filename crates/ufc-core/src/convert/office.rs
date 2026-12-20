//! Office formats.
//!
//! * Spreadsheet data (built-in): XLSX/XLS/ODS → CSV/TSV/JSON with calamine,
//!   CSV/TSV → XLSX with rust_xlsxwriter. Cell values only (no formatting).
//! * Layout conversions (LibreOffice, headless): DOC/DOCX/ODT/RTF, spreadsheets
//!   and presentations to PDF and between Office formats. LibreOffice is
//!   **not bundled** in 1.0.0; these routes work only where it is installed and
//!   are excluded from the offline support claim.

use super::Ctx;
use crate::engines::{EngineKind, process};
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use std::ffi::OsString;

const SHEETS: &[&str] = &["xlsx", "xls", "ods"];

pub fn register(routes: &mut Vec<Route>) {
    for &from in SHEETS {
        for to in ["csv", "tsv", "json"] {
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, sheet_to_data)
                    .describe(format!(
                        "Exports the cell values of one worksheet (default: the first) as {to}. Formulas are exported as their last calculated values; formatting, charts and other sheets are not included."
                    ))
                    .fidelity(Fidelity::Partial)
                    .options(vec![OptionSpec::int("sheet", "Worksheet", 1, 10_000, 1, "Worksheet number (1 = first)")])
                    .validate(Validation::DataParse)
                    .fixture(from)
                    .cost(5)
                    .build(),
            );
        }
    }
    for from in ["csv", "tsv"] {
        routes.push(
            RouteBuilder::new(from, "xlsx", EngineKind::Builtin, table_to_xlsx)
                .describe(format!(
                    "Writes the {from} table to a single-sheet Excel workbook. Numbers are stored as numbers when infer_types is on; the header row is bold."
                ))
                .options(vec![
                    OptionSpec::boolean("infer_types", "Store numbers as numbers", true, "Convert numeric cells to numbers"),
                    OptionSpec::boolean("header", "Bold first row", true, "Format the first row as a header"),
                ])
                .validate(Validation::ZipContainer)
                .fixture(from)
                .cost(5)
                .build(),
        );
    }

    // LibreOffice layout routes.
    let lo_pairs: &[(&str, &[&str])] = &[
        ("doc", &["pdf", "docx", "odt", "rtf"]),
        ("docx", &["pdf", "doc"]),
        ("odt", &["pdf", "doc"]),
        ("rtf", &["pdf", "doc"]),
        ("xlsx", &["pdf", "ods", "xls"]),
        ("xls", &["pdf", "xlsx", "ods"]),
        ("ods", &["pdf", "xlsx", "xls"]),
        ("pptx", &["pdf", "odp", "ppt"]),
        ("ppt", &["pdf", "pptx", "odp"]),
        ("odp", &["pdf", "pptx", "ppt"]),
    ];
    for (from, tos) in lo_pairs {
        for to in *tos {
            let validation = match *to {
                "pdf" => Validation::PdfParse,
                "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" => Validation::ZipContainer,
                _ => Validation::TextUtf8,
            };
            let validation = if matches!(*to, "doc" | "xls" | "ppt" | "rtf") {
                Validation::Signature
            } else {
                validation
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::LibreOffice, libreoffice)
                    .describe(format!(
                        "Converts {from} to {to} with LibreOffice in headless mode (macros are not run). Requires a LibreOffice installation; layout fidelity depends on LibreOffice's import filters."
                    ))
                    .fidelity(Fidelity::Lossy)
                    .validate(validation)
                    .fixture(from)
                    .cost(60)
                    .build(),
            );
        }
    }
}

fn sheet_to_data(ctx: &Ctx) -> Result<()> {
    use calamine::{Data, Reader, open_workbook_auto};
    let meta = std::fs::metadata(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    if meta.len() > ctx.limits.max_in_memory_input_bytes {
        return Err(UfcError::resource(
            "workbook is larger than the in-memory limit",
        ));
    }
    // calamine picks the reader by extension, so give it a correctly named copy.
    let named = ctx.work_dir.join(format!("input.{}", ctx.route.from));
    std::fs::copy(ctx.input, &named).map_err(|e| UfcError::io_at(ctx.input, e))?;
    let mut wb = open_workbook_auto(&named)
        .map_err(|e| UfcError::invalid(format!("could not open workbook: {e}")))?;
    let names = wb.sheet_names().to_vec();
    let idx = ctx.opt_i64("sheet").max(1) as usize - 1;
    let name = names
        .get(idx)
        .ok_or_else(|| UfcError::invalid(format!("the workbook has {} sheet(s)", names.len())))?
        .clone();
    let range = wb
        .worksheet_range(&name)
        .map_err(|e| UfcError::invalid(format!("could not read sheet '{name}': {e}")))?;
    let cell = |d: &Data| -> String {
        match d {
            Data::Empty => String::new(),
            Data::String(s) => s.clone(),
            Data::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{}", *f as i64)
                } else {
                    f.to_string()
                }
            }
            Data::Int(i) => i.to_string(),
            Data::Bool(b) => b.to_string(),
            Data::DateTime(dt) => excel_serial_to_iso(dt.as_f64()),
            Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
            Data::Error(e) => format!("#{e:?}"),
        }
    };
    let rows: Vec<Vec<String>> = range.rows().map(|r| r.iter().map(cell).collect()).collect();
    match ctx.route.to {
        "csv" | "tsv" => {
            let out =
                std::fs::File::create(ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
            let mut w = csv::WriterBuilder::new()
                .delimiter(if ctx.route.to == "tsv" { b'\t' } else { b',' })
                .flexible(true)
                .from_writer(out);
            for r in &rows {
                w.write_record(r)
                    .map_err(|e| UfcError::internal(e.to_string()))?;
            }
            w.flush().map_err(|e| UfcError::io_at(ctx.output, e))?;
            Ok(())
        }
        _ => {
            let mut it = rows.into_iter();
            let header = it.next().unwrap_or_default();
            let mut arr = Vec::new();
            for r in it {
                let mut o = serde_json::Map::new();
                for (i, v) in r.into_iter().enumerate() {
                    let k = header
                        .get(i)
                        .filter(|h| !h.is_empty())
                        .cloned()
                        .unwrap_or_else(|| format!("column{}", i + 1));
                    o.insert(k, serde_json::Value::String(v));
                }
                arr.push(serde_json::Value::Object(o));
            }
            let s = serde_json::to_string_pretty(&serde_json::Value::Array(arr))
                .map_err(|e| UfcError::internal(e.to_string()))?;
            ctx.write_output(s.as_bytes())
        }
    }
}

fn table_to_xlsx(ctx: &Ctx) -> Result<()> {
    let rows = super::data::read_table(
        ctx.input,
        if ctx.route.from == "tsv" { b'\t' } else { b',' },
    )?;
    if rows.len() > 1_048_576 {
        return Err(UfcError::invalid(
            "Excel worksheets hold at most 1,048,576 rows",
        ));
    }
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    let infer = ctx.opt_bool("infer_types");
    let header = ctx.opt_bool("header");
    let xe = |e: rust_xlsxwriter::XlsxError| UfcError::invalid(format!("XLSX: {e}"));
    for (r, row) in rows.iter().enumerate() {
        if row.len() > 16_384 {
            return Err(UfcError::invalid(
                "Excel worksheets hold at most 16,384 columns",
            ));
        }
        if r % 10_000 == 0 {
            ctx.check_cancel()?;
        }
        for (c, v) in row.iter().enumerate() {
            let (r32, c16) = (r as u32, c as u16);
            if r == 0 && header {
                ws.write_string_with_format(r32, c16, v, &bold)
                    .map_err(xe)?;
            } else if infer
                && let Ok(n) = v.trim().parse::<f64>().map_err(|_| ()).and_then(|n| {
                    if n.is_finite() && !v.trim().is_empty() {
                        Ok(n)
                    } else {
                        Err(())
                    }
                })
            {
                ws.write_number(r32, c16, n).map_err(xe)?;
            } else {
                ws.write_string(r32, c16, v).map_err(xe)?;
            }
        }
    }
    wb.save(ctx.output).map_err(xe)
}

fn libreoffice(ctx: &Ctx) -> Result<()> {
    let soffice = ctx
        .engines
        .path(EngineKind::LibreOffice)
        .ok_or_else(|| UfcError::dependency("LibreOffice is not installed; Office layout conversions need it (it is not bundled in 1.0.0)"))?;
    let filter = match (ctx.route.to, ctx.route.from) {
        ("pdf", _) => "pdf",
        ("docx", _) => "docx:MS Word 2007 XML",
        ("doc", _) => "doc:MS Word 97",
        ("odt", _) => "odt",
        ("rtf", _) => "rtf",
        ("xlsx", _) => "xlsx:Calc MS Excel 2007 XML",
        ("xls", _) => "xls:MS Excel 97",
        ("ods", _) => "ods",
        ("pptx", _) => "pptx:Impress MS PowerPoint 2007 XML",
        ("ppt", _) => "ppt:MS PowerPoint 97",
        ("odp", _) => "odp",
        _ => return Err(UfcError::unsupported("no LibreOffice filter")),
    };
    // Isolated copy, profile and output directory inside the job's scratch space.
    let job = ctx.work_dir.join("lo");
    let outdir = job.join("out");
    let profile = job.join("profile");
    std::fs::create_dir_all(&outdir).map_err(|e| UfcError::io_at(&outdir, e))?;
    let input = job.join(format!(
        "document.{}",
        crate::format::by_id(ctx.route.from)
            .unwrap()
            .default_extension()
    ));
    std::fs::copy(ctx.input, &input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    let profile_url = file_url(&profile);
    let args: Vec<OsString> = vec![
        format!("-env:UserInstallation={profile_url}").into(),
        "--headless".into(),
        "--invisible".into(),
        "--nologo".into(),
        "--nodefault".into(),
        "--norestore".into(),
        "--nolockcheck".into(),
        "--convert-to".into(),
        filter.into(),
        "--outdir".into(),
        outdir.as_os_str().into(),
        input.as_os_str().into(),
    ];
    (ctx.progress)(None);
    process::run_engine(soffice, &args, &job, ctx.cancel, |_| {}, |_| {})?;
    let produced = std::fs::read_dir(&outdir)
        .map_err(|e| UfcError::io_at(&outdir, e))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_file())
        .ok_or_else(|| UfcError::invalid("LibreOffice did not produce an output file (the input may be damaged or password-protected)"))?;
    std::fs::copy(&produced, ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
    Ok(())
}

fn file_url(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut enc = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    if enc.starts_with('/') {
        format!("file://{enc}")
    } else {
        format!("file:///{enc}")
    }
}

/// Excel serial date (1900 system, days since 1899-12-30) to ISO 8601.
fn excel_serial_to_iso(serial: f64) -> String {
    if !serial.is_finite() || !(0.0..=2_958_465.0).contains(&serial) {
        return serial.to_string();
    }
    let days = serial.floor() as i64;
    let secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    // Civil-from-days (Howard Hinnant), epoch 1970-01-01 = serial 25569.
    let z = days - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    if secs == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
            secs / 3600,
            (secs / 60) % 60,
            secs % 60
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn excel_dates() {
        assert_eq!(super::excel_serial_to_iso(45_000.0), "2023-03-15");
        assert_eq!(super::excel_serial_to_iso(25_569.5), "1970-01-01T12:00:00");
    }
}
