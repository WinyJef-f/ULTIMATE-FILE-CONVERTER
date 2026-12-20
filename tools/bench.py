#!/usr/bin/env python3
"""Measure end-to-end conversion times of the release `ufc` CLI.

Generates deterministic inputs (with the bundled FFmpeg where media is
needed), runs each conversion N times into fresh output folders and records
the median and range of wall-clock time, including process start, detection,
planning, conversion, validation and history. Writes docs/BENCHMARKS.md.

    cargo build --release -p ufc-cli
    UFC_ENGINE_DIR=desktop/src-tauri/engines python3 tools/bench.py [--runs 5]
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import platform
import random
import shutil
import statistics
import sys
import subprocess
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UFC = ROOT / "target/release" / ("ufc.exe" if os.name == "nt" else "ufc")


def peak_rss_mib(proc: subprocess.Popen) -> float:
    """Peak resident memory of the finished child, in MiB.

    Uses the rusage collected when the child was reaped. ru_maxrss is the
    largest single process in that tree (ufc itself, or an engine it waited
    for), not the sum. Linux reports KiB, macOS bytes. Returns 0 elsewhere."""
    try:
        import resource
        ru = proc.rusage if hasattr(proc, "rusage") else None
        if ru is None:
            return 0.0
        return ru.ru_maxrss / (2**20 if sys.platform == "darwin" else 1024)
    except ImportError:
        return 0.0


class Popen(subprocess.Popen):
    """Popen that keeps the child's rusage (wait4) when it is reaped."""

    def _try_wait(self, wait_flags):
        try:
            pid, sts, ru = os.wait4(self.pid, wait_flags)
        except ChildProcessError:
            return (self.pid, 0)
        if pid == self.pid:
            self.rusage = ru
        return (pid, sts)


def ffmpeg() -> str:
    d = os.environ.get("UFC_ENGINE_DIR")
    if d and (Path(d) / "ffmpeg").exists():
        return str(Path(d) / "ffmpeg")
    return shutil.which("ffmpeg") or "ffmpeg"


