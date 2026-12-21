# Platforms, installers and system integration

Status key: **verified** = built and exercised in this repository's
development environment (Linux x86_64) with recorded evidence;
**CI** = covered by `.github/workflows/ci.yml` but not yet observed passing;
**unverified** = implemented from platform documentation, not yet run on that platform.

## Supported systems (2.0.0)

| Platform | Minimum | Architectures | Installers | Status |
| --- | --- | --- | --- | --- |
| Windows | Windows 10 version 1809 / Windows 11 | x64, arm64 | MSI, NSIS `.exe` | CI / unverified |
| macOS | macOS 12 Monterey | Apple Silicon, Intel | `.dmg` containing the `.app` | CI / unverified |
| Linux | glibc 2.28 and WebKitGTK 4.1 (e.g. Ubuntu 22.04+, Debian 12+, Fedora 39+) | x86_64, aarch64 | `.deb`, AppImage | x86_64 deb **verified**; others CI |

Reasons for the minimums:
- The bundled FFmpeg builds need glibc 2.28 and macOS 12 on Apple Silicon (wheel tags `manylinux_2_28`, `macosx_12_0_arm64`).
- Tauri 2 needs WebView2 on Windows and WebKitGTK 4.1 on Linux.

## Offline installation

- **Windows:** the installers embed the WebView2 *offline* installer
  (`webviewInstallMode = offlineInstaller`). Installation needs no network even
  on a Windows 10 machine without WebView2. Windows 11 already includes it.
- **macOS:** uses the system WebKit, so nothing is downloaded.
- **Linux:** the AppImage carries its own GTK/WebKit libraries. The `.deb`
  depends on the distribution's `libwebkit2gtk-4.1-0` and `libgtk-3-0`. This
  is the one unavoidable OS prerequisite, and the package manager satisfies it
  from the installation media or a local mirror.
- **All platforms:** FFmpeg and Pandoc are inside the installer
  ([ENGINES.md](ENGINES.md)). No package manager, account or download is
  needed after installation.

## Signing (external blocker)

Builds from CI are **not signed with a developer certificate**:
- **Windows:** SmartScreen warns. Click "More info", then "Run anyway".
- **macOS:** the app is ad-hoc signed (`signingIdentity: "-"`). It has a
  complete signature, but not one Apple can trace to a developer.
  - Gatekeeper refuses the first launch. Allow it once in System Settings →
    Privacy & Security → "Open Anyway".
  - Alternatively, after copying the app to Applications, run
    `xattr -dr com.apple.quarantine "/Applications/Ultimate File Converter.app"`.
  - Builds before 2026-12-21 had no bundle signature, and macOS called them
    "damaged". The `xattr` command above also opens those.

Signing needs an Authenticode certificate (Windows) and an Apple Developer ID
plus notarization credentials (macOS). These belong to the project owner and
are not available to this repository. On macOS, the bundled `ffmpeg` and
`pandoc` executables must also be signed with the same Developer ID and the
hardened runtime before notarization. Credentials are never committed.

## "Convert with Ultimate File Converter" context-menu entry

Every mechanism only starts the app with the selected paths as separate
arguments. Nothing is converted inside the file manager, and file names are
never interpolated into a shell command. A second launch hands its files to
the running window (single instance; on Linux this needs a D-Bus session bus,
which every desktop session provides).

| Platform | Mechanism | Registered by | Removed by | Status |
| --- | --- | --- | --- | --- |
| Windows | Classic verb under `*\shell\UltimateFileConverter`: HKCU (NSIS, app) or HKLM (per-machine MSI) | Installer; or Settings / `--install-shell-integration` | Uninstaller; or Settings / `--uninstall-shell-integration` | CI smoke test checks registration and removal |
| macOS | Finder Quick Action `~/Library/Services/Convert with Ultimate File Converter.workflow` running `open -a` | Settings / `--install-shell-integration` | Settings / `--uninstall-shell-integration` | unverified |
| Linux (GNOME Files) | `~/.local/share/nautilus/scripts/` | Settings / flag | Settings / flag | **verified** (files, idempotence, removal) |
| Linux (Dolphin) | `~/.local/share/kio/servicemenus/*.desktop` | Settings / flag | Settings / flag | **verified** (files) |
| Linux (Nemo) | `~/.local/share/nemo/actions/*.nemo_action` | Settings / flag | Settings / flag | **verified** (files) |
| Linux (Thunar) | Entry added to `~/.config/Thunar/uca.xml`, preserving the user's own actions | Settings / flag | Settings / flag | **verified** (files, user actions preserved) |

"Verified" for Linux means the files were created, are well-formed and were
removed cleanly in an isolated home directory, through both the command-line
flags and the Settings buttons. It does not yet include clicking the entry
inside each file manager.

Known platform limits:
- **Windows 11** shows classic verbs under **Show more options**
  (Shift+F10). A top-level entry needs an `IExplorerCommand` COM handler
  with package identity (MSIX or a sparse package), which 2.0.0 does not ship.
- With multiple files selected, Windows starts one process per file
  (`MultiSelectModel=Player`), and the single-instance handler collects them
  into one batch.
- **macOS** may require the Quick Action to be enabled once in System
  Settings → Keyboard → Keyboard Shortcuts → Services → Files and Folders.
  Finder "Open With" and dropping files on the Dock icon also work: the app
  handles the open-documents event.
- The Linux entries are per-user. Run the flag once per user, or use Settings.

## Maintenance flags of the desktop binary

These run without opening a window. On Windows they attach to the calling console.

| Flag | Effect |
| --- | --- |
| `--install-shell-integration` | Register the context-menu entry for the current user (idempotent) |
| `--uninstall-shell-integration` | Remove it |
| `--shell-integration-status` | Print the registration state as JSON |
| `--doctor` | Print the engine/route report (same as `ufc doctor --json`) |

## File locations

| | Linux | macOS | Windows |
| --- | --- | --- | --- |
| Config | `~/.config/ultimatefileconverter/config.toml` | `~/Library/Application Support/io.github.WinyJef-f.UltimateFileConverter/config.toml` | `%APPDATA%\WinyJef-f\UltimateFileConverter\config\config.toml` |
| History | `~/.local/share/ultimatefileconverter/history.sqlite3` | same folder as config | `%APPDATA%\WinyJef-f\UltimateFileConverter\data\history.sqlite3` |

The CLI and the app share these files. `ufc doctor` prints the exact config
path in use. `UFC_CONFIG` and `UFC_DATA_DIR` override them.
