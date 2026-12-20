//! Archive routes: repack between ZIP, TAR (+gz/bz2/xz/zst) and 7z, and
//! recompress single-stream formats (gz/bz2/xz/zst). Entries stream through
//! without being written to disk.
//!
//! Safety: entry names are sanitised (no absolute paths, drive letters or `..`
//! components); symlinks, hard links and device entries are skipped and
//! reported; entry count, total expanded size and expansion ratio are
//! limited (Settings → Limits).

use super::Ctx;
use crate::config::Limits;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::jobs::CancelToken;
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

pub const CONTAINERS: &[&str] = &["zip", "tar", "tgz", "tbz2", "txz", "tzst", "7z"];
pub const STREAMS: &[&str] = &["gz", "bz2", "xz", "zst"];

pub fn register(routes: &mut Vec<Route>) {
    for &from in CONTAINERS {
        for &to in CONTAINERS {
            if from == to {
                continue;
            }
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert_container)
                    .describe(format!(
                        "Repacks every file and folder from the {from} archive into a new {to} archive. File contents and modification times are kept; symbolic links, hard links and special files are skipped (reported as warnings); Unix permissions are kept where both formats store them."
                    ))
                    .fidelity(Fidelity::Lossless)
                    .options(vec![level_option()])
                    .validate(Validation::ArchiveList)
                    .fixture(from)
                    .cost(10)
                    .build(),
            );
        }
    }
    for &from in STREAMS {
        for &to in STREAMS {
            if from == to {
                continue;
            }
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert_stream)
                    .describe(format!("Decompresses the {from} stream and recompresses the identical bytes as {to}."))
                    .fidelity(Fidelity::Lossless)
                    .options(vec![level_option()])
                    .validate(Validation::ArchiveList)
                    .fixture(from)
                    .cost(6)
                    .build(),
            );
        }
    }
}

fn level_option() -> OptionSpec {
    OptionSpec::choice(
        "level",
        "Compression",
        &["fast", "default", "best"],
        "default",
        "Compression effort",
    )
    .advanced()
}

