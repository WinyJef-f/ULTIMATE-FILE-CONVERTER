//! Experimental routes (off by default; ENGINE.md "Experimental transformations").
//! Each route documents its exact semantics. The byte representations are
//! reversible and verified by round trip before an output is committed.
//!
//! Byte container header (PNG pixels and WAV samples share it), little-endian:
//! ```text
//! offset size field
//! 0      4    magic "UFCB"
//! 4      1    version (1)
//! 5      1    flags (0)
//! 6      2    file-name length N (≤ 255)
//! 8      8    payload length L
//! 16     32   SHA-256 of the payload
//! 48     N    original file name (UTF-8)
//! 48+N   L    payload
//! ```
//! PNG: the header+payload bytes fill 8-bit RGBA pixels in raster order
//! (4 bytes per pixel), zero-padded; width = ceil(sqrt(pixels)).
//! WAV: each byte is one unsigned 8-bit mono sample.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use sha2::{Digest, Sha256};
use std::f64::consts::PI;
use std::path::Path;

const MAGIC: &[u8; 4] = b"UFCB";
const VERSION: u8 = 1;
const HEADER: usize = 48;

pub fn register(routes: &mut Vec<Route>) {
    routes.push(
        RouteBuilder::new("txt", "png", EngineKind::Builtin, txt_to_png)
            .experimental("txt-to-png")
            .describe("Renders the text as an image with the bundled DejaVu Sans Mono font: black on white, wrapped at the given width, paginated (page 0 = all pages stacked). Text that the font lacks (e.g. CJK) shows as boxes.")
            .fidelity(Fidelity::Representation)
            .options(vec![
                OptionSpec::int("page", "Page", 0, 100_000, 0, "Page to render (0 = all pages in one image)"),
                OptionSpec::int("columns", "Characters per line", 20, 300, 100, "Wrap width"),
                OptionSpec::int("lines_per_page", "Lines per page", 10, 500, 60, "Page length"),
                OptionSpec::float("font_size", "Font size (px)", 8.0, 72.0, 16.0, "Glyph size in pixels"),
            ])
            .validate(Validation::ImageDecode)
            .fixture("txt")
            .cost(10)
            .build(),
    );
    routes.push(
        RouteBuilder::new("png", "mp4", EngineKind::Ffmpeg, png_to_mp4)
            .experimental("png-to-mp4")
            .describe("Creates an H.264 MP4 video that shows the still image for the chosen duration (silent).")
            .fidelity(Fidelity::Representation)
            .options(vec![
                OptionSpec::float("duration", "Duration (s)", 0.5, 3600.0, 5.0, "Clip length"),
                OptionSpec::int("fps", "Frame rate", 1, 60, 25, "Frames per second"),
            ])
            .validate(Validation::MediaProbe)
            .fixture("png")
            .cost(30)
            .build(),
    );
    let sonify_opts = || {
        vec![
            OptionSpec::float(
                "duration",
                "Duration (s)",
                0.5,
                600.0,
                5.0,
                "Length of the sound",
            ),
            OptionSpec::int(
                "min_freq",
                "Lowest frequency (Hz)",
                20,
                2000,
                100,
                "Frequency of the bottom row",
            ),
            OptionSpec::int(
                "max_freq",
                "Highest frequency (Hz)",
                1000,
                20000,
                8000,
                "Frequency of the top row",
            ),
        ]
    };
    let sonify_desc = "Deterministic sonification: the image is read left to right as time; each of 128 rows is a sine tone on a logarithmic frequency scale (top = high), with loudness from pixel brightness. The spectrogram route turns the result back into a picture resembling the image. Not reversible.";
    routes.push(
        RouteBuilder::new("png", "wav", EngineKind::Builtin, png_to_wav)
            .experimental("png-to-wav")
            .describe(sonify_desc)
            .fidelity(Fidelity::Representation)
            .options(sonify_opts())
            .validate(Validation::AudioDecode)
            .fixture("png")
            .cost(15)
            .build(),
    );
    let mut mp3_opts = sonify_opts();
    mp3_opts.push(OptionSpec::int(
        "bitrate",
        "Bitrate (kbit/s)",
        64,
        320,
        192,
        "MP3 bitrate",
    ));
    routes.push(
        RouteBuilder::new("png", "mp3", EngineKind::Ffmpeg, png_to_mp3)
            .experimental("png-to-mp3")
            .describe(format!("{sonify_desc} Encoded as MP3 with FFmpeg."))
            .fidelity(Fidelity::Representation)
            .options(mp3_opts)
            .validate(Validation::AudioDecode)
            .fixture("png")
            .cost(20)
            .build(),
    );
    routes.push(
        RouteBuilder::new("wav", "png", EngineKind::Builtin, spectrogram)
            .experimental("audio-to-png")
            .describe("Draws a spectrogram of the audio: time left to right, frequency bottom to top (logarithmic by default), brightness = level in dB (short-time Fourier transform, Hann window). Other audio formats are decoded to WAV first.")
            .fidelity(Fidelity::Representation)
            .options(vec![
                OptionSpec::int("width", "Width", 64, 8192, 1024, "Image width in pixels"),
                OptionSpec::int("height", "Height", 64, 4096, 512, "Image height in pixels"),
                OptionSpec::choice("scale", "Frequency scale", &["log", "linear"], "log", "Frequency axis"),
                OptionSpec::int("range_db", "Dynamic range (dB)", 30, 140, 90, "Levels below this are black").advanced(),
            ])
            .validate(Validation::ImageDecode)
            .fixture("wav")
            .cost(15)
            .build(),
    );
    routes.push(
        RouteBuilder::new("bin", "png", EngineKind::Builtin, bytes_to_png)
            .experimental("bytes-to-png")
            .describe("Packs the file's exact bytes into the pixels of a lossless PNG with a versioned header (name, length, SHA-256). Reversible with exp-png-to-bytes. The image looks like noise; recompressing it lossily destroys the data.")
            .fidelity(Fidelity::Representation)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("bin")
            .cost(8)
            .build(),
    );
    routes.push(
        RouteBuilder::new("png", "bin", EngineKind::Builtin, png_to_bytes)
            .experimental("png-to-bytes")
            .describe("Recovers the original bytes from a PNG made by exp-bytes-to-png, verifying length and SHA-256. The original file name is reported as a warning.")
            .fidelity(Fidelity::Representation)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("png-packed")
            .cost(8)
            .build(),
    );
    routes.push(
        RouteBuilder::new("bin", "wav", EngineKind::Builtin, bytes_to_wav)
            .experimental("bytes-to-wav")
            .describe("Stores the file's exact bytes as unsigned 8-bit mono PCM samples (one byte per sample) after a versioned header. Reversible with exp-wav-to-bytes as long as the WAV is not re-encoded or edited. Played back it sounds like noise; mind the volume.")
            .fidelity(Fidelity::Representation)
            .reversible()
            .options(vec![OptionSpec::choice("sample_rate", "Sample rate", &["8000", "22050", "44100", "48000"], "44100", "Playback rate (does not change the data)")])
            .validate(Validation::RoundTrip)
            .fixture("bin")
            .cost(6)
            .build(),
    );
    routes.push(
        RouteBuilder::new("wav", "bin", EngineKind::Builtin, wav_to_bytes)
            .experimental("wav-to-bytes")
            .describe("Recovers the original bytes from a WAV made by exp-bytes-to-wav, verifying length and SHA-256.")
            .fidelity(Fidelity::Representation)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("wav-packed")
            .cost(6)
            .build(),
    );
    routes.push(
        RouteBuilder::new("bin", "zip", EngineKind::Builtin, bytes_to_zip)
            .experimental("bytes-to-zip")
            .describe("Stores the file unchanged inside a ZIP archive (Deflate-compressed). Any unzip tool restores it exactly.")
            .fidelity(Fidelity::Lossless)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("bin")
            .cost(5)
            .build(),
    );
    routes.push(
        RouteBuilder::new("bin", "txt", EngineKind::Builtin, bytes_to_txt)
            .experimental("bytes-to-txt")
            .describe("Encodes the file as Base64 text (76-character lines) after a short manifest with the file name, size and SHA-256. Reversible with exp-txt-to-bytes or any Base64 decoder (skip the manifest).")
            .fidelity(Fidelity::Representation)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("bin")
            .cost(4)
            .build(),
    );
    routes.push(
        RouteBuilder::new("txt", "bin", EngineKind::Builtin, txt_to_bytes)
            .experimental("txt-to-bytes")
            .describe("Decodes a Base64 manifest file made by exp-bytes-to-txt back into the original bytes, verifying size and SHA-256.")
            .fidelity(Fidelity::Representation)
            .reversible()
            .validate(Validation::RoundTrip)
            .fixture("txt-packed")
            .cost(4)
            .build(),
    );
}

