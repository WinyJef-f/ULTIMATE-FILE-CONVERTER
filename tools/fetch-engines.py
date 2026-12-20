#!/usr/bin/env python3
"""Fetch and verify the engine binaries pinned in engines/manifest.toml.

Used by release builds and CI; end users never run it (installers already
contain the engines). Standard library only (Python >= 3.11).

For each engine and the requested Rust target triple it downloads the pinned
wheel, checks its SHA-256 and size, extracts exactly one member, checks that
member's SHA-256 and size, and writes it as engines/<name>[.exe] in the output
directory together with the licence texts. Nothing is executed, and a
mismatch aborts with no partial file left behind.

    python3 tools/fetch-engines.py                       # host target
    python3 tools/fetch-engines.py --target aarch64-apple-darwin
    python3 tools/fetch-engines.py --out desktop/src-tauri/engines --cache ~/.cache/ufc-engines
"""

from __future__ import annotations

import argparse
import hashlib
import os
import platform
import shutil
import sys
import tempfile
import tomllib
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENCES = {
    "ffmpeg": ["GPL-3.0.txt"],
    "pandoc": ["GPL-2.0.txt", "pandoc-COPYRIGHT.txt"],
}


def host_target() -> str:
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}.get(machine)
    if arch is None:
        sys.exit(f"unsupported host architecture {machine!r}; pass --target")
    if sys.platform.startswith("linux"):
        return f"{arch}-unknown-linux-gnu"
    if sys.platform == "darwin":
        return f"{arch}-apple-darwin"
    if sys.platform == "win32":
        return f"{arch}-pc-windows-msvc"
    sys.exit(f"unsupported host platform {sys.platform!r}; pass --target")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def download(url: str, sha256: str, size: int, cache: Path) -> Path:
    cache.mkdir(parents=True, exist_ok=True)
    dest = cache / f"{sha256}.whl"
    if dest.exists() and dest.stat().st_size == size and sha256_file(dest) == sha256:
        print(f"  cached  {dest.name}")
        return dest
    if not url.startswith("https://"):
        sys.exit(f"refusing non-HTTPS URL {url}")
    print(f"  fetch   {url.rsplit('/', 1)[-1]} ({size / 1e6:.1f} MB)")
    fd, tmp = tempfile.mkstemp(dir=cache, prefix=".partial-")
    h = hashlib.sha256()
    n = 0
    try:
        with os.fdopen(fd, "wb") as out, urllib.request.urlopen(url, timeout=120) as r:
            for chunk in iter(lambda: r.read(1 << 20), b""):
                n += len(chunk)
                if n > size:
                    raise ValueError(f"download larger than pinned size {size}")
                h.update(chunk)
                out.write(chunk)
        if n != size or h.hexdigest() != sha256:
            raise ValueError(f"checksum mismatch for {url}: got {h.hexdigest()} ({n} bytes), expected {sha256} ({size} bytes)")
        os.replace(tmp, dest)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise
    return dest


def extract(wheel: Path, member: str, sha256: str, size: int, dest: Path) -> None:
    with zipfile.ZipFile(wheel) as z:
        info = z.getinfo(member)
        if info.file_size != size:
            raise ValueError(f"{member}: size {info.file_size} != pinned {size}")
        fd, tmp = tempfile.mkstemp(dir=dest.parent, prefix=".partial-")
        try:
            h = hashlib.sha256()
            with os.fdopen(fd, "wb") as out, z.open(info) as src:
                for chunk in iter(lambda: src.read(1 << 20), b""):
                    h.update(chunk)
                    out.write(chunk)
            if h.hexdigest() != sha256:
                raise ValueError(f"{member}: checksum {h.hexdigest()} != pinned {sha256}")
            os.chmod(tmp, 0o755)
            os.replace(tmp, dest)
        except BaseException:
            Path(tmp).unlink(missing_ok=True)
            raise


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--target", default=None, help="Rust target triple (default: host)")
    ap.add_argument("--out", type=Path, default=ROOT / "desktop/src-tauri/engines")
    ap.add_argument("--cache", type=Path, default=ROOT / "target/engine-cache")
    ap.add_argument("--manifest", type=Path, default=ROOT / "engines/manifest.toml")
    ap.add_argument("--only", action="append", help="engine name to fetch (repeatable); default all")
    args = ap.parse_args()

    target = args.target or host_target()
    manifest = tomllib.loads(args.manifest.read_text(encoding="utf-8"))
    if manifest.get("schema") != 1:
        sys.exit("unsupported manifest schema")
    exe = ".exe" if "windows" in target else ""
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "licenses").mkdir(exist_ok=True)

    print(f"engines for {target} -> {args.out}")
    for name, eng in manifest["engine"].items():
        if args.only and name not in args.only:
            continue
        pin = eng["target"].get(target)
        if pin is None:
            sys.exit(f"{name}: no pinned binary for {target}")
        print(f"{name}: {eng['description']}")
        wheel = download(pin["url"], pin["sha256"], pin["size"], args.cache)
        extract(wheel, pin["member"], pin["member_sha256"], pin["member_size"], args.out / f"{name}{exe}")
        for lic in LICENCES[name]:
            shutil.copyfile(ROOT / "licenses" / lic, args.out / "licenses" / (lic if lic.startswith(name) else f"{name}-{lic}"))
        print(f"  ok      {name}{exe} sha256={pin['member_sha256']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
