//! Raster image routes (image crate, jxl-oxide) and SVG rasterisation (resvg).

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use image::{DynamicImage, ImageFormat, ImageReader};
use std::io::{BufWriter, Write};

/// Formats the built-in engine decodes.
pub const READ: &[&str] = &[
    "png", "jpeg", "gif", "webp", "tiff", "bmp", "ico", "tga", "qoi", "pnm", "hdr", "exr", "dds",
    "jxl",
];
/// Formats the built-in engine encodes.
pub const WRITE: &[&str] = &[
    "png", "jpeg", "gif", "webp", "tiff", "bmp", "ico", "tga", "qoi", "pnm", "hdr", "exr", "avif",
];

fn lossy_target(to: &str) -> bool {
    matches!(to, "jpeg" | "avif")
}

/// Options shared by every raster output.
pub fn output_options(to: &str) -> Vec<OptionSpec> {
    let mut o = Vec::new();
    match to {
        "jpeg" => o.push(OptionSpec::int(
            "quality",
            "Quality",
            1,
            100,
            90,
            "JPEG quality (higher is larger and better)",
        )),
        "avif" => {
            o.push(OptionSpec::int(
                "quality",
                "Quality",
                1,
                100,
                80,
                "AVIF quality (higher is larger and better)",
            ));
            o.push(
                OptionSpec::int(
                    "speed",
                    "Encoder speed",
                    1,
                    10,
                    6,
                    "1 = slowest/smallest, 10 = fastest",
                )
                .advanced(),
            );
        }
        "png" => o.push(
            OptionSpec::choice(
                "compression",
                "Compression",
                &["fast", "default", "best"],
                "default",
                "PNG compression effort",
            )
            .advanced(),
        ),
        _ => {}
    }
    o.push(
        OptionSpec::int(
            "max_width",
            "Max width",
            0,
            65_535,
            0,
            "Downscale to at most this width (0 = keep)",
        )
        .advanced(),
    );
    o.push(
        OptionSpec::int(
            "max_height",
            "Max height",
            0,
            65_535,
            0,
            "Downscale to at most this height (0 = keep)",
        )
        .advanced(),
    );
    o
}

pub fn register(routes: &mut Vec<Route>) {
    for &from in READ {
        for &to in WRITE {
            if from == to {
                continue;
            }
            let multi = matches!(from, "gif" | "webp" | "tiff" | "ico");
            let hdr_src = matches!(from, "hdr" | "exr");
            let fidelity = if lossy_target(to) || (hdr_src && !matches!(to, "hdr" | "exr" | "tiff"))
            {
                Fidelity::Lossy
            } else if multi {
                Fidelity::Partial
            } else {
                Fidelity::Lossless
            };
            let mut desc = format!("Decodes the {from} image and re-encodes it as {to}.");
            if multi {
                desc.push_str(" Animated or multi-image inputs: the first frame/image only.");
            }
            match to {
                "jpeg" | "pnm" => desc.push_str(" Transparency is flattened onto white."),
                "ico" => desc.push_str(" Images larger than 256×256 are scaled down to fit."),
                "webp" => desc.push_str(" WebP output is lossless."),
                "gif" => desc.push_str(" Colours are quantised to a 256-colour palette."),
                _ => {}
            }
            desc.push_str(" Metadata (EXIF, ICC) is not copied.");
            let fidelity = if to == "gif" && fidelity == Fidelity::Lossless {
                Fidelity::Lossy
            } else {
                fidelity
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert)
                    .describe(desc)
                    .fidelity(fidelity)
                    .options(output_options(to))
                    .validate(Validation::ImageDecode)
                    .fixture(from)
                    .cost(if to == "avif" { 30 } else { 5 })
                    .build(),
            );
        }
    }
    for &to in WRITE {
        let mut opts = vec![OptionSpec::float(
            "scale",
            "Scale",
            0.05,
            32.0,
            1.0,
            "Render scale relative to the SVG's size",
        )];
        opts.extend(output_options(to));
        routes.push(
            RouteBuilder::new("svg", to, EngineKind::Builtin, convert_svg)
                .describe(format!(
                    "Renders the SVG with resvg and encodes the raster as {to}. External file and network references are not loaded; text uses system fonts or the bundled DejaVu fonts."
                ))
                .fidelity(Fidelity::Lossy)
                .options(opts)
                .validate(Validation::ImageDecode)
                .fixture("svg")
                .cost(8)
                .build(),
        );
    }
}

