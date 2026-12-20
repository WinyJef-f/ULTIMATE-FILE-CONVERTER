//! File Tools (UX-CLI.md sidebar "File Tools"): operations that are not a
//! format conversion. All of them treat inputs as untrusted, enforce the same
//! limits as conversions, write atomically and never replace an input.

use crate::config::{Collision, Limits};
use crate::detect;
use crate::error::{Result, UfcError};
use crate::jobs::{CancelToken, resolve_output};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Writes `data` produced by `f` to `dest` atomically (temp file in the same
/// directory, then rename without clobbering).
fn write_atomic(dest: &Path, f: impl FnOnce(&mut std::fs::File) -> Result<()>) -> Result<()> {
    let dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| UfcError::io_at(dir, e))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".ufc-partial-tool-")
        .tempfile_in(dir)
        .map_err(|e| UfcError::io_at(dir, e))?;
    f(tmp.as_file_mut())?;
    tmp.as_file_mut()
        .sync_all()
        .map_err(|e| UfcError::io_at(dest, e))?;
    tmp.persist_noclobber(dest)
        .map_err(|e| UfcError::io_at(dest, e.error))?;
    Ok(())
}

fn out_path(
    input: &Path,
    out_dir: &Path,
    suffix: &str,
    ext: &str,
    collision: Collision,
) -> Result<PathBuf> {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let pseudo = input.with_file_name(format!("{stem}{suffix}.{ext}"));
    resolve_output(&pseudo, out_dir, ext, collision)?
        .ok_or_else(|| UfcError::invalid("output exists (collision policy: skip)"))
}

fn expect_format(input: &Path, want: &[&str]) -> Result<&'static str> {
    let d = detect::detect_path(input).map_err(|e| UfcError::io_at(input, e))?;
    match d.format {
        Some(f) if want.contains(&f.id) => Ok(f.id),
        Some(f) => Err(UfcError::invalid(format!(
            "{} is {}, expected {}",
            input.display(),
            f.name,
            want.join("/")
        ))),
        None => Err(UfcError::invalid(format!(
            "{} is not a recognised file",
            input.display()
        ))),
    }
}

// ------------------------------------------------------------ PDF

fn load_pdf(p: &Path, limits: &Limits) -> Result<lopdf::Document> {
    let len = std::fs::metadata(p)
        .map_err(|e| UfcError::io_at(p, e))?
        .len();
    if len > limits.max_in_memory_input_bytes {
        return Err(UfcError::resource(
            "PDF is larger than the in-memory input limit (Settings → Limits)",
        ));
    }
    let doc = lopdf::Document::load(p)
        .map_err(|e| UfcError::invalid(format!("{}: invalid PDF: {e}", p.display())))?;
    if doc.is_encrypted() {
        return Err(UfcError::unsupported(format!(
            "{} is encrypted; UFC does not remove PDF passwords",
            p.display()
        )));
    }
    Ok(doc)
}

/// Merges PDFs in the given order into `output`.
pub fn pdf_merge(
    inputs: &[PathBuf],
    output: &Path,
    limits: &Limits,
    cancel: &CancelToken,
) -> Result<u32> {
    use lopdf::{Document, Object, ObjectId, dictionary};
    if inputs.len() < 2 {
        return Err(UfcError::invalid("choose at least two PDFs to merge"));
    }
    if inputs.iter().any(|i| same_file(i, output)) {
        return Err(UfcError::invalid(
            "the output would replace one of the inputs",
        ));
    }
    let mut max_id = 1;
    let mut pages: Vec<(ObjectId, Object)> = Vec::new();
    let mut objects = std::collections::BTreeMap::new();
    for p in inputs {
        if cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        expect_format(p, &["pdf"])?;
        let mut doc = load_pdf(p, limits)?;
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;
        for (_, id) in doc.get_pages() {
            pages.push((
                id,
                doc.get_object(id)
                    .map_err(|e| UfcError::invalid(e.to_string()))?
                    .to_owned(),
            ));
        }
        objects.extend(doc.objects);
    }
    if pages.len() as u32 > limits.max_render_pages {
        return Err(UfcError::resource(format!(
            "merged document would have {} pages; the limit is {}",
            pages.len(),
            limits.max_render_pages
        )));
    }
    let mut doc = Document::with_version("1.7");
    let pages_id: ObjectId = (max_id, 0);
    for (id, obj) in objects {
        // Old catalogs and page trees are replaced by one new tree.
        let ty = obj
            .as_dict()
            .ok()
            .and_then(|d| d.get(b"Type").ok())
            .and_then(|t| t.as_name().ok())
            .map(|n| n.to_vec());
        match ty.as_deref() {
            Some(b"Catalog") | Some(b"Pages") | Some(b"Outlines") | Some(b"Outline") => {}
            _ => {
                doc.objects.insert(id, obj);
            }
        }
    }
    for (id, obj) in &pages {
        if let Ok(mut d) = obj.as_dict().cloned() {
            d.set("Parent", pages_id);
            doc.objects.insert(*id, Object::Dictionary(d));
        }
    }
    let kids: Vec<Object> = pages.iter().map(|(id, _)| Object::Reference(*id)).collect();
    doc.objects.insert(
        pages_id,
        Object::Dictionary(
            dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids },
        ),
    );
    let catalog_id = (max_id + 1, 0);
    doc.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! { "Type" => "Catalog", "Pages" => pages_id }),
    );
    doc.trailer.set("Root", catalog_id);
    doc.max_id = max_id + 1;
    doc.renumber_objects();
    doc.compress();
    let n = pages.len() as u32;
    write_atomic(output, |f| {
        doc.save_to(f)
            .map_err(|e| UfcError::internal(format!("PDF write failed: {e}")))
    })?;
    crate::convert::pdf::pdf_page_count(output).and_then(|c| {
        if c == n {
            Ok(n)
        } else {
            Err(UfcError::validation(format!(
                "merged PDF has {c} pages, expected {n}"
            )))
        }
    })
}

