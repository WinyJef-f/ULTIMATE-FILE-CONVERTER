# Execution milestones
M0 audit: inspect legacy repo, inventory features/licenses, establish target OS/arch matrix, toolchain and dependency proof-of-concepts; record decisions and gaps. Do not overwrite legacy implementation blindly.
M1 foundation: workspace, CI, registry schema, detection, planner, jobs, persistence, CLI, real PNG/JPEG and WAV/FLAC routes; tests and cancellation.
M2 core coverage: images, audio/video, text, archives, documents/PDF; bundle engines and validate outputs; expand registry only with tests.
M3 desktop: complete simple/advanced workflows, settings, history, batch and accessibility; connect real backend; test policy parity.
M4 experimental: implement deterministic routes, toggles, route explanations and round-trip tests; expand 3D/CAD/data/fonts based on audited feasibility. File tools.
M5 integration: platform shell adapters, installers, offline clean-machine tests, multi-select and uninstall. Parallelize independent work only if available and safe.
M6 hardening: malicious fixtures, fuzzing, resource tests, performance benchmarks, dependency/license audit, UI polish, cross-platform CI.
M7 release: complete release gates, docs, changelog, artifacts, checksums, SBOM, release candidate; authorized publication only.

For each milestone: define acceptance tests, implement, run checks, inspect outputs, fix, record evidence and remaining gaps. Do not stop at scaffolding. If blocked, work on independent tasks and record exact blocker. No fabricated tests or blanket TODO completion. Reassess dependencies when evidence contradicts plan.