/// Normalise an archive entry path; `None` if it could escape the extraction root.
pub fn safe_entry_name(raw: &str) -> Option<String> {
    let s = raw.replace('\\', "/");
    if s.starts_with('/') || (s.len() >= 2 && s.as_bytes()[1] == b':') {
        return None;
    }
    let mut parts = Vec::new();
    for p in s.split('/') {
        match p {
            "" | "." => continue,
            ".." => return None,
            p if p.chars().any(|c| c.is_control()) => return None,
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Validated entry name, or `None` for a root entry such as `./` (GNU tar
/// writes one), which carries no data and is skipped.
fn entry_name(raw: &str) -> Result<Option<String>> {
    if raw
        .replace('\\', "/")
        .split('/')
        .all(|p| p.is_empty() || p == ".")
        && !raw.starts_with('/')
    {
        return Ok(None);
    }
    safe_entry_name(raw)
        .map(Some)
        .ok_or_else(|| UfcError::invalid(format!("archive contains an unsafe path: {raw:?}")))
}

#[derive(Debug, Clone)]
pub struct EntryMeta {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub mtime: Option<u64>,
    pub mode: Option<u32>,
}

/// Enforces expansion limits across all entries of one archive.
pub struct Budget<'a> {
    limits: &'a Limits,
    input_len: u64,
    entries: u64,
    expanded: u64,
    cancel: &'a CancelToken,
}

impl<'a> Budget<'a> {
    pub fn new(limits: &'a Limits, input_len: u64, cancel: &'a CancelToken) -> Self {
        Self {
            limits,
            input_len,
            entries: 0,
            expanded: 0,
            cancel,
        }
    }
    fn entry(&mut self) -> Result<()> {
        self.entries += 1;
        if self.entries > self.limits.max_archive_entries {
            return Err(UfcError::resource(format!(
                "archive has more than {} entries (Settings → Limits)",
                self.limits.max_archive_entries
            )));
        }
        if self.cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        Ok(())
    }
    fn add(&mut self, n: u64) -> Result<()> {
        self.expanded += n;
        if self.expanded > self.limits.max_archive_expanded_bytes {
            return Err(UfcError::resource(format!(
                "archive expands beyond {} (Settings → Limits)",
                crate::error::human_bytes(self.limits.max_archive_expanded_bytes)
            )));
        }
        let ratio_floor = 256 * 1024 * 1024;
        if self.expanded > ratio_floor
            && self.expanded / self.input_len.max(1) > self.limits.max_compression_ratio
        {
            return Err(UfcError::resource(format!(
                "archive expands more than {}× its size; refusing a likely decompression bomb (Settings → Limits)",
                self.limits.max_compression_ratio
            )));
        }
        Ok(())
    }
}

/// Reader wrapper that charges every byte against the budget.
struct Metered<'b, 'a, R> {
    inner: R,
    budget: &'b mut Budget<'a>,
}

impl<R: Read> Read for Metered<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.budget.cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.budget
            .add(n as u64)
            .map_err(|e| std::io::Error::other(e.message))?;
        Ok(n)
    }
}

/// The 7z writer wraps reader errors; recover limit and cancel errors from them.
fn map_7z(e: sevenz_rust2::Error) -> UfcError {
    let msg = e.to_string();
    if msg.contains("Settings → Limits") {
        let start = msg.find("archive").unwrap_or(0);
        let end = msg.find("Limits)").map_or(msg.len(), |i| i + 7);
        UfcError::resource(msg[start..end].to_string())
    } else if msg.contains("\"cancelled\"") || msg.contains("stopped") {
        UfcError::cancelled()
    } else {
        UfcError::internal(format!("7z: {msg}"))
    }
}

fn map_io(e: std::io::Error) -> UfcError {
    let msg = e.to_string();
    if msg == "cancelled" {
        UfcError::cancelled()
    } else if msg.contains("Settings → Limits") {
        UfcError::resource(msg)
    } else {
        UfcError::invalid(format!("archive data error: {msg}"))
    }
}

fn decompressor<'a>(fmt: &str, f: impl Read + 'a) -> Result<Box<dyn Read + 'a>> {
    Ok(match fmt {
        "tar" => Box::new(f),
        "tgz" | "gz" => Box::new(flate2::read::MultiGzDecoder::new(f)),
        "tbz2" | "bz2" => Box::new(bzip2::read::MultiBzDecoder::new(f)),
        "txz" | "xz" => Box::new(xz2::read::XzDecoder::new_multi_decoder(f)),
        "tzst" | "zst" => Box::new(
            zstd::stream::read::Decoder::new(f).map_err(|e| UfcError::invalid(e.to_string()))?,
        ),
        _ => {
            return Err(UfcError::unsupported(format!(
                "{fmt} is not a stream format"
            )));
        }
    })
}

