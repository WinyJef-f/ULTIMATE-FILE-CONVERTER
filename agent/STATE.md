# Persistent state

Branch: `rebuild/v1.0.0` (from `main`; main untouched). Pushed to origin.
Current milestone: M3 (desktop app) — core engine, CLI, experimental routes and File Tools are done and tested.

## Status by milestone
| Milestone | State | Evidence |
|---|---|---|
| M0 audit | done | docs/M0-AUDIT.md, commit 6652efb |
| M1 core + CLI | done | f9a22cf |
| M2 standard routes | done | 650b4fc, e6911e1 (605 routes registered) |
| M4 experimental + File Tools | done | 650b4fc, 2a8ea37, e43830f |
| M3 desktop | in progress | — |
| M5 shell/packaging/CI | not started | — |
| M6 hardening | partial (hostile tests) | crates/ufc-core/tests/hostile.rs |
| M7 docs/release | not started | docs/SUPPORT-MATRIX.md generated |

## Evidence log
### 2026-12-20 — Linux x86_64 (Ubuntu 24.04 container), rustc 1.97
- `cargo test --workspace` → all pass: core unit 28, hostile/policy 15, round-trip 6, tools 5, route suite 1 (605 routes), CLI 7 + matrix freshness 1.
- Route suite (`cargo test -p ufc-core --test routes`):
  - system engines (FFmpeg 6.1.1, Pandoc 3.1.3, LibreOffice 24.2.7.2): 584 passed, 21 skipped (Pandoc sandbox data files, see D-009), 0 failed.
  - with official Pandoc 3.9 via `UFC_ENGINE_DIR`: 605 passed, 0 skipped, 0 failed.
- `cargo clippy --workspace --all-targets`: no warnings.
- Manual verification: rendered TXT→PNG and spectrogram images inspected; WAV→FLAC→WAV bit-identical; EXR output checked with FFmpeg's decoder; File Tools checked with pdfinfo/pdftotext/identify.
- Platforms NOT tested: Windows, macOS, Linux ARM64 (no runners in this environment).

## Blockers / unverifiable here
- GitHub release downloads return 403 through the proxy: prebuilt FFmpeg/Pandoc cannot be fetched or bundled from this environment (D-006). PyPI is reachable.
- No Windows/macOS machines or runners: installers, context menus and the app on those OSes are unverified.
- No code-signing or notarisation credentials.

## Next actions
1. Desktop app (Tauri 2 + React): build on Linux, screenshot-verify.
2. Shell integration, engine manifest + acquisition script, CI workflows, installer config.
3. Docs (README, ENGINES, FORMATS limitations, SECURITY, CHANGELOG), THIRD-PARTY-NOTICES, SBOM, benchmarks.
