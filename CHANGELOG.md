# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased] — rebuild, planned as 1.0.0

**Not released.** The version number is still open: the tag `v1.0.0` already
belongs to a published release of the previous application (2026-05-29), and
its latest release is `v1.1.0`. See `agent/STATE.md`.

A ground-up rebuild. The previous macOS (SwiftUI) and Windows (WinUI 3) apps
are preserved under `legacy/` with their Git history.

### Added
- One shared Rust conversion core for Windows, macOS and Linux, used by both
  the desktop app (Tauri 2 + React) and the `ufc` command-line tool.
- A machine-readable capability registry of 605 routes (593 standard, 12
  experimental). `docs/SUPPORT-MATRIX.md`, the Linux desktop entry and the
  route test suite are generated from it.
- Bundled engines: FFmpeg 9.0 and Pandoc 3.9 ship inside the installers,
  pinned by SHA-256 in `engines/manifest.toml`. Every advertised standard
  conversion works offline after installation, except the office-document
  routes, which use LibreOffice when it is installed.
- A planner that chains up to three conversions (e.g. Markdown → ODT → PDF)
  and labels each result lossless, lossy or partial.
- File Tools: PDF merge and split, PDF to images (PNG/JPEG, page ranges,
  36–600 DPI), image resize, metadata removal and archive extraction.
- Experimental mode, off by default, with explicit and reversible routes
  (for example text ↔ image containers), each labelled with what it does.
- Context-menu integration: Windows Explorer, a macOS Finder Quick Action,
  and Nautilus, Dolphin, Nemo and Thunar on Linux. It can be added, repaired
  and removed from Settings or with `--install-shell-integration`.
- A queue with progress, cancellation, retry, collision handling (rename,
  skip, overwrite; the source is never overwritten) and optional history.
- Resource limits for pixels, memory, archive size, entry count, compression
  ratio and pages, enforced before allocation.
- Security tests for hostile inputs (zip slip, decompression bombs, pixel
  bombs, XXE, SVG external references, Pandoc file reads), plus mutation
  fuzzing of every in-process route in CI.
- `THIRD-PARTY-NOTICES.md` and a CycloneDX SBOM generated from the lock
  files, with a licence allow-list check in CI.
- CI on Linux (x86_64, arm64), Windows (x64, arm64) and macOS (Apple
  Silicon, Intel), and installer builds with smoke tests: `.deb`,
  AppImage, MSI, NSIS, `.app` and `.dmg`.
- Documentation: README, SECURITY, ENGINES, FORMATS, PLATFORMS, LIMITATIONS
  and BENCHMARKS.

### Changed
- Engines are bundled instead of installed at runtime through Homebrew or
  winget.
- No network access: the update check is gone. New versions are published
  on the GitHub releases page.

### Removed
- "Weird mode" (reinterpreting any file's raw bytes as any format), which
  produced files with misleading extensions. Explicit experimental routes
  replace it.
- Runtime dependencies on 7-Zip, Calibre, FontForge, ImageMagick and MuPDF.
  Their formats are handled in Rust or by the bundled engines, or are listed
  as not supported in `docs/FORMATS.md`.

### Known limitations
See `docs/LIMITATIONS.md`. In short:
- the installers are unsigned;
- LibreOffice is not bundled;
- WebM on Windows on Arm is AV1 rather than VP9;
- the Windows 11 context-menu entry appears under "Show more options".

## Previous releases

`v1.0.0` to `v1.1.0` (May 2026) were the legacy macOS and Windows apps; see
the GitHub releases page and `legacy/`.
