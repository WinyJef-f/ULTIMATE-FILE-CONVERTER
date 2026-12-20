//! Font container routes. TTF/OTF ⇄ WOFF ⇄ WOFF2 re-wrap the same SFNT
//! tables: outlines, hinting and metadata are preserved. TrueType ⇄ CFF
//! outline conversion (TTF ⇄ OTF) is *not* offered: it is a lossy redesign
//! step that needs a font editor.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, Route, RouteBuilder, Validation};
use std::io::{Read, Write};
use std::path::Path;

pub fn register(routes: &mut Vec<Route>) {
    let pairs = [
        ("ttf", "woff"),
        ("ttf", "woff2"),
        ("otf", "woff"),
        ("otf", "woff2"),
        ("woff", "ttf"),
        ("woff", "otf"),
        ("woff", "woff2"),
        ("woff2", "ttf"),
        ("woff2", "otf"),
        ("woff2", "woff"),
    ];
    for (from, to) in pairs {
        let note = match to {
            "ttf" => {
                " The font must have TrueType (glyf) outlines; CFF fonts convert to OTF instead."
            }
            "otf" => {
                " The font must have CFF outlines; TrueType-outline fonts convert to TTF instead."
            }
            "woff2" => " Tables are Brotli-compressed without the optional glyf/loca transform.",
            _ => "",
        };
        routes.push(
            RouteBuilder::new(from, to, EngineKind::Builtin, convert)
                .describe(format!(
                    "Repackages the font tables from {from} into {to} unchanged.{note}"
                ))
                .fidelity(Fidelity::Lossless)
                .validate(Validation::FontParse)
                .fixture(match (from, to) {
                    ("woff", "otf") => "woff-cff",
                    ("woff2", "otf") => "woff2-cff",
                    _ => from,
                })
                .cost(3)
                .build(),
        );
    }
}

#[derive(Clone)]
struct Table {
    tag: [u8; 4],
    checksum: u32,
    data: Vec<u8>,
}

struct Sfnt {
    flavor: u32,
    tables: Vec<Table>,
}

const TRUETYPE: u32 = 0x0001_0000;
const CFF: u32 = 0x4F54_544F; // 'OTTO'

fn be16(b: &[u8], o: usize) -> Result<u16> {
    b.get(o..o + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
        .ok_or_else(|| UfcError::invalid("font data is truncated"))
}
fn be32(b: &[u8], o: usize) -> Result<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| UfcError::invalid("font data is truncated"))
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut w = [0u8; 4];
        w[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(w));
    }
    sum
}

fn parse_sfnt(b: &[u8]) -> Result<Sfnt> {
    let flavor = be32(b, 0)?;
    if flavor == u32::from_be_bytes(*b"ttcf") {
        return Err(UfcError::unsupported(
            "font collections (TTC) are not supported",
        ));
    }
    if flavor != TRUETYPE && flavor != CFF && flavor != u32::from_be_bytes(*b"true") {
        return Err(UfcError::invalid("not an SFNT (TrueType/OpenType) font"));
    }
    let n = be16(b, 4)? as usize;
    if n == 0 || n > 512 {
        return Err(UfcError::invalid("implausible table count"));
    }
    let mut tables = Vec::with_capacity(n);
    for i in 0..n {
        let r = 12 + i * 16;
        let tag: [u8; 4] = b
            .get(r..r + 4)
            .ok_or_else(|| UfcError::invalid("truncated table directory"))?
            .try_into()
            .unwrap();
        let cs = be32(b, r + 4)?;
        let off = be32(b, r + 8)? as usize;
        let len = be32(b, r + 12)? as usize;
        let data = b
            .get(
                off..off
                    .checked_add(len)
                    .ok_or_else(|| UfcError::invalid("bad table length"))?,
            )
            .ok_or_else(|| UfcError::invalid("table extends past end of file"))?;
        tables.push(Table {
            tag,
            checksum: cs,
            data: data.to_vec(),
        });
    }
    tables.sort_by_key(|t| t.tag);
    Ok(Sfnt { flavor, tables })
}