/// Parses "1-3,5,8-" style page ranges (1-based, inclusive) against `total`.
pub fn parse_ranges(spec: &str, total: u32) -> Result<Vec<(u32, u32)>> {
    let bad = || {
        UfcError::invalid(format!(
            "invalid page range '{spec}' (examples: 1-3,5 or 4-)"
        ))
    };
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (
                if a.trim().is_empty() {
                    1
                } else {
                    a.trim().parse().map_err(|_| bad())?
                },
                if b.trim().is_empty() {
                    total
                } else {
                    b.trim().parse().map_err(|_| bad())?
                },
            ),
            None => {
                let n = part.parse().map_err(|_| bad())?;
                (n, n)
            }
        };
        if a == 0 || a > b || b > total {
            return Err(UfcError::invalid(format!(
                "page range {part} is outside 1-{total}"
            )));
        }
        out.push((a, b));
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

/// Splits a PDF: one file per range, or one file per page when `ranges` is None.
pub fn pdf_split(
    input: &Path,
    out_dir: &Path,
    ranges: Option<&str>,
    collision: Collision,
    limits: &Limits,
    cancel: &CancelToken,
) -> Result<Vec<PathBuf>> {
    expect_format(input, &["pdf"])?;
    let doc = load_pdf(input, limits)?;
    let total = doc.get_pages().len() as u32;
    let ranges = match ranges {
        Some(r) => parse_ranges(r, total)?,
        None => (1..=total).map(|p| (p, p)).collect(),
    };
    let mut outs = Vec::new();
    for (a, b) in ranges {
        if cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        let mut part = doc.clone();
        let drop: Vec<u32> = (1..=total).filter(|p| *p < a || *p > b).collect();
        part.delete_pages(&drop);
        part.prune_objects();
        part.compress();
        let suffix = if a == b {
            format!("-p{a}")
        } else {
            format!("-p{a}-{b}")
        };
        let dest = out_path(input, out_dir, &suffix, "pdf", collision)?;
        write_atomic(&dest, |f| {
            part.save_to(f)
                .map_err(|e| UfcError::internal(format!("PDF write failed: {e}")))
        })?;
        let got = crate::convert::pdf::pdf_page_count(&dest)?;
        if got != b - a + 1 {
            return Err(UfcError::validation(format!(
                "split part has {got} pages, expected {}",
                b - a + 1
            )));
        }
        outs.push(dest);
    }
    Ok(outs)
}

/// What [`pdf_to_images`] renders.
#[derive(Debug, Clone, Copy)]
pub struct PageImages<'a> {
    /// "png" (lossless) or "jpeg" (quality 90).
    pub format: &'a str,
    /// Render resolution, 36 to 600.
    pub dpi: u32,
    /// Same syntax as `pdf_split` ("1-3,5,8-"); None means every page.
    pub pages: Option<&'a str>,
}

