# Decision log
Owner decisions: Rust core; one desktop product; Windows/macOS/Linux; bundled dependencies; no size cap; no AI; professional simple/advanced UI; CLI; experimental OFF by default; per-route toggles; native context menus; autonomous implementation; free GitHub distribution.
Proposed, not owner-mandated: Tauri/React, SQLite, candidate engines, CLI syntax, installer formats, specific route algorithms. Verify and record alternatives.
For each new decision: date, context, options, choice, rationale, consequences, verification, whether owner approval needed.

---
## D-001 (2026-12-20) Repository layout: legacy preserved under `legacy/`
Context: the new product replaces two per-platform apps. Options: (a) delete the legacy code, (b) leave it at the root, (c) `git mv` it to `legacy/`. Choice: (c). Rationale: history is kept (`git log --follow`), the root stays clean for the Rust workspace, and the legacy CI workflows are disabled so they cannot publish from this branch. Verification: `git status` shows only renames. Owner approval: not needed (reversible, on a branch).

## D-002 (2026-12-20) Stack: Rust workspace + Tauri 2.13 + React/TypeScript (Vite)
Options: Tauri 2, Tauri 3-alpha, egui/iced (native Rust GUI), Electron. Choice: Tauri 2 stable. Rationale: it is stable; one shared Rust backend; the frontend is accessible HTML (screen readers through the platform webview); its bundler produces MSI/NSIS, DMG and AppImage/deb; and it has a single-instance plugin. egui accessibility (AccessKit) is less mature for complex forms. Electron would mean a second runtime and a larger attack surface. Consequence: Linux needs WebKitGTK 4.1 from the OS (a documented OS prerequisite, in line with PLATFORMS.md). Windows needs WebView2 (Evergreen, pre-installed on Windows 11; the installer bundles the bootstrapper).

## D-003 (2026-12-20) Engine strategy: in-process Rust first, bundled sidecars second
Pure-Rust crates handle images, SVG, PDF rendering (hayro), WAV/FLAC, archives, data formats, Markdown, subtitles, fonts (WOFF), and all experimental routes. These work with no external binaries on every platform. FFmpeg (audio/video codecs) and Pandoc (rich documents) run as **bundled sidecar executables**. They are resolved from (1) the app's bundled `engines/` dir, (2) an `UFC_ENGINE_DIR` override, and (3) `PATH`, and `ufc doctor` reports which source was used. LibreOffice (Office layout formats) is too large and complex to bundle for 1.0.0 without a dedicated packaging effort, so Office routes are labelled `requires LibreOffice` and are excluded from release claims unless the engine is detected. See D-006.

## D-004 (2026-12-20) Persistence: TOML config file + SQLite history
Config (route switches, experimental master, defaults) lives in a versioned TOML file in the platform config dir, shared by the GUI and CLI. Migrations are explicit and never re-enable a disabled route. History lives in SQLite (rusqlite, bundled SQLite) with schema migrations, and can be disabled or cleared.

## D-005 (2026-12-20) Legacy "weird mode" not carried forward
It produced arbitrary raw-byte files with misleading extensions, which is forbidden by ENGINE.md. It is replaced by the eight documented experimental routes, each with defined semantics and round-trip tests where reversible.

## D-006 (2026-12-20) Engine binaries cannot be fetched in this session
GitHub release downloads return 403 through the egress proxy. Engine acquisition is scripted with pinned URLs and SHA-256 values in `engines/manifest.toml`, to be run in CI. Local tests use Ubuntu's system FFmpeg 6.1.1 and Pandoc 3.1.3, and this is recorded wherever results are reported. Release artifacts cannot be claimed to bundle engines until a CI run proves it.

## D-007 (2026-12-20) XML via roxmltree; WOFF2 decoding via allsorts; two usvg versions
quick-xml's 0.42 API churn and the unmaintained `woff2` 0.3 crate (does not compile against current `bytes`) were replaced by roxmltree 0.21 (read-only, DTDs refused, node limit) and allsorts 0.17 (WOFF2 decode, behind a brotli expansion pre-check). WOFF2 encoding is our own code (null transforms, brotli 11). svg2pdf 0.13 needs usvg 0.45 while resvg 0.51 uses usvg 0.51; both are linked (renamed `usvg045`) until svg2pdf catches up. Verification: font and SVG routes pass in the route suite.

## D-008 (2026-12-20) Generic byte routes are explicit-only
Route `exp-bytes-to-*` accepts any input but the planner only chooses it for unrecognised input; for a recognised format it must be selected by route ID. Reason: found by tests — with `exp-txt-to-png` disabled, auto-planning silently fell back to packing the text's bytes into pixels, which is not what "TXT→PNG" means. A disabled route now yields `disabled`, never a semantically different substitute.

## D-009 (2026-12-20) Pandoc always sandboxed
Pandoc runs with `--sandbox` so a hostile document cannot pull local files (`![](/etc/passwd)`, includes) into the output. Distribution Pandoc builds that read templates from disk fail docx/odt/epub writing under `--sandbox`; UFC reports `dependency_unavailable` instead of retrying unsandboxed. Official Pandoc releases embed their data files. Verification: with the official Pandoc 3.9 binary (from the PyPI `pypandoc_binary` 1.17 wheel, used only for testing here) all 61 Pandoc routes pass; with Ubuntu's Pandoc 3.1.3, 21 are skipped as dependency_unavailable.

## D-010 (2026-12-20) PDF page editing via lopdf 0.42
File Tools merge/split use lopdf 0.42, already linked through pdf-extract, so no second PDF writer is added. Results are page-counted by hayro, an independent parser. Encrypted PDFs are refused (no password removal).

## D-011 (2026-12-20) Float images: linear ↔ sRGB, no tone mapping
EXR/HDR are scene-linear. Converting to 8/16-bit formats clips to [0,1] and applies the sRGB transfer curve; 8-bit → EXR/HDR linearises. Verified against FFmpeg's EXR decoder (`-apply_trc iec61966_2_1`): RMSE 0.07 % vs source. Real tone mapping is out of scope for 1.0.0 and documented as a limitation.
