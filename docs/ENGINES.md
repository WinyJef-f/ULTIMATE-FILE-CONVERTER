# Conversion engines

Ultimate File Converter has one conversion core in Rust (`crates/ufc-core`).
Most routes run **in-process** in Rust. Two external programs, FFmpeg and
Pandoc, are **bundled** with the installers and run as separate child
processes. LibreOffice is **optional**: it is not bundled and is used only
when it is already installed. `ufc doctor` (or Settings → Engines in the app)
shows which engines were found, where, and which version.

## Engine search order

For FFmpeg, Pandoc and LibreOffice, the first match wins:

1. `UFC_ENGINE_DIR` (environment) or `engine_dir` in the config file: an explicit override.
2. The installed bundle's `engines/` directory, resolved by Tauri for each
   package type: next to the executable on Windows, `Contents/Resources/engines`
   in the macOS app, and `/usr/lib/<product>/engines` in deb/AppImage. The CLI
   also checks `engines/` next to its own executable.
3. `PATH` and the standard install locations, if "Also use engines installed on
   this system" is on. It is on by default, and can be turned off in Settings
   or with `allow_system_engines = false`.

A route whose engine is missing is reported as *unavailable* with the reason,
and is never attempted.

## In-process (Rust) engines

These are compiled into the `ufc` CLI and the app under their own licences
(see THIRD-PARTY-NOTICES).

| Area | Crates (direct dependencies of `ufc-core`) |
| --- | --- |
| Raster images (PNG, JPEG, GIF, WebP, TIFF, BMP, ICO, TGA, PNM, QOI, DDS, EXR, HDR, AVIF) | `image` (with its format features); JPEG XL decode `jxl-oxide` |
| SVG rendering and SVG → PDF | `resvg`, `usvg`, `svg2pdf` |
| PDF rendering and page count | `hayro`; text extraction `pdf-extract`; page editing (File Tools) `lopdf`; PDF writing `pdf-writer` |
| Audio (WAV, FLAC encode; MP3/Ogg/FLAC decode) | `hound`, `flacenc`, `symphonia` |
| Archives (ZIP, TAR, GZ, BZ2, XZ, ZST, 7z) | `zip`, `tar`, `flate2`, `bzip2`, `xz2`, `zstd`, `sevenz-rust2` |
| Data (JSON, YAML, TOML, CSV, TSV, XML) and spreadsheets (XLSX/ODS read, XLSX write) | `serde_json`, `serde_yaml_ng`, `toml`, `csv`, `roxmltree`, `calamine`, `rust_xlsxwriter` |
| Markdown and HTML text | `pulldown-cmark`, `html2text` |
| Subtitles (SRT, VTT, SBV, ASS) | own parser (`convert/subtitle.rs`) |
| Fonts (TTF, OTF, WOFF, WOFF2) | `allsorts`, `ttf-parser`, `brotli` |
| Experimental routes | `ab_glyph` with the bundled DejaVu Sans Mono font (`assets/fonts`), `rustfft` |

The exact crate versions are pinned in `Cargo.lock`. Every route has a fixture
in `fixtures/files` and is run by `crates/ufc-core/tests/routes.rs`.

## Bundled: FFmpeg

