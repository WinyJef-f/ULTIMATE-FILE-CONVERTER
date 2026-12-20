//! PDF routes: page rendering (hayro, pure Rust), text extraction
//! (pdf-extract), images → PDF and plain text → PDF (pdf-writer), SVG → PDF
//! (svg2pdf). Output PDFs are validated by re-parsing with hayro.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use image::DynamicImage;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str};
use std::path::Path;

const RENDER_TO: &[&str] = &["png", "jpeg", "webp", "tiff", "bmp", "avif"];

pub fn register(routes: &mut Vec<Route>) {
    for &to in RENDER_TO {
        let mut opts = vec![
            OptionSpec::int(
                "page",
                "Page",
                1,
                100_000,
                1,
                "Page number to render (1 = first)",
            ),
            OptionSpec::int("dpi", "Resolution (DPI)", 36, 600, 150, "Render resolution"),
        ];
        opts.extend(
            super::image::output_options(to)
                .into_iter()
                .filter(|o| !o.key.starts_with("max_")),
        );
        routes.push(
            RouteBuilder::new("pdf", to, EngineKind::Builtin, render_page)
                .describe(format!(
                    "Renders one page of the PDF (default: page 1) to a {to} image with the hayro rasteriser. Use File Tools → PDF to images for every page."
                ))
                .fidelity(Fidelity::Partial)
                .options(opts)
                .validate(Validation::ImageDecode)
                .fixture("pdf")
                .cost(12)
                .build(),
        );
    }
    routes.push(
        RouteBuilder::new("pdf", "txt", EngineKind::Builtin, extract_text)
            .describe("Extracts the text layer of the PDF. Scanned pages without a text layer produce no text (no OCR).")
            .fidelity(Fidelity::Partial)
            .validate(Validation::TextUtf8)
            .fixture("pdf")
            .cost(8)
            .build(),
    );
    for &from in &[
        "png", "jpeg", "gif", "webp", "tiff", "bmp", "tga", "qoi", "pnm", "jxl",
    ] {
        routes.push(
            RouteBuilder::new(from, "pdf", EngineKind::Builtin, image_to_pdf)
                .describe(if from == "jpeg" {
                    "Embeds the JPEG unchanged in a one-page PDF (no re-encoding).".to_string()
                } else {
                    format!("Places the {from} image on a one-page PDF (losslessly compressed; first frame of animations).")
                })
                .fidelity(if matches!(from, "gif" | "webp" | "tiff") { Fidelity::Partial } else { Fidelity::Lossless })
                .options(vec![
                    OptionSpec::choice("page_size", "Page size", &["image", "a4", "letter"], "image", "Page sized to the image, or the image fitted on A4/Letter"),
                    OptionSpec::int("dpi", "Image DPI", 36, 1200, 150, "Physical size of the image when the page is sized to it").advanced(),
                ])
                .validate(Validation::PdfParse)
                .fixture(from)
                .cost(6)
                .build(),
        );
    }
    routes.push(
        RouteBuilder::new("svg", "pdf", EngineKind::Builtin, svg_to_pdf)
            .describe("Converts the SVG to vector PDF with svg2pdf (shapes stay vectors; text is embedded with system or bundled fonts). External references are not loaded.")
            .fidelity(Fidelity::Lossless)
            .validate(Validation::PdfParse)
            .fixture("svg")
            .cost(6)
            .build(),
    );
    routes.push(
        RouteBuilder::new("txt", "pdf", EngineKind::Builtin, text_to_pdf)
            .describe("Typesets plain text into a paginated PDF using the bundled DejaVu Sans Mono font (text stays selectable and searchable). Scripts the font lacks, such as CJK, show as empty boxes.")
            .fidelity(Fidelity::Lossless)
            .options(vec![
                OptionSpec::choice("page_size", "Page size", &["a4", "letter"], "a4", "Paper size"),
                OptionSpec::float("font_size", "Font size (pt)", 6.0, 24.0, 10.0, "Text size"),
            ])
            .validate(Validation::PdfParse)
            .fixture("txt")
            .cost(5)
            .build(),
    );
}