/// Renders PDF pages to images, one file per page (`<name>-p<n>.<ext>`).
pub fn pdf_to_images(
    input: &Path,
    out_dir: &Path,
    opts: &PageImages,
    collision: Collision,
    limits: &Limits,
    cancel: &CancelToken,
) -> Result<Vec<PathBuf>> {
    let PageImages { format, dpi, pages } = *opts;
    expect_format(input, &["pdf"])?;
    let ext = match format {
        "png" => "png",
        "jpeg" | "jpg" => "jpg",
        other => {
            return Err(UfcError::invalid(format!(
                "unsupported image format '{other}' (use png or jpeg)"
            )));
        }
    };
    if !(36..=600).contains(&dpi) {
        return Err(UfcError::invalid("DPI must be between 36 and 600"));
    }
    let len = std::fs::metadata(input)
        .map_err(|e| UfcError::io_at(input, e))?
        .len();
    if len > limits.max_in_memory_input_bytes {
        return Err(UfcError::resource(
            "PDF is larger than the in-memory input limit (Settings → Limits)",
        ));
    }
    let data = std::fs::read(input).map_err(|e| UfcError::io_at(input, e))?;
    let pdf = hayro::hayro_syntax::Pdf::new(std::sync::Arc::new(data)).map_err(|e| match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => {
            UfcError::unsupported("the PDF is encrypted; UFC does not remove PDF passwords")
        }
        other => UfcError::invalid(format!("could not parse PDF: {other:?}")),
    })?;
    let all = pdf.pages();
    let total = all.len() as u32;
    let ranges = match pages {
        Some(r) => parse_ranges(r, total)?,
        None => vec![(1, total)],
    };
    let mut outs = Vec::new();
    for (a, b) in ranges {
        for n in a..=b {
            if cancel.is_cancelled() {
                return Err(UfcError::cancelled());
            }
            let img =
                crate::convert::pdf::rasterize(&all[n as usize - 1], dpi as f32, limits, cancel)?;
            let (w, h) = (img.width(), img.height());
            let dest = out_path(input, out_dir, &format!("-p{n}"), ext, collision)?;
            write_atomic(&dest, |f| {
                let mut buf = std::io::BufWriter::new(f);
                let r = if ext == "png" {
                    img.write_to(&mut buf, image::ImageFormat::Png)
                } else {
                    let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
                    rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                        &mut buf, 90,
                    ))
                };
                r.map_err(|e| UfcError::internal(format!("image encode failed: {e}")))?;
                buf.flush().map_err(|e| UfcError::io_at(&dest, e))
            })?;
            // Validate: the written file decodes to the rendered size.
            let back = image::image_dimensions(&dest)
                .map_err(|e| UfcError::validation(format!("{}: {e}", dest.display())))?;
            if back != (w, h) {
                let _ = std::fs::remove_file(&dest);
                return Err(UfcError::validation(format!(
                    "{} decodes to {back:?}, expected {w}×{h}",
                    dest.display()
                )));
            }
            outs.push(dest);
        }
    }
    Ok(outs)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

// ------------------------------------------------------------ images

/// What `strip_metadata` removed.
#[derive(Debug, Default, serde::Serialize)]
pub struct StripReport {
    pub removed: Vec<String>,
    pub output: PathBuf,
}

/// Removes metadata (EXIF, XMP, IPTC, comments, text chunks, timestamps)
/// from JPEG, PNG and WebP files without re-encoding the image data. ICC
/// colour profiles are kept unless `keep_icc` is false, because removing them
/// changes how colours display.
pub fn strip_metadata(
    input: &Path,
    out_dir: &Path,
    keep_icc: bool,
    collision: Collision,
    limits: &Limits,
) -> Result<StripReport> {
    let fmt = expect_format(input, &["jpeg", "png", "webp"])?;
    let len = std::fs::metadata(input)
        .map_err(|e| UfcError::io_at(input, e))?
        .len();
    if len > limits.max_in_memory_input_bytes {
        return Err(UfcError::resource(
            "file is larger than the in-memory input limit (Settings → Limits)",
        ));
    }
    let data = std::fs::read(input).map_err(|e| UfcError::io_at(input, e))?;
    let mut removed = Vec::new();
    let out = match fmt {
        "jpeg" => strip_jpeg(&data, keep_icc, &mut removed)?,
        "png" => strip_png(&data, keep_icc, &mut removed)?,
        _ => strip_webp(&data, keep_icc, &mut removed)?,
    };
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(fmt)
        .to_ascii_lowercase();
    let dest = out_path(input, out_dir, "-clean", &ext, collision)?;
    write_atomic(&dest, |f| {
        f.write_all(&out).map_err(|e| UfcError::io_at(&dest, e))
    })?;
    // The result must still decode to the same pixels.
    let a = image::load_from_memory(&data).map_err(UfcError::from)?;
    let b = image::open(&dest)
        .map_err(|e| UfcError::validation(format!("stripped file does not decode: {e}")))?;
    if a.to_rgba8() != b.to_rgba8() {
        let _ = std::fs::remove_file(&dest);
        return Err(UfcError::validation(
            "stripped image differs from the original",
        ));
    }
    Ok(StripReport {
        removed,
        output: dest,
    })
}

