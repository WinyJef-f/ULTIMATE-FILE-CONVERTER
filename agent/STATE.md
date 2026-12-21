# Persistent state

Branch: `rebuild/v1.0.0`, created from `main` at `e351f00`. `main` is untouched. Pushed to origin.
Release version: **2.0.0** (owner decision, D-022). Current milestone: M7 (release preparation). M0 to M6 are done. Release is blocked on credentials and owner approval (see Blockers).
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
- Run 50661317660 (83a9f03): cancelled by the next push.
- Run 50661876517 (13d62a6):
  - windows-11-arm: every route passed with the bundled engines, including the 7 WebM routes, now encoded as AV1.
  - The new fallback test failed: it expected VP8 where that build has no libvpx at all. Test bug, fixed in the next commit.
  - Other jobs were cancelled by the next push.
- Run 50663446169 (755325f, v2.0.0):
  - All 7 test jobs passed.
  - Linux `.deb` and AppImage passed the smoke test: bundled FFmpeg and Pandoc found, 565/605 routes usable (the other 40 are LibreOffice and experimental).
  - macOS `.app` passed the same check; the `.dmg` was built but not smoke-tested.
  - The Windows smoke test hung: Git Bash rewrote the NSIS `/S` switch, so the installer waited at its dialog. The run was cancelled.
- Run 50670904575 (da6fd2e): all tests passed. The Windows installer no longer hung, but installed to its default folder. Installers were uploaded.
- Run 50676171632 (7b62409):
  - All tests passed; Linux and macOS packages passed.
  - Windows NSIS passed the whole check: silent install, bundled engines found, context-menu verb registered, uninstall removed it.
  - Windows MSI timed out: the unquoted `/l*v` switch was lost and msiexec opened its usage dialog. Fixed in the next commit.
- Run 50682104077 (f709722):
  - All tests and all three package jobs passed.
  - Windows NSIS passed again. The MSI installed silently, registered the verb, found the bundled engines and uninstalled cleanly.
  - Caveat: the MSI reused the folder the NSIS test had recorded in the registry, so the check was ambiguous. The next commit gives the MSI its own `INSTALLDIR`, verifies the verb points there, and confirms the NSIS uninstall deletes its files.
- Run 50687360779 (361322a):
  - All tests passed; Linux and macOS packages passed.
  - The NSIS uninstall was confirmed to delete the program files and the verb.
  - The MSI ignored the explicit `INSTALLDIR` and used the NSIS folder again. Cause, read from the tauri-bundler 2.11.1 templates: the NSIS uninstaller keeps `HKCU\Software\<manufacturer>\<product>` unless "Delete app data" (`/DELETEAPPDATA`) is chosen, and the MSI's `RegistrySearch` for `INSTALLDIR` prefers that key.
  - This is upstream behaviour, harmless for users, and documented in LIMITATIONS. The smoke test now uninstalls NSIS with `/DELETEAPPDATA`.
- Run 50692849655 (5a3291c): **everything passed.**
  - Lint and all 7 test jobs.
  - Linux `.deb` and AppImage, and the macOS `.app`.
  - Windows NSIS: silent install, bundled engines, verb registered, uninstall removed the files and the verb.
  - Windows MSI: installed into its own folder, bundled engines, uninstall removed the verb.
  - Every package: 565/605 routes usable; the other 40 are LibreOffice and experimental.
  - Installers are uploaded as artifacts of this run, for owner testing.
- Owner testing (2026-12-21): the macOS `.dmg` from that run showed "damaged and can't be opened". Cause: no bundle signature (D-024).
- Run 50701082599 (ac57a64): **everything passed.**
  - macOS is now ad-hoc signed. `codesign --verify --deep --strict` passes on the `.app` and on the app inside the mounted `.dmg` (`Signature=adhoc`). The doctor passes from the `.dmg`.
  - Windows NSIS and MSI and Linux `.deb` and AppImage passed as before.
  - Still unverified: whether macOS now offers "Open Anyway" on a real downloaded copy. Awaiting the owner.

## Blockers and things not verifiable here
1. **Version number: resolved.** The owner chose 2.0.0 (the legacy app used `v1.0.0` to `v1.1.0`). Manifests, lock files, the CLI and docs say 2.0.0 (D-022).
2. **No code-signing or notarisation credentials** (Windows Authenticode, Apple Developer ID). The installers are unsigned.
3. **Action SHA pinning (D-016).** This session's GitHub access cannot resolve commit SHAs of `actions/*`. Pin them before release.
4. **GPL source for the bundled engines.** The release must attach, or offer, the FFmpeg and Pandoc corresponding source (docs/ENGINES.md). Not done, because there is no release.
5. **Not tested by a person:** Windows and macOS installers and GUIs (CI smoke tests pass; owner testing in progress with the artifacts of run 50701082599); the Windows Explorer verb and the macOS Quick Action in a real session; AppImage (CI only); Linux arm64 packages.
6. **Environment limits:** GitHub release downloads return 403 here, so engines are pinned via PyPI wheels (D-013). LibreOffice is not bundled (D-003).

## Next actions
1. Pin action SHAs; add signing secrets if available.
2. Tag a release candidate (`v2.0.0-rc.1`) from CI artifacts. Generate `SHA256SUMS` over the artifacts. Attach the GPL source archives.
3. After owner approval: merge `rebuild/v1.0.0` into `main`, and publish.
