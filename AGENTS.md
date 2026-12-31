# Working on Lichess Ink

Build the best Lichess client for E Ink readers. Use the Lichess web client as the feature reference.

## Before work

Read the `AGENTS.md` files along each affected path, from the root down, even when starting at the repository root. Follow only the linked topics that apply. Include affected consumers when a change crosses directories.

- [App](app/AGENTS.md) covers Rust, Cargo, preview, readers, packaging and release.
- [Auth](auth/AGENTS.md) covers the Cloudflare Worker, shared sign-in configuration and pairing protocol.
- [Site](site/AGENTS.md) covers GitHub Pages, browser sign-in and the installer.
- [Tools](tools/AGENTS.md) covers project scripts, host automation and mise tasks.
- Read [Git conventions](docs/git.md) before creating branches or commits.

## Shared agreements

- Discuss lasting design changes, changes to product behavior and reductions in hardware support with maintainers before implementation.
- Before starting and before handoff, trace the affected path end to end. Check callers, contracts, caches, cancellation, errors, dependencies, builds, tests and documentation as applicable.
- Find the existing owner before adding code. Share repeated behavior, keep distinct policies separate and introduce abstractions only for concrete variations. Use focused modules and small interfaces. Keep large test suites beside the implementation. Remove obsolete paths and redundant state while preserving validation, recovery, accessibility and useful coverage.
- Fix known bottlenecks before building on them. Among correct, reliable and maintainable designs, prioritize performance.
- Prefer Python for new project scripts unless the runtime or integration requires another language. Keep host automation in `tools/` so Ruff and Pyright check it.
- Keep the Cargo workspace, lockfile, mise tasks and build output at the root. Leave `.cargo-home/` and `target/` untracked. Use mise for versions and public tasks.
- On a fresh checkout run `mise install` and `mise run setup-parity`. Format sources with `mise run fmt`. After changes run `mise run check` plus the checks for each affected component.

## Maintaining instructions

Maintain these instructions as part of the work without waiting for a separate request. Keep only repository-wide rules and routing here. Put each new rule in the narrowest applicable directory's `AGENTS.md`. Create one when needed. Move detailed topics into that component's `.agents/` and link them with a clear trigger.

Give shared guidance one owner and link to it from other consumers. When adding or moving components, update the parent index, move the relevant guidance and repair links. Before handoff, check for stale references, duplication and lost requirements.

Keep contributor preferences, local paths, hostnames and private device identifiers out of tracked instructions. Preserve reproducible setup steps and anonymized test evidence.