/// Visit every regular file and directory. Unsafe or special entries are
/// reported through `skipped` (symlinks etc.) or rejected (path traversal).
pub fn read_entries(
    fmt: &str,
    path: &Path,
    budget: &mut Budget,
    skipped: &mut Vec<String>,
    visit: &mut dyn FnMut(&EntryMeta, &mut dyn Read) -> Result<()>,
) -> Result<()> {
    let file = File::open(path).map_err(|e| UfcError::io_at(path, e))?;
    match fmt {
        "zip" => {
            let mut z = zip::ZipArchive::new(BufReader::new(file))
                .map_err(|e| UfcError::invalid(format!("invalid ZIP: {e}")))?;
            if z.len() as u64 > budget.limits.max_archive_entries {
                return Err(UfcError::resource(format!(
                    "archive has {} entries (limit {})",
                    z.len(),
                    budget.limits.max_archive_entries
                )));
            }
            for i in 0..z.len() {
                budget.entry()?;
                let mut e = z.by_index(i).map_err(|e| match e {
                    zip::result::ZipError::UnsupportedArchive(m)
                        if m.contains("assword") || m.contains("ncrypt") =>
                    {
                        UfcError::unsupported("encrypted ZIP entries are not supported")
                    }
                    other => UfcError::invalid(format!("invalid ZIP entry: {other}")),
                })?;
                let raw = e
                    .name()
                    .map(|n| n.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(e.name_raw()).into_owned());
                let Some(name) = entry_name(&raw)? else {
                    continue;
                };
                if e.is_symlink() {
                    skipped.push(format!("symbolic link {name}"));
                    continue;
                }
                let meta = EntryMeta {
                    name,
                    is_dir: e.is_dir(),
                    size: e.size(),
                    mtime: e.last_modified().and_then(zip_time_to_unix),
                    mode: e.unix_mode(),
                };
                let mut m = Metered {
                    inner: &mut e,
                    budget,
                };
                visit(&meta, &mut m)?;
            }
            Ok(())
        }
        "tar" | "tgz" | "tbz2" | "txz" | "tzst" => {
            let dec = decompressor(fmt, BufReader::new(file))?;
            let mut ar = tar::Archive::new(dec);
            let entries = ar
                .entries()
                .map_err(|e| UfcError::invalid(format!("invalid TAR: {e}")))?;
            for e in entries {
                budget.entry()?;
                let mut e = e.map_err(map_io)?;
                let raw = String::from_utf8_lossy(&e.path_bytes()).into_owned();
                let Some(name) = entry_name(&raw)? else {
                    continue;
                };
                let et = e.header().entry_type();
                let is_dir = et.is_dir();
                if !(et.is_file() || is_dir) {
                    if !(et.is_pax_global_extensions()
                        || et.is_pax_local_extensions()
                        || et.is_gnu_longname()
                        || et.is_gnu_longlink())
                    {
                        skipped.push(format!(
                            "{} {name}",
                            if et.is_symlink() {
                                "symbolic link"
                            } else if et.is_hard_link() {
                                "hard link"
                            } else {
                                "special file"
                            }
                        ));
                    }
                    continue;
                }
                let meta = EntryMeta {
                    name,
                    is_dir,
                    size: e.header().size().unwrap_or(0),
                    mtime: e.header().mtime().ok(),
                    mode: e.header().mode().ok(),
                };
                let mut m = Metered {
                    inner: &mut e,
                    budget,
                };
                visit(&meta, &mut m)?;
            }
            Ok(())
        }
        "7z" => {
            let mut r = sevenz_rust2::ArchiveReader::new_with_memory_limit(
                BufReader::new(file),
                sevenz_rust2::Password::empty(),
                1024 * 1024,
            )
            .map_err(|e| UfcError::invalid(format!("invalid 7z archive: {e}")))?;
            let mut err: Option<UfcError> = None;
            let res = r.for_each_entries(|entry, reader| {
                let step = (|| -> Result<()> {
                    budget.entry()?;
                    if entry.is_anti_item {
                        return Ok(());
                    }
                    let Some(name) = entry_name(entry.name())? else {
                        return Ok(());
                    };
                    // Windows reparse points / Unix symlinks stored by 7-Zip.
                    let attrs = entry.windows_attributes;
                    if entry.has_windows_attributes
                        && ((attrs & 0x400) != 0 || ((attrs >> 16) & 0o170000) == 0o120000)
                    {
                        skipped.push(format!("symbolic link {name}"));
                        return Ok(());
                    }
                    let mtime = entry
                        .has_last_modified_date
                        .then(|| nt_to_unix(entry.last_modified_date))
                        .flatten();
                    let mode = (entry.has_windows_attributes && (attrs & 0x8000) != 0)
                        .then_some((attrs >> 16) & 0o7777);
                    let meta = EntryMeta {
                        name,
                        is_dir: entry.is_directory(),
                        size: entry.size(),
                        mtime,
                        mode,
                    };
                    let mut m = Metered {
                        inner: reader,
                        budget: &mut *budget,
                    };
                    visit(&meta, &mut m)
                })();
                match step {
                    Ok(()) => Ok(true),
                    Err(e) => {
                        err = Some(e);
                        Err(sevenz_rust2::Error::Other("stopped".into()))
                    }
                }
            });
            if let Some(e) = err {
                return Err(e);
            }
            res.map_err(|e| UfcError::invalid(format!("7z decode error: {e}")))
        }
        _ => Err(UfcError::unsupported(format!(
            "{fmt} is not an archive format"
        ))),
    }
}