// ------------------------------------------------------------ byte header

fn input_name(ctx: &Ctx) -> String {
    let n = ctx
        .input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut s = String::new();
    for c in n.chars() {
        if s.len() + c.len_utf8() > 255 {
            break;
        }
        s.push(c);
    }
    s
}

pub fn pack(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + name.len() + payload.len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.push(0);
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&Sha256::digest(payload));
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(payload);
    out
}

/// Returns (name, payload) after verifying length and checksum.
pub fn unpack(data: &[u8]) -> Result<(String, Vec<u8>)> {
    let bad = |m: &str| UfcError::invalid(format!("not a UFC byte container: {m}"));
    if data.len() < HEADER || &data[0..4] != MAGIC {
        return Err(bad(
            "missing UFCB header (was this file made by an exp-bytes-to-* route?)",
        ));
    }
    if data[4] != VERSION {
        return Err(bad(&format!("unsupported container version {}", data[4])));
    }
    let name_len = u16::from_le_bytes([data[6], data[7]]) as usize;
    let len = u64::from_le_bytes(data[8..16].try_into().unwrap()) as usize;
    let start = HEADER + name_len;
    let end = start.checked_add(len).ok_or_else(|| bad("bad length"))?;
    if name_len > 255 || data.len() < end {
        return Err(bad("data is truncated"));
    }
    let payload = &data[start..end];
    if Sha256::digest(payload).as_slice() != &data[16..48] {
        return Err(bad("checksum mismatch: the data was modified"));
    }
    let name = String::from_utf8_lossy(&data[HEADER..start]).into_owned();
    Ok((name, payload.to_vec()))
}

