# Reader app and developer tools

## Product and release

Bring over as much of the Lichess web client as makes sense for E Ink.

- Target portrait E Ink readers only. No landscape UI or orientation controls. Shared drawing primitives may be dimension-independent. Validate each reader explicitly. Desktop hosts, including macOS, are for development and simulation only. Do not add desktop hardware integrations.
- The Kobo Libra 2 is the baseline for performance and capability. Assume one 1 GHz ARM core, 512 MB total RAM shared with the OS and a 1264 × 1680 panel. Keep Kobo, Nickel and NickelMenu behind an adapter so other readers can use the same core.

## Read the relevant guides before work

Follow every applicable guide, including when a change crosses subsystems. The first four describe requirements. The last two record evidence and history. Check implementation and verification status separately.

| When working on | Read |
| --- | --- |
| Shared state, chess or Lichess behavior, networking, engines, storage, threads, device adapters, handoff, keys, builds or diagnostics | [Architecture](.agents/architecture.md) |
| App controls, touch, layout, typography, status, color, rendering, damage or cleaning | [Rendering and interaction](.agents/rendering.md) |
| Desktop host, preview, mock accounts, simulation, export or metrics | [Developer tools](.agents/developer-tools.md) |
| Any app change, performance comparison, hardware run or release | [Testing and release checks](.agents/testing.md) |
| Hardware, firmware, Kobo integration, launch or deployment | [Device evidence and open checks](.agents/device-notes.md) |
| Original board acceptance criteria or historical desktop measurements | [Foundation record](.agents/foundation.md) |

## Implementation

- Keep Rust packages, developer tools, tests and app artwork here. Use idiomatic Rust, Cargo for dependencies and Rust for Cargo build scripts. Keep the workspace `Cargo.lock` current.
- Trace input through state, rendering and device output. Compare Native, timed E Ink and reader paths where applicable. Distinguish desktop results from hardware verification.
- Favor predictable input latency, startup and sustained use. Review hot paths for allocation, copies, blocking and full-screen work.
- Keep installs and transfers small. Weigh dependency cost in startup, memory, CPU and bytes. Prefer bounded caches, precomputation or retained buffers when measurements justify them. Reserve headroom for the OS, services, graphics, transient peaks and safe exit. When uncertain, estimate added bytes, bound growth, preserve a fallback and identify what to measure.
- Reclaim optional caches or scale optional work first. Avoid slowing every reader to accommodate a hypothetical model. Document measured tradeoffs before reducing responsiveness, features or device coverage.
- For pairing or origin changes follow the [shared sign-in checks](../auth/AGENTS.md#shared-sign-in-checks).

Record device discoveries in [device notes](.agents/device-notes.md) before finishing, including sources or verification method, relevant model and exact firmware, and whether verified or inferred. Correct or remove contradicted facts.
