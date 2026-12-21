# Known limitations (2.0.0)

Per-route fidelity (what each conversion keeps and drops) is stated in the
app, in `ufc routes`, and in [SUPPORT-MATRIX.md](SUPPORT-MATRIX.md). This page
lists the limits that cut across routes. Family-level gaps (HEIF, RAW, RAR,
3D, CAD, OCR and others) are explained in [FORMATS.md](FORMATS.md).

## Engines and fidelity

- **Office layout formats need LibreOffice, which is not bundled.** That
  covers DOC/DOCX/ODT/RTF ↔ PDF and the spreadsheet and presentation
  formats. Without LibreOffice these routes show as *requires LibreOffice*
  and are not part of the offline guarantee.
- **Documents to PDF without LibreOffice are text-only.** Markdown, HTML and
  similar go to PDF through ODT and LibreOffice when it is installed, keeping
  headings, emphasis and tables. Otherwise the only route is plain text
  typeset in a monospace font, labelled *partial*.
- **Text → PDF and text → image use DejaVu Sans Mono**, which has no CJK
  and only limited coverage of some other scripts. Missing glyphs show as
  empty boxes.
- **PDF → text reads the text layer only.** Scanned pages produce no text, and there is no OCR.
- **PDF → image renders one page per conversion**; use File Tools → PDF to
  images for every page. Rendering uses hayro, a young pure-Rust renderer:
  unusual PDFs may render differently from Acrobat or pdf.js. The
  conversion does not fail when that happens.
- **Animated GIF/WebP → still formats keep the first frame.** GIF → WebP is a still image too.
- **WebP output is always lossless** (larger files than lossy WebP).
  **WebM output drops transparency** (VP9 in yuv420p).
- **On Windows on Arm, WebM video is AV1, not VP9.** The bundled FFmpeg
  build for that platform has no VP9 encoder, so UFC encodes AV1 (SVT-AV1)
  in WebM and says so in the job's warnings. Current browsers and VLC play
  it; some older devices only play VP9.
- **HDR/EXR → 8-bit clips without tone mapping.** Very bright areas become white.
- **MP3 below 32 kHz is limited to 160 kbit/s.** The job warns when a higher
  bitrate was requested. Choose a 44.1 or 48 kHz sample rate for higher bitrates.
- **There is no TTF ↔ OTF outline conversion.** Font routes repackage tables.
- **XML → JSON/YAML/TOML** loses comments, processing instructions and
  mixed-content order. XML with a DTD is refused for security.
- **Video conversions re-encode by default** (H.264/AAC, VP9/Opus and others
  per container). The *remux* option copies the streams instead, which is
  fast and lossless, but it fails if the target container cannot hold the
  source codecs.

## Platforms

- **Release builds have no developer signature.** Windows SmartScreen warns, and macOS needs "Open Anyway" once (macOS builds are ad-hoc signed). See PLATFORMS.md.
- **Verified so far:**
  - Linux x86_64 in development: the full route suite, the `.deb` installed
    and uninstalled, and the GUI driven on Xvfb.
  - Linux arm64 in CI: the full route suite with the bundled engines.
  - Windows (x64, arm64) and macOS (Apple Silicon, Intel): the full test
    suite, including every route with the bundled FFmpeg and Pandoc, passes in
    CI (LibreOffice routes are skipped there). Installers and the GUI on these
    systems have only been built and smoke-tested in CI, not used by a person.
- **Windows 11 shows the context-menu entry under "Show more options".**
- **Switching from the `.exe` installer to the `.msi` keeps the old folder.**
  The `.exe` uninstaller keeps its install-location registry entry unless
  "Delete app data" is ticked, and the MSI then installs into that folder
  (standard Tauri installer behaviour). Tick "Delete app data" when
  uninstalling to start clean. Use one installer type per machine.
- **Windows on Arm runs the x64 Pandoc under emulation.** There is no native arm64 Pandoc build.
- **The macOS Quick Action** may need enabling once in System Settings.
- **The AppImage build** uses Tauri's linuxdeploy tooling, which is
  downloaded at build time. It has only been built in CI.
- **Linux single-instance hand-off** (opening files in the running window)
  uses D-Bus. It is present in every desktop session but not in bare
  X/Wayland sessions; without it, a second window opens instead.

## Performance

- **Conversions that load the whole input** (images, PDF, data formats, fonts)
  refuse inputs over 512 MiB by default. Streaming routes (FFmpeg, archives)
  have no such limit. The limit is configurable.
- **Batch concurrency** defaults to the number of CPU cores, at most 4. Video
  encodes are themselves multi-threaded, so large video batches can saturate
  the machine.
- Measured numbers for one machine: [BENCHMARKS.md](BENCHMARKS.md).