fn bytes_to_png(ctx: &Ctx) -> Result<()> {
    let data = pack(&input_name(ctx), &ctx.read_input()?);
    let pixels = data.len().div_ceil(4).max(1) as u64;
    if pixels > ctx.limits.max_image_pixels {
        return Err(UfcError::resource(
            "file is too large to pack into an image under the pixel limit",
        ));
    }
    let w = (pixels as f64).sqrt().ceil() as u32;
    let h = pixels.div_ceil(w as u64) as u32;
    let mut buf = data;
    buf.resize((w as usize) * (h as usize) * 4, 0);
    let img =
        image::RgbaImage::from_raw(w, h, buf).ok_or_else(|| UfcError::internal("buffer size"))?;
    img.save_with_format(ctx.output, image::ImageFormat::Png)?;
    Ok(())
}

fn png_payload(path: &Path, limits: &crate::config::Limits) -> Result<(String, Vec<u8>)> {
    let mut r = image::ImageReader::open(path).map_err(|e| UfcError::io_at(path, e))?;
    r.set_format(image::ImageFormat::Png);
    let mut l = image::Limits::default();
    l.max_alloc = Some(limits.max_alloc_bytes);
    r.limits(l);
    let img = r.decode()?;
    if !matches!(img, image::DynamicImage::ImageRgba8(_)) {
        return Err(UfcError::invalid(
            "not a UFC byte container: expected an 8-bit RGBA PNG",
        ));
    }
    unpack(img.as_bytes())
}

