//! Format catalogue. A *format* is a file type (usually a container). Codecs are
//! route options, not formats. Read and write support are derived from the
//! route registry, never declared here.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Image,
    Vector,
    Audio,
    Video,
    Document,
    Office,
    Pdf,
    Data,
    Text,
    Archive,
    Font,
    Subtitle,
    Opaque,
}

impl Category {
    pub const ALL: [Category; 13] = [
        Category::Image,
        Category::Vector,
        Category::Audio,
        Category::Video,
        Category::Document,
        Category::Office,
        Category::Pdf,
        Category::Data,
        Category::Text,
        Category::Archive,
        Category::Font,
        Category::Subtitle,
        Category::Opaque,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Image => "image",
            Category::Vector => "vector",
            Category::Audio => "audio",
            Category::Video => "video",
            Category::Document => "document",
            Category::Office => "office",
            Category::Pdf => "pdf",
            Category::Data => "data",
            Category::Text => "text",
            Category::Archive => "archive",
            Category::Font => "font",
            Category::Subtitle => "subtitle",
            Category::Opaque => "opaque",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Category::Image => "Images",
            Category::Vector => "Vector graphics",
            Category::Audio => "Audio",
            Category::Video => "Video",
            Category::Document => "Documents",
            Category::Office => "Office",
            Category::Pdf => "PDF",
            Category::Data => "Data",
            Category::Text => "Text",
            Category::Archive => "Archives",
            Category::Font => "Fonts",
            Category::Subtitle => "Subtitles",
            Category::Opaque => "Any file",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Format {
    /// Stable identifier, also used on the CLI (`--to webp`).
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    /// Lower-case extensions without a dot; the first is the default output extension.
    pub extensions: &'static [&'static str],
    pub mime: &'static str,
}

macro_rules! f {
    ($id:literal, $name:literal, $cat:ident, [$($ext:literal),+], $mime:literal) => {
        Format { id: $id, name: $name, category: Category::$cat, extensions: &[$($ext),+], mime: $mime }
    };
}

pub static FORMATS: &[Format] = &[
    // Raster images
    f!("png", "PNG", Image, ["png"], "image/png"),
    f!(
        "jpeg",
        "JPEG",
        Image,
        ["jpg", "jpeg", "jpe", "jfif"],
        "image/jpeg"
    ),
    f!("gif", "GIF", Image, ["gif"], "image/gif"),
    f!("webp", "WebP", Image, ["webp"], "image/webp"),
    f!("tiff", "TIFF", Image, ["tiff", "tif"], "image/tiff"),
    f!("bmp", "BMP", Image, ["bmp", "dib"], "image/bmp"),
    f!(
        "ico",
        "ICO icon",
        Image,
        ["ico"],
        "image/vnd.microsoft.icon"
    ),
    f!("tga", "TGA", Image, ["tga"], "image/x-tga"),
    f!("qoi", "QOI", Image, ["qoi"], "image/qoi"),
    f!(
        "pnm",
        "Netpbm (PNM/PPM/PGM)",
        Image,
        ["ppm", "pnm", "pgm", "pbm", "pam"],
        "image/x-portable-anymap"
    ),
    f!("avif", "AVIF", Image, ["avif"], "image/avif"),
    f!("hdr", "Radiance HDR", Image, ["hdr"], "image/vnd.radiance"),
    f!("exr", "OpenEXR", Image, ["exr"], "image/x-exr"),
    f!(
        "dds",
        "DirectDraw Surface",
        Image,
        ["dds"],
        "image/vnd-ms.dds"
    ),
    f!("jxl", "JPEG XL", Image, ["jxl"], "image/jxl"),
    // Vector
    f!("svg", "SVG", Vector, ["svg"], "image/svg+xml"),
    // PDF
    f!("pdf", "PDF", Pdf, ["pdf"], "application/pdf"),
    // Audio
    f!("wav", "WAV", Audio, ["wav", "wave"], "audio/wav"),
    f!("flac", "FLAC", Audio, ["flac"], "audio/flac"),
    f!("mp3", "MP3", Audio, ["mp3"], "audio/mpeg"),
    f!("aac", "AAC (ADTS)", Audio, ["aac"], "audio/aac"),
    f!("m4a", "M4A (AAC/ALAC)", Audio, ["m4a"], "audio/mp4"),
    f!("ogg", "Ogg Vorbis", Audio, ["ogg", "oga"], "audio/ogg"),
    f!("opus", "Opus", Audio, ["opus"], "audio/opus"),
    f!("aiff", "AIFF", Audio, ["aiff", "aif", "aifc"], "audio/aiff"),
    // Video
    f!("mp4", "MP4", Video, ["mp4", "m4v"], "video/mp4"),
    f!("mkv", "Matroska (MKV)", Video, ["mkv"], "video/x-matroska"),
    f!(
        "mov",
        "QuickTime (MOV)",
        Video,
        ["mov", "qt"],
        "video/quicktime"
    ),
    f!("webm", "WebM", Video, ["webm"], "video/webm"),
    f!("avi", "AVI", Video, ["avi"], "video/x-msvideo"),
    f!("ts", "MPEG-TS", Video, ["ts", "mts", "m2ts"], "video/mp2t"),
    f!("mpeg", "MPEG-PS", Video, ["mpg", "mpeg"], "video/mpeg"),
    // Documents (Pandoc-class)
    f!(
        "md",
        "Markdown",
        Document,
        ["md", "markdown"],
        "text/markdown"
    ),
    f!("html", "HTML", Document, ["html", "htm"], "text/html"),
    f!(
        "docx",
        "Word (DOCX)",
        Document,
        ["docx"],
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    ),
    f!(
        "odt",
        "OpenDocument Text",
        Document,
        ["odt"],
        "application/vnd.oasis.opendocument.text"
    ),
    f!(
        "rtf",
        "Rich Text Format",
        Document,
        ["rtf"],
        "application/rtf"
    ),
    f!("epub", "EPUB", Document, ["epub"], "application/epub+zip"),
    f!(
        "latex",
        "LaTeX",
        Document,
        ["tex", "latex"],
        "application/x-tex"
    ),
    f!("rst", "reStructuredText", Document, ["rst"], "text/x-rst"),
    // Office (layout formats)
    f!(
        "doc",
        "Word 97-2003 (DOC)",
        Office,
        ["doc"],
        "application/msword"
    ),
    f!(
        "xlsx",
        "Excel (XLSX)",
        Office,
        ["xlsx"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    ),
    f!(
        "xls",
        "Excel 97-2003 (XLS)",
        Office,
        ["xls"],
        "application/vnd.ms-excel"
    ),
    f!(
        "ods",
        "OpenDocument Spreadsheet",
        Office,
        ["ods"],
        "application/vnd.oasis.opendocument.spreadsheet"
    ),
    f!(
        "pptx",
        "PowerPoint (PPTX)",
        Office,
        ["pptx"],
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    ),
    f!(
        "ppt",
        "PowerPoint 97-2003 (PPT)",
        Office,
        ["ppt"],
        "application/vnd.ms-powerpoint"
    ),
    f!(
        "odp",
        "OpenDocument Presentation",
        Office,
        ["odp"],
        "application/vnd.oasis.opendocument.presentation"
    ),
    // Plain text
    f!(
        "txt",
        "Plain text",
        Text,
        ["txt", "text", "log"],
        "text/plain"
    ),
    // Data
    f!("csv", "CSV", Data, ["csv"], "text/csv"),
    f!(
        "tsv",
        "TSV",
        Data,
        ["tsv", "tab"],
        "text/tab-separated-values"
    ),
    f!("json", "JSON", Data, ["json"], "application/json"),
    f!(
        "jsonl",
        "JSON Lines",
        Data,
        ["jsonl", "ndjson"],
        "application/x-ndjson"
    ),
    f!("yaml", "YAML", Data, ["yaml", "yml"], "application/yaml"),
    f!("toml", "TOML", Data, ["toml"], "application/toml"),
    f!("xml", "XML", Data, ["xml"], "application/xml"),
    // Archives
    f!("zip", "ZIP", Archive, ["zip"], "application/zip"),
    f!("tar", "TAR", Archive, ["tar"], "application/x-tar"),
    f!(
        "tgz",
        "TAR.GZ",
        Archive,
        ["tar.gz", "tgz"],
        "application/gzip"
    ),
    f!(
        "tbz2",
        "TAR.BZ2",
        Archive,
        ["tar.bz2", "tbz2", "tbz"],
        "application/x-bzip2"
    ),
    f!(
        "txz",
        "TAR.XZ",
        Archive,
        ["tar.xz", "txz"],
        "application/x-xz"
    ),
    f!(
        "tzst",
        "TAR.ZST",
        Archive,
        ["tar.zst", "tzst"],
        "application/zstd"
    ),
    f!(
        "7z",
        "7-Zip",
        Archive,
        ["7z"],
        "application/x-7z-compressed"
    ),
    f!("gz", "Gzip", Archive, ["gz"], "application/gzip"),
    f!("bz2", "Bzip2", Archive, ["bz2"], "application/x-bzip2"),
    f!("xz", "XZ", Archive, ["xz"], "application/x-xz"),
    f!("zst", "Zstandard", Archive, ["zst"], "application/zstd"),
    // Fonts
    f!("ttf", "TrueType font", Font, ["ttf"], "font/ttf"),
    f!("otf", "OpenType font", Font, ["otf"], "font/otf"),
    f!("woff", "WOFF", Font, ["woff"], "font/woff"),
    f!("woff2", "WOFF2", Font, ["woff2"], "font/woff2"),
    // Subtitles
    f!(
        "srt",
        "SubRip (SRT)",
        Subtitle,
        ["srt"],
        "application/x-subrip"
    ),
    f!("vtt", "WebVTT", Subtitle, ["vtt"], "text/vtt"),
    f!(
        "ass",
        "Advanced SubStation (ASS/SSA)",
        Subtitle,
        ["ass", "ssa"],
        "text/x-ssa"
    ),
    f!("sbv", "YouTube SBV", Subtitle, ["sbv"], "text/x-sbv"),
    // Any bytes (experimental byte-representation routes only)
    f!(
        "bin",
        "Any file (raw bytes)",
        Opaque,
        ["bin"],
        "application/octet-stream"
    ),
];

pub fn by_id(id: &str) -> Option<&'static Format> {
    let id = id.trim().to_ascii_lowercase();
    let id = match id.as_str() {
        "jpg" => "jpeg",
        "tif" => "tiff",
        "markdown" => "md",
        "htm" => "html",
        "yml" => "yaml",
        "tex" => "latex",
        "tar.gz" => "tgz",
        "tar.bz2" => "tbz2",
        "tar.xz" => "txz",
        "tar.zst" => "tzst",
        "ssa" => "ass",
        "ndjson" => "jsonl",
        "ppm" | "pgm" | "pbm" | "pam" => "pnm",
        "m4v" => "mp4",
        "oga" => "ogg",
        "aif" => "aiff",
        "mpg" => "mpeg",
        other => other,
    };
    FORMATS.iter().find(|f| f.id == id)
}

/// Format suggested by a file name. Compound extensions (`.tar.gz`) win.
pub fn by_file_name(name: &str) -> Option<&'static Format> {
    let lower = name.to_ascii_lowercase();
    let mut best: Option<(&'static Format, usize)> = None;
    for f in FORMATS.iter().filter(|f| f.category != Category::Opaque) {
        for ext in f.extensions {
            let suffix_len = ext.len() + 1;
            if lower.len() > suffix_len
                && lower.ends_with(ext)
                && lower.as_bytes()[lower.len() - suffix_len] == b'.'
                && best.is_none_or(|(_, l)| ext.len() > l)
            {
                best = Some((f, ext.len()));
            }
        }
    }
    best.map(|(f, _)| f)
}

impl Format {
    pub fn default_extension(&self) -> &'static str {
        self.extensions[0]
    }
}
