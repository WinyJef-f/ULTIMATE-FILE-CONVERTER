# Bundled engines

Release builds place the pinned FFmpeg and Pandoc executables here, with
their licence texts in `licenses/`, by running:

    python3 tools/fetch-engines.py --target <rust-target-triple>

The binaries are not committed. `engines/manifest.toml` (repository root)
pins every URL, size and SHA-256. The app looks in this directory first
(see docs/ENGINES.md).