fn nt_to_unix(t: sevenz_rust2::NtTime) -> Option<u64> {
    let ticks: u64 = t.into();
    ticks
        .checked_sub(116_444_736_000_000_000)
        .map(|t| t / 10_000_000)
}

fn unix_to_nt(secs: u64) -> sevenz_rust2::NtTime {
    sevenz_rust2::NtTime::from(secs * 10_000_000 + 116_444_736_000_000_000)
}

fn zip_time_to_unix(t: zip::DateTime) -> Option<u64> {
    let days = days_from_civil(t.year() as i64, t.month() as i64, t.day() as i64);
    let secs = days * 86_400 + t.hour() as i64 * 3600 + t.minute() as i64 * 60 + t.second() as i64;
    u64::try_from(secs).ok()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn unix_to_zip_time(secs: u64) -> zip::DateTime {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    zip::DateTime::from_date_and_time(
        y.clamp(1980, 2107) as u16,
        m as u8,
        d as u8,
        (rem / 3600) as u8,
        ((rem / 60) % 60) as u8,
        (rem % 60) as u8,
    )
    .unwrap_or_default()
}

fn level_of(ctx: &Ctx) -> u32 {
    match ctx.opt("level") {
        "fast" => 1,
        "best" => 9,
        _ => 6,
    }
}

#[allow(clippy::large_enum_variant)] // one per job; boxing buys nothing
enum Writer {
    Zip(zip::ZipWriter<BufWriter<File>>),
    Tar(tar::Builder<Box<dyn Write>>),
    SevenZ(sevenz_rust2::ArchiveWriter<File>),
}

fn compressor(fmt: &str, f: BufWriter<File>, level: u32) -> Result<Box<dyn Write>> {
    Ok(match fmt {
        "tar" => Box::new(f),
        "tgz" | "gz" => Box::new(flate2::write::GzEncoder::new(
            f,
            flate2::Compression::new(level),
        )),
        "tbz2" | "bz2" => Box::new(bzip2::write::BzEncoder::new(
            f,
            bzip2::Compression::new(level.max(1)),
        )),
        "txz" | "xz" => Box::new(xz2::write::XzEncoder::new(f, level)),
        "tzst" | "zst" => {
            let zl = match level {
                1 => 1,
                9 => 19,
                _ => 3,
            };
            Box::new(
                zstd::stream::write::Encoder::new(f, zl)
                    .map_err(|e| UfcError::internal(e.to_string()))?
                    .auto_finish(),
            )
        }
        _ => return Err(UfcError::unsupported(fmt.to_string())),
    })
}

impl Writer {
    fn create(fmt: &str, out: &Path, level: u32) -> Result<Self> {
        let file = File::create(out).map_err(|e| UfcError::io_at(out, e))?;
        Ok(match fmt {
            "zip" => Writer::Zip(zip::ZipWriter::new(BufWriter::new(file))),
            "7z" => Writer::SevenZ(
                sevenz_rust2::ArchiveWriter::new(file)
                    .map_err(|e| UfcError::internal(format!("7z writer: {e}")))?,
            ),
            _ => {
                let mut b = tar::Builder::new(compressor(fmt, BufWriter::new(file), level)?);
                b.mode(tar::HeaderMode::Complete);
                Writer::Tar(b)
            }
        })
    }

    fn add(&mut self, m: &EntryMeta, data: &mut dyn Read, level: u32) -> Result<()> {
        match self {
            Writer::Zip(z) => {
                let mut opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .compression_level(Some(level as i64))
                    .large_file(m.size >= 0xFFFF_FFFF);
                if let Some(t) = m.mtime {
                    opts = opts.last_modified_time(unix_to_zip_time(t));
                }
                if let Some(mode) = m.mode {
                    opts = opts.unix_permissions(mode & 0o7777);
                }
                if m.is_dir {
                    z.add_directory(&m.name, opts)
                        .map_err(|e| UfcError::internal(format!("ZIP: {e}")))?;
                } else {
                    z.start_file(&m.name, opts)
                        .map_err(|e| UfcError::internal(format!("ZIP: {e}")))?;
                    std::io::copy(data, z).map_err(map_io)?;
                }
            }
            Writer::Tar(b) => {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(if m.is_dir {
                    tar::EntryType::Directory
                } else {
                    tar::EntryType::Regular
                });
                h.set_size(if m.is_dir { 0 } else { m.size });
                h.set_mode(m.mode.map(|x| x & 0o7777).unwrap_or(if m.is_dir {
                    0o755
                } else {
                    0o644
                }));
                h.set_mtime(m.mtime.unwrap_or(0));
                let name = if m.is_dir {
                    format!("{}/", m.name)
                } else {
                    m.name.clone()
                };
                if m.is_dir {
                    b.append_data(&mut h, &name, std::io::empty())
                        .map_err(map_io)?;
                } else {
                    // The header's size must match the bytes written exactly.
                    let mut limited = ExactReader {
                        inner: data,
                        remaining: m.size,
                    };
                    b.append_data(&mut h, &name, &mut limited).map_err(map_io)?;
                    if limited.remaining != 0 {
                        return Err(UfcError::invalid(format!(
                            "entry {} is shorter than its declared size",
                            m.name
                        )));
                    }
                }
            }
            Writer::SevenZ(w) => {
                let mut e = if m.is_dir {
                    sevenz_rust2::ArchiveEntry::new_directory(&m.name)
                } else {
                    sevenz_rust2::ArchiveEntry::new_file(&m.name)
                };
                if let Some(t) = m.mtime {
                    e.has_last_modified_date = true;
                    e.last_modified_date = unix_to_nt(t);
                }
                if let Some(mode) = m.mode {
                    e.has_windows_attributes = true;
                    e.windows_attributes =
                        0x8000 | ((mode & 0o7777) << 16) | if m.is_dir { 0x10 } else { 0x20 };
                }
                // Keep the source's own read error: the 7z writer wraps it
                // in an opaque I/O error, which must not read as internal.
                let mut src = CaptureErr {
                    inner: data,
                    err: None,
                };
                let r: Option<&mut dyn Read> = if m.is_dir { None } else { Some(&mut src) };
                let pushed = w.push_archive_entry(e, r);
                if let Some(e) = src.err.take() {
                    return Err(map_io(e));
                }
                pushed.map_err(map_7z)?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self {
            Writer::Zip(z) => {
                let mut w = z
                    .finish()
                    .map_err(|e| UfcError::internal(format!("ZIP: {e}")))?;
                w.flush().map_err(map_io)?;
            }
            Writer::Tar(b) => {
                let mut inner = b.into_inner().map_err(map_io)?;
                inner.flush().map_err(map_io)?;
                drop(inner);
            }
            Writer::SevenZ(w) => {
                w.finish()
                    .map_err(|e| UfcError::internal(format!("7z: {e}")))?;
            }
        }
        Ok(())
    }
}

/// Passes reads through and remembers the first error.
struct CaptureErr<'a> {
    inner: &'a mut dyn Read,
    err: Option<std::io::Error>,
}

impl Read for CaptureErr<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf).map_err(|e| {
            let copy = std::io::Error::new(e.kind(), e.to_string());
            self.err.get_or_insert(e);
            copy
        })
    }
}