fn write_sfnt(s: &Sfnt) -> Vec<u8> {
    let n = s.tables.len() as u16;
    let mut entry_selector = 0u16;
    while (1u32 << (entry_selector + 1)) <= n as u32 {
        entry_selector += 1;
    }
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = n * 16 - search_range;
    let mut out = Vec::new();
    out.extend_from_slice(&s.flavor.to_be_bytes());
    for v in [n, search_range, entry_selector, range_shift] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * s.tables.len();
    let mut dir = Vec::new();
    for t in &s.tables {
        dir.extend_from_slice(&t.tag);
        dir.extend_from_slice(&t.checksum.to_be_bytes());
        dir.extend_from_slice(&(offset as u32).to_be_bytes());
        dir.extend_from_slice(&(t.data.len() as u32).to_be_bytes());
        offset += t.data.len().div_ceil(4) * 4;
    }
    out.extend_from_slice(&dir);
    for t in &s.tables {
        out.extend_from_slice(&t.data);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    out
}

// ------------------------------------------------------------------ WOFF 1.0

fn write_woff(s: &Sfnt) -> Result<Vec<u8>> {
    let n = s.tables.len();
    let total_sfnt = 12
        + 16 * n
        + s.tables
            .iter()
            .map(|t| t.data.len().div_ceil(4) * 4)
            .sum::<usize>();
    let mut blobs = Vec::with_capacity(n);
    for t in &s.tables {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&t.data)
            .map_err(|e| UfcError::internal(e.to_string()))?;
        let c = z.finish().map_err(|e| UfcError::internal(e.to_string()))?;
        blobs.push(if c.len() < t.data.len() {
            c
        } else {
            t.data.clone()
        });
    }
    let mut offset = 44 + 20 * n;
    let mut dir = Vec::new();
    let mut body = Vec::new();
    for (t, b) in s.tables.iter().zip(&blobs) {
        dir.extend_from_slice(&t.tag);
        dir.extend_from_slice(&(offset as u32).to_be_bytes());
        dir.extend_from_slice(&(b.len() as u32).to_be_bytes());
        dir.extend_from_slice(&(t.data.len() as u32).to_be_bytes());
        dir.extend_from_slice(&t.checksum.to_be_bytes());
        body.extend_from_slice(b);
        let padded = b.len().div_ceil(4) * 4;
        body.resize(body.len() + (padded - b.len()), 0);
        offset += padded;
    }
    let length = 44 + dir.len() + body.len();
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(b"wOFF");
    out.extend_from_slice(&s.flavor.to_be_bytes());
    out.extend_from_slice(&(length as u32).to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(total_sfnt as u32).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 20]); // no metadata or private blocks
    out.extend_from_slice(&dir);
    out.extend_from_slice(&body);
    Ok(out)
}

fn read_woff(b: &[u8]) -> Result<Sfnt> {
    if b.get(0..4) != Some(b"wOFF") {
        return Err(UfcError::invalid("not a WOFF file"));
    }
    let flavor = be32(b, 4)?;
    let n = be16(b, 12)? as usize;
    if n == 0 || n > 512 {
        return Err(UfcError::invalid("implausible table count"));
    }
    let mut tables = Vec::with_capacity(n);
    for i in 0..n {
        let r = 44 + i * 20;
        let tag: [u8; 4] = b
            .get(r..r + 4)
            .ok_or_else(|| UfcError::invalid("truncated WOFF directory"))?
            .try_into()
            .unwrap();
        let off = be32(b, r + 4)? as usize;
        let clen = be32(b, r + 8)? as usize;
        let olen = be32(b, r + 12)? as usize;
        let cs = be32(b, r + 16)?;
        if olen > 256 * 1024 * 1024 {
            return Err(UfcError::resource("WOFF table larger than 256 MiB"));
        }
        let comp = b
            .get(off..off + clen)
            .ok_or_else(|| UfcError::invalid("WOFF table extends past end of file"))?;
        let data = if clen < olen {
            let mut d = Vec::with_capacity(olen);
            flate2::read::ZlibDecoder::new(comp)
                .take(olen as u64 + 1)
                .read_to_end(&mut d)
                .map_err(|e| UfcError::invalid(format!("corrupt WOFF table: {e}")))?;
            if d.len() != olen {
                return Err(UfcError::invalid("WOFF table length mismatch"));
            }
            d
        } else if clen == olen {
            comp.to_vec()
        } else {
            return Err(UfcError::invalid(
                "WOFF compressed length exceeds original length",
            ));
        };
        tables.push(Table {
            tag,
            checksum: cs,
            data,
        });
    }
    tables.sort_by_key(|t| t.tag);
    Ok(Sfnt { flavor, tables })
}