fn strip_jpeg(d: &[u8], keep_icc: bool, removed: &mut Vec<String>) -> Result<Vec<u8>> {
    let bad = || UfcError::invalid("malformed JPEG marker structure");
    if !d.starts_with(&[0xFF, 0xD8]) {
        return Err(bad());
    }
    let mut out = vec![0xFF, 0xD8];
    let mut i = 2;
    loop {
        if i + 4 > d.len() || d[i] != 0xFF {
            return Err(bad());
        }
        let m = d[i + 1];
        if m == 0xFF {
            i += 1; // fill byte
            continue;
        }
        if m == 0xDA {
            out.extend_from_slice(&d[i..]); // start of scan: copy the rest verbatim
            return Ok(out);
        }
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        let end = i + 2 + len;
        if len < 2 || end > d.len() {
            return Err(bad());
        }
        let seg = &d[i..end];
        let payload = &d[i + 4..end];
        let drop = match m {
            0xE1 if payload.starts_with(b"Exif\0") => Some("EXIF"),
            0xE1 => Some("XMP"),
            0xED => Some("IPTC/Photoshop"),
            0xFE => Some("comment"),
            0xE2 if payload.starts_with(b"ICC_PROFILE\0") => (!keep_icc).then_some("ICC profile"),
            0xE3..=0xEC | 0xEF => Some("application data"),
            _ => None,
        };
        match drop {
            Some(what) => {
                if !removed.iter().any(|r| r == what) {
                    removed.push(what.into());
                }
            }
            None => out.extend_from_slice(seg),
        }
        i = end;
    }
}

fn strip_png(d: &[u8], keep_icc: bool, removed: &mut Vec<String>) -> Result<Vec<u8>> {
    let bad = || UfcError::invalid("malformed PNG chunk structure");
    let mut out = d.get(..8).ok_or_else(bad)?.to_vec();
    let mut i = 8;
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        let end = i
            .checked_add(12 + len)
            .filter(|e| *e <= d.len())
            .ok_or_else(bad)?;
        let ty = &d[i + 4..i + 8];
        let drop = match ty {
            b"tEXt" | b"zTXt" | b"iTXt" => Some("text"),
            b"eXIf" => Some("EXIF"),
            b"tIME" => Some("timestamp"),
            b"iCCP" if !keep_icc => Some("ICC profile"),
            _ => None,
        };
        match drop {
            Some(what) => {
                if !removed.iter().any(|r| r == what) {
                    removed.push(what.into());
                }
            }
            None => out.extend_from_slice(&d[i..end]),
        }
        if ty == b"IEND" {
            return Ok(out);
        }
        i = end;
    }
    Err(bad())
}

fn strip_webp(d: &[u8], keep_icc: bool, removed: &mut Vec<String>) -> Result<Vec<u8>> {
    let bad = || UfcError::invalid("malformed WebP container");
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return Err(bad());
    }
    let mut body = Vec::new();
    let mut i = 12;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().unwrap()) as usize;
        let end = i
            .checked_add(8 + len + (len & 1))
            .ok_or_else(bad)?
            .min(d.len());
        let ty = &d[i..i + 4];
        let drop = match ty {
            b"EXIF" => Some("EXIF"),
            b"XMP " => Some("XMP"),
            b"ICCP" if !keep_icc => Some("ICC profile"),
            _ => None,
        };
        match drop {
            Some(what) => removed.push(what.into()),
            None => {
                let mut chunk = d[i..end].to_vec();
                if ty == b"VP8X" && chunk.len() > 8 {
                    // Clear the EXIF (0x08), XMP (0x04) and, if dropped, ICC (0x20) flags.
                    chunk[8] &= !(0x08 | 0x04 | if keep_icc { 0 } else { 0x20 });
                }
                body.extend_from_slice(&chunk);
            }
        }
        i = end;
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    Ok(out)
}

