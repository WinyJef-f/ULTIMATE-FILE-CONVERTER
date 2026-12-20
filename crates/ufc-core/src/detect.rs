//! Content-based format detection. Signatures and parsers decide. The file
//! extension is only a hint, used for text formats that share no signature and
//! for ambiguous containers (OLE2, generic text).

use crate::format::{self, Format};
use serde::Serialize;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Nothing matched; the file can only be treated as opaque bytes.
    Unknown,
    /// Only the extension suggested this format (content is compatible text).
    Extension,
    /// Content heuristics matched (e.g. parsed as JSON, subtitle timing lines).
    Content,
    /// A binary signature or container structure matched.
    Signature,
}

#[derive(Debug, Clone, Serialize)]
pub struct Detection {
    pub format: Option<&'static Format>,
    pub confidence: Confidence,
    /// Set when the extension disagrees with the detected content.
    pub note: Option<String>,
}

const SNIFF: usize = 64 * 1024;

pub fn detect_path(path: &Path) -> std::io::Result<Detection> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut f = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(SNIFF.min(meta.len() as usize));
    (&mut f).take(SNIFF as u64).read_to_end(&mut buf)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut det = detect_bytes(&buf, &name);
    // Container formats need a look inside.
    if let Some(fmt) = det.format {
        match fmt.id {
            "zip" => {
                if let Some(refined) = refine_zip(path) {
                    det.format = Some(refined);
                }
            }
            "gz" | "bz2" | "xz" | "zst" => {
                if let Some(t) = refine_compressed_tar(path, fmt.id) {
                    det.format = Some(t);
                }
            }
            _ => {}
        }
    }
    let hint = format::by_file_name(&name);
    if let (Some(d), Some(h)) = (det.format, hint)
        && d.id != h.id
        && det.confidence >= Confidence::Content
        && !compatible_hint(d.id, h.id)
    {
        det.note = Some(format!(
            "extension suggests {} but content is {}",
            h.name, d.name
        ));
    }
    Ok(det)
}

/// Hints that legitimately disagree with content detection (same bytes, different naming).
fn compatible_hint(detected: &str, hint: &str) -> bool {
    matches!(
        (detected, hint),
        ("txt", _)
            | ("xml", "svg")
            | ("mp4", "m4a")
            | ("m4a", "mp4")
            | ("mkv", "webm")
            | ("webm", "mkv")
    )
}

fn sig(id: &str) -> Detection {
    Detection {
        format: format::by_id(id),
        confidence: Confidence::Signature,
        note: None,
    }
}