/// Reads exactly `remaining` bytes (pads nothing; stops early on EOF).
struct ExactReader<'a> {
    inner: &'a mut dyn Read,
    remaining: u64,
}

impl Read for ExactReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let max = buf
            .len()
            .min(self.remaining.min(usize::MAX as u64) as usize);
        let n = self.inner.read(&mut buf[..max])?;
        self.remaining -= n as u64;
        Ok(n)
    }
}

fn convert_container(ctx: &Ctx) -> Result<()> {
    let input_len = std::fs::metadata(ctx.input)
        .map_err(|e| UfcError::io_at(ctx.input, e))?
        .len();
    let mut budget = Budget::new(ctx.limits, input_len, ctx.cancel);
    let level = level_of(ctx);
    let mut w = Writer::create(ctx.route.to, ctx.output, level)?;
    let mut skipped = Vec::new();
    let mut seen = std::collections::HashSet::new();
    read_entries(
        ctx.route.from,
        ctx.input,
        &mut budget,
        &mut skipped,
        &mut |m, data| {
            if !seen.insert((m.name.clone(), m.is_dir)) {
                ctx.warn(format!("duplicate entry {} kept once", m.name));
                return Ok(());
            }
            w.add(m, data, level)
        },
    )?;
    w.finish()?;
    for s in skipped {
        ctx.warn(format!("skipped {s}"));
    }
    Ok(())
}