/// Scales an image to fit within `max_w`×`max_h` (0 = unconstrained),
/// keeping its aspect ratio and format. Never enlarges.
pub fn resize_image(
    input: &Path,
    out_dir: &Path,
    max_w: u32,
    max_h: u32,
    collision: Collision,
    limits: &Limits,
) -> Result<PathBuf> {
    let fmt = expect_format(
        input,
        &[
            "png", "jpeg", "gif", "webp", "tiff", "bmp", "tga", "qoi", "pnm",
        ],
    )?;
    if max_w == 0 && max_h == 0 {
        return Err(UfcError::invalid("give a maximum width, height or both"));
    }
    let ifmt = crate::convert::image::image_format(fmt).unwrap();
    let mut probe = image::ImageReader::open(input).map_err(|e| UfcError::io_at(input, e))?;
    probe.set_format(ifmt);
    let (w, h) = probe.into_dimensions()?;
    if w as u64 * h as u64 > limits.max_image_pixels {
        return Err(UfcError::resource(format!(
            "image is {w}×{h}; above the pixel limit (Settings → Limits)"
        )));
    }
    let mut r = image::ImageReader::open(input).map_err(|e| UfcError::io_at(input, e))?;
    r.set_format(ifmt);
    let mut l = image::Limits::default();
    l.max_alloc = Some(limits.max_alloc_bytes);
    r.limits(l);
    let img = r.decode()?;
    let (tw, th) = (
        if max_w == 0 { w } else { max_w.min(w) },
        if max_h == 0 { h } else { max_h.min(h) },
    );
    let img = if (tw, th) == (w, h) {
        img
    } else {
        img.resize(tw, th, image::imageops::FilterType::Lanczos3)
    };
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(fmt)
        .to_ascii_lowercase();
    let dest = out_path(
        input,
        out_dir,
        &format!("-{}x{}", img.width(), img.height()),
        &ext,
        collision,
    )?;
    write_atomic(&dest, |f| {
        let mut w = std::io::BufWriter::new(f);
        if fmt == "jpeg" {
            let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
            rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut w, 90,
            ))?;
        } else {
            img.write_to(&mut w, ifmt)?;
        }
        w.flush().map_err(|e| UfcError::io_at(&dest, e))
    })?;
    Ok(dest)
}

// ------------------------------------------------------------ archives, hashes

/// Extracts an archive into a new folder named after it inside `out_dir`.
pub fn extract_archive(
    input: &Path,
    out_dir: &Path,
    limits: &Limits,
    cancel: &CancelToken,
) -> Result<(PathBuf, u64, Vec<String>)> {
    let fmt = expect_format(input, &["zip", "tar", "tgz", "tbz2", "txz", "tzst", "7z"])?;
    let name = input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base = crate::format::by_file_name(&name)
        .and_then(|f| {
            f.extensions
                .iter()
                .find(|e| name.to_ascii_lowercase().ends_with(&format!(".{e}")))
                .map(|e| name[..name.len() - e.len() - 1].to_string())
        })
        .unwrap_or(name);
    let base = crate::jobs::sanitize_file_stem(&base);
    std::fs::create_dir_all(out_dir).map_err(|e| UfcError::io_at(out_dir, e))?;
    let mut dest = out_dir.join(&base);
    let mut n = 1;
    while dest.exists() {
        dest = out_dir.join(format!("{base} ({n})"));
        n += 1;
    }
    std::fs::create_dir(&dest).map_err(|e| UfcError::io_at(&dest, e))?;
    match crate::convert::archive::extract(fmt, input, &dest, limits, cancel) {
        Ok((count, skipped)) => Ok((dest, count, skipped)),
        Err(e) => {
            // Remove the partial extraction; it lives in a folder we just created.
            let _ = std::fs::remove_dir_all(&dest);
            Err(e)
        }
    }
}

/// SHA-256 of a file, streamed.
pub fn sha256(path: &Path, cancel: &CancelToken) -> Result<String> {
    let mut f = std::fs::File::open(path).map_err(|e| UfcError::io_at(path, e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        let n = f.read(&mut buf).map_err(|e| UfcError::io_at(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_ranges("1-3,5", 10).unwrap(), vec![(1, 3), (5, 5)]);
        assert_eq!(parse_ranges("8-", 10).unwrap(), vec![(8, 10)]);
        assert!(parse_ranges("0", 10).is_err());
        assert!(parse_ranges("4-2", 10).is_err());
        assert!(parse_ranges("11", 10).is_err());
        assert!(parse_ranges("x", 10).is_err());
    }
}