fn png_to_bytes(ctx: &Ctx) -> Result<()> {
    let (name, payload) = png_payload(ctx.input, ctx.limits)?;
    ctx.warn(format!("original file name: {name}"));
    ctx.write_output(&payload)
}

fn bytes_to_wav(ctx: &Ctx) -> Result<()> {
    let data = pack(&input_name(ctx), &ctx.read_input()?);
    let rate: u32 = ctx.opt("sample_rate").parse().unwrap_or(44_100);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 8,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(ctx.output, spec)
        .map_err(|e| UfcError::internal(e.to_string()))?;
    for (i, b) in data.iter().enumerate() {
        if i % (1 << 20) == 0 {
            ctx.check_cancel()?;
        }
        // hound takes signed samples for 8-bit and writes them offset by 128, so the stored byte equals `b`.
        w.write_sample((*b as i16 - 128) as i8)
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    w.finalize().map_err(|e| UfcError::internal(e.to_string()))
}

fn wav_payload(path: &Path) -> Result<(String, Vec<u8>)> {
    let r =
        hound::WavReader::open(path).map_err(|e| UfcError::invalid(format!("invalid WAV: {e}")))?;
    let s = r.spec();
    if s.bits_per_sample != 8 || s.channels != 1 || s.sample_format != hound::SampleFormat::Int {
        return Err(UfcError::invalid(
            "not a UFC byte container: expected 8-bit mono PCM",
        ));
    }
    let bytes: Vec<u8> = r
        .into_samples::<i8>()
        .map(|x| x.map(|v| (v as i16 + 128) as u8))
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| UfcError::invalid(format!("invalid WAV samples: {e}")))?;
    unpack(&bytes)
}

fn wav_to_bytes(ctx: &Ctx) -> Result<()> {
    let (name, payload) = wav_payload(ctx.input)?;
    ctx.warn(format!("original file name: {name}"));
    ctx.write_output(&payload)
}

fn bytes_to_zip(ctx: &Ctx) -> Result<()> {
    super::archive::zip_single(ctx.input, &input_name(ctx), ctx.output)
}

