# Verification and release checks

Set up the ARM target once with `mise run setup-arm`. Node and chessops are development references only.

## Checks by change

Run `mise run check` after changes and add the applicable checks below. The main task covers Python linting, type checks and host tests, workflow linting, formatting, the default library tests, color library compilation, workspace Clippy and tests with all features, and short parity. It does not run the other tasks in this table.

`mise run check-all` includes `check`, `check-deps` (requires network access for Rust advisories), color-only library tests, `check-arm`,
`check-targets`, the Worker, site and origin checks, sign-in staging and long
parity. Run `mise run verify-packages` separately for linked packages. Neither
task deploys a build or requires a reader. Performance measurements and physical
acceptance remain separate.

| Work | Additional checks |
| --- | --- |
| Chess rules, moves, puzzles or interaction behavior | Follow [Lichess behavior](architecture.md#lichess-behavior). Run `mise run parity-long` and focused tests for the changed behavior. Position parity alone cannot verify puzzle scoring or interactions. |
| Shared library | `mise run check-arm` for default and color libraries. Check affected reader binaries separately. |
| UI, layout, input, color or rendering | [UI and presentation](#ui-and-presentation) in Native and timed modes. Cover default, color-only and desktop configurations for color changes. |
| Engines, networking, accounts, storage or process lifecycle | [Failure and cancellation cases](#workers-and-persistence) across affected adapters. |
| Device code, capabilities, packaging or dependencies | [Device builds](#device-builds), staged sizes and applicable [hardware checks](#hardware-validation). |
| Performance-sensitive work | `mise run bench` and the relevant [measurements](#performance-and-size). |

### Device builds

Cargo unifies features. Build and check affected profiles separately with isolated output and staging directories. `mise run check-arm` only checks shared libraries. A host test or ARM type check cannot establish linking, launch or safe handoff.

- `mise run check-targets` checks each ARM binary and runs its host tests without
  development features.
- `mise run verify-packages` links both development packages below, checks the
  staged files, ARM headers and generic archive, and reports sizes.

| Task | Feature | Staging |
| --- | --- | --- |
| `mise run build-kobo` | `libra2` | `target/kobo` |
| `mise run build-generic-linux` | `generic-linux` | `target/generic-linux` and `target/lichess-ink-generic-linux-armv7.zip` |

Both tasks currently stage ARMv7 Linux **development** packages with the same [Kobo firmware guard](device-notes.md#logging-and-deployment). Verify identification, missing capabilities, unsupported firmware and safe exit in both configurations when adding a reader. For a requested USB deployment, `mise run deploy-kobo` builds and copies only the targeted package. Preserve settings, logs and other menu entries.

## UI and presentation

- Test normal actions, edges and cancellation at small, baseline, large and odd portrait sizes with and without the status line. Include constrained containers, long labels, drag clipping and partial repaints. Landscape is outside the supported layouts.
- Check all callers of shared controls. Test edge taps, leaving while held, re-entry, contact loss and release in Native, timed preview and the reader input adapter. Include asynchronous suggestion or overlay changes while pressed.
- Compare incremental results to a fresh render through selections, special moves, disappearing highlights, promotion, dialogs, layout changes, dropped frames and cancellation. Check that status-only updates preserve gestures, status visibility changes cancel stale input without losing progress, and static images respond to panel and grayscale changes.
- Use developer-tools tests for actual texture submissions. Protect zero Native drag uploads after warm-up, partial selection updates and bounded work on ordinary control changes. Renderer damage, texture payload and hardware transfers are different measurements.
- Test [cleaning](rendering.md#panel-cleaning) at completed untimed moves, puzzle completion and replacement, and protected selection, drag, promotion and live timed play. Include queued gestures, stale sequences, revoked opportunities, debt retained through navigation and cancellation, entry, resume, manual refresh, zero threshold, unchanged frames, concentrated versus distributed damage, overlaps and status-only changes.

## Workers and persistence

- Exercise failures, retries, full queues, cancellation, replacement, stale or reordered replies and disconnected workers. Check that valid newer work completes and the UI stays responsive.
- For engines, cover timeout, exit while stopping, active Go deeper during a source or settings change and cancellation on navigation. Test idle and busy shutdown independently. Check defaults for validated models, the conservative fallback and saved user overrides.
- For account and storage work, use controlled transports and temporary stores. Cover offline startup, reconnect, revoked credentials, rate limits, interrupted pairing, storage failures and editing settings immediately before Quit during slow network work. Check the [developer-tools offline rules](developer-tools.md#accounts-and-offline-mode).

## Performance and size

- Measure a representative workload before and after changing an existing system. Establish a baseline for new systems. Report build, environment, workload and gaps. Include the common path from input through state and presentation. Keep headless timings separate from on-screen responsiveness. The [foundation record](foundation.md) preserves earlier measurements.
- Compare staged installed bytes and compressed transfer bytes separately before and after packaging or dependency changes. Include engines, fonts, artwork and native dependencies. Measure font bytes, cold rasterization, warm rendering and peak cache memory independently. File compression alone proves no runtime improvement.
- For device-facing changes, compare optimized builds on a physical Libra 2 when available. Record exact firmware, cold startup, peak memory, remaining system headroom, idle CPU and tap-to-visible times for selection, moves and promotion. Include transitions and extended sessions. Evaluate the slowest CPU, tightest memory budget and larger displays separately.

## Hardware validation

- Exercise multiple portrait resolutions in developer tools before hardware. Record model, exact firmware, build and verification method in [device notes](device-notes.md). Distinguish rendering, framebuffer transfer, driver submission and confirmed completion. Desktop results cannot prove touch orientation, ghosting, refresh latency or safe return to Nickel.
- Before shipping on Kobo, check first launch after USB, offline launch, reconnect, cancellation on user activity, repeated launches, touch mapping, page buttons, power, sleep cover, forced UI failure and intact return to Nickel. Verify USB while running exposes no storage until Quit. Inspect the logs after reconnecting. Verify capture and rotation after launcher or deployment changes. Compare like-for-like timings and verify visible results on the panel when logs alone are inconclusive.
- Before selecting production cleaning thresholds or permitting mid-game cleaning, test sustained moves and frequent clock updates without cleaning on a physical Libra 2. Then clean and compare legibility and localized residue. Record firmware, supported waveforms, cleaning duration and move-to-visible latency during an in-flight refresh. Verify safe completion, routine cleaning and protected timed play on supported hardware.

## Before release

Run the full set of checks above, including both separate device builds, the [shared sign-in checks](../../auth/AGENTS.md#shared-sign-in-checks) for the Worker, site and origin, extended parity, measurements and physical acceptance checks. Verify production feature selection and absence of development diagnostics. Record any unverified requirement as outstanding.

Follow the [first-release requirements](../AGENTS.md#product-and-release). Before tagging, test an upgrade between untagged builds on the Libra 2, including settings preservation and recovery from an interrupted download. Verify the installer and updater consume the same published binary for each target.

## Reader licensing

For changes to bundled dependencies, assets, engines or packaging, check the
[reader release instructions](../../docs/reader-release.md). Verify the notices
in both packages and the matching source archive before distribution.
