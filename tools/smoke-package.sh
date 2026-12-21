#!/usr/bin/env bash
# Smoke-tests built installers: installs (or unpacks) each one into a
# throwaway location, asks the installed app which engines it found
# (`--doctor`), requires FFmpeg and Pandoc to come from the bundle, checks the
# context-menu registration where the installer creates it, then uninstalls
# and checks that it is gone.
#   tools/smoke-package.sh target/release/bundle
set -euo pipefail
BUNDLE=${1:?usage: smoke-package.sh <bundle-dir>}
BUNDLE=$(cd "$BUNDLE" && pwd)
BIN=ultimate-file-converter
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
# Isolate config/history so the check never touches the runner's profile.
export HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/home/.config" XDG_DATA_HOME="$WORK/home/.local/share"
mkdir -p "$HOME"
checked=0
# Every install, query and uninstall gets a deadline: an installer that shows
# a dialog on an unattended runner must fail the job, not hang it.
run() {
  local rc=0
  if command -v timeout > /dev/null; then timeout 300 "$@" || rc=$?; else "$@" || rc=$?; fi
  if [ "$rc" -eq 124 ]; then echo "timed out after 300 s: $*" >&2; fi
  return "$rc"
}

check_doctor() { # <label> <executable>
  echo "== $1: $2 --doctor"
  run "$2" --doctor > "$WORK/doctor.json"
  python3 - "$WORK/doctor.json" "$1" <<'EOF'
import json, sys
report = json.load(open(sys.argv[1]))
engines = {e["engine"]: e for e in report["engines"]}
bad = []
for name in ("ffmpeg", "pandoc"):
    e = engines.get(name, {})
    print(f"  {name:<8} available={e.get('available')} source={e.get('source')} version={(e.get('version') or '')[:60]}")
    if not e.get("available") or str(e.get("source", "")).lower() != "bundled":
        bad.append(name)
print(f"  routes usable: {report.get('routes_usable')} of {report.get('routes_total')}")
if bad:
    sys.exit(f"{sys.argv[2]}: bundled engine(s) not found: {', '.join(bad)}")
EOF
  checked=$((checked + 1))
}

