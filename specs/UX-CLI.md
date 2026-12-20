# UX and CLI
Professional desktop design: restrained color, clear typography, responsive layout, native window behavior. Sidebar Convert, Queue, File Tools, History, Formats, Settings. Main drop zone and batch table; searchable format chooser with standard/experimental labels, route explanation and advanced options. Accessible focus, contrast, screen-reader labels, reduced motion, keyboard shortcuts. Avoid fake progress, dead buttons and clutter. Settings: appearance, output defaults, concurrency, history, experimental master, per-route switches, shell integration, dependency status, licenses. No AI controls.

Proposed CLI (finalize and document):
```
ufc formats --json
ufc routes --from png --to mp4
ufc convert input.png --to webp --output-dir ./out
ufc convert input.png --to mp4 --experimental --option duration=5
ufc config routes disable <route-id>
ufc doctor --json
```
Support batch inputs, dry-run, machine-readable results, stable exit codes, stderr diagnostics, cancellation, collision policy and shared configuration. No shell expansion internally. GUI and CLI must agree on route availability. Document headless usage and installation of CLI path without modifying shell profiles unexpectedly.
