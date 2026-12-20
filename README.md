<div align="center">
  <img src="desktop/app-icon.svg" width="120" alt="">
  <h1>Ultimate File Converter</h1>
  <p><b>Select files, choose a format, convert, all on your own computer.</b><br>
  Free and open source for Windows, macOS and Linux. Offline. No accounts, uploads, ads or telemetry.</p>
</div>

![Convert view](docs/screenshots/convert.png)

## What it does

- **Converts about 75 formats** across images, audio, video, documents,
  Office files, PDF, data, archives, fonts and subtitles: 593 standard
  conversion routes, each tested with a real sample file. The full list is
  in [docs/SUPPORT-MATRIX.md](docs/SUPPORT-MATRIX.md), and the per-family
  scope and exclusions are in [docs/FORMATS.md](docs/FORMATS.md).
- **Says what a conversion keeps.** Every route is labelled lossless, lossy
  or partial, with a one-line explanation of what is dropped (for example
  "first frame only" or "formatting is not preserved").
- **Never touches your originals.** Results go into new files. A name clash
  gets a numbered name unless you choose otherwise.
- **Batch conversion.** Drop files or folders, convert to one target, follow progress in the queue, cancel at any time.
- **File Tools:** merge and split PDFs, PDF to images, remove photo metadata
  (EXIF/GPS) without re-compressing, resize images, extract archives safely,
  SHA-256 checksums.
- **Context menu:** "Convert with Ultimate File Converter" in Explorer,
  Finder, GNOME Files, Dolphin, Nemo and Thunar ([details](docs/PLATFORMS.md)).
- **Command line:** `ufc` does everything the app does, with JSON output for scripts.
- **Experimental routes**, off by default and always labelled: turn text
  into an image, an image into sound, audio into a spectrogram, or any file
  into a lossless PNG/WAV/Base64 "container" and back.
- **No AI features.** Conversions are deterministic.

FFmpeg and Pandoc are included in the installers, so audio, video and
document conversions work offline right after installation. Office layout
conversions (Word/Excel/PowerPoint ↔ PDF) use LibreOffice if it is installed
([why it isn't bundled](docs/ENGINES.md#optional-libreoffice)).

## Install

Version 1.0.0 has **not been published yet**. Installers are built by CI for
every commit: `.msi` and `.exe` for Windows, `.dmg` for macOS, and `.deb` and
AppImage for Linux. Once a release is published, it will list installers for
each platform together with `SHA256SUMS`, the SBOM and third-party notices.
Builds are currently unsigned: see [PLATFORMS.md](docs/PLATFORMS.md#signing-external-blocker)
for what your operating system will show.

Supported: Windows 10 (1809) or later, macOS 12 or later, and Linux with
glibc 2.28 and WebKitGTK 4.1 (Ubuntu 22.04+, Debian 12+, Fedora 39+). Both
x86-64 and ARM64 are supported.

To **uninstall**, use the operating system's normal uninstaller. This removes
the context-menu entry the installer added. Your settings and conversion
history stay in your user profile ([locations](docs/PLATFORMS.md#file-locations))
until you delete them, or clear the history in the app first.

## Use

**App:** drop files onto the window (or use *Add files…*), pick a target
format, and press **Convert**. Settings covers the output folder, what to do
on name clashes, concurrency, history, experimental routes, individual
routes, the context menu and engine status.

**Command line:**

```sh
ufc convert photo.png --to webp                 # next to the input
ufc convert ./photos -r --to jpeg -o ./out      # a whole folder
ufc convert talk.wav --to mp3 --option bitrate=128 --json
ufc targets song.flac                           # what can this become?
ufc routes --from md                            # routes, with fidelity
ufc tool pdf-merge a.pdf b.pdf -o both.pdf
ufc tool strip-metadata *.jpg
ufc tool pdf-images report.pdf --format png --dpi 150
ufc doctor                                      # engines and paths
```

Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | success |
| 2 | usage error |
| 3 | unsupported conversion |
| 4 | route disabled |
| 5 | invalid input |
| 6 | engine missing |
| 7 | resource limit |
| 8 | permission denied |
| 9 | output validation failed |
| 10 | I/O error |
| 130 | cancelled |

`ufc --help` documents every command.

## Build from source

Requirements:
- Rust 1.89+
- Node.js 22+
- Python 3.11+
- On Linux: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev` and `librsvg2-dev`

```sh
python3 tools/fetch-engines.py                      # pinned FFmpeg + Pandoc, hash-verified
cargo test --workspace                              # all tests, including every route
cd desktop && npm ci && npx tauri build             # installers in target/release/bundle
```

`cargo build -p ufc-cli --release` builds only the command line. The build
needs the network once, for crates, npm packages and the pinned engines.
After that, nothing at runtime uses the network.

## Documentation

- [docs/FORMATS.md](docs/FORMATS.md): coverage, exclusions and mapping rules
- [docs/SUPPORT-MATRIX.md](docs/SUPPORT-MATRIX.md): every route (generated)
- [docs/ENGINES.md](docs/ENGINES.md): engines, versions, licences, updating
- [docs/PLATFORMS.md](docs/PLATFORMS.md): installers, context menu, file locations
- [docs/LIMITATIONS.md](docs/LIMITATIONS.md): known limitations
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md): measured performance
- [SECURITY.md](SECURITY.md): threat model and how to report vulnerabilities
- [CHANGELOG.md](CHANGELOG.md)

## Licence and credits

Ultimate File Converter is MIT-licensed ([LICENSE](LICENSE)). The installers
also contain FFmpeg (GPL-3.0-or-later), Pandoc (GPL-2.0-or-later) and the
DejaVu fonts, each under its own licence. See
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and the
[SBOM](sbom.cdx.json).

Created by WinyJef-f. Version 1.0.0 is a rewrite of the original
macOS (SwiftUI) and Windows (WinUI) apps around a single Rust core.
The original code is preserved in [legacy/](legacy/).
