# Persistent state

Branch: `rebuild/v1.0.0`, created from `main` at `e351f00`. `main` is untouched. Pushed to origin.
Current milestone: M7 (release preparation). M0 to M6 are done. Release is blocked on owner decisions and credentials (see Blockers).
Nothing has been merged or published.

## Status by milestone
| Milestone | State | Evidence |
|---|---|---|
| M0 audit | done | docs/M0-AUDIT.md, 6652efb |
| M1 core + CLI | done | f9a22cf |
| M2 standard routes | done | 650b4fc, e6911e1. 605 routes registered. |
| M3 desktop | done | 3b61606. Linux GUI driven on Xvfb; screenshots in docs/screenshots. |
| M4 experimental + File Tools | done | 650b4fc, 2a8ea37, e43830f, 9c06317 (PDF → images) |
| M5 shell/packaging/CI | done, with gaps | 3072e57, 0391db8, 9c06317. Gaps: action SHA pinning (D-016); Windows/macOS installers verified only by CI smoke tests. |
| M6 hardening | done | 83a9f03. Hostile-input tests, mutation fuzzing, panic isolation, licence audit, benchmarks. |
| M7 docs/release | docs done; release blocked | README, CHANGELOG, SECURITY, docs/*. No release candidate tagged (see Blockers). |

## Evidence log

### 2026-12-20, Linux x86_64 (Ubuntu 24.04 container), rustc 1.97, 4 vCPU
Commands (from the repository root):
- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `UFC_ENGINE_DIR=$PWD/desktop/src-tauri/engines UFC_REQUIRE_ENGINES=ffmpeg,pandoc cargo test --workspace --locked --no-fail-fast`: all pass. Breakdown:
  - CLI: unit 2, integration 8.
  - Core: lib 33, fuzz 1, hostile 15, roundtrip 6, routes 2, tools 6.
  - Desktop: 1.
- Route suite with the bundled FFmpeg 9.0.2, Pandoc 3.9 and system LibreOffice 24.2: 605/605 passed.
- `python3 tools/gen-notices.py --check`: passes. Output is identical across `PYTHONHASHSEED` values; before 9c06317 it was not deterministic.
- `cd desktop && npm ci && npm run build`: ok.
- Fuzzing: `UFC_FUZZ_SEED={1,2,3,4} UFC_FUZZ_ITERS=200 cargo test --release -p ufc-core --test fuzz`.
  - 272,000 cases. No panics, internal errors, time-outs, partial files or modified inputs.
  - One bug was found and fixed first: a corrupt ZIP entry during ZIP → 7z was reported as an internal error.
- Benchmarks: `cargo build --release -p ufc-cli && UFC_ENGINE_DIR=… python3 tools/bench.py --runs 5`, on an otherwise idle machine. Results: docs/BENCHMARKS.md.
- Packaging: release `.deb` (122.5 MiB).
  - `tools/smoke-package.sh deb` passed.
  - `dpkg -i` installed it; `--doctor` showed the bundled engines; `desktop-file-validate` was clean.
  - A file opened from the command line converted in the GUI.
  - `dpkg -r` removed everything and kept user files.
- Shell integration (Linux): install and uninstall are idempotent; the Thunar XML stays valid; the GUI buttons work.

### CI (GitHub Actions, `.github/workflows/ci.yml`)
- Run 50658292555 (9c06317):
  - Passed: lint, ubuntu-24.04, ubuntu-24.04-arm, windows-2025, macos-15, macos-15-intel. Each ran the full test suite, with every FFmpeg/Pandoc route against the bundled engines; LibreOffice routes were skipped.
  - windows-11-arm failed: its FFmpeg has no libvpx, so the 7 WebM routes failed. Fixed in 83a9f03 (D-018).
  - The package job was skipped because the test job failed.
- Run 50661317660 (83a9f03): see the update below.

## Blockers and things not verifiable here
1. **Version number (owner decision).** Tag `v1.0.0` already exists, on a published legacy release (2026-05-29), and the latest legacy release is `v1.1.0`. Publishing the rebuild as 1.0.0 would collide with that tag and look older than v1.1.0. The code says 1.0.0, as the spec asks. Choose a version, for example 2.0.0, before tagging.
2. **No code-signing or notarisation credentials** (Windows Authenticode, Apple Developer ID). The installers are unsigned.
3. **Action SHA pinning (D-016).** This session's GitHub access cannot resolve commit SHAs of `actions/*`. Pin them before release.
4. **GPL source for the bundled engines.** The release must attach, or offer, the FFmpeg and Pandoc corresponding source (docs/ENGINES.md). Not done, because there is no release.
5. **Not tested by a person:** Windows and macOS installers and GUIs (CI smoke tests only); the Windows Explorer verb and the macOS Quick Action in a real session; AppImage (CI only); Linux arm64 packages.
6. **Environment limits:** GitHub release downloads return 403 here, so engines are pinned via PyPI wheels (D-013). LibreOffice is not bundled (D-003).

## Next actions
1. The owner chooses the release version. Then bump `Cargo.toml`, `tauri.conf.json` and `package.json`, and finalise CHANGELOG.
2. Pin action SHAs; add signing secrets if available.
3. Tag a release candidate from CI artifacts. Generate `SHA256SUMS` over the artifacts. Attach the GPL source archives.
4. After owner approval: merge `rebuild/v1.0.0` into `main`, and publish.