shopt -s nullglob
for deb in "$BUNDLE"/deb/*.deb; do
  dpkg-deb -x "$deb" "$WORK/deb"
  check_doctor deb "$WORK/deb/usr/bin/$BIN"
done
for img in "$BUNDLE"/appimage/*.AppImage; do
  chmod +x "$img"
  APPIMAGE_EXTRACT_AND_RUN=1 check_doctor appimage "$img"
done
# macOS reports a downloaded app whose bundle is not fully signed as
# "damaged". Builds are ad-hoc signed (signingIdentity "-"): require a valid
# signature over the whole bundle, in the .app and inside the .dmg.
check_signature() { # <app>
  codesign --verify --deep --strict --verbose=2 "$1" 2>&1 | sed 's/^/  /'
  codesign -dv "$1" 2>&1 | grep -E '^(Signature|CodeDirectory)' | sed 's/^/  /'
}
for app in "$BUNDLE"/macos/*.app; do
  check_signature "$app"
  check_doctor app "$app/Contents/MacOS/$BIN"
done
for dmg in "$BUNDLE"/dmg/*.dmg; do
  echo "== dmg: $dmg"
  hdiutil verify -quiet "$dmg"
  mnt=$(mktemp -d)
  hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" > /dev/null
  set +e
  ( set -e
    app=$(ls -d "$mnt"/*.app)
    check_signature "$app"
    check_doctor dmg "$app/Contents/MacOS/$BIN" )
  rc=$?
  set -e
  hdiutil detach "$mnt" > /dev/null
  [ "$rc" -eq 0 ] || exit "$rc"
done
for exe in "$BUNDLE"/nsis/*-setup.exe; do
  dest="$(cygpath -w "$WORK/nsis" 2>/dev/null || echo "$WORK/nsis")"
  # Git Bash rewrites arguments that start with "/" as paths; switch that
  # off so NSIS gets /S and /D= verbatim (/D must be last and unquoted).
  run env MSYS_NO_PATHCONV=1 "$exe" /S "/D=$dest"
  if [ ! -x "$WORK/nsis/$BIN.exe" ]; then
    echo "NSIS did not install into $dest; found instead:" >&2
    ls -la "$WORK/nsis" "${LOCALAPPDATA:-/nonexistent}/Ultimate File Converter" 2>&1 | head -20 >&2 || true
    exit 1
  fi
  check_doctor nsis "$WORK/nsis/$BIN.exe"
  reg.exe query 'HKCU\Software\Classes\*\shell\UltimateFileConverter\command' > /dev/null
  echo "  context-menu verb registered"
  # /DELETEAPPDATA also removes the install-location key the NSIS uninstaller
  # otherwise keeps; Tauri's MSI reuses that key over INSTALLDIR.
  run env MSYS_NO_PATHCONV=1 "$WORK/nsis/uninstall.exe" /S /DELETEAPPDATA
  # The NSIS uninstaller re-launches itself from a temp copy: wait for it.
  for _ in $(seq 30); do [ -e "$WORK/nsis/$BIN.exe" ] || break; sleep 2; done
  if [ -e "$WORK/nsis/$BIN.exe" ]; then
    echo "NSIS uninstall left $BIN.exe behind" >&2
    exit 1
  fi
  echo "  uninstall removed the program files"
  if reg.exe query 'HKCU\Software\Classes\*\shell\UltimateFileConverter' > /dev/null 2>&1; then
    echo "context-menu verb left behind after uninstall" >&2
    exit 1
  fi
  echo "  uninstall removed the verb"
done
for msi in "$BUNDLE"/msi/*.msi; do
  log="$(cygpath -w "$WORK/msi.log" 2>/dev/null || echo "$WORK/msi.log")"
  # Verbatim switches, and '/l*v' quoted: unquoted, the * is a glob and the
  # switch vanished, so msiexec showed its usage dialog and waited.
  # An explicit INSTALLDIR, checked below, so the doctor check runs the
  # MSI's own copy and not a leftover of the NSIS test.
  msidir="$(cygpath -w "$WORK/msi")"
  run env MSYS_NO_PATHCONV=1 msiexec.exe /i "$(cygpath -w "$msi")" /qn '/l*v' "$log" "INSTALLDIR=$msidir"
  installed=$(env MSYS_NO_PATHCONV=1 reg.exe query 'HKLM\Software\Classes\*\shell\UltimateFileConverter\command' /ve | sed -n 's/.*REG_SZ *"\(.*\.exe\)".*/\1/p')
  test -n "$installed" || { echo "MSI did not register the context-menu verb" >&2; exit 1; }
  # Compare long, lower-case Windows paths (8.3 short names vary).
  got=$(cygpath -w -l "$installed" | tr '[:upper:]' '[:lower:]')
  want=$(cygpath -w -l "$WORK/msi" | tr '[:upper:]' '[:lower:]')
  case "$got" in
    "$want"\\*) echo "  MSI installed into its own folder" ;;
    *) echo "MSI verb points to $installed, not into $msidir" >&2; exit 1 ;;
  esac
  check_doctor msi "$(cygpath -u "$installed")"
  run env MSYS_NO_PATHCONV=1 msiexec.exe /x "$(cygpath -w "$msi")" /qn
  if reg.exe query 'HKLM\Software\Classes\*\shell\UltimateFileConverter' > /dev/null 2>&1; then
    echo "context-menu verb left behind after MSI uninstall" >&2
    exit 1
  fi
  echo "  MSI uninstall removed the verb"
done

test "$checked" -gt 0 || { echo "no installers found under $BUNDLE" >&2; exit 1; }
echo "smoke test passed for $checked package(s)"
