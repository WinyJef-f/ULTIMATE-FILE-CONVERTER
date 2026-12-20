# Security policy

## Reporting a vulnerability

Please report security problems **privately** through GitHub's
"Report a vulnerability" button on the repository's Security tab (private
vulnerability reporting). Do not open a public issue for an unfixed
vulnerability. Include the version (`ufc --version`), the platform, and,
where possible, a sample file that triggers the problem.

This is a volunteer-maintained project. Reports are acknowledged on a best-effort basis.

Supported versions: the latest 1.x release.

## What Ultimate File Converter assumes

Every input file is treated as untrusted: it may come from anywhere and may
be crafted to attack the converter. The application:

- **Never needs the network.** No telemetry, accounts, update checks or
  remote fetches. External engines are run with network access disabled
  where the engine supports it: FFmpeg `-protocol_whitelist file,pipe`, and
  Pandoc `--sandbox`.
- **Never executes inputs or outputs**, and never creates executables. It
  runs no document macros: LibreOffice runs headless with a fresh, empty
  profile per job. No engine is given scripts, filters or templates taken
  from the input.
- **Never modifies or overwrites the original.** Output goes to a new file. An
  existing *output* is only replaced when overwrite is explicitly chosen.
  Files are written to a temporary name and moved into place only after
  validation, so a failed or cancelled job leaves no partial output.
- **Isolates each job** in its own temporary working directory, removed
  afterwards. External engines run as child processes in their own process
  group or tree, and cancellation kills the whole tree.
- **Runs with the user's own privileges.** It never asks for elevation.
  Context-menu integration is per user.

## Resource limits (defaults, configurable in the config file)

| Limit | Default |
| --- | --- |
| Decoded image size | 16,384 × 16,384 pixels (268 MP) |
| Single in-memory decode allocation | 4 GiB |
| Inputs that must be loaded fully into memory | 512 MiB |
| Archive entries | 200,000 |
| Total extracted archive size | 64 GiB |
| Compression ratio before an archive is treated as a bomb | 2,000 : 1 |
| Pages produced by text rendering | 5,000 |
| Free space kept on the output volume | 64 MiB |

These are safety limits, not quotas. Raising them is allowed. Experimental
mode never relaxes them, nor any other check.

## Specific protections, with tests

`crates/ufc-core/tests/hostile.rs` covers each of these:
- archive path traversal ("zip slip"), absolute paths and symlink entries;
- zip/gzip decompression bombs and entry-count limits;
- image pixel bombs;
- truncated or corrupt inputs in 15 formats, which must fail with a clear error and no partial output;
- XML entity expansion and external entities (XXE);
- SVG external references;
- Pandoc attempts to read local files;
- output-name collisions and the no-overwrite rule;
- cancellation;
- the standard/experimental policy matrix;
- unknown input;
- tampered experimental containers (a checksum mismatch is rejected).

`crates/ufc-core/tests/fuzz.rs` mutation-fuzzes every in-process route: each
route's fixture is mutated (bit flips, boundary values, truncation,
duplication, splicing with other fixtures) and converted under tight limits.
A case fails on a panic, an internal (untyped) error, a time-out, a partial
file or a modified input. CI runs 12 mutants per route on every platform;
before release, 4 seeds × 200 mutants × 340 routes (272,000 cases) ran with
no failures (`UFC_FUZZ_SEED`, `UFC_FUZZ_ITERS`). That campaign found one bug,
a corrupt ZIP entry reported as an internal error during ZIP → 7z, now fixed.
External engines are separate processes and are not fuzzed by this harness.

As a last line of defence, a panic inside a converter fails only that job
with an `internal` error; the batch and the app keep running (unit test
`a_panicking_converter_fails_only_its_job`).

## Residual risk

- **FFmpeg, Pandoc and LibreOffice are large native programs that parse
  complex formats.** UFC limits what they may do (no network, no scripts,
  isolated working directory, killable process tree), but it cannot remove
  memory-safety bugs inside them. It does not sandbox them at the OS level
  (no seccomp, AppContainer or App Sandbox profile in 2.0.0). Keep UFC
  updated: engine updates ship with UFC releases, pinned by hash in
  `engines/manifest.toml`.
- **LibreOffice is not bundled.** If installed, the system copy is used, and
  its security depends on the version you keep installed.
- **Release builds are not code-signed yet** (no signing credentials).
  Verify downloads against the published `SHA256SUMS`.
- Converted outputs carry the content of their inputs. A document converted
  to PDF can still contain links, and an image can still contain whatever it
  depicts. Metadata is not removed unless you ask for it (File Tools →
  Remove metadata, or the route's metadata option).

## Supply chain

- Rust dependencies are locked (`Cargo.lock`, built with `--locked`), and npm
  dependencies are locked (`package-lock.json`, `npm ci`).
- Engine binaries are pinned by URL, size and SHA-256 for both the download
  and the extracted executable. `tools/fetch-engines.py` refuses any mismatch.
- `tools/gen-notices.py` generates `THIRD-PARTY-NOTICES.md` and a CycloneDX
  SBOM (`sbom.cdx.json`) and fails on licences outside the allow-list.
- CI uses read-only repository permissions, does not persist checkout
  credentials, and publishes nothing.