| | |
| --- | --- |
| Version | 9.0.2 static build (9.0 on macOS arm64, 9.0.1 on Windows arm64: see the manifest notes) |
| Build differences | The Windows arm64 build is configured without libvpx and libaom. WebM output there uses SVT-AV1 instead of VP9 (the job warns); every route still passes. |
| Builds | The wheels carry builds from different builders (read from each binary's version string and configure line): Linux x86_64 and arm64 and Windows arm64 are BtbN FFmpeg-Builds; Windows x64 is gyan.dev's "essentials" build; macOS Intel is evermeet.cx's build; the macOS Apple Silicon binary does not name its builder. `engines/manifest.toml` records each as `build`. |
| Configuration | `--enable-gpl`, never `--enable-nonfree`. Every build except macOS Apple Silicon also has `--enable-version3`. Codecs include libx264, libx265, libsvtav1, libmp3lame, libopus, libvorbis and libwebp, plus libvpx everywhere except Windows arm64 |
| Licence | **GPL-3.0-or-later** as configured; the macOS Apple Silicon build is GPL-2.0-or-later, which may be distributed under GPLv3. Text: `licenses/GPL-3.0.txt`, installed as `engines/licenses/ffmpeg-GPL-3.0.txt` |
| Obtained from | The `imageio-ffmpeg` 0.8.2 wheels on PyPI (the wrapper is BSD-2-Clause; only the `ffmpeg` executable is used). See *Builds* for each binary's origin |
| Upstream source | <https://ffmpeg.org/releases/> and <https://git.ffmpeg.org/ffmpeg.git>. Build recipes: <https://github.com/BtbN/FFmpeg-Builds>, <https://www.gyan.dev/ffmpeg/builds/>, <https://evermeet.cx/ffmpeg/>. The GPL source offer for a release must cover each build's FFmpeg source and its statically linked libraries |
| Pinned in | `engines/manifest.toml`: wheel URL, size and SHA-256, plus the SHA-256 of the extracted executable |

How UFC runs it: always with explicit `-i <file>` inputs, an explicit output
format and codec, `-nostdin`, and the `file` protocol only
(`-protocol_whitelist file`). Network protocols and devices are never enabled.
Cancellation kills the whole process tree.

## Bundled: Pandoc

| | |
| --- | --- |
| Version | 3.9 (official release binary) |
| Licence | **GPL-2.0-or-later**. Texts: `licenses/GPL-2.0.txt`, `licenses/pandoc-COPYRIGHT.txt` |
| Obtained from | The `pypandoc_binary` 1.17 wheels on PyPI, which carry the official Pandoc release executables unchanged. macOS uses one universal binary for both architectures. There is no native Windows arm64 build, so the x64 binary runs under Windows 11's x64 emulation (not verified). |
| Upstream source | <https://github.com/jgm/pandoc/releases/tag/3.9> |
| Pinned in | `engines/manifest.toml` |

How UFC runs it: always with `--sandbox` (no file reads beyond the input, no
network), no filters, Lua or templates from the input, and an explicit
reader and writer (agent/DECISIONS.md D-009).

## Optional: LibreOffice

Office layout formats (DOC, DOCX → PDF, ODT, XLS(X), PPT(X), ODS, ODP, RTF to
and from PDF) need LibreOffice. It is not bundled in 2.0.0 (D-003, D-006):
its size and per-platform packaging need their own work. These routes are
labelled **requires LibreOffice** in the app, the CLI and
[SUPPORT-MATRIX.md](SUPPORT-MATRIX.md). They are not part of the offline
release claim unless LibreOffice is installed. UFC runs it headless (`--headless --norestore`) with a fresh, throw-away
user profile per job, so LibreOffice's default macro security applies and
macros are not run. Only `--convert-to` is used.

## Licence compliance for distributors

Installers contain the FFmpeg and Pandoc executables unmodified, next to the
MIT-licensed application ("mere aggregation"). The GPL requires the
corresponding source to be offered with every binary release. The release
checklist (agent/STATE.md) therefore attaches, for each engine version:

- the FFmpeg source tarball for the exact commit, plus the build recipe revision, and
- the Pandoc 3.9 source tarball

to the GitHub release, and THIRD-PARTY-NOTICES links to them.

## Updating an engine

1. Change the pin with a generated manifest (see the comments in
   `engines/manifest.toml`); never edit hashes by hand.
2. `python3 tools/fetch-engines.py` (it checks the wheel hash, then the executable's hash).
3. `UFC_ENGINE_DIR=desktop/src-tauri/engines UFC_REQUIRE_ENGINES=ffmpeg,pandoc cargo test -p ufc-core --test routes`
4. Record the change and the route-suite result in `agent/DECISIONS.md`.