fn bytes_to_txt(ctx: &Ctx) -> Result<()> {
    use base64::Engine;
    let payload = ctx.read_input()?;
    let name = input_name(ctx).replace(['\n', '\r'], " ");
    let b64 = base64::engine::general_purpose::STANDARD.encode(&payload);
    let mut out = format!(
        "UFC-BASE64 1\nname: {name}\nsize: {}\nsha256: {}\n\n",
        payload.len(),
        hex(&Sha256::digest(&payload))
    );
    for chunk in b64.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    ctx.write_output(out.as_bytes())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn txt_payload(text: &str) -> Result<(String, Vec<u8>)> {
    use base64::Engine;
    let bad = |m: &str| UfcError::invalid(format!("not a UFC Base64 manifest: {m}"));
    let (head, body) = text
        .split_once("\n\n")
        .ok_or_else(|| bad("missing manifest"))?;
    let mut lines = head.lines();
    if lines.next() != Some("UFC-BASE64 1") {
        return Err(bad("missing 'UFC-BASE64 1' first line"));
    }
    let (mut name, mut size, mut sum) = (String::new(), None, None);
    for l in lines {
        if let Some(v) = l.strip_prefix("name: ") {
            name = v.to_string();
        } else if let Some(v) = l.strip_prefix("size: ") {
            size = v.trim().parse::<usize>().ok();
        } else if let Some(v) = l.strip_prefix("sha256: ") {
            sum = Some(v.trim().to_string());
        }
    }
    let clean: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let payload = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .map_err(|e| bad(&e.to_string()))?;
    if Some(payload.len()) != size {
        return Err(bad("size mismatch"));
    }
    if sum.as_deref() != Some(hex(&Sha256::digest(&payload)).as_str()) {
        return Err(bad("checksum mismatch: the data was modified"));
    }
    Ok((name, payload))
}

fn txt_to_bytes(ctx: &Ctx) -> Result<()> {
    let (name, payload) = txt_payload(&ctx.read_input_text()?)?;
    ctx.warn(format!("original file name: {name}"));
    ctx.write_output(&payload)
}

/// Round-trip validation for reversible routes.
pub fn validate_roundtrip(format: &str, out: &Path, input: &Path) -> Result<()> {
    let limits = crate::config::Limits::default();
    let v = |e: UfcError| UfcError::validation(format!("round-trip check failed: {}", e.message));
    let original = || std::fs::read(input).map_err(|e| UfcError::io_at(input, e));
    let recovered = match format {
        "png" => png_payload(out, &limits).map_err(v)?.1,
        "wav" => wav_payload(out).map_err(v)?.1,
        "txt" => {
            txt_payload(&std::fs::read_to_string(out).map_err(|e| UfcError::io_at(out, e))?)
                .map_err(v)?
                .1
        }
        "zip" => {
            let f = std::fs::File::open(out).map_err(|e| UfcError::io_at(out, e))?;
            let mut z = zip::ZipArchive::new(f).map_err(|e| v(UfcError::invalid(e.to_string())))?;
            let mut e = z
                .by_index(0)
                .map_err(|e| v(UfcError::invalid(e.to_string())))?;
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut e, &mut buf)
                .map_err(|e| v(UfcError::invalid(e.to_string())))?;
            buf
        }
        // Decoding routes verified the embedded SHA-256 while converting.
        "bin" => return Ok(()),
        _ => {
            return Err(UfcError::internal(format!(
                "no round-trip check for {format}"
            )));
        }
    };
    if recovered != original()? {
        return Err(UfcError::validation(
            "round-trip check failed: recovered bytes differ from the input",
        ));
    }
    Ok(())
}

// ------------------------------------------------------------ text render

fn txt_to_png(ctx: &Ctx) -> Result<()> {
    use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
    let text = ctx.read_input_text()?;
    let font = FontRef::try_from_slice(crate::assets::DEJAVU_SANS_MONO)
        .map_err(|_| UfcError::internal("bundled font invalid"))?;
    let px = ctx.opt_f64("font_size").clamp(8.0, 72.0) as f32;
    let scaled = font.as_scaled(PxScale::from(px));
    let adv = scaled.h_advance(font.glyph_id('M')).ceil() as u32;
    let line_h = (px * 1.3).ceil() as u32;
    let cols = ctx.opt_i64("columns").clamp(20, 300) as usize;
    let per_page = ctx.opt_i64("lines_per_page").clamp(10, 500) as usize;
    let lines = super::pdf::wrap_lines(&text, cols);
    let pages: Vec<&[String]> = lines.chunks(per_page).collect();
    let page = ctx.opt_i64("page").max(0) as usize;
    if pages.len() as u32 > ctx.limits.max_render_pages {
        return Err(UfcError::resource(format!(
            "text has {} pages; the limit is {}",
            pages.len(),
            ctx.limits.max_render_pages
        )));
    }
    let selected: Vec<&[String]> =
        if page == 0 {
            pages.clone()
        } else {
            vec![*pages.get(page - 1).ok_or_else(|| {
                UfcError::invalid(format!("the text has {} page(s)", pages.len()))
            })?]
        };
    let margin = (px * 2.0) as u32;
    let page_h = margin * 2 + per_page as u32 * line_h;
    let width = margin * 2 + cols as u32 * adv;
    let height = page_h * selected.len().max(1) as u32;
    if width as u64 * height as u64 > ctx.limits.max_image_pixels {
        return Err(UfcError::resource(
            "rendered text exceeds the image pixel limit; render single pages or a smaller font",
        ));
    }
    let mut img = image::GrayImage::from_pixel(width, height, image::Luma([255]));
    for (pi, pg) in selected.iter().enumerate() {
        ctx.check_cancel()?;
        let top = pi as u32 * page_h;
        if pi > 0 {
            for x in 0..width {
                img.put_pixel(x, top, image::Luma([200]));
            }
        }
        for (li, line) in pg.iter().enumerate() {
            let baseline = top as f32 + margin as f32 + li as f32 * line_h as f32 + scaled.ascent();
            for (ci, ch) in line.chars().enumerate() {
                let g = font.glyph_id(ch).with_scale_and_position(
                    PxScale::from(px),
                    ab_glyph::point(margin as f32 + (ci as u32 * adv) as f32, baseline),
                );
                if let Some(o) = font.outline_glyph(g) {
                    let b = o.px_bounds();
                    o.draw(|x, y, c| {
                        let (xx, yy) = (b.min.x as i32 + x as i32, b.min.y as i32 + y as i32);
                        if xx >= 0 && yy >= 0 && (xx as u32) < width && (yy as u32) < height {
                            let p = img.get_pixel_mut(xx as u32, yy as u32);
                            p[0] = p[0].min((255.0 * (1.0 - c.clamp(0.0, 1.0))) as u8);
                        }
                    });
                }
            }
        }
    }
    image::DynamicImage::ImageLuma8(img).save_with_format(ctx.output, image::ImageFormat::Png)?;
    Ok(())
}