pub fn image_format(id: &str) -> Option<ImageFormat> {
    Some(match id {
        "png" => ImageFormat::Png,
        "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::WebP,
        "tiff" => ImageFormat::Tiff,
        "bmp" => ImageFormat::Bmp,
        "ico" => ImageFormat::Ico,
        "tga" => ImageFormat::Tga,
        "qoi" => ImageFormat::Qoi,
        "pnm" => ImageFormat::Pnm,
        "hdr" => ImageFormat::Hdr,
        "exr" => ImageFormat::OpenExr,
        "dds" => ImageFormat::Dds,
        "avif" => ImageFormat::Avif,
        _ => return None,
    })
}

fn limits(ctx: &Ctx) -> image::Limits {
    let mut l = image::Limits::default();
    let side = (ctx.limits.max_image_pixels as f64).sqrt().ceil() as u32;
    l.max_image_width = Some(side.saturating_mul(4).max(1));
    l.max_image_height = Some(side.saturating_mul(4).max(1));
    l.max_alloc = Some(ctx.limits.max_alloc_bytes);
    l
}

pub fn decode(ctx: &Ctx, from: &str) -> Result<DynamicImage> {
    if from == "jxl" {
        let file = std::fs::File::open(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
        let dec = jxl_oxide::integration::JxlDecoder::new(file)
            .map_err(|e| UfcError::invalid(format!("could not decode JPEG XL: {e}")))?;
        let (w, h) = image::ImageDecoder::dimensions(&dec);
        check_pixels(ctx, w, h)?;
        return Ok(DynamicImage::from_decoder(dec)?);
    }
    let fmt =
        image_format(from).ok_or_else(|| UfcError::unsupported(format!("cannot decode {from}")))?;
    let mut probe = ImageReader::open(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    probe.set_format(fmt);
    let (w, h) = probe.into_dimensions()?;
    check_pixels(ctx, w, h)?;
    let mut reader = ImageReader::open(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    reader.set_format(fmt);
    reader.limits(limits(ctx));
    Ok(reader.decode()?)
}

fn check_pixels(ctx: &Ctx, w: u32, h: u32) -> Result<()> {
    let px = w as u64 * h as u64;
    if px > ctx.limits.max_image_pixels {
        return Err(UfcError::resource(format!(
            "image is {w}×{h} ({} MP); the safety limit is {} MP (Settings → Limits)",
            px / 1_000_000,
            ctx.limits.max_image_pixels / 1_000_000
        )));
    }
    if w == 0 || h == 0 {
        return Err(UfcError::invalid("image has zero size"));
    }
    Ok(())
}

fn flatten_on_white(img: &DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        for c in 0..3 {
            o[c] = ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

fn apply_resize(ctx: &Ctx, img: DynamicImage) -> DynamicImage {
    let mw = ctx.opt_i64("max_width").max(0) as u32;
    let mh = ctx.opt_i64("max_height").max(0) as u32;
    if mw == 0 && mh == 0 {
        return img;
    }
    let (w, h) = (img.width(), img.height());
    let mw = if mw == 0 { w } else { mw.min(w) };
    let mh = if mh == 0 { h } else { mh.min(h) };
    if mw == w && mh == h {
        return img;
    }
    img.resize(mw, mh, image::imageops::FilterType::Lanczos3)
}

/// Encode `img` to `ctx.output` as `to`, honouring the route's options.
fn is_float(img: &DynamicImage) -> bool {
    matches!(
        img,
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)
    )
}

fn linear_to_srgb(v: f32) -> f32 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Moves between scene-linear float images (HDR, EXR) and display-referred
/// sRGB images: values are clipped to [0, 1] and gamma-encoded on the way
/// down (no tone mapping), and linearised on the way up.
fn match_transfer(img: DynamicImage, to: &str) -> DynamicImage {
    let float_target = matches!(to, "hdr" | "exr");
    if is_float(&img) && !float_target && to != "tiff" {
        let mut f = img.to_rgba32f();
        for p in f.pixels_mut() {
            for c in &mut p.0[..3] {
                *c = linear_to_srgb(*c);
            }
            p.0[3] = p.0[3].clamp(0.0, 1.0);
        }
        let has_alpha = img.color().has_alpha();
        let d = DynamicImage::ImageRgba32F(f);
        if has_alpha {
            DynamicImage::ImageRgba16(d.to_rgba16())
        } else {
            DynamicImage::ImageRgb16(d.to_rgb16())
        }
    } else if !is_float(&img) && float_target {
        let mut f = img.to_rgba32f();
        for p in f.pixels_mut() {
            for c in &mut p.0[..3] {
                *c = srgb_to_linear(*c);
            }
        }
        let d = DynamicImage::ImageRgba32F(f);
        if img.color().has_alpha() {
            d
        } else {
            DynamicImage::ImageRgb32F(d.to_rgb32f())
        }
    } else {
        img
    }
}

pub fn encode(ctx: &Ctx, img: DynamicImage, to: &str) -> Result<()> {
    let img = match_transfer(apply_resize(ctx, img), to);
    ctx.check_cancel()?;
    let file = std::fs::File::create(ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
    let mut w = BufWriter::new(file);
    match to {
        "jpeg" => {
            let q = ctx.opt_i64("quality").clamp(1, 100) as u8;
            let rgb = flatten_on_white(&img);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, q).encode_image(&rgb)?;
        }
        "png" => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            let ct = match ctx.opt("compression") {
                "fast" => CompressionType::Fast,
                "best" => CompressionType::Best,
                _ => CompressionType::Default,
            };
            img.write_with_encoder(PngEncoder::new_with_quality(
                &mut w,
                ct,
                FilterType::Adaptive,
            ))?;
        }
        "avif" => {
            let q = ctx.opt_i64("quality").clamp(1, 100) as u8;
            let s = ctx.opt_i64("speed").clamp(1, 10) as u8;
            let rgba = DynamicImage::ImageRgba8(img.to_rgba8());
            rgba.write_with_encoder(image::codecs::avif::AvifEncoder::new_with_speed_quality(
                &mut w, s, q,
            ))?;
        }
        "ico" => {
            let img = if img.width() > 256 || img.height() > 256 {
                img.resize(256, 256, image::imageops::FilterType::Lanczos3)
            } else {
                img
            };
            DynamicImage::ImageRgba8(img.to_rgba8()).write_to(&mut w, ImageFormat::Ico)?;
        }
        "pnm" => {
            DynamicImage::ImageRgb8(flatten_on_white(&img)).write_to(&mut w, ImageFormat::Pnm)?
        }
        "hdr" => DynamicImage::ImageRgb32F(img.to_rgb32f()).write_to(&mut w, ImageFormat::Hdr)?,
        "exr" => {
            let conv = if img.color().has_alpha() {
                DynamicImage::ImageRgba32F(img.to_rgba32f())
            } else {
                DynamicImage::ImageRgb32F(img.to_rgb32f())
            };
            conv.write_to(&mut w, ImageFormat::OpenExr)?
        }
        "gif" | "webp" | "qoi" | "tga" | "bmp" => {
            let conv = if img.color().has_alpha() {
                DynamicImage::ImageRgba8(img.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(img.to_rgb8())
            };
            let conv = if to == "gif" {
                DynamicImage::ImageRgba8(conv.to_rgba8())
            } else {
                conv
            };
            conv.write_to(&mut w, image_format(to).unwrap())?
        }
        "tiff" => {
            let conv = match img {
                DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
                    DynamicImage::ImageRgba32F(img.to_rgba32f())
                }
                DynamicImage::ImageLuma16(_)
                | DynamicImage::ImageLumaA16(_)
                | DynamicImage::ImageRgb16(_)
                | DynamicImage::ImageRgba16(_) => {
                    if img.color().has_alpha() {
                        DynamicImage::ImageRgba16(img.to_rgba16())
                    } else {
                        DynamicImage::ImageRgb16(img.to_rgb16())
                    }
                }
                other => {
                    if other.color().has_alpha() {
                        DynamicImage::ImageRgba8(other.to_rgba8())
                    } else {
                        DynamicImage::ImageRgb8(other.to_rgb8())
                    }
                }
            };
            conv.write_to(&mut w, ImageFormat::Tiff)?
        }
        other => return Err(UfcError::unsupported(format!("cannot encode {other}"))),
    }
    w.flush().map_err(|e| UfcError::io_at(ctx.output, e))?;
    Ok(())
}

fn convert(ctx: &Ctx) -> Result<()> {
    (ctx.progress)(None);
    let img = decode(ctx, ctx.route.from)?;
    ctx.check_cancel()?;
    encode(ctx, img, ctx.route.to)
}

/// Font resolver with system fonts plus the bundled DejaVu faces (loaded once).
fn font_resolver() -> &'static resvg::usvg::FontdbResolver {
    static R: std::sync::OnceLock<resvg::usvg::FontdbResolver> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        resvg::usvg::FontdbResolver::new(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.load_font_data(crate::assets::DEJAVU_SANS.to_vec());
            db.load_font_data(crate::assets::DEJAVU_SANS_MONO.to_vec());
            db.set_sans_serif_family("DejaVu Sans");
            db.set_serif_family("DejaVu Sans");
            db.set_monospace_family("DejaVu Sans Mono");
            db
        })
    })
}

