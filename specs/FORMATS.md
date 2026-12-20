# Coverage backlog (not a support claim)
Prioritize broad tested coverage; read/write support is asymmetric. Investigate maintained Rust libraries first, mature native engines second. Verify versions, codecs, redistribution and security before adoption.

| Family | Candidate formats | Candidate engines |
|---|---|---|
| Raster | PNG JPEG WebP GIF TIFF BMP ICO AVIF HEIF JPEG XL RAW | image, libvips, ImageMagick, libheif, libraw |
| Vector | SVG PDF EPS | resvg, PDF renderer, licensed PostScript engine |
| Audio | WAV FLAC MP3 AAC OGG Opus ALAC AIFF M4A | FFmpeg, native libraries |
| Video | MP4 MKV MOV WebM AVI MPEG TS GIF | FFmpeg |
| Office | DOCX DOC ODT RTF XLSX XLS ODS PPTX PPT ODP | LibreOffice headless |
| Text/ebook | TXT MD HTML EPUB CSV JSON XML YAML TOML | Pandoc, Rust parsers |
| PDF | PDF, page images, text | PDFium, qpdf or alternatives |
| Archive | ZIP TAR GZ BZ2 XZ ZST 7Z RAR (read where lawful) | libarchive, Rust crates, 7-Zip |
| 3D | OBJ STL PLY GLTF GLB FBX 3MF | Assimp, specialist libraries |
| CAD | STEP IGES BREP DXF | Open CASCADE and vetted adapters |
| Scientific/data | TSV Parquet Arrow FITS HDF5 NetCDF | Arrow and specialist libraries |
| Fonts | TTF OTF WOFF WOFF2 | vetted font libraries |

Include conventional compression, resizing, merging/splitting, metadata stripping, archive extraction, media extraction, PDF operations, deterministic non-AI OCR only if feasible and explicitly documented (no bundled learned AI models; omit if ambiguous). For each candidate record supported direction, options, fidelity limitations, license, fixture, platform and reason for deferral. Do not promise proprietary formats, DRM removal, arbitrary executable conversion, or perfect Office layout. Validate archive traversal and decompression limits. Prioritize common formats before niche families; release gates require explicit disposition of every family, not universal support.