fn convert_stream(ctx: &Ctx) -> Result<()> {
    let input_len = std::fs::metadata(ctx.input)
        .map_err(|e| UfcError::io_at(ctx.input, e))?
        .len();
    let mut budget = Budget::new(ctx.limits, input_len, ctx.cancel);
    let f = File::open(ctx.input).map_err(|e| UfcError::io_at(ctx.input, e))?;
    let dec = decompressor(ctx.route.from, BufReader::new(f))?;
    let mut src = Metered {
        inner: dec,
        budget: &mut budget,
    };
    let out = File::create(ctx.output).map_err(|e| UfcError::io_at(ctx.output, e))?;
    let mut enc = compressor(ctx.route.to, BufWriter::new(out), level_of(ctx))?;
    std::io::copy(&mut src, &mut enc).map_err(map_io)?;
    finish_stream(enc)
}

fn finish_stream(mut enc: Box<dyn Write>) -> Result<()> {
    enc.flush().map_err(map_io)?;
    // Dropping finishes gzip/bzip2/xz trailers; zstd uses auto_finish.
    drop(enc);
    Ok(())
}

/// Compress a single file into a stream format (used by file tools).
pub fn compress_file(fmt: &str, input: &Path, output: &Path, level: u32) -> Result<()> {
    let mut f = File::open(input).map_err(|e| UfcError::io_at(input, e))?;
    let out = File::create(output).map_err(|e| UfcError::io_at(output, e))?;
    let mut enc = compressor(fmt, BufWriter::new(out), level)?;
    std::io::copy(&mut f, &mut enc).map_err(map_io)?;
    finish_stream(enc)
}

/// Create a ZIP from one file (experimental bytes→ZIP and file tools).
pub fn zip_single(input: &Path, entry_name: &str, output: &Path) -> Result<()> {
    let mut w = Writer::create("zip", output, 6)?;
    let meta = std::fs::metadata(input).map_err(|e| UfcError::io_at(input, e))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let mut f = File::open(input).map_err(|e| UfcError::io_at(input, e))?;
    let name = safe_entry_name(entry_name).unwrap_or_else(|| "file.bin".into());
    w.add(
        &EntryMeta {
            name,
            is_dir: false,
            size: meta.len(),
            mtime,
            mode: None,
        },
        &mut f,
        6,
    )?;
    w.finish()
}