def ff(*args: str) -> None:
    subprocess.run([ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-y", *args], check=True)


def make_inputs(d: Path) -> dict[str, Path]:
    d.mkdir(parents=True)
    p: dict[str, Path] = {}
    # 24-megapixel photo-like image (6000x4000) and a batch of 50 smaller ones.
    p["png24"] = d / "photo24mp.png"
    ff("-f", "lavfi", "-i", "mandelbrot=size=6000x4000", "-vf", "noise=alls=12:allf=u", "-frames:v", "1", str(p["png24"]))
    batch = d / "batch"
    batch.mkdir()
    for i in range(50):
        ff("-f", "lavfi", "-i", f"testsrc2=size=1920x1080:rate=1,hue=h={i * 7}", "-frames:v", "1", str(batch / f"img{i:02}.png"))
    p["batch50"] = batch
    # 3 minutes of 44.1 kHz stereo audio.
    p["wav3m"] = d / "audio3min.wav"
    ff("-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=180", "-ac", "2", str(p["wav3m"]))
    # 10 s 1080p30 H.264 clip.
    p["mp4"] = d / "clip1080p10s.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=30", "-t", "10", "-c:v", "libx264", "-pix_fmt", "yuv420p", str(p["mp4"]))
    # 100,000-row CSV.
    p["csv"] = d / "rows100k.csv"
    rnd = random.Random(1)
    with open(p["csv"], "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["id", "name", "city", "amount", "date"])
        for i in range(100_000):
            w.writerow([i, f"user{rnd.randrange(10**6)}", rnd.choice(["Berlin", "Lagos", "Lima", "Osaka"]), f"{rnd.random() * 1000:.2f}", f"2026-{rnd.randrange(1, 13):02}-{rnd.randrange(1, 29):02}"])
    # ZIP of 2,000 files (~60 MB, mixed compressible and random content).
    p["zip"] = d / "files2000.zip"
    with zipfile.ZipFile(p["zip"], "w", zipfile.ZIP_DEFLATED) as z:
        for i in range(2000):
            data = (f"line {i}\n" * 2000).encode() if i % 2 else rnd.randbytes(30_000)
            z.writestr(f"dir{i % 20}/file{i}.txt", data)
    # 50-page Markdown document.
    p["md"] = d / "doc.md"
    p["md"].write_text("\n\n".join(f"## Section {i}\n\n" + ("Lorem ipsum dolor sit amet, *consectetur* adipiscing. " * 40) + "\n\n- a\n- b\n\n| x | y |\n|---|---|\n| 1 | 2 |" for i in range(150)))
    return p


CASES = [
    # (label, input key, target, extra args)
    ("24 MP PNG → JPEG", "png24", "jpeg", []),
    ("24 MP PNG → WebP (lossless)", "png24", "webp", []),
    ("50 × 1080p PNG → WebP lossless (batch)", "batch50", "webp", ["-r"]),
    ("3 min WAV → MP3 192k (FFmpeg)", "wav3m", "mp3", []),
    ("3 min WAV → FLAC (Rust)", "wav3m", "flac", []),
    ("10 s 1080p H.264 → WebM VP9 (FFmpeg)", "mp4", "webm", []),
    ("10 s 1080p H.264 → GIF (FFmpeg)", "mp4", "gif", []),
    ("100k-row CSV → JSON", "csv", "json", []),
    ("100k-row CSV → XLSX", "csv", "xlsx", []),
    ("ZIP 2,000 files → tar.zst", "zip", "tzst", []),
    ("Markdown (150 sections) → PDF (Pandoc → LibreOffice)", "md", "pdf", []),
]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--out", type=Path, default=ROOT / "docs/BENCHMARKS.md")
    args = ap.parse_args()
    if not UFC.exists():
        raise SystemExit("build first: cargo build --release -p ufc-cli")
    work = Path(tempfile.mkdtemp(prefix="ufc-bench-"))
    env = dict(os.environ, UFC_CONFIG=str(work / "cfg.toml"), UFC_DATA_DIR=str(work / "data"))
    try:
        print("generating inputs …")
        inputs = make_inputs(work / "in")
        doctor = json.loads(subprocess.run([str(UFC), "doctor", "--json"], env=env, check=True, capture_output=True, text=True).stdout)
        rows = []
        for label, key, to, extra in CASES:
            src = inputs[key]
            size = sum(f.stat().st_size for f in src.rglob("*") if f.is_file()) if src.is_dir() else src.stat().st_size
            times, peaks, out_size, status = [], [], 0, "ok"
            for r in range(args.runs):
                out = work / "out" / f"{to}-{key}-{r}"
                t = time.perf_counter()
                proc = Popen([str(UFC), "convert", str(src), "--to", to, "-o", str(out), "--json", "-q", *extra], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                stdout, stderr = proc.communicate()
                times.append(time.perf_counter() - t)
                res = subprocess.CompletedProcess(proc.args, proc.returncode, stdout, stderr)
                peaks.append(peak_rss_mib(proc))
                results = json.loads(res.stdout or "{}").get("results", [])
                if res.returncode != 0 or not results or any(x["state"] != "completed" for x in results):
                    status = "FAILED: " + (results[0]["error"]["message"] if results and results[0].get("error") else res.stderr.strip()[:200])
                    break
                out_size = sum(x.get("output_bytes") or 0 for x in results)
                shutil.rmtree(out, ignore_errors=True)
            rows.append((label, size, out_size, times, max(peaks, default=0.0), status))
            print(f"{label:<42} median {statistics.median(times):7.2f} s  {status}")
        cpu = next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), platform.processor()) if Path("/proc/cpuinfo").exists() else platform.processor()
        mem = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30 if hasattr(os, "sysconf") else 0
        eng = {e["engine"]: " ".join((e.get("version") or "").split()[:3]) for e in doctor["engines"]}
        mb = lambda n: f"{n / 1e6:.1f} MB"
        lines = [
            "# Benchmarks\n",
            "Measured by `tools/bench.py`: wall-clock time of the release `ufc convert` command, end to end",
            "(process start, detection, planning, conversion, output validation, history), median of",
            f"{args.runs} runs, with min–max. Default options, default concurrency. These are measurements on one",
            "machine, not guarantees; rerun the script on your hardware. Peak memory is the largest resident",
            "set of any single process involved (the `ufc` CLI or the engine it ran), across all runs.\n",
            f"- Machine: {cpu}, {os.cpu_count()} logical CPUs, {mem:.0f} GiB RAM, {platform.system()} {platform.release()} (cloud VM)",
            f"- ufc {doctor.get('version', '1.0.0')} release build; FFmpeg `{eng.get('ffmpeg')}`; Pandoc `{eng.get('pandoc')}`",
            f"- Date: {time.strftime('%Y-%m-%d')}\n",
            "| Conversion | Input | Output | Median | Range | Peak memory | Result |",
            "| --- | --- | --- | --- | --- | --- | --- |",
        ]
        for label, size, out_size, times, peak, status in rows:
            lines.append(f"| {label} | {mb(size)} | {mb(out_size) if out_size else '–'} | {statistics.median(times):.2f} s | {min(times):.2f}–{max(times):.2f} s | {peak:.0f} MiB | {status} |")
        lines.append("\nInputs are generated deterministically by the script (FFmpeg test patterns, a seeded random CSV and ZIP).")
        args.out.write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"wrote {args.out}")
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