// ------------------------------------------------------------------ WOFF 2.0

const KNOWN_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

fn base128(mut v: u32, out: &mut Vec<u8>) {
    let mut bytes = vec![(v & 0x7F) as u8];
    v >>= 7;
    while v > 0 {
        bytes.push((v & 0x7F) as u8 | 0x80);
        v >>= 7;
    }
    bytes.reverse();
    out.extend_from_slice(&bytes);
}

fn write_woff2(s: &Sfnt) -> Result<Vec<u8>> {
    let mut dir = Vec::new();
    let mut stream = Vec::new();
    for t in &s.tables {
        let idx = KNOWN_TAGS.iter().position(|k| **k == t.tag);
        // Null transform: version 3 for glyf/loca, version 0 for everything else.
        let version: u8 = if &t.tag == b"glyf" || &t.tag == b"loca" {
            3
        } else {
            0
        };
        match idx {
            Some(i) => dir.push((version << 6) | i as u8),
            None => {
                dir.push((version << 6) | 63);
                dir.extend_from_slice(&t.tag);
            }
        }
        base128(t.data.len() as u32, &mut dir);
        stream.extend_from_slice(&t.data);
    }
    let mut compressed = Vec::new();
    {
        let params = brotli::enc::BrotliEncoderParams {
            quality: 11,
            lgwin: 22,
            mode: brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_FONT,
            ..Default::default()
        };
        brotli::BrotliCompress(&mut stream.as_slice(), &mut compressed, &params)
            .map_err(|e| UfcError::internal(format!("brotli: {e}")))?;
    }
    let total_sfnt = 12
        + 16 * s.tables.len()
        + s.tables
            .iter()
            .map(|t| t.data.len().div_ceil(4) * 4)
            .sum::<usize>();
    let header_len = 48;
    let length = (header_len + dir.len() + compressed.len()).div_ceil(4) * 4;
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(b"wOF2");
    out.extend_from_slice(&s.flavor.to_be_bytes());
    out.extend_from_slice(&(length as u32).to_be_bytes());
    out.extend_from_slice(&(s.tables.len() as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(total_sfnt as u32).to_be_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 20]);
    out.extend_from_slice(&dir);
    out.extend_from_slice(&compressed);
    out.resize(length, 0);
    Ok(out)
}

const MAX_WOFF2_DECODED: u64 = 256 * 1024 * 1024;

fn read_woff2(b: &[u8]) -> Result<Sfnt> {
    use allsorts::binary::read::ReadScope;
    if b.get(0..4) != Some(b"wOF2") {
        return Err(UfcError::invalid("not a WOFF2 file"));
    }
    // Bound the Brotli expansion before handing the data to the parser (decompression bombs).
    let n = be16(b, 12)? as usize;
    let comp_len = be32(b, 20)? as usize;
    let mut pos = 48;
    for _ in 0..n {
        let flags = *b
            .get(pos)
            .ok_or_else(|| UfcError::invalid("truncated WOFF2 directory"))?;
        pos += 1 + if flags & 63 == 63 { 4 } else { 0 };
        let tag_idx = flags & 63;
        let version = flags >> 6;
        let transformed = if tag_idx == 10 || tag_idx == 11 {
            version != 3
        } else {
            version != 0
        };
        for _ in 0..(1 + transformed as usize) {
            loop {
                let byte = *b
                    .get(pos)
                    .ok_or_else(|| UfcError::invalid("truncated WOFF2 directory"))?;
                pos += 1;
                if byte & 0x80 == 0 {
                    break;
                }
            }
        }
    }
    let flavor = be32(b, 4)?;
    if flavor == u32::from_be_bytes(*b"ttcf") {
        return Err(UfcError::unsupported(
            "WOFF2 font collections are not supported",
        ));
    }
    let comp = b
        .get(pos..pos + comp_len)
        .ok_or_else(|| UfcError::invalid("WOFF2 data is truncated"))?;
    let mut sink = std::io::sink();
    let expanded = std::io::copy(
        &mut brotli::Decompressor::new(comp, 4096).take(MAX_WOFF2_DECODED + 1),
        &mut sink,
    )
    .map_err(|e| UfcError::invalid(format!("corrupt WOFF2 data: {e}")))?;
    if expanded > MAX_WOFF2_DECODED {
        return Err(UfcError::resource("WOFF2 font expands beyond 256 MiB"));
    }
    let font = ReadScope::new(b)
        .read::<allsorts::woff2::Woff2Font<'_>>()
        .map_err(|e| UfcError::invalid(format!("could not decode WOFF2: {e:?}")))?;
    let flavor = font.flavor();
    let provider = font
        .table_provider(0)
        .map_err(|e| UfcError::invalid(format!("could not decode WOFF2 tables: {e:?}")))?;
    let mut tables: Vec<Table> = provider
        .into_tables()
        .into_iter()
        .map(|(tag, data)| Table {
            tag: tag.to_be_bytes(),
            checksum: checksum(&data),
            data: data.into_vec(),
        })
        .collect();
    tables.sort_by_key(|t| t.tag);
    Ok(Sfnt { flavor, tables })
}