fn load_pdf(ctx: &Ctx) -> Result<hayro::hayro_syntax::Pdf> {
    let data = ctx.read_input()?;
    hayro::hayro_syntax::Pdf::new(data).map_err(|e| match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => {
            UfcError::invalid("the PDF is encrypted; password-protected PDFs are not supported")
        }
        other => UfcError::invalid(format!("could not parse PDF: {other:?}")),
    })
}

fn render_page(ctx: &Ctx) -> Result<()> {
    let pdf = load_pdf(ctx)?;
    let pages = pdf.pages();
    let n = ctx.opt_i64("page").max(1) as usize;
    if n > pages.len() {
        return Err(UfcError::invalid(format!(
            "the PDF has {} page(s); page {n} does not exist",
            pages.len()
        )));
    }
    let img = render_one(ctx, &pages[n - 1], ctx.opt_i64("dpi").clamp(36, 600) as f32)?;
    super::image::encode(ctx, img, ctx.route.to)
}

pub fn render_one(
    ctx: &Ctx,
    page: &hayro::hayro_syntax::page::Page,
    dpi: f32,
) -> Result<DynamicImage> {
    rasterize(page, dpi, ctx.limits, ctx.cancel)
}

/// Renders one page at `dpi` on a white background, refusing sizes above the
/// pixel limit before allocating.
pub fn rasterize(
    page: &hayro::hayro_syntax::page::Page,
    dpi: f32,
    limits: &crate::config::Limits,
    cancel: &crate::jobs::CancelToken,
) -> Result<DynamicImage> {
    use hayro::vello_cpu::color::palette::css::WHITE;
    let scale = dpi / 72.0;
    let (w, h) = page.render_dimensions();
    let (pw, ph) = ((w * scale).ceil(), (h * scale).ceil());
    if pw >= 65_535.0 || ph >= 65_535.0 || (pw as u64 * ph as u64) > limits.max_image_pixels {
        return Err(UfcError::resource(format!(
            "page renders to {pw}×{ph} px at {dpi} DPI, above the safety limit; lower the DPI"
        )));
    }
    if cancel.is_cancelled() {
        return Err(UfcError::cancelled());
    }
    let cache = hayro::RenderCache::new();
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    let pix = hayro::render(
        page,
        &cache,
        &settings,
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (pw, ph) = (pix.width() as u32, pix.height() as u32);
    let rgba = pix.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::Alpha);
    let img = image::RgbaImage::from_raw(pw, ph, rgba)
        .ok_or_else(|| UfcError::internal("render buffer size mismatch"))?;
    Ok(DynamicImage::ImageRgba8(img))
}

fn extract_text(ctx: &Ctx) -> Result<()> {
    let data = ctx.read_input()?;
    // pdf-extract can panic on malformed input; contain it.
    let r = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&data));
    let text = match r {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => return Err(UfcError::invalid(format!("could not extract text: {e}"))),
        Err(_) => {
            return Err(UfcError::invalid(
                "the PDF's text layer could not be parsed",
            ));
        }
    };
    ctx.write_output(text.as_bytes())
}

/// Minimal PDF document builder shared by the image and text writers.
struct Doc {
    pdf: Pdf,
    next: i32,
    catalog: Ref,
    tree: Ref,
    pages: Vec<Ref>,
}

impl Doc {
    fn new() -> Self {
        let mut d = Self {
            pdf: Pdf::new(),
            next: 1,
            catalog: Ref::new(1),
            tree: Ref::new(2),
            pages: vec![],
        };
        d.catalog = d.alloc();
        d.tree = d.alloc();
        d
    }
    fn alloc(&mut self) -> Ref {
        let r = Ref::new(self.next);
        self.next += 1;
        r
    }
    fn finish(mut self) -> Vec<u8> {
        self.pdf.catalog(self.catalog).pages(self.tree);
        let count = self.pages.len() as i32;
        self.pdf
            .pages(self.tree)
            .kids(self.pages.iter().copied())
            .count(count);
        let info = Ref::new(self.next);
        self.pdf
            .document_info(info)
            .producer(pdf_writer::TextStr("Ultimate File Converter"));
        self.pdf.finish()
    }
}

