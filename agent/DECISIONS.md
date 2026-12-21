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

## D-012 (2026-12-20) Context-menu integration: per-user, launch-only
Every platform registers a launcher that starts the app with the selected paths as separate argv entries (`desktop/src-tauri/src/shell.rs`). Linux: Nautilus script, Dolphin service menu, Nemo action, and a Thunar `uca.xml` entry that is merged with, and removed from, the user's own actions. Windows: a classic `*\shell` verb, in HKCU from NSIS and the app, and HKMU from the MSI so a per-machine install does not trip ICE57. macOS: a Finder Quick Action plus the open-documents event. A Windows 11 top-level entry needs an `IExplorerCommand` handler with package identity (MSIX or a sparse package), which is out of scope for 1.0.0: documented in docs/PLATFORMS.md. Alternatives rejected: a native shell-extension DLL in Explorer's process (crash and attack surface) and system-wide Linux files (needs root).

## D-013 (2026-12-20) Engine binaries pinned via PyPI wheels
GitHub release downloads are blocked here (403), and FFmpeg publishes no official binaries. The engines therefore come from PyPI wheels that carry them unchanged: `imageio-ffmpeg` 0.8.2 (FFmpeg 9.0.x, BtbN static GPLv3 builds) and `pypandoc_binary` 1.17 (official Pandoc 3.9). `engines/manifest.toml` pins each wheel's URL, size and SHA-256, plus the SHA-256 of the extracted executable taken from the wheel's RECORD. `tools/fetch-engines.py` verifies both and refuses on mismatch (tested by tampering a hash). Evidence: the Linux x86_64 binaries hash-match the ones the route suite ran with, and 605/605 routes passed (LibreOffice routes used the system install). Trade-off: provenance runs through the wheel packagers; release builds should be able to switch to direct upstream URLs once reachable, keeping the same executable hashes where the builds are identical. GPL source obligations: docs/ENGINES.md.

## D-014 (2026-12-20) FFmpeg 9: explicit VP9 pixel format
The route suite with the bundled FFmpeg 9.0.2 found gif→webm failing: FFmpeg 9 auto-selects `gbrap` for RGBA input and libvpx-vp9 rejects it. WebM output now always uses `-pix_fmt yuv420p` (the same as the MP4 branch, and the most widely playable). GIF transparency is not carried into WebM, which no route description claimed.

## D-015 (2026-12-20) Offline WebView2, macOS 12 minimum, rlib-only desktop crate
Windows installers embed the WebView2 offline installer, because the spec requires full offline installers and does not cap size. The macOS minimum is 12.0 because the pinned arm64 FFmpeg is built for macOS 12. The desktop library is built as `rlib` only: staticlib/cdylib exist for Tauri mobile targets, which are not built, and cost 3.5 GB per debug build.

## D-016 (2026-12-20) CI actions pinned to major tags, not SHAs (open item)
This session cannot resolve action commit SHAs: its GitHub access is scoped to this repository. The workflow uses only first-party `actions/*` at major tags, with `permissions: contents: read`, `persist-credentials: false` and Dependabot for actions. Before the 1.0.0 release, pin each action to a full commit SHA (supply-chain requirement).

## D-017 (2026-12-20) Formatted Markdown/HTML → PDF through ODT
The planner chose md→txt→pdf (Partial) even with LibreOffice installed, because no chain through a formatted document existed. `odt` is now a planner pivot: Markdown/HTML/RST/LaTeX → PDF goes Pandoc → ODT → LibreOffice → PDF (Lossy, keeps headings, emphasis, tables). Without LibreOffice the text chain remains and is labelled Partial. Alternative rejected: bundling a LaTeX engine for Pandoc's PDF writer (hundreds of MB, more GPL/LPPL components). Tests: `planner::tests::markdown_to_pdf_*`.