fn load(from: &str, data: &[u8]) -> Result<Sfnt> {
    match from {
        "ttf" | "otf" => parse_sfnt(data),
        "woff" => read_woff(data),
        "woff2" => read_woff2(data),
        _ => Err(UfcError::unsupported(from.to_string())),
    }
}

fn convert(ctx: &Ctx) -> Result<()> {
    let data = ctx.read_input()?;
    let mut sfnt = load(ctx.route.from, &data)?;
    let is_cff = sfnt.flavor == CFF;
    match ctx.route.to {
        "ttf" if is_cff => {
            return Err(UfcError::invalid(
                "this font has CFF (PostScript) outlines; convert it to OTF instead of TTF",
            ));
        }
        "otf" if !is_cff => {
            return Err(UfcError::invalid(
                "this font has TrueType outlines; convert it to TTF instead of OTF",
            ));
        }
        _ => {}
    }
    // Normalise legacy 'true' flavour.
    if !is_cff {
        sfnt.flavor = TRUETYPE;
    }
    for t in sfnt.tables.iter_mut() {
        if &t.tag != b"head" {
            t.checksum = checksum(&t.data);
        }
    }
    let out = match ctx.route.to {
        "ttf" | "otf" => write_sfnt(&sfnt),
        "woff" => write_woff(&sfnt)?,
        "woff2" => write_woff2(&sfnt)?,
        other => return Err(UfcError::unsupported(other.to_string())),
    };
    ctx.write_output(&out)
}

/// Validation: unwrap the container and parse the font with ttf-parser.
pub fn validate_font(fmt: &str, path: &Path) -> Result<()> {
    let data = std::fs::read(path).map_err(|e| UfcError::io_at(path, e))?;
    let sfnt = load(fmt, &data).map_err(|e| UfcError::validation(e.message))?;
    let bytes = write_sfnt(&sfnt);
    let face = ttf_parser::Face::parse(&bytes, 0)
        .map_err(|e| UfcError::validation(format!("font did not parse: {e}")))?;
    if face.number_of_glyphs() == 0 {
        return Err(UfcError::validation("font has no glyphs"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables_of(s: &Sfnt) -> Vec<([u8; 4], Vec<u8>)> {
        s.tables.iter().map(|t| (t.tag, t.data.clone())).collect()
    }

    #[test]
    fn woff_and_woff2_roundtrip_bundled_font() {
        let src = parse_sfnt(crate::assets::DEJAVU_SANS_MONO).unwrap();
        let w1 = write_woff(&src).unwrap();
        assert_eq!(tables_of(&read_woff(&w1).unwrap()), tables_of(&src));
        let w2 = write_woff2(&src).unwrap();
        assert!(w2.len() < crate::assets::DEJAVU_SANS_MONO.len());
        assert_eq!(tables_of(&read_woff2(&w2).unwrap()), tables_of(&src));
    }

    #[test]
    fn base128_encoding() {
        let mut v = Vec::new();
        base128(63, &mut v);
        base128(128, &mut v);
        assert_eq!(v, vec![63, 0x81, 0x00]);
    }
}