pub fn detect_bytes(b: &[u8], file_name: &str) -> Detection {
    let hint = format::by_file_name(file_name);
    let starts = |p: &[u8]| b.starts_with(p);
    let at = |off: usize, p: &[u8]| b.len() >= off + p.len() && &b[off..off + p.len()] == p;

    if starts(b"\x89PNG\r\n\x1a\n") {
        return sig("png");
    }
    if starts(&[0xFF, 0xD8, 0xFF]) {
        return sig("jpeg");
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return sig("gif");
    }
    if starts(b"RIFF") && b.len() >= 12 {
        match &b[8..12] {
            b"WEBP" => return sig("webp"),
            b"WAVE" => return sig("wav"),
            b"AVI " => return sig("avi"),
            _ => {}
        }
    }
    if starts(b"II*\0") || starts(b"MM\0*") {
        return sig("tiff");
    }
    if starts(b"BM")
        && b.len() >= 26
        && at(14, &[40, 0, 0, 0])
            | at(14, &[12, 0, 0, 0])
            | at(14, &[108, 0, 0, 0])
            | at(14, &[124, 0, 0, 0])
    {
        return sig("bmp");
    }
    if starts(&[0, 0, 1, 0]) && b.len() >= 6 && b[4] > 0 && hint.is_none_or(|h| h.id == "ico") {
        return sig("ico");
    }
    if starts(b"qoif") {
        return sig("qoi");
    }
    if starts(b"#?RADIANCE") || starts(b"#?RGBE") {
        return sig("hdr");
    }
    if starts(&[0x76, 0x2F, 0x31, 0x01]) {
        return sig("exr");
    }
    if starts(b"DDS ") {
        return sig("dds");
    }
    if starts(&[0xFF, 0x0A])
        || starts(&[
            0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
        ])
    {
        return sig("jxl");
    }
    if b.len() >= 12 && at(4, b"ftyp") {
        let brand = &b[8..12];
        let compat = &b[8..b.len().min(64)];
        let has = |x: &[u8]| compat.windows(4).any(|w| w == x);
        if brand == b"avif" || brand == b"avis" {
            return sig("avif");
        }
        if brand == b"heic" || brand == b"heix" || brand == b"mif1" || brand == b"msf1" {
            return Detection {
                format: None,
                confidence: Confidence::Signature,
                note: Some("HEIF/HEIC images are not supported in this release".into()),
            };
        }
        if brand == b"qt  " {
            return sig("mov");
        }
        if brand == b"M4A "
            || brand == b"M4B "
            || (has(b"M4A ") && hint.is_some_and(|h| h.id == "m4a"))
        {
            return sig("m4a");
        }
        return sig("mp4");
    }
    if starts(b"%PDF-") {
        return sig("pdf");
    }
    if starts(b"fLaC") {
        return sig("flac");
    }
    if starts(b"OggS") {
        if b.windows(8).take(200).any(|w| w == b"OpusHead") {
            return sig("opus");
        }
        return sig("ogg");
    }
    if starts(b"FORM") && b.len() >= 12 && (&b[8..12] == b"AIFF" || &b[8..12] == b"AIFC") {
        return sig("aiff");
    }
    if starts(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let head = &b[..b.len().min(64)];
        if head.windows(4).any(|w| w == b"webm") {
            return sig("webm");
        }
        return sig("mkv");
    }
    if b.len() > 376 && b[0] == 0x47 && b[188] == 0x47 && b[376] == 0x47 {
        return sig("ts");
    }
    if starts(&[0, 0, 1, 0xBA]) {
        return sig("mpeg");
    }
    if starts(b"ID3") {
        return sig("mp3");
    }
    if b.len() >= 2 && b[0] == 0xFF && (b[1] & 0xF6) == 0xF0 {
        return sig("aac");
    }
    if b.len() >= 2 && b[0] == 0xFF && (b[1] & 0xE0) == 0xE0 && (b[1] & 0x06) != 0 {
        return sig("mp3");
    }
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") {
        return sig("zip");
    }
    if starts(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        return sig("7z");
    }
    if starts(&[0x1F, 0x8B]) {
        return sig("gz");
    }
    if starts(b"BZh") && b.len() > 3 && (b'1'..=b'9').contains(&b[3]) {
        return sig("bz2");
    }
    if starts(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
        return sig("xz");
    }
    if starts(&[0x28, 0xB5, 0x2F, 0xFD]) {
        return sig("zst");
    }
    if at(257, b"ustar") {
        return sig("tar");
    }
    if starts(&[0, 1, 0, 0]) || starts(b"true") {
        return sig("ttf");
    }
    if starts(b"OTTO") {
        return sig("otf");
    }
    if starts(b"wOFF") {
        return sig("woff");
    }
    if starts(b"wOF2") {
        return sig("woff2");
    }
    if starts(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        // OLE2 compound file: Word, Excel and PowerPoint share it; use the hint.
        if let Some(h) = hint.filter(|h| matches!(h.id, "doc" | "xls" | "ppt")) {
            return Detection {
                format: Some(h),
                confidence: Confidence::Extension,
                note: None,
            };
        }
        return Detection {
            format: None,
            confidence: Confidence::Unknown,
            note: Some("OLE2 compound document with an unrecognised extension".into()),
        };
    }
    if starts(b"{\\rtf") {
        return sig("rtf");
    }
    if (starts(b"P") && b.len() > 2 && (b'1'..=b'7').contains(&b[1]) && b[2].is_ascii_whitespace())
        && hint.is_none_or(|h| h.id == "pnm")
    {
        return sig("pnm");
    }
    // TGA has no signature: accept the extension when the header is plausible.
    if let Some(h) = hint.filter(|h| h.id == "tga")
        && b.len() >= 18
        && b[1] <= 1
        && matches!(b[2], 1 | 2 | 3 | 9 | 10 | 11)
        && matches!(b[16], 8 | 15 | 16 | 24 | 32)
    {
        return Detection {
            format: Some(h),
            confidence: Confidence::Extension,
            note: None,
        };
    }
    detect_text(b, hint)
}

fn detect_text(b: &[u8], hint: Option<&'static Format>) -> Detection {
    let unknown = Detection {
        format: None,
        confidence: Confidence::Unknown,
        note: None,
    };
    if b.is_empty() {
        return match hint {
            Some(h) if is_text_family(h.id) => Detection {
                format: Some(h),
                confidence: Confidence::Extension,
                note: None,
            },
            _ => unknown,
        };
    }
    let body = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    // A sniff window may end mid-character; tolerate an incomplete trailing sequence.
    let text = match std::str::from_utf8(body) {
        Ok(t) => t,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&body[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return unknown,
    };
    if text.contains('\0') {
        return unknown;
    }
    let content = |id: &str| Detection {
        format: format::by_id(id),
        confidence: Confidence::Content,
        note: None,
    };
    let t = text.trim_start();
    let lower_head: String = t.chars().take(512).collect::<String>().to_ascii_lowercase();

    if t.starts_with("WEBVTT") {
        return content("vtt");
    }
    if t.starts_with("[Script Info]") {
        return content("ass");
    }
    if looks_like_srt(t) {
        return content("srt");
    }
    if looks_like_sbv(t) {
        return content("sbv");
    }
    if lower_head.starts_with("<!doctype html") || lower_head.starts_with("<html") {
        return content("html");
    }
    if lower_head.starts_with("<svg") || (lower_head.starts_with("<?xml") && text.contains("<svg"))
    {
        return Detection {
            format: format::by_id("svg"),
            confidence: Confidence::Content,
            note: None,
        };
    }
    if lower_head.starts_with("<?xml") {
        return content("xml");
    }
    // Hints for text families are trusted once the content is valid text.
    if let Some(h) = hint
        && is_text_family(h.id)
    {
        return Detection {
            format: Some(h),
            confidence: Confidence::Extension,
            note: None,
        };
    }
    if (t.starts_with('{') || t.starts_with('['))
        && b.len() < SNIFF
        && serde_json::from_str::<serde_json::Value>(t).is_ok()
    {
        return content("json");
    }
    Detection {
        format: format::by_id("txt"),
        confidence: Confidence::Content,
        note: None,
    }
}

fn is_text_family(id: &str) -> bool {
    matches!(
        id,
        "txt"
            | "md"
            | "html"
            | "latex"
            | "rst"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "yaml"
            | "toml"
            | "xml"
            | "svg"
            | "srt"
            | "vtt"
            | "ass"
            | "sbv"
            | "rtf"
    )
}

fn looks_like_srt(t: &str) -> bool {
    let mut lines = t.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("");
    let second = lines.next().unwrap_or("");
    first.chars().all(|c| c.is_ascii_digit())
        && !first.is_empty()
        && second.contains("-->")
        && second.contains(',')
}

fn looks_like_sbv(t: &str) -> bool {
    let first = t.lines().next().unwrap_or("").trim();
    let parts: Vec<&str> = first.split(',').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            p.contains(':')
                && p.contains('.')
                && p.chars()
                    .all(|c| c.is_ascii_digit() || c == ':' || c == '.')
        })
}