/// Validation: list (and fully decode) every entry.
pub fn validate_archive(fmt: &str, path: &Path, limits: &Limits) -> Result<()> {
    let token = CancelToken::new();
    let len = std::fs::metadata(path)
        .map_err(|e| UfcError::io_at(path, e))?
        .len();
    let mut budget = Budget::new(limits, len, &token);
    let v = |e: UfcError| {
        UfcError::validation(format!("output archive did not read back: {}", e.message))
    };
    if STREAMS.contains(&fmt) {
        let f = File::open(path).map_err(|e| UfcError::io_at(path, e))?;
        let mut r = Metered {
            inner: decompressor(fmt, BufReader::new(f)).map_err(v)?,
            budget: &mut budget,
        };
        std::io::copy(&mut r, &mut std::io::sink()).map_err(|e| v(map_io(e)))?;
        return Ok(());
    }
    let mut skipped = Vec::new();
    read_entries(fmt, path, &mut budget, &mut skipped, &mut |_, r| {
        std::io::copy(r, &mut std::io::sink()).map_err(map_io)?;
        Ok(())
    })
    .map_err(v)
}

/// Extract an archive into `dest` (must exist and be empty or new). Used by
/// File Tools. Never writes outside `dest` and never follows symlinks.
pub fn extract(
    fmt: &str,
    input: &Path,
    dest: &Path,
    limits: &Limits,
    cancel: &CancelToken,
) -> Result<(u64, Vec<String>)> {
    let len = std::fs::metadata(input)
        .map_err(|e| UfcError::io_at(input, e))?
        .len();
    let mut budget = Budget::new(limits, len, cancel);
    let mut skipped = Vec::new();
    let mut count = 0u64;
    let root = dest.canonicalize().map_err(|e| UfcError::io_at(dest, e))?;
    read_entries(fmt, input, &mut budget, &mut skipped, &mut |m, data| {
        let target = root.join(&m.name);
        // Every existing ancestor must be a real directory inside root (no symlink escapes).
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| UfcError::io_at(parent, e))?;
            let canon = parent
                .canonicalize()
                .map_err(|e| UfcError::io_at(parent, e))?;
            if !canon.starts_with(&root) {
                return Err(UfcError::invalid(format!(
                    "entry {} would be written outside the destination",
                    m.name
                )));
            }
        }
        if m.is_dir {
            std::fs::create_dir_all(&target).map_err(|e| UfcError::io_at(&target, e))?;
            return Ok(());
        }
        if target.symlink_metadata().is_ok() {
            return Err(UfcError::invalid(format!(
                "entry {} already exists in the destination",
                m.name
            )));
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| UfcError::io_at(&target, e))?;
        std::io::copy(data, &mut f).map_err(map_io)?;
        count += 1;
        Ok(())
    })?;
    Ok((count, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names() {
        assert_eq!(safe_entry_name("a/./b//c"), Some("a/b/c".into()));
        assert_eq!(safe_entry_name("../etc/passwd"), None);
        assert_eq!(safe_entry_name("a/../../b"), None);
        assert_eq!(safe_entry_name("/abs"), None);
        assert_eq!(safe_entry_name("C:\\x"), None);
        assert_eq!(
            safe_entry_name("dir\\file.txt"),
            Some("dir/file.txt".into())
        );
        assert_eq!(entry_name("./").unwrap(), None);
        assert_eq!(entry_name(".").unwrap(), None);
        assert!(entry_name("/").is_err());
        assert_eq!(entry_name("./a.txt").unwrap(), Some("a.txt".into()));
    }

    #[test]
    fn time_roundtrip() {
        let t = 1_700_000_000u64;
        let z = unix_to_zip_time(t);
        assert_eq!(zip_time_to_unix(z), Some(t));
    }
}