fn image_to_pdf(ctx: &Ctx) -> Result<()> {
    let from = ctx.route.from;
    let mut doc = Doc::new();
    let img_ref = doc.alloc();
    let mut smask_ref = None;
    let (w, h);
    if from == "jpeg" {
        let data = ctx.read_input()?;
        let mut probe = image::ImageReader::new(std::io::Cursor::new(&data));
        probe.set_format(image::ImageFormat::Jpeg);
        let dec = probe.into_decoder()?;
        let color = image::ImageDecoder::color_type(&dec);
        (w, h) = image::ImageDecoder::dimensions(&dec);
        let mut x = doc.pdf.image_xobject(img_ref, &data);
        x.width(w as i32).height(h as i32).bits_per_component(8);
        x.filter(Filter::DctDecode);
        match color.channel_count() {
            1 => x.color_space().device_gray(),
            4 => {
                x.color_space().device_cmyk();
                // Adobe CMYK JPEGs are usually stored inverted.
                x.decode([1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
            }
            _ => x.color_space().device_rgb(),
        }
        x.finish();
    } else {
        let img = super::image::decode(ctx, from)?;
        (w, h) = (img.width(), img.height());
        let rgba = img.to_rgba8();
        let has_alpha = rgba.pixels().any(|p| p[3] != 255);
        let rgb: Vec<u8> = rgba.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let compressed = deflate(&rgb);
        if has_alpha {
            let a: Vec<u8> = rgba.pixels().map(|p| p[3]).collect();
            let r = doc.alloc();
            let ca = deflate(&a);
            let mut m = doc.pdf.image_xobject(r, &ca);
            m.width(w as i32).height(h as i32).bits_per_component(8);
            m.filter(Filter::FlateDecode);
            m.color_space().device_gray();
            m.finish();
            smask_ref = Some(r);
        }
        let mut x = doc.pdf.image_xobject(img_ref, &compressed);
        x.width(w as i32).height(h as i32).bits_per_component(8);
        x.filter(Filter::FlateDecode);
        x.color_space().device_rgb();
        if let Some(s) = smask_ref {
            x.s_mask(s);
        }
        x.finish();
    }
    ctx.check_cancel()?;
    let dpi = ctx.opt_f64("dpi").clamp(36.0, 1200.0) as f32;
    let (img_w_pt, img_h_pt) = (w as f32 * 72.0 / dpi, h as f32 * 72.0 / dpi);
    let (page_w, page_h, draw_w, draw_h) = match ctx.opt("page_size") {
        size @ ("a4" | "letter") => {
            let (pw, ph) = if size == "a4" {
                (595.28, 841.89)
            } else {
                (612.0, 792.0)
            };
            let (pw, ph) = if w > h { (ph, pw) } else { (pw, ph) };
            let margin = 36.0;
            let s = ((pw - 2.0 * margin) / w as f32).min((ph - 2.0 * margin) / h as f32);
            (pw, ph, w as f32 * s, h as f32 * s)
        }
        _ => (img_w_pt, img_h_pt, img_w_pt, img_h_pt),
    };
    let mut content = Content::new();
    content.save_state();
    content.transform([
        draw_w,
        0.0,
        0.0,
        draw_h,
        (page_w - draw_w) / 2.0,
        (page_h - draw_h) / 2.0,
    ]);
    content.x_object(Name(b"Im0"));
    content.restore_state();
    let content_ref = doc.alloc();
    doc.pdf.stream(content_ref, &content.finish());
    let page_ref = doc.alloc();
    let tree = doc.tree;
    let mut page = doc.pdf.page(page_ref);
    page.media_box(Rect::new(0.0, 0.0, page_w, page_h))
        .parent(tree)
        .contents(content_ref);
    page.resources().x_objects().pair(Name(b"Im0"), img_ref);
    page.finish();
    doc.pages.push(page_ref);
    ctx.write_output(&doc.finish())
}

fn deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).expect("in-memory write");
    e.finish().expect("in-memory write")
}

