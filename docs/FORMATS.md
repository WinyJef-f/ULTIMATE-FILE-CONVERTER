# Format coverage and disposition (1.0.0)

The authoritative per-route list is [SUPPORT-MATRIX.md](SUPPORT-MATRIX.md),
generated from the route registry and tested route by route
(`crates/ufc-core/tests/routes.rs`). This page records, for every family in
the product specification, what 1.0.0 supports, what it deliberately does
not, and why. Engines and licences: [ENGINES.md](ENGINES.md).

Fidelity labels used everywhere:
- **lossless**: content kept exactly.
- **lossy**: a lossy codec or format change.
- **partial**: only part of the content is kept, for example the first frame, the text only, or one sheet.
- **representation**: experimental routes only.

## Supported families

| Family | Read | Write | Engine | Notes |
| --- | --- | --- | --- | --- |
| Raster images | PNG, JPEG, GIF, WebP, TIFF, BMP, ICO, TGA, QOI, PNM, HDR, EXR, DDS, JPEG XL | PNG, JPEG, GIF, WebP, TIFF, BMP, ICO, TGA, QOI, PNM, HDR, EXR, AVIF | Rust (`image`, `jxl-oxide`) | WebP output is lossless. Animated inputs: first frame. Float formats: see [Float images](#float-images). |
| Vector | SVG | (via PDF and raster outputs) | Rust (`resvg`, `svg2pdf`) | External references in SVG are never loaded. |
| PDF | PDF | PDF (from images, text, SVG, Office) | Rust (`hayro`, `pdf-extract`, `pdf-writer`, `lopdf`) | PDF → image renders one chosen page; File Tools → **PDF to images** renders every page. PDF → text uses the text layer only (no OCR). Encrypted PDFs are refused. |
| Audio | WAV, FLAC, MP3, AAC, M4A (AAC/ALAC), Ogg Vorbis, Opus, AIFF | same | FFmpeg; WAV↔FLAC in Rust | MP3 below 32 kHz is limited to 160 kbit/s (the job warns). |
| Video | MP4, MKV, MOV, WebM, AVI, MPEG-TS, MPEG | MP4, MKV, MOV, WebM, AVI, MPEG-TS, MPEG, GIF | FFmpeg | H.264/AAC in MP4/MOV/MKV/TS; VP9/Opus in WebM (AV1/Opus where the FFmpeg build has no VP9 encoder, i.e. Windows on Arm). Video → audio extracts the first audio track. Video → image extracts one frame. |
| Documents | Markdown, HTML, DOCX, ODT, RTF, EPUB, LaTeX, reStructuredText | same, plus plain text | Pandoc (sandboxed); Markdown → HTML in Rust | Document structure is converted; page layout and fonts are not. To PDF: through ODT and LibreOffice when it is installed, otherwise text-only (labelled partial). |
| Office | DOC, DOCX, ODT, RTF, XLS, XLSX, ODS, PPT, PPTX, ODP | same family, and PDF | LibreOffice (optional, not bundled); XLS/XLSX/ODS → CSV and CSV → XLSX in Rust | Layout fidelity depends on LibreOffice's filters; no promise of identical layout. Macros never run. |
| Data | CSV, TSV, JSON, JSON Lines, YAML, TOML, XML | same | Rust | Tree formats convert through a JSON data model; see [XML mapping](#xml-mapping). TOML cannot store `null`: such conversions fail rather than drop data. |
| Text | TXT | TXT, PDF | Rust | PDF typesetting uses the bundled DejaVu Sans Mono font. Scripts it lacks (for example CJK) show as empty boxes. |
| Archives | ZIP, TAR, TAR.GZ, TAR.BZ2, TAR.XZ, TAR.ZST, 7z, GZ, BZ2, XZ, ZST | same | Rust | Repacking keeps files, folders and modification times. Links and special files are skipped with a warning. Traversal, bomb and entry limits are enforced. |
| Fonts | TTF, OTF, WOFF, WOFF2 | same | Rust (`allsorts`, `brotli`) | Lossless repackaging between the desktop formats and the WOFF/WOFF2 web wrappers. There is no TTF ↔ OTF route: that would need TrueType ↔ CFF outline conversion. WOFF/WOFF2 unwrap to TTF or OTF depending on the outlines inside. |
| Subtitles | SRT, WebVTT, ASS/SSA, SBV | same | Rust | Timing and text are kept. ASS styling and positioning are dropped when converting to the simpler formats. |

File Tools (not format conversions): merge PDFs, split PDF, PDF to images,
remove image metadata, resize images, extract archives, SHA-256 checksums.

Experimental routes (off by default, always labelled): text → image, image →
video, image → sound, audio → spectrogram, and reversible byte containers
(any file → PNG, WAV, ZIP or Base64 text, and back). See SUPPORT-MATRIX.md.

## Deferred or excluded families

| Family | Disposition | Reason |
| --- | --- | --- |
| HEIF/HEIC | Deferred | Needs libheif plus an HEVC decoder (a patent-encumbered codec), and there is no maintained pure-Rust decoder. |
| Camera RAW (CR2, NEF, ARW, DNG, …) | Deferred | Needs LibRaw or rawler, plus demosaicing and colour-management decisions that deserve their own validation suite. |
| EPS/PostScript | Excluded | Requires Ghostscript (AGPL) or a commercial interpreter; interpreting PostScript is executing a program. |
| AVIF input, DDS/JPEG XL output | Deferred | No maintained encoder/decoder in the Rust stack for that direction. AVIF *output* is supported. |
| RAR | Excluded | The RAR decompression licence forbids using the code to recreate the compression algorithm and is not OSI-compatible. Open-source alternatives (libarchive) read only some RAR versions. |
| 3D (OBJ, STL, PLY, glTF, GLB, FBX, 3MF) | Deferred | Needs a mesh library (for example Assimp) and a validation approach per format. FBX is proprietary. |
| CAD (STEP, IGES, BREP, DXF) | Deferred | Needs Open CASCADE (LGPL with exception) and specialist validation. Conversions would be lossy in ways that are hard to state honestly. |
| Scientific (Parquet, Arrow, FITS, HDF5, NetCDF) | Deferred | Typed columnar or array data with no faithful mapping to the supported data formats beyond CSV/JSON. Planned after 1.0.0, starting with Parquet/Arrow ↔ CSV/JSON. |
| OCR | Excluded | Spec allows only deterministic, non-AI OCR; current open engines (Tesseract 4+) use learned LSTM models. |
| DRM-protected media, password removal | Excluded | Never supported (SECURITY.md). |
| Executables | Excluded | No conversion to or from executable formats. |

## XML mapping

Used for XML ↔ JSON/YAML/TOML (`convert/data.rs`):

- The document becomes an object with one key, the root element's name.
- An element becomes an object. Attributes are keys prefixed with `@`
  (`@id`), with the namespace prefix kept (`@xml:lang`). Text content is
  `#text`. An element with only text becomes a plain string, and an empty
  element becomes `null`.
- Repeated child elements with the same name become an array.
- Comments, processing instructions, the DOCTYPE and the interleaving order
  of mixed text and elements are not kept. That is why XML → other routes
  are marked **partial**.
- Writing XML reverses the mapping: `@key` becomes an attribute, `#text`
  becomes text, and arrays repeat the element. Keys that are not valid XML
  names have invalid characters replaced. A root that is not a single-key
  object is wrapped in `<root>`.
- Documents containing a DTD (`<!DOCTYPE …>`) are refused, so no entity
  can be expanded or loaded (no "billion laughs", no XXE). Only the five
  predefined entities and character references are understood. Nesting deeper
  than 512 levels is refused.

## Float images

EXR and HDR hold scene-linear light values. Converting to 8- or 16-bit formats
clips to [0, 1] and applies the sRGB transfer curve. Converting 8-bit images to
EXR/HDR linearises them. There is no tone mapping, so very bright HDR content
clips (agent/DECISIONS.md D-011).
