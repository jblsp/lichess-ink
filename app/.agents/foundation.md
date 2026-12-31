# Board experiment — historical record

This file preserves the original plan, acceptance criteria, desktop measurements and checks that were outstanding at the time. Its scope, build instructions and implementation order are historical. Use [AGENTS.md](../AGENTS.md) for current priorities, [testing](testing.md) for verification and [device notes](device-notes.md) for later hardware evidence.

## Implementation record

Implemented the shared Rust and desktop changes for the board experiment. The original design and acceptance criteria follow this record. References to previous behavior in that plan describe the starting point.

- Game history, puzzle scoring and interaction now have separate owners. Free-play hints and moves after terminal positions have regression tests. Render jobs carry a fixed-size view. The history itself remains intact.
- Native and timed drawing share retained grayscale surfaces. Workers hand off complete surfaces by ownership. Only changes relative to the last displayed frame reach partial panel processing. An input generation and a worker sequence cutoff discard obsolete work. Disconnected workers get one retry for the latest view.
- Dev tools report board texture area, patch count and RGBA payload per update. These exclude the separate Native sprite and other UI textures. The renderer benchmark reports grayscale regions including repeated writes. These counts measure different stages. A headless egui test checks actual texture deltas during drag and another checks partial selection uploads.
- The [pinned web reference](https://github.com/lichess-org/lila/blob/02340c5ae95efcff9e995025961ededce2858599/pnpm-lock.yaml) uses chessops 0.15.1. The short and extended comparisons matched 265 and 10,584 positions respectively. These are sampled standard chess comparisons. Puzzle behavior has separate Rust tests.

### Local measurements

The uncommitted starting snapshot of Rust sources and Cargo files had archive SHA-256 `b569f43099a53227f10e2eeb73273ac683a82f098662112dee02930c7951d2a0`. On this desktop the original full selection draw took 905 µs median and the original incremental path took 71 µs. The goal was to preserve that incremental performance while making it available to timed rendering.

One release run of `mise run bench` at 1264 × 1680 took 9.47 ms for the first draw. Each row below covers 120 warm samples. Allocation totals are cumulative.

| Shared renderer operation | Median | p95 | Allocated bytes |
| --- | ---: | ---: | ---: |
| Selection with fresh buffer | 906 µs | 1323 µs | 254,822,400 |
| Retained selection | 71 µs | 73 µs | 0 |
| Composited drag | 54 µs | 56 µs | 0 |
| Move history navigation | 48 µs | 49 µs | 0 |
| Promotion open and cancel | 404 µs | 409 µs | 0 |

The view snapshot also allocated zero bytes. These numbers exclude egui, queue delays, panel processing and actual display latency. Selection touched three tiles per sample. Promotion dims the board and still touches all 64 tiles.

### Remaining validation

ARMv7 library type checking passed. Linking and launch, firmware ABI, available memory under stress, battery use, touch mapping, refresh behavior and Nickel handoff await hardware. Run section 5 before deciding on extra device buffers or widening support. Desktop patch images still require egui-owned allocations. Measure those costs before introducing a more complex upload strategy or tuning a full-screen crossover threshold.

## Original scope

Keep the current visual design, controls, single `mise run dev` entry point and offline fixtures. Leave the production UI, networking, engine, installer, updater and device launcher for their own tasks.

## Decisions and constraints

- The Libra 2 is the responsiveness baseline. A preview preset only describes a screen. No additional reader has been declared supported or excluded. Test slower CPUs, lower available RAM and larger framebuffers as separate constraints.
- Prioritize the time from touch to useful feedback, especially slow interactions at the 95th percentile. Then consider startup, battery use and memory headroom. Accept bounded extra memory for a measured speed benefit. Preserve chess correctness, safe exit and recovery throughout.
- The original design used a single Rust crate. Shared code owns rules, interaction and grayscale output. Dev tools own egui, colors, desktop threads and artificial delays. Separate modules where there is a concrete ownership boundary. Avoid parallel implementations of board rules or geometry.
- The initial audit found no baseline commit and all sources untracked. Keep behavior changes separate from mechanical moves. No release tags.

## 1. Capture baselines and protect correctness

**First implementation slice.** Reproduce the following failures as focused tests, fix them and keep the tests. Collect pre-change timings before restructuring rendering. Record the current source revision or local snapshot identifier alongside results.

1. Play e2–e4 in free play, then call `Board::hint()`. It currently indexes an empty solution. Return an unavailable outcome without changing selection, promotion, assistance or history. Use checked lookup for every puzzle-only action. Test free play, review, completed and active puzzles.
2. Load `7k/8/8/8/8/8/8/K7 w - - 0 1`. The UI reports game over but permits a1–a2. Default to enforcing terminal state for free play. Keep history navigation and reset available. Allow a new branch from an earlier playable free-play position. If free play is intended to allow post-game analysis, confirm that product decision before changing the behavior. Do not implement a separate analysis mode here.
3. Guard taps, drags, promotion selection, hints and legal indicators with the same action eligibility checks. A cancelled drag, illegal destination or stale promotion must not alter the position or score. Review must not modify a puzzle or reveal a hint. Test both colors, flipped boards and off-board releases.
4. Preserve Lichess scoring. A legal wrong move records the first loss and permits practice. A hint before scoring makes the attempt unrated. Revealing an unresolved solution records a loss. A later hint or retry cannot rewrite a recorded result. Test alternate mates, equivalent castling encodings, underpromotion and automatic replies. Consult the [web move validator](https://github.com/lichess-org/lila/blob/master/ui/puzzle/src/moveTest.ts) and [Mobile V2 controller](https://github.com/lichess-org/mobile/blob/main/lib/src/model/puzzle/puzzle_controller.dart) again before implementation.

**Done when** both reproduced failures have passing regression tests, unavailable actions have no side effects and current valid interactions still pass.

## 2. Make state and ownership explicit

Keep `Board` as the caller-facing coordinator while moving responsibilities in small, testable steps.

| Owner | Responsibility |
| --- | --- |
| Game | Own position history and cursor. Apply validated moves, truncate a branch only after accepting a replacement and expose terminal status. Use shakmaty for legality and outcomes. |
| Puzzle session | Own the validated solution, attempt and hint eligibility. Track active play separately from the review cursor. Keep the first score and its rated eligibility together. |
| Interaction | Model idle, selected, dragging and choosing promotion as exclusive states. Keep hint display separate from selection. Centralize cancellation and coordinate transforms. |
| Board view | Carry only current visible position, orientation, interaction, hints and legal destinations. Use fixed-size data independent of history and solution length. |
| Developer Tools | Own device identifiers, controls, messages, diagnostics and profile selection. Keep resolution overrides separate from timing profiles. |

- Replace empty-solution and boolean mode inference with explicit free-play and puzzle variants. Replace strings returned by move logic with typed outcomes. Format log messages and labels at the UI boundary. Replace numeric scenario and device checks with exhaustive matches.
- Share one function for square geometry and orientation between hit testing, highlight bounds, redraws and the overlay. Cache legal destinations per position and selected origin. Invalidate on position, origin or interaction eligibility changes. Moving the pointer alone must not generate legal moves.
- Stop cloning `Board` in the draw loop. Build a view when visible state changes. Keep the full history only in the session. Measure history growth in long free play before replacing its representation. If needed, retain compact moves and periodic checkpoints without silently shortening undo history.

**Done when** an initial position and a 500-ply synthetic history produce equally sized render requests, with no history-dependent copies or allocations in request creation. Test navigation, branching, state transitions and an unchanged legal destination set during pointer motion.

## 3. Share incremental rendering without losing frames

The existing Native drag overlay and retained square cache are the reference. The current timed worker calls `Board::render()` for every request, and presentation scans and uploads a full image. Preserve Native's fast path while removing that duplication.

1. Make the retained renderer own its grayscale buffer and tile cache together. Reuse storage until geometry changes. Expose changed rectangles and row slices. Keep an independent fresh-render comparison in tests. Include pieces, side, markers, hints, promotion dimming, orientation and artwork generation in invalidation.
2. Start with one retained surface per active renderer. Compare each requested view against that surface's last rendered state. For simulated drags, restore the previous sprite footprint from the board, draw the next sprite clipped to the preview and include both footprints in damage. Native continues to draw a cached texture overlay with zero board uploads during movement.
3. Keep one authoritative presented image. Every job carries a geometry/session generation and increasing sequence number. Workers may finish out of order. Compare the newest completed view against the **last actually presented view** to determine all required tiles, including skipped transitions and old sprite bounds. Supply pixels for those tiles from a consistent completed surface. A worker's local damage alone is insufficient.
4. Begin with bounded reusable complete grayscale surfaces passed by ownership between workers and the presenter. Return storage after consumption and coalescing. Avoid copying whole buffers to send them. Record which view belongs to each retained surface. Limit the queue to one pending input snapshot, one in-flight job per active worker, one active refresh and one newest waiting result. Do not allocate a framebuffer per input event.
5. Apply simulated quantization, ghosting and color only to damage. Preserve unaffected pixels. Reuse bounded staging storage and partial texture uploads. Include old debug highlights when removing them. Full refresh clears accumulated ghosting. Force full invalidation on geometry, palette, piece set or incompatible cache changes. Merge overlapping damage. Tune the switch to a full redraw from measurements of update overhead and area.
6. Keep egui textures, worker pools and simulated panel state out of the device build. Budget one retained app surface initially on hardware. Add a second only if measurements show better response and safe headroom. Do not assume the device driver accepts the same rectangle alignment or pixel format as the dev tools.

**Done when** sequences of taps, captures, castling, en passant, promotion, rotation, drag cancellation and puzzle replies match fresh grayscale renders after every presented state. Inject skipped and reordered frames, including A → B → C with B never presented. Check C against A. Test full-screen fallback, no-change frames, stale markers, profile switches and two-level contrast. A routine selection or move must not allocate a fresh full-screen image or upload the whole texture after warm-up.

## 4. Keep input and workers reliable

- Stamp delayed input with the session and mapping generation. Invalidate stale input on reset, puzzle replacement, history jumps, reveal, flip, rotation and profile transitions that reset the display. Preserve ordered taps belonging to the same valid interaction. A render completion must never mutate chess state.
- Keep the current 64-event bound strict. Coalesce consecutive drag updates. Under pressure discard obsolete motion first. If a terminal gesture cannot fit, cancel that gesture safely and clear its queued motion. Never leave the piece floating. Test cancellation under focus loss, queue saturation and delayed release.
- Treat worker disconnection separately from an empty response. Retire the failed lane, invalidate its surface and retry the latest valid view once on a fresh lane. On repeated failure show a recoverable dev tools error and stop retrying until reset. Keep the UI responsive. Ensure completion or failure wakes the UI and retired threads exit.
- Split display controls, timing and input handling around these responsibilities. Use deterministic scheduling tests with supplied timestamps and synthetic worker results. Test active worker reduction, resets during slowdown, stale results, coalesced refreshes and idle dev tools with no continuous redraws.

**Done when** delayed input cannot affect a different puzzle or history position, the queue never exceeds its bound and an injected worker failure cannot freeze the preview.

## 5. Measurement and lower-end hardware

Add `mise run bench` as a proposed release-mode benchmark task. Keep long benchmarks separate from normal tests. Run on the same machine and build settings before and after each relevant change. Warm caches, then run at least 120 iterations per interaction. Report median and p95, cold startup separately, counts of full redraws and uploads, allocations and bytes copied. Use repeated runs to investigate timing noise. Gate deterministic work counts in tests instead of enforcing desktop wall-clock thresholds.

The initial audit used a release library on Apple Silicon at 1264 × 1680. Alternating e2 selection and deselection gave a 0.91 ms median full redraw and 0.071 ms incremental redraw. The first draw took 8.4 ms in one run. These are desktop reference observations. The separate headless egui drag test excludes GPU presentation.

| Workload | Evidence to collect |
| --- | --- |
| First launch, first puzzle and first artwork use | Cold time, peak memory, time until input works. Compare cached SVGs with pre-rasterized pieces only if initialization is material. |
| Select, move, drag, promote, retry and review | Input processing, rules, rendering, queued delay, display processing, refresh wait and total response measured separately. |
| Sustained play and rapid puzzle changes | Peak and steady resident memory, allocation growth, queue depth, dropped frames, input order and responsiveness after repeated resets. |
| Idle, suspend and exit on hardware | CPU wakeups, outstanding work, clean display handoff and successful return to Nickel. |

Label measured wall time and synthetic slowdown separately. Use consistent definitions of pixels changed, rectangles submitted and tap-to-preview across Native and timed paths. Current Native counts tile area while timed rendering compares individual pixels. Use an opt-in measurement pass for exact pixel counts if it would burden the fast path.

### Memory decisions

At 1264 × 1680, one 8-bit surface costs 2,123,520 bytes (2.03 MiB). Twelve cached 158 × 158 sprites at two bytes per pixel cost about 0.57 MiB. A second surface adds 2.03 MiB. A desktop RGBA image costs 8.10 MiB and belongs only in the dev tools. These figures exclude the OS, driver, allocator, transient rasterization and other application state.

On each physical test reader, record model, firmware, available system memory before launch, lowest available memory during the stress run, peak app RSS and recovery on exit. Include device startup, larger screen sizes, cache replacement, long play and the return to Nickel. Track system availability and process RSS separately to avoid counting shared pages twice. Repeat runs and keep a reserve for observed variation and future workload growth. A successful launch alone does not establish safe headroom.

Prefer the faster implementation when the extra cost is bounded, repeatable benefits are visible and the measured reserve stays intact. If headroom is tight, reclaim inactive assets and optional buffers first. Preserve immediate board input. Before sacrificing features, performance on the Libra 2 or model support, compare measured alternatives. No minimum RAM threshold or supported-device list is established by this plan.

## 6. Compatibility and build checks

- Add a development-only Node toolchain through mise and a locked chessops reference matching the [Lichess web lockfile](https://github.com/lichess-org/lila/blob/master/pnpm-lock.yaml). The researched version is 0.15.1. Record the upstream revision when implementing. Keep Node out of runtime builds.
- Add `mise run parity` for standard chess. Compare sorted legal UCI moves, check and terminal status, SAN and resulting positions across curated FEN cases and deterministic seeded games. Normalize equivalent castling moves and en passant conventions explicitly. Preserve counters and castling rights. Emit the seed, starting FEN and shortest failing move prefix. Save regressions as fixtures. Check Lichess-specific puzzle and gesture behavior separately.
- Extend `mise run check` with a bounded offline parity suite after dependencies are installed, plus library-only checks with desktop features disabled. Keep formatting, Clippy, all-feature tests and the single dev tools command. Run longer seeded comparisons separately.
- Add `mise run check-arm` for `cargo check --locked --lib --no-default-features --target armv7-unknown-linux-musleabihf` using the pinned Rust toolchain. Install the target in setup, not during normal checks. This [Rust target](https://doc.rust-lang.org/rustc/platform-support.html) provides an ARMv7 hard-float compile check. Verify linking, ABI, firmware compatibility and launch on actual hardware separately.

## Original implementation order

Work through sections 1–4 in order. Introduce the measurement harness in section 5 before performance refactors and the parity fixtures in section 6 before changing chess behavior. Run the ARM check as soon as setup permits. At each step report what changed, which supporting changes became necessary, measured effects, test results and remaining hardware gaps. Keep the previous working path until the replacement passes its correctness and performance checks.