/// Wrap text into lines of at most `cols` characters (tabs expand to 4 spaces).
pub fn wrap_lines(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line: String = raw
            .replace('\t', "    ")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if line.is_empty() {
            out.push(String::new());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        for chunk in chars.chunks(cols.max(1)) {
            out.push(chunk.iter().collect());
        }
    }
    while out.last().is_some_and(String::is_empty) && out.len() > 1 {
        out.pop();
    }
    out
}

fn text_to_pdf(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let face = ttf_parser::Face::parse(crate::assets::DEJAVU_SANS_MONO, 0)
        .map_err(|_| UfcError::internal("bundled font is invalid"))?;
    let upem = face.units_per_em() as f32;
    let adv = face
        .glyph_hor_advance(face.glyph_index('M').unwrap_or_default())
        .unwrap_or(1233) as f32;
    let font_size = ctx.opt_f64("font_size").clamp(6.0, 24.0) as f32;
    let (pw, ph) = if ctx.opt("page_size") == "letter" {
        (612.0, 792.0)
    } else {
        (595.28, 841.89)
    };
    let margin = 50.0;
    let char_w = adv / upem * font_size;
    let leading = font_size * 1.2;
    let cols = ((pw - 2.0 * margin) / char_w).floor() as usize;
    let rows = ((ph - 2.0 * margin) / leading).floor() as usize;
    let lines = wrap_lines(&text, cols);
    let page_count = lines.len().div_ceil(rows).max(1);
    if page_count as u32 > ctx.limits.max_render_pages {
        return Err(UfcError::resource(format!(
            "text needs {page_count} pages; the limit is {}",
            ctx.limits.max_render_pages
        )));
    }

    let mut doc = Doc::new();
    let font_ref = doc.alloc();
    let cid_ref = doc.alloc();
    let desc_ref = doc.alloc();
    let file_ref = doc.alloc();
    let cmap_ref = doc.alloc();
    let mut used = std::collections::BTreeMap::<u16, char>::new();

    let mut page_contents = Vec::new();
    for (pi, chunk) in lines.chunks(rows).enumerate() {
        if pi % 16 == 0 {
            ctx.check_cancel()?;
        }
        let mut c = Content::new();
        c.begin_text();
        c.set_font(Name(b"F0"), font_size);
        c.set_leading(leading);
        c.next_line(margin, ph - margin - font_size);
        for line in chunk {
            let mut bytes = Vec::with_capacity(line.len() * 2);
            for ch in line.chars() {
                let gid = face.glyph_index(ch).map(|g| g.0).unwrap_or(0);
                if gid != 0 {
                    used.entry(gid).or_insert(ch);
                }
                bytes.extend_from_slice(&gid.to_be_bytes());
            }
            c.show(Str(&bytes));
            c.next_line_using_leading();
        }
        c.end_text();
        page_contents.push(c.finish());
    }
    if page_contents.is_empty() {
        page_contents.push(Content::new().finish());
    }
    for data in page_contents {
        let cref = doc.alloc();
        doc.pdf.stream(cref, &data);
        let pref = doc.alloc();
        let tree = doc.tree;
        let mut page = doc.pdf.page(pref);
        page.media_box(Rect::new(0.0, 0.0, pw, ph))
            .parent(tree)
            .contents(cref);
        page.resources().fonts().pair(Name(b"F0"), font_ref);
        page.finish();
        doc.pages.push(pref);
    }

    let base = Name(b"DejaVuSansMono");
    doc.pdf
        .type0_font(font_ref)
        .base_font(base)
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(cid_ref)
        .to_unicode(cmap_ref);
    let dw = adv / upem * 1000.0;
    let mut cid = doc.pdf.cid_font(cid_ref);
    cid.subtype(pdf_writer::types::CidFontType::Type2)
        .base_font(base)
        .system_info(pdf_writer::types::SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        })
        .font_descriptor(desc_ref)
        .default_width(dw);
    cid.cid_to_gid_map_predefined(Name(b"Identity"));
    cid.finish();
    let bbox = face.global_bounding_box();
    let s = 1000.0 / upem;
    doc.pdf
        .font_descriptor(desc_ref)
        .name(base)
        .flags(
            pdf_writer::types::FontFlags::FIXED_PITCH | pdf_writer::types::FontFlags::NON_SYMBOLIC,
        )
        .bbox(Rect::new(
            bbox.x_min as f32 * s,
            bbox.y_min as f32 * s,
            bbox.x_max as f32 * s,
            bbox.y_max as f32 * s,
        ))
        .italic_angle(0.0)
        .ascent(face.ascender() as f32 * s)
        .descent(face.descender() as f32 * s)
        .cap_height(face.capital_height().unwrap_or(face.ascender()) as f32 * s)
        .stem_v(80.0)
        .font_file2(file_ref);
    let font_data = deflate(crate::assets::DEJAVU_SANS_MONO);
    doc.pdf
        .stream(file_ref, &font_data)
        .filter(Filter::FlateDecode)
        .pair(
            Name(b"Length1"),
            crate::assets::DEJAVU_SANS_MONO.len() as i32,
        );
    let mut cmap = pdf_writer::types::UnicodeCmap::new(
        Name(b"Custom"),
        pdf_writer::types::SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"UCS"),
            supplement: 0,
        },
    );
    for (gid, ch) in &used {
        cmap.pair(*gid, *ch);
    }
    doc.pdf.cmap(cmap_ref, &cmap.finish());
    ctx.write_output(&doc.finish())
}

