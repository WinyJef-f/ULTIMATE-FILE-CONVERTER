# Persistent project instructions
Build a new, unified, offline desktop file converter with a Rust core for Windows, macOS and Linux. The owner’s requirements in specs/PRODUCT.md override implementation suggestions. No AI models or AI-powered runtime features. Claude is a development tool only.

- Read all specifications and agent/STATE.md at session start. Follow agent/ROADMAP.md. Record deviations with reasons in agent/DECISIONS.md.
- Implement, run tests, inspect failures, fix, repeat. Never substitute mock UI or extension renaming for working conversion. Never mark a gate passed without evidence.
- Prefer stable, maintained dependencies; verify current official documentation, platform support and redistribution rights. Pin versions and hashes. Do not assume MIT covers bundled engines.
- Keep shared conversion logic in Rust; platform-specific adapters may use native languages. No duplicated conversion engines.
- All advertised conversions work offline after installation, with bundled engines. No required package managers, accounts, telemetry, ads, paywalls, cloud APIs or arbitrary quotas.
- Preserve originals, treat all files as untrusted, use least privilege, and enforce real resource constraints. Experimental mode never disables security checks.
- Work on a branch; preserve existing user changes. No destructive git operations, secrets in commits, unapproved publishing or permission bypass. Commit coherent tested milestones when authorized.
- Maintain a machine-readable capability registry, generate documentation from it, and test advertised routes. Unsupported functionality must be clearly labeled or omitted from release claims.
- At session end update STATE with commands, results, commits, blockers and next steps. Do not claim background work or a release that does not exist.