/// Distinguish ZIP-based document formats by their mandatory entries.
fn refine_zip(path: &Path) -> Option<&'static Format> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    if let Ok(mut m) = zip.by_name("mimetype") {
        let mut s = String::new();
        let _ = (&mut m).take(128).read_to_string(&mut s);
        let id = match s.trim() {
            "application/epub+zip" => "epub",
            "application/vnd.oasis.opendocument.text" => "odt",
            "application/vnd.oasis.opendocument.spreadsheet" => "ods",
            "application/vnd.oasis.opendocument.presentation" => "odp",
            _ => "",
        };
        if !id.is_empty() {
            return format::by_id(id);
        }
    }
    if zip.by_name("[Content_Types].xml").is_ok() {
        let names: Vec<String> = zip
            .file_names()
            .take(10_000)
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        let has = |p: &str| names.iter().any(|n| n.starts_with(p));
        if has("word/") {
            return format::by_id("docx");
        }
        if has("xl/") {
            return format::by_id("xlsx");
        }
        if has("ppt/") {
            return format::by_id("pptx");
        }
    }
    None
}

fn refine_compressed_tar(path: &Path, id: &str) -> Option<&'static Format> {
    let f = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 512];
    let reader: Box<dyn Read> = match id {
        "gz" => Box::new(flate2::read::GzDecoder::new(f)),
        "bz2" => Box::new(bzip2::read::BzDecoder::new(f)),
        "xz" => Box::new(xz2::read::XzDecoder::new(f)),
        "zst" => Box::new(zstd::stream::read::Decoder::new(f).ok()?),
        _ => return None,
    };
    let mut r = reader.take(512);
    let mut filled = 0;
    while filled < 512 {
        match r.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    if filled >= 262 && &head[257..262] == b"ustar" {
        return format::by_id(match id {
            "gz" => "tgz",
            "bz2" => "tbz2",
            "xz" => "txz",
            _ => "tzst",
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_signature_beats_extension() {
        let d = detect_bytes(b"\x89PNG\r\n\x1a\n0000", "photo.jpg");
        assert_eq!(d.format.unwrap().id, "png");
        assert_eq!(d.confidence, Confidence::Signature);
    }

    #[test]
    fn text_formats_use_hint() {
        assert_eq!(
            detect_bytes(b"a,b\n1,2\n", "x.csv").format.unwrap().id,
            "csv"
        );
        assert_eq!(detect_bytes(b"{\"a\":1}", "x").format.unwrap().id, "json");
        assert_eq!(
            detect_bytes(b"hello", "x.unknownext").format.unwrap().id,
            "txt"
        );
    }

    #[test]
    fn subtitles() {
        assert_eq!(
            detect_bytes(b"1\n00:00:01,000 --> 00:00:02,000\nHi\n", "a")
                .format
                .unwrap()
                .id,
            "srt"
        );
        assert_eq!(detect_bytes(b"WEBVTT\n\n", "a").format.unwrap().id, "vtt");
        assert_eq!(
            detect_bytes(b"0:00:01.000,0:00:02.000\nHi\n", "a")
                .format
                .unwrap()
                .id,
            "sbv"
        );
    }

    #[test]
    fn binary_garbage_is_unknown() {
        let d = detect_bytes(&[0u8, 159, 146, 150, 1, 2, 3, 0], "x.dat");
        assert!(d.format.is_none());
        assert_eq!(d.confidence, Confidence::Unknown);
    }

    #[test]
    fn heic_is_explicitly_unsupported() {
        let d = detect_bytes(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic", "a.heic");
        assert!(d.format.is_none());
        assert!(d.note.unwrap().contains("HEIF"));
    }
}