fn svg_to_pdf(ctx: &Ctx) -> Result<()> {
    use usvg045 as usvg;
    let data = ctx.read_input()?;
    let mut opt = usvg::Options {
        resources_dir: None,
        ..Default::default()
    };
    opt.image_href_resolver = usvg::ImageHrefResolver {
        resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
        resolve_string: Box::new(|_, _| None),
    };
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    db.load_font_data(crate::assets::DEJAVU_SANS.to_vec());
    db.load_font_data(crate::assets::DEJAVU_SANS_MONO.to_vec());
    db.set_sans_serif_family("DejaVu Sans");
    db.set_serif_family("DejaVu Sans");
    db.set_monospace_family("DejaVu Sans Mono");
    opt.fontdb = std::sync::Arc::new(db);
    opt.font_family = "DejaVu Sans".into();
    let tree = usvg::Tree::from_data(&data, &opt)
        .map_err(|e| UfcError::invalid(format!("invalid SVG: {e}")))?;
    let pdf = svg2pdf::to_pdf(
        &tree,
        svg2pdf::ConversionOptions::default(),
        svg2pdf::PageOptions::default(),
    )
    .map_err(|e| UfcError::invalid(format!("SVG could not be converted to PDF: {e}")))?;
    ctx.write_output(&pdf)
}

/// Page count according to hayro (a parser independent of the writer).
pub fn pdf_page_count(path: &Path) -> Result<u32> {
    let data = std::fs::read(path).map_err(|e| UfcError::io_at(path, e))?;
    let pdf = hayro::hayro_syntax::Pdf::new(data)
        .map_err(|e| UfcError::validation(format!("output is not a valid PDF: {e:?}")))?;
    Ok(pdf.pages().len() as u32)
}

/// Validation: the output must parse and have at least one page.
pub fn validate_pdf(path: &Path) -> Result<()> {
    let data = std::fs::read(path).map_err(|e| UfcError::io_at(path, e))?;
    let pdf = hayro::hayro_syntax::Pdf::new(data)
        .map_err(|e| UfcError::validation(format!("output is not a valid PDF: {e:?}")))?;
    if pdf.pages().is_empty() {
        return Err(UfcError::validation("output PDF has no pages"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping() {
        let l = wrap_lines("abcdef\n\tx\n", 4);
        assert_eq!(l, vec!["abcd", "ef", "    ", "x"]);
    }
}