// ------------------------------------------------------------ sonification

const ROWS: usize = 128;

fn sonify(ctx: &Ctx) -> Result<(Vec<i16>, u32)> {
    let img = super::image::decode(ctx, "png")?.to_luma8();
    let duration = ctx.opt_f64("duration").clamp(0.5, 600.0);
    let (fmin, fmax) = (
        ctx.opt_i64("min_freq").max(20) as f64,
        ctx.opt_i64("max_freq").max(1000) as f64,
    );
    if fmin >= fmax {
        return Err(UfcError::invalid("min_freq must be below max_freq"));
    }
    let rate = 44_100u32;
    let cols = img.width().clamp(1, 2048);
    let small = image::imageops::resize(
        &img,
        cols,
        ROWS as u32,
        image::imageops::FilterType::Triangle,
    );
    let total = (duration * rate as f64) as usize;
    let freqs: Vec<f64> = (0..ROWS)
        .map(|r| fmin * (fmax / fmin).powf((ROWS - 1 - r) as f64 / (ROWS - 1) as f64))
        .collect();
    let mut phase = vec![0.0f64; ROWS];
    let mut out = Vec::with_capacity(total);
    let mut amps = vec![0.0f64; ROWS];
    let mut peak = 1e-9f64;
    let mut raw = Vec::with_capacity(total);
    for n in 0..total {
        if n % 44_100 == 0 {
            ctx.check_cancel()?;
            (ctx.progress)(Some(n as f32 / total as f32));
        }
        let col = ((n as f64 / total as f64) * cols as f64) as u32;
        let col = col.min(cols - 1);
        for (r, a) in amps.iter_mut().enumerate() {
            let target = (small.get_pixel(col, r as u32)[0] as f64 / 255.0).powi(2);
            *a += (target - *a) * 0.002; // ~10 ms smoothing avoids clicks
        }
        let mut s = 0.0;
        for r in 0..ROWS {
            if amps[r] > 1e-4 {
                s += amps[r] * phase[r].sin();
            }
            phase[r] += 2.0 * PI * freqs[r] / rate as f64;
            if phase[r] > 2.0 * PI {
                phase[r] -= 2.0 * PI;
            }
        }
        peak = peak.max(s.abs());
        raw.push(s);
    }
    for s in raw {
        out.push((s / peak * 0.8 * i16::MAX as f64) as i16);
    }
    Ok((out, rate))
}

