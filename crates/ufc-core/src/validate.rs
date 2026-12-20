//! Independent output validation: every output is parsed again by a reader
//! that did not produce it, before it is committed to its final name.

use crate::config::Limits;
use crate::engines::{EngineKind, Engines};
use crate::error::{Result, UfcError};
use crate::route::Validation;
use std::io::Read;
use std::path::Path;

pub fn validate(
    kind: Validation,
    format: &str,
    out: &Path,
    input: &Path,
    engines: &Engines,
    limits: &Limits,
) -> Result<()> {
    let fail = |m: String| {
        Err(UfcError::validation(format!(
            "output failed validation as {format}: {m}"
        )))
    };
    match kind {
        Validation::ImageDecode => {
            if format == "svg" {
                return validate_text_parse(format, out);
            }
            if format == "avif" {
                validate_avif_structure(out)?;
                // Decode with FFmpeg (dav1d/libaom) when present for a full check.
                return if engines.available(EngineKind::Ffmpeg) {
                    media_probe(out, engines)
                } else {
                    Ok(())
                };
            }
            let mut reader = image::ImageReader::open(out).map_err(|e| UfcError::io_at(out, e))?;
            reader.set_format(
                image::ImageFormat::from_path(out)
                    .map_err(|e| UfcError::validation(e.to_string()))?,
            );
            let mut l = image::Limits::default();
            l.max_alloc = Some(limits.max_alloc_bytes);
            reader.limits(l);
            match reader.decode() {
                Ok(img) if img.width() > 0 && img.height() > 0 => Ok(()),
                Ok(_) => fail("zero-sized image".into()),
                Err(e) => fail(e.to_string()),
            }
        }
        Validation::AudioDecode => crate::convert::audio::validate_decodes(out).or_else(|e| {
            // Symphonia lacks Opus/encoders' containers; fall back to the media prober.
            if engines.available(EngineKind::Ffmpeg) {
                media_probe(out, engines)
            } else {
                Err(e)
            }
        }),
        Validation::MediaProbe => media_probe(out, engines),
        Validation::PdfParse => crate::convert::pdf::validate_pdf(out),
        Validation::ZipContainer => validate_zip_container(format, out),
        Validation::ArchiveList => crate::convert::archive::validate_archive(format, out, limits),
        Validation::TextUtf8 => {
            let b = std::fs::read(out).map_err(|e| UfcError::io_at(out, e))?;
            match std::str::from_utf8(&b) {
                Ok(_) => Ok(()),
                Err(e) => fail(e.to_string()),
            }
        }
        Validation::DataParse => validate_text_parse(format, out),
        Validation::FontParse => crate::convert::font::validate_font(format, out),
        Validation::SubtitleParse => crate::convert::subtitle::validate_subtitle(format, out),
        Validation::Signature => {
            let d = crate::detect::detect_path(out).map_err(|e| UfcError::io_at(out, e))?;
            match d.format {
                Some(f) if f.id == format => Ok(()),
                other => fail(format!(
                    "content detected as {}",
                    other.map(|f| f.id).unwrap_or("unknown")
                )),
            }
        }
        Validation::RoundTrip => {
            crate::convert::experimental::validate_roundtrip(format, out, input)
        }
    }
}

