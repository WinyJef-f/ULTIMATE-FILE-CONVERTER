#!/usr/bin/env python3
"""Generate THIRD-PARTY-NOTICES.md and a CycloneDX SBOM for what ships.

Covers, from machine-readable sources only:
  * Rust crates reachable through *normal* (non-dev, non-build) dependency
    edges from the shipped binaries (ufc-cli, ufc-desktop), for any target;
  * production npm packages bundled into the desktop frontend;
  * bundled engines (engines/manifest.toml) and bundled fonts.

Fails if any component has a licence outside the allow-list, or if a
licence text cannot be found, so the notices never silently miss anything.

    python3 tools/gen-notices.py                # writes THIRD-PARTY-NOTICES.md, sbom.cdx.json
    python3 tools/gen-notices.py --check        # exit 1 if the files are out of date
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHIPPED = {"ufc-cli", "ufc-desktop", "ufc-core"}
# Licences compatible with distributing the MIT app plus aggregated GPL engines.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause",
    "ISC", "Zlib", "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "0BSD", "BSL-1.0", "MPL-2.0",
    "Unlicense", "BSD-1-Clause", "CDLA-Permissive-2.0", "bzip2-1.0.6", "NCSA",
}
LICENCE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|authors)([-_.].*)?$", re.I)


def run(cmd: list[str], cwd: Path = ROOT) -> str:
    return subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True).stdout


def spdx_ok(expr: str) -> bool:
    """True if some branch of an SPDX OR-expression is entirely allowed."""
    expr = expr.replace("/", " OR ")
    for alt in re.split(r"\s+OR\s+", expr.strip("() ")):
        parts = [p.strip("() ") for p in re.split(r"\s+AND\s+", alt)]
        if all(p in ALLOWED for p in parts):
            return True
    return False


def licence_texts(pkg_dir: Path) -> list[tuple[str, str]]:
    out = []
    if pkg_dir.is_dir():
        for f in sorted(pkg_dir.iterdir()):
            if f.is_file() and LICENCE_FILE.match(f.name) and f.stat().st_size < 400_000:
                out.append((f.name, f.read_text(encoding="utf-8", errors="replace").strip()))
    return out


def rust_components() -> list[dict]:
    targets = tomllib.loads((ROOT / "engines/manifest.toml").read_text(encoding="utf-8"))["engine"]["ffmpeg"]["target"]
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked"]
    for t in sorted(targets):  # the release targets: only what can ship
        cmd += ["--filter-platform", t]
    meta = json.loads(run(cmd))
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    roots = [p["id"] for p in meta["packages"] if p["name"] in SHIPPED]
    seen, stack = set(), list(roots)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for d in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):  # normal edge, any target
                stack.append(d["pkg"])
    # Licence files by repository, to cover crates published without one from
    # a repository whose sibling crate ships the file (e.g. alloc-stdlib).
    by_repo: dict[str, tuple[str, list]] = {}
    for p in meta["packages"]:
        t = licence_texts(Path(p["manifest_path"]).parent)
        if t and p.get("repository"):
            by_repo.setdefault(p["repository"].rstrip("/"), (p["name"], t))
    comps = []
    for pid in sorted(seen):
        p = pkgs[pid]
        if p["name"] in SHIPPED:
            continue
        lic = p.get("license") or ""
        texts = licence_texts(Path(p["manifest_path"]).parent)
        sib = by_repo.get((p.get("repository") or "").rstrip("/"))
        if not texts and sib:
            texts = [(f"{n} (from {sib[0]}, same repository)", t) for n, t in sib[1]]
        if not lic and p.get("license_file"):
            lic = "LicenseRef-file"
        comps.append({
            "kind": "cargo", "name": p["name"], "version": p["version"], "licence": lic,
            "url": p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{p['name']}",
            "texts": texts, "purl": f"pkg:cargo/{p['name']}@{p['version']}",
            "hash": (p.get("source") or ""),
        })
    return comps


def npm_components() -> list[dict]:
    desk = ROOT / "desktop"
    tree = json.loads(run(["npm", "ls", "--omit=dev", "--all", "--json"], cwd=desk))
    found: dict[str, str] = {}

    def walk(deps: dict):
        for name, d in (deps or {}).items():
            if "version" in d:
                found[name] = d["version"]
            walk(d.get("dependencies"))

    walk(tree.get("dependencies"))
    comps = []
    for name, ver in sorted(found.items()):
        pdir = desk / "node_modules" / name
        pj = json.loads((pdir / "package.json").read_text(encoding="utf-8"))
        lic = pj.get("license") or ""
        if isinstance(lic, dict):
            lic = lic.get("type", "")
        repo = pj.get("repository") or {}
        url = repo.get("url", "") if isinstance(repo, dict) else repo
        comps.append({
            "kind": "npm", "name": name, "version": ver, "licence": lic,
            "url": url or f"https://www.npmjs.com/package/{name}", "texts": licence_texts(pdir),
            "purl": f"pkg:npm/{name.replace('@', '%40')}@{ver}",
        })
    return comps


def bundled_components() -> list[dict]:
    man = tomllib.loads((ROOT / "engines/manifest.toml").read_text(encoding="utf-8"))
    comps = []
    files = {"ffmpeg": ["GPL-3.0.txt"], "pandoc": ["pandoc-COPYRIGHT.txt", "GPL-2.0.txt"]}
    for name, e in man["engine"].items():
        texts = [(f, (ROOT / "licenses" / f).read_text(encoding="utf-8")) for f in files[name]]
        comps.append({
            "kind": "engine", "name": name, "version": e["description"], "licence": e["licence"],
            "url": e["source"], "texts": texts, "engine": True,
            "hashes": {t: v["member_sha256"] for t, v in e["target"].items()},
        })
    comps.append({
        "kind": "font", "name": "DejaVu fonts (Sans, Sans Mono)", "version": "2.37",
        "licence": "LicenseRef-DejaVu-Bitstream-Vera", "url": "https://dejavu-fonts.github.io/",
        "texts": [("DejaVu-LICENSE.txt", (ROOT / "assets/fonts/DejaVu-LICENSE.txt").read_text(encoding="utf-8"))],
        "engine": True,
    })
    return comps


def render(comps: list[dict]) -> str:
    out = [
        "# Third-party notices\n",
        "Ultimate File Converter is MIT-licensed (see LICENSE). It includes the",
        "components below under their own licences. Generated by",
        "`tools/gen-notices.py` from Cargo.lock, desktop/package-lock.json and",
        "engines/manifest.toml; do not edit by hand.\n",
        "## Bundled programs and fonts\n",
        "FFmpeg and Pandoc are separate programs distributed alongside the",
        "application, unmodified, and run as child processes. Their licences",
        "grant you the rights to their corresponding source code, which the",
        "release page provides (see docs/ENGINES.md).\n",
    ]
    bundled = [c for c in comps if c.get("engine")]
    libs = sorted((c for c in comps if not c.get("engine")), key=lambda c: (c["kind"], c["name"].lower(), c["version"]))
    for c in bundled:
        out.append(f"### {c['name']}: {c['version']}\n\nLicence: {c['licence']}. Source: {c['url']}\n")
        for fname, text in c["texts"]:
            out.append(f"<details><summary>{fname}</summary>\n\n```text\n{text}\n```\n</details>\n")
    out.append("## Libraries compiled into the application\n")
    out.append("| Component | Version | Licence | Source |\n| --- | --- | --- | --- |")
    for c in libs:
        out.append(f"| {c['name']} ({c['kind']}) | {c['version']} | {c['licence']} | {c['url']} |")
    out.append("\n## Licence texts\n")
    out.append("Texts as shipped by each library. Identical texts are listed once, with every component that uses them.\n")
    by_text: dict[str, list[str]] = {}
    for c in libs:
        for _fname, text in c["texts"]:
            by_text.setdefault(text, []).append(f"{c['name']} {c['version']}")
    for text, users in sorted(by_text.items(), key=lambda kv: kv[1][0].lower()):
        out.append(f"<details><summary>{', '.join(users)}</summary>\n\n```text\n{text}\n```\n</details>\n")
    return "\n".join(out) + "\n"


def sbom(comps: list[dict], version: str) -> str:
    items = []
    for c in sorted(comps, key=lambda c: (c["kind"], c["name"], c["version"])):
        item = {
            "type": "application" if c["kind"] == "engine" else "library",
            "name": c["name"], "version": c["version"],
            "licenses": [{"expression": c["licence"]}] if c["licence"] else [],
            "externalReferences": [{"type": "vcs" if "git" in c["url"] else "website", "url": c["url"]}],
        }
        if c.get("purl"):
            item["purl"] = c["purl"]
        if c.get("hashes"):
            item["properties"] = [{"name": f"ufc:sha256:{t}", "value": h} for t, h in sorted(c["hashes"].items())]
        items.append(item)
    doc = {
        "bomFormat": "CycloneDX", "specVersion": "1.5",
        # Deterministic serial so the file only changes when its content does.
        "serialNumber": "urn:uuid:" + str(uuid.uuid5(uuid.NAMESPACE_URL, json.dumps(items, sort_keys=True))),
        "version": 1,
        "metadata": {"component": {"type": "application", "name": "Ultimate File Converter", "version": version,
                                   "licenses": [{"expression": "MIT"}]}},
        "components": items,
    }
    return json.dumps(doc, indent=1) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="fail if the generated files differ")
    args = ap.parse_args()
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    comps = rust_components() + npm_components() + bundled_components()
    # Packages that publish only an SPDX id: fall back to the standard text we
    # ship for that licence, so every component still has a text.
    # Only licences whose text carries no project-specific copyright line.
    std = {"MIT": "licenses/MIT.txt", "Apache-2.0": "licenses/Apache-2.0.txt", "MPL-2.0": "licenses/MPL-2.0.txt"}
    still = []
    for c in comps:
        if c.get("engine"):
            continue
        label = f"{c['kind']} {c['name']} {c['version']}"
        if not spdx_ok(c["licence"]):
            still.append(f"{label}: licence '{c['licence']}' not in the allow-list")
        if not c["texts"]:
            alt = next((std[x] for x in re.split(r"\s+OR\s+|/", c["licence"].strip("() ")) if x in std), None)
            if alt and (ROOT / alt).exists():
                c["texts"] = [(Path(alt).name + " (standard text; the package ships none)",
                               (ROOT / alt).read_text(encoding="utf-8"))]
            else:
                still.append(f"{label}: no licence file found")
    if still:
        print("licence problems:\n  " + "\n  ".join(still), file=sys.stderr)
        return 1
    outputs = {ROOT / "THIRD-PARTY-NOTICES.md": render(comps), ROOT / "sbom.cdx.json": sbom(comps, version)}
    stale = [p for p, text in outputs.items() if not p.exists() or p.read_text(encoding="utf-8") != text]
    if args.check:
        if stale:
            import difflib
            for p in stale:
                old = p.read_text(encoding="utf-8").splitlines() if p.exists() else []
                diff = list(difflib.unified_diff(old, outputs[p].splitlines(), "committed", "generated", n=1, lineterm=""))
                print(f"--- {p.name}: first differences", file=sys.stderr)
                print("\n".join(line[:300] for line in diff[:60]), file=sys.stderr)
            print("out of date: " + ", ".join(p.name for p in stale) + " (run tools/gen-notices.py)", file=sys.stderr)
            return 1
        return 0
    for p, text in outputs.items():
        p.write_text(text, encoding="utf-8")
    kinds = {k: sum(c["kind"] == k for c in comps) for k in ("cargo", "npm", "engine", "font")}
    print(f"wrote THIRD-PARTY-NOTICES.md and sbom.cdx.json: {kinds}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