fn png_to_wav(ctx: &Ctx) -> Result<()> {
    let (samples, rate) = sonify(ctx)?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(ctx.output, spec)
        .map_err(|e| UfcError::internal(e.to_string()))?;
    for s in samples {
        w.write_sample(s)
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    w.finalize().map_err(|e| UfcError::internal(e.to_string()))
}

fn png_to_mp3(ctx: &Ctx) -> Result<()> {
    let wav = ctx.work_dir.join("sonified.wav");
    let (samples, rate) = sonify(ctx)?;
    {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w =
            hound::WavWriter::create(&wav, spec).map_err(|e| UfcError::internal(e.to_string()))?;
        for s in samples {
            w.write_sample(s)
                .map_err(|e| UfcError::internal(e.to_string()))?;
        }
        w.finalize()
            .map_err(|e| UfcError::internal(e.to_string()))?;
    }
    if !ctx.engines.has_ffmpeg_encoder("libmp3lame") {
        return Err(UfcError::dependency(
            "the FFmpeg build lacks the MP3 encoder (libmp3lame)",
        ));
    }
    let br = format!("{}k", ctx.opt_i64("bitrate").clamp(64, 320));
    let args: Vec<std::ffi::OsString> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        wav.into_os_string(),
        "-c:a".into(),
        "libmp3lame".into(),
        "-b:a".into(),
        br.into(),
        "-f".into(),
        "mp3".into(),
        ctx.output.as_os_str().into(),
    ];
    super::ffmpeg::run_ffmpeg(ctx, &args)
}

fn png_to_mp4(ctx: &Ctx) -> Result<()> {
    let dur = ctx.opt_f64("duration").clamp(0.5, 3600.0);
    let fps = ctx.opt_i64("fps").clamp(1, 60);
    let enc = ["libx264", "libopenh264", "mpeg4"]
        .into_iter()
        .find(|e| ctx.engines.has_ffmpeg_encoder(e))
        .ok_or_else(|| UfcError::dependency("the FFmpeg build has no H.264/MPEG-4 encoder"))?;
    let mut args: Vec<std::ffi::OsString> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-protocol_whitelist".into(),
        "file".into(),
        "-loop".into(),
        "1".into(),
        "-framerate".into(),
        fps.to_string().into(),
        "-i".into(),
        ctx.input.as_os_str().into(),
        "-t".into(),
        format!("{dur}").into(),
        "-c:v".into(),
        enc.into(),
    ];
    if enc == "libx264" {
        args.extend(["-tune", "stillimage", "-crf", "20"].iter().map(Into::into));
    }
    args.extend(
        [
            "-pix_fmt",
            "yuv420p",
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
            "-f",
            "mp4",
        ]
        .iter()
        .map(Into::into),
    );
    args.push(ctx.output.as_os_str().into());
    super::ffmpeg::run_ffmpeg(ctx, &args)
}

// ------------------------------------------------------------ spectrogram