fn validate_text_parse(format: &str, out: &Path) -> Result<()> {
    let s =
        std::fs::read_to_string(out).map_err(|_| UfcError::validation("output is not UTF-8"))?;
    let r: std::result::Result<(), String> = match format {
        "json" => serde_json::from_str::<serde_json::Value>(&s)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "jsonl" => s
            .lines()
            .filter(|l| !l.trim().is_empty())
            .try_for_each(|l| serde_json::from_str::<serde_json::Value>(l).map(|_| ()))
            .map_err(|e| e.to_string()),
        "yaml" => serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&s)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "toml" => s
            .parse::<toml::Table>()
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "xml" | "svg" | "html" => {
            if format == "html" {
                Ok(())
            } else {
                roxmltree::Document::parse_with_options(
                    &s,
                    roxmltree::ParsingOptions {
                        allow_dtd: format == "svg",
                        nodes_limit: 50_000_000,
                        ..Default::default()
                    },
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
        }
        "csv" | "tsv" => {
            let delim = if format == "tsv" { b'\t' } else { b',' };
            let mut rdr = csv::ReaderBuilder::new()
                .delimiter(delim)
                .has_headers(false)
                .flexible(true)
                .from_reader(s.as_bytes());
            rdr.records()
                .try_for_each(|r| r.map(|_| ()))
                .map_err(|e| e.to_string())
        }
        _ => Ok(()),
    };
    r.map_err(|m| UfcError::validation(format!("output failed validation as {format}: {m}")))
}

fn validate_zip_container(format: &str, out: &Path) -> Result<()> {
    let f = std::fs::File::open(out).map_err(|e| UfcError::io_at(out, e))?;
    let mut z = zip::ZipArchive::new(f)
        .map_err(|e| UfcError::validation(format!("{format} is not a valid ZIP container: {e}")))?;
    let required: &[&str] = match format {
        "docx" => &["[Content_Types].xml", "word/document.xml"],
        "xlsx" => &["[Content_Types].xml", "xl/workbook.xml"],
        "pptx" => &["[Content_Types].xml", "ppt/presentation.xml"],
        "odt" | "ods" | "odp" => &["mimetype", "content.xml"],
        "epub" => &["mimetype", "META-INF/container.xml"],
        _ => &[],
    };
    for r in required {
        let mut e = z
            .by_name(r)
            .map_err(|_| UfcError::validation(format!("{format} output lacks {r}")))?;
        let mut sink = Vec::new();
        (&mut e)
            .take(1 << 20)
            .read_to_end(&mut sink)
            .map_err(|e| UfcError::validation(e.to_string()))?;
    }
    Ok(())
}

/// Decode the first seconds of every stream with FFmpeg; any decode error fails.
pub fn media_probe(out: &Path, engines: &Engines) -> Result<()> {
    let Some(ff) = engines.path(EngineKind::Ffmpeg) else {
        return Err(UfcError::dependency(
            "FFmpeg is required to validate this output",
        ));
    };
    let args: Vec<std::ffi::OsString> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-v".into(),
        "error".into(),
        "-xerror".into(),
        "-protocol_whitelist".into(),
        "file".into(),
        "-t".into(),
        "10".into(),
        "-i".into(),
        out.as_os_str().into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ];
    let token = crate::jobs::CancelToken::new();
    let dir = out.parent().unwrap_or(Path::new("."));
    crate::engines::process::run_engine(ff, &args, dir, &token, |_| {}, |_| {})
        .map(|_| ())
        .map_err(|e| UfcError::validation(format!("media output did not decode: {}", e.message)))
}

/// Structural AVIF check (ISOBMFF): `ftyp` with an AVIF brand, an `av1C`
/// codec configuration and a non-zero `ispe` image size.
fn validate_avif_structure(out: &Path) -> Result<()> {
    let b = std::fs::read(out).map_err(|e| UfcError::io_at(out, e))?;
    let bad = |m: &str| {
        Err(UfcError::validation(format!(
            "output failed validation as avif: {m}"
        )))
    };
    if b.len() < 32 || &b[4..8] != b"ftyp" || !(&b[8..12] == b"avif" || &b[8..12] == b"avis") {
        return bad("missing AVIF ftyp brand");
    }
    if !b.windows(4).any(|w| w == b"av1C") {
        return bad("missing av1C configuration box");
    }
    match b.windows(4).position(|w| w == b"ispe") {
        Some(i) if b.len() >= i + 16 => {
            let w = u32::from_be_bytes(b[i + 8..i + 12].try_into().unwrap());
            let h = u32::from_be_bytes(b[i + 12..i + 16].try_into().unwrap());
            if w == 0 || h == 0 {
                return bad("zero image size");
            }
        }
        _ => return bad("missing ispe image size"),
    }
    if !b.windows(4).any(|w| w == b"mdat") {
        return bad("missing media data");
    }
    Ok(())
}
