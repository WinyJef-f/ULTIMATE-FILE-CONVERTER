# Benchmarks

Measured by `tools/bench.py`: wall-clock time of the release `ufc convert` command, end to end
(process start, detection, planning, conversion, output validation, history), median of
5 runs, with min–max. Default options, default concurrency. These are measurements on one
machine, not guarantees; rerun the script on your hardware. Peak memory is the largest resident
set of any single process involved (the `ufc` CLI or the engine it ran), across all runs.

- Machine: Intel(R) Xeon(R) Processor, 4 logical CPUs, 16 GiB RAM, Linux 6.18.44-fc-v3140 (cloud VM)
- ufc release build (measured before the version number changed from 1.0.0 to 2.0.0; same code); FFmpeg `ffmpeg version n9.0.2-17-g2a571b6068-20260930`; Pandoc `pandoc 3.9`
- Date: 2026-12-20

| Conversion | Input | Output | Median | Range | Peak memory | Result |
| --- | --- | --- | --- | --- | --- | --- |
| 24 MP PNG → JPEG | 40.9 MB | 5.1 MB | 1.13 s | 1.13–1.16 s | 154 MiB | ok |
| 24 MP PNG → WebP (lossless) | 40.9 MB | 43.8 MB | 1.19 s | 1.14–1.32 s | 288 MiB | ok |
| 50 × 1080p PNG → WebP lossless (batch) | 10.5 MB | 8.8 MB | 0.66 s | 0.63–0.69 s | 98 MiB | ok |
| 3 min WAV → MP3 192k (FFmpeg) | 31.8 MB | 4.3 MB | 1.22 s | 1.22–1.31 s | 72 MiB | ok |
| 3 min WAV → FLAC (Rust) | 31.8 MB | 2.2 MB | 1.25 s | 1.22–1.25 s | 72 MiB | ok |
| 10 s 1080p H.264 → WebM VP9 (FFmpeg) | 7.7 MB | 9.3 MB | 11.69 s | 11.33–12.22 s | 399 MiB | ok |
| 10 s 1080p H.264 → GIF (FFmpeg) | 7.7 MB | 1.6 MB | 1.23 s | 1.17–1.23 s | 177 MiB | ok |
| 100k-row CSV → JSON | 4.2 MB | 12.4 MB | 0.41 s | 0.39–0.41 s | 125 MiB | ok |
| 100k-row CSV → XLSX | 4.2 MB | 3.3 MB | 0.75 s | 0.75–0.78 s | 156 MiB | ok |
| ZIP 2,000 files → tar.zst | 30.3 MB | 30.6 MB | 0.29 s | 0.29–0.32 s | 72 MiB | ok |
| Markdown (150 sections) → PDF (Pandoc → LibreOffice) | 0.3 MB | 1.1 MB | 2.49 s | 2.37–4.14 s | 214 MiB | ok |

Inputs are generated deterministically by the script (FFmpeg test patterns, a seeded random CSV and ZIP).