fn spectrogram(ctx: &Ctx) -> Result<()> {
    let mut dec = super::audio::open(ctx.input, Some("wav"))?;
    // Decode to mono f32, bounded by the in-memory limit.
    let mut mono: Vec<f32> = Vec::new();
    let max_samples = (ctx.limits.max_in_memory_input_bytes / 4) as usize;
    loop {
        ctx.check_cancel()?;
        let ch = dec.channels.max(1);
        let chunk = dec.next_chunk()?;
        if chunk.is_empty() {
            break;
        }
        for frame in chunk.chunks(ch) {
            let s: f64 = frame
                .iter()
                .map(|&x| x as f64 / i32::MAX as f64)
                .sum::<f64>()
                / ch as f64;
            mono.push(s as f32);
        }
        if mono.len() > max_samples {
            return Err(UfcError::resource(
                "audio is too long for a spectrogram under the memory limit",
            ));
        }
    }
    let rate = dec.rate.max(1) as f64;
    if mono.len() < 64 {
        return Err(UfcError::invalid("audio is too short"));
    }
    let width = ctx.opt_i64("width").clamp(64, 8192) as usize;
    let height = ctx.opt_i64("height").clamp(64, 4096) as usize;
    let log = ctx.opt("scale") != "linear";
    let range = ctx.opt_i64("range_db").clamp(30, 140) as f64;
    let n_fft = 4096usize;
    let mut planner = rustfft::FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n_fft);
    let window: Vec<f32> = (0..n_fft)
        .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / n_fft as f64).cos()) as f32)
        .collect();
    let bins = n_fft / 2;
    let (fmin, fmax) = (20.0f64.max(rate / n_fft as f64), rate / 2.0);
    // Map each output row to an FFT bin range.
    let row_bin = |row: usize| -> f64 {
        let t = 1.0 - row as f64 / (height - 1) as f64;
        let f = if log {
            fmin * (fmax / fmin).powf(t)
        } else {
            t * fmax
        };
        (f / fmax * bins as f64).clamp(0.0, (bins - 1) as f64)
    };
    let mut db = vec![0f32; width * height];
    let mut buf = vec![rustfft::num_complex::Complex32::new(0.0, 0.0); n_fft];
    for x in 0..width {
        if x % 64 == 0 {
            ctx.check_cancel()?;
            (ctx.progress)(Some(x as f32 / width as f32));
        }
        let center = (x as f64 / width as f64 * mono.len() as f64) as isize;
        for (i, b) in buf.iter_mut().enumerate() {
            let idx = center - (n_fft as isize / 2) + i as isize;
            let s = if idx >= 0 && (idx as usize) < mono.len() {
                mono[idx as usize]
            } else {
                0.0
            };
            *b = rustfft::num_complex::Complex32::new(s * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mags: Vec<f32> = buf[..bins]
            .iter()
            .map(|c| c.norm() / (n_fft as f32 / 4.0))
            .collect();
        for y in 0..height {
            let (b0, b1) = (row_bin(y + 1).floor() as usize, row_bin(y).ceil() as usize);
            let m = mags[b0.min(bins - 1)..=b1.clamp(b0, bins - 1)]
                .iter()
                .cloned()
                .fold(0.0f32, f32::max);
            db[y * width + x] = 20.0 * (m.max(1e-12)).log10();
        }
    }
    let mut img = image::RgbImage::new(width as u32, height as u32);
    for y in 0..height {
        for x in 0..width {
            let v = ((db[y * width + x] as f64 + range) / range).clamp(0.0, 1.0);
            img.put_pixel(x as u32, y as u32, image::Rgb(heat(v)));
        }
    }
    image::DynamicImage::ImageRgb8(img).save_with_format(ctx.output, image::ImageFormat::Png)?;
    Ok(())
}

/// Perceptually ordered dark-to-bright palette (black → purple → orange → yellow-white).
fn heat(v: f64) -> [u8; 3] {
    let stops: [(f64, [f64; 3]); 5] = [
        (0.0, [0.0, 0.0, 4.0]),
        (0.3, [87.0, 16.0, 110.0]),
        (0.6, [188.0, 55.0, 84.0]),
        (0.85, [249.0, 142.0, 9.0]),
        (1.0, [252.0, 255.0, 164.0]),
    ];
    for w in stops.windows(2) {
        let ((a, ca), (b, cb)) = (w[0], w[1]);
        if v <= b {
            let t = (v - a) / (b - a);
            return [0, 1, 2].map(|i| (ca[i] + (cb[i] - ca[i]) * t) as u8);
        }
    }
    [252, 255, 164]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack() {
        let p = pack("a.pdf", b"hello world");
        let (n, d) = unpack(&p).unwrap();
        assert_eq!(n, "a.pdf");
        assert_eq!(d, b"hello world");
        let mut tampered = p.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(unpack(&tampered).is_err());
    }

    #[test]
    fn base64_manifest() {
        let text = "UFC-BASE64 1\nname: x\nsize: 3\nsha256: ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n\nYWJj\n";
        assert_eq!(txt_payload(text).unwrap().1, b"abc");
    }
}