/// Parse SVG bytes with external resource loading disabled: only `data:` URLs
/// are resolved; files and network URLs referenced by the SVG are ignored.
pub fn parse_svg_bytes(data: &[u8]) -> Result<resvg::usvg::Tree> {
    let opt = resvg::usvg::Options {
        resources_dir: None,
        font_family: "DejaVu Sans".into(),
        ..Default::default()
    };
    let resolvers = resvg::usvg::Resolvers {
        image_href: resvg::usvg::ImageHrefResolver {
            resolve_data: resvg::usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: font_resolver(),
    };
    resvg::usvg::Tree::from_data(data, &opt, &resolvers)
        .map_err(|e| UfcError::invalid(format!("invalid SVG: {e}")))
}

pub fn parse_svg(ctx: &Ctx) -> Result<resvg::usvg::Tree> {
    parse_svg_bytes(&ctx.read_input()?)
}

fn convert_svg(ctx: &Ctx) -> Result<()> {
    let tree = parse_svg(ctx)?;
    let scale = ctx.opt_f64("scale").clamp(0.05, 32.0) as f32;
    let size = tree
        .size()
        .to_int_size()
        .scale_by(scale)
        .ok_or_else(|| UfcError::invalid("SVG has no size"))?;
    check_pixels(ctx, size.width(), size.height())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or_else(|| UfcError::resource("could not allocate render surface"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    ctx.check_cancel()?;
    // tiny-skia stores premultiplied RGBA; convert to straight alpha.
    let mut rgba = image::RgbaImage::new(size.width(), size.height());
    for (dst, src) in rgba.pixels_mut().zip(pixmap.pixels()) {
        let c = src.demultiply();
        *dst = image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    encode(ctx, DynamicImage::ImageRgba8(rgba), ctx.route.to)
}