## D-018 (2026-12-20) WebM falls back to AV1 when FFmpeg has no VP9
CI found that the pinned Windows arm64 FFmpeg (BtbN build in imageio-ffmpeg 0.8.2) is configured with `--disable-libvpx --disable-libaom`, so all seven WebM routes failed there. WebM now tries libvpx-vp9 → libvpx (VP8) → libsvtav1 → librav1e and warns when it is not VP9. AV1/Opus in WebM is a standard WebM profile. Alternative rejected: dropping WebM on that platform (an advertised route would vanish) or a separate arm64 FFmpeg source (none pinned/reachable from here). Test: `webm_falls_back_to_av1_without_libvpx` hides the VP8/VP9 encoders and probes the outputs (all seven sources). SVT-AV1 before 2.0 (e.g. in Ubuntu's FFmpeg 6.1) refuses frames under 64 px, so with SVT-AV1 tiny sources are scaled up to 64 px, keeping the aspect ratio; the test passes with both FFmpeg 6.1.1 and 9.0.2.

## D-019 (2026-12-20) Stable-toolchain mutation fuzzing instead of cargo-fuzz
cargo-fuzz/libFuzzer needs nightly; the project builds on stable only. `tests/fuzz.rs` is a deterministic mutation fuzzer over every in-process route that runs in the normal test suite (12 mutants/route in CI) and can run long campaigns via `UFC_FUZZ_ITERS`/`UFC_FUZZ_SEED`. It is not coverage-guided; coverage-guided fuzzing of the parsers remains a post-1.0 improvement. Also: `run_job` now catches panics so one crashing decoder cannot stall a batch.

## D-020 (2026-12-20) LF line endings in the repository
Windows CI checked out generated docs with CRLF and the freshness tests failed. `.gitattributes` pins `eol=lf` for text and marks binaries; the freshness tests also ignore CR so a local `autocrlf` checkout cannot fail them.

## D-021 (2026-12-20) PDF → images as a File Tool, not a route
Multi-page PDF → PNG/JPEG produces one file per page, which does not fit the one-input/one-output route model. It is a File Tool (`ufc tool pdf-images`, desktop File Tools) with page ranges and 36–600 DPI, rendered by hayro under the pixel limit. The single-output `pdf-to-png`/`pdf-to-jpeg` routes keep rendering one chosen page (default page 1).

## D-022 (2026-12-20) Release version 2.0.0
The specification targets "1.0.0", but the previous application already published `v1.0.0` to `v1.1.0` (May 2026) from this repository. Reusing 1.0.0 would collide with an existing tag and sort below v1.1.0 for current users. The owner chose 2.0.0. Earlier entries that say "1.0.0" mean this release. The branch keeps its name `rebuild/v1.0.0`; the construction-kit specs and the M0 audit are left as written.

## D-023 (2026-12-20) FFmpeg builds differ by target (correction to D-013)
D-013 called every pinned FFmpeg a BtbN build, which was only verified on Linux x86_64. Reading every binary's version string and configure line shows: BtbN on Linux x86_64/arm64 and Windows arm64; gyan.dev "essentials" on Windows x64; evermeet.cx (tessus) on macOS Intel; macOS Apple Silicon unnamed and configured without `--enable-version3` (GPL-2.0-or-later). None uses `--enable-nonfree`. The manifest now records `build` per target and docs/ENGINES.md lists them. Consequence: the release's GPL corresponding-source offer must cover each of these builds, not one BtbN tree.

## D-024 (2026-12-21) Ad-hoc signing of macOS builds
Owner testing found the CI `.dmg` app reported as "damaged and can't be opened" after a Safari download. With no signing identity, tauri-bundler 2.11.1 skips `codesign` entirely, so only the linker's signature on the main executable existed and the bundle had no seal; Gatekeeper reports such a quarantined bundle as damaged, with no "Open Anyway". CI never saw it because nothing it runs is quarantined. Now `bundle.macOS.signingIdentity = "-"` (tauri-macos-sign 2.5.0 runs `codesign --force -s -` on the bundle) with `hardenedRuntime: false`, as recommended for ad-hoc signatures. The smoke test requires `codesign --verify --deep --strict` on the `.app` and on the app inside the mounted `.dmg`. A Developer ID signature and notarization remain the proper fix (blocked on credentials).
