# Lichess Ink Developer Tools

Use `mise run dev-tool` as the single optimized entry point. The independent desktop window and macOS bundle are named **Lichess Ink Developer Tools**.

## Host and preview

- The host in `app/dev-tools/` launches the development-only `ink-preview` child in `app/preview/` over private, versioned pipes. Keep eframe in the host. Exclude desktop dependencies from reader and default library builds.
- Use the same synchronous `Application` for navigation and analysis as the reader. Keep live state sequential. Native draws on the UI thread. Only timed preview workers render immutable snapshots, including `BoardView` and `AnalysisView`. See [ownership](architecture.md) and [shared rendering](rendering.md).
- Start the app at Home automatically. Put compact Pause/Play, Restart, Stop and Rebuild controls above the embedded preview. Pause holds the image and cancels pending input and frames. On Stop, Quit or a crash, leave the host open with an explanation, Run and Rebuild. Keep device settings and the event log across sessions.
- The hidden `mise run rebuild` task compiles only the optimized preview and its dependencies. Build in the background. Keep the current session usable on failure and start a fresh one on success. Reap children without blocking input.
- Serialize rebuild and PNG export so a restart cannot interrupt an export. Neither job may block the UI or own live app state. Export the original grayscale framebuffer to `target/` without simulation effects.
- The host supervises preview exit independently of both pipes. On window close, allow up to two seconds for an export, then two seconds for exit and one second to confirm forced termination. A build already running can finish after Stop or close, but its result must never restart the stopped preview.

## Controls

- Keep collapsible controls in the sidebar and the event log above diagnostics in independently resizable bottom panels. Omit tabs and a project heading.
- Keep mock account and offline controls, portrait device presets and the E-ink display test. The chart temporarily replaces the app view for color samples and motion. Keep board scenarios and sample puzzles out of the UI. Never submit ratings from developer tools.
- Inside App, keep a collapsible **Status line** section with a master toggle, individual visibility toggles and sample values. Start with the strip and all four indicators enabled. Disabling the strip preserves individual settings and values.
- Use local time, checked once per minute while the strip and clock are enabled. Simulate charge and signal levels with explicit fixtures. Never read the desktop's battery, Wi-Fi or cellular state.
- Start Resolution at Custom, 1264 × 1680, followed by alphabetical presets. Only Custom permits editing width and height. Keep resolution, panel capability and performance independent. Presets establish no hardware support.

## Accounts and offline mode

Mock accounts use isolated state. Mock sign-in and sign-out must leave real credentials untouched.

**Offline (mock network)** blocks all network traffic, including startup validation, reachability probes, pairing, cloud evaluation and token revocation. A user with a real saved account can still sign out locally. Report success only after removing the saved credentials and warn that remote revocation was skipped. Report a storage failure if removal fails.

The preview passes the initial route to the worker before startup. The worker
checks routing before issuing each request and discards replies from an older
connection. Switching modes cannot recall an already sent request. Keep the
fake-transport checks in `app/src/account_io/tests.rs` and the temporary-store
preview checks in `app/tests/preview.rs` when changing this path.

## Timing and display simulation

Give Performance and E-ink separate one-time buttons in an **Apply preset** group at the top of each section, apart from manual settings. Each button writes only its own section. Derive behavior from the current values and retain no active preset. Flashing is opt-in.

| Starting point | Simulated CPU clock | Render workers | Display |
| --- | --- | --- | --- |
| Native | Unlimited | UI thread for Native drawing | Color, no artificial delay |
| [Libra 2](https://ereader.kobo.com/en-us/products/certified-refurbished-kobo-libra-2) | 1000 MHz | 1 | Monochrome |
| [Libra Colour](https://ereader.kobo.com/en-us/products/kobo-libra-colour) | 2000 MHz | 2 | Color |

- Always show the simulated CPU clock slider in MHz. Performance sets the worker count and CPU clock independently of panel timing. E-ink buttons leave the clock alone.
- Use the same estimated Libra 2 per-workload budgets in `app/preview/cpu.rs` on every host, nominally at 1000 MHz. Scale new jobs inversely with clock speed. Leave Native unrestricted. The model does not emulate CPU cycles, desktop scheduling, memory limits or CPU architecture.
- Benchmark the host asynchronously at startup, with no manual recalibration control. Subtract actual input and render time each frame and compensate for measured timer overshoot. Queue gestures while simulated CPU capacity is occupied.
- Keep the shared image grayscale. The [Kaleido 3](https://www.eink.com/brand/detail/Kaleido3) reference has 16 grays and 4096 colors. Approximate color in the chart with muted 4-bit channels.
- Treat CPU budgets, refresh cadence, ghosting, timings and cleaning thresholds as **uncalibrated**. Both Libra presets start at three changed presentations per square. The 300 ms partial and 1000 ms full defaults come from [generic e-paper guidance](https://www.good-display.com/faq/1.html). Replace estimates with measurements when available. Follow the [cleaning rules](rendering.md#panel-cleaning).
- The timed preview simulates optical residue in `app/preview/display/optics.rs` using provisional coefficients and a signed 16-level response table. Only completed simulated partial presentations advance it on driven pixels; held pixels keep their residue until a Libra 2 sequence establishes recovery, desktop redraws and debug tints never feed history, and a completed full refresh or Ghosting at zero shows exact targets. A full texture upload alone is not a clean. One extra byte per pixel retains the previous quantized target for stippling and equal-quantizer accuracy, costing about 2.03 MiB at 1264 × 1680. Label these coefficients uncalibrated and do not change reader waveforms or cleaning policy from preview results.

## Presentation and measurements

- Native dragging reuses a cached grayscale layer and a separate piece texture. Pointer motion must cause zero board redraws and texture uploads. Timed workers composite drags on reusable grayscale surfaces. Compare against the last displayed surface even when intermediate results are dropped. Invalidate pending input and frames on session or coordinate mapping changes.
- Measure input-to-preview from receipt in the preview process through preview preparation, including configured delays. Keep diagnostics focused on app updates. Exclude desktop UI FPS, pointer frequency and UI frame-time graphs.
- Graph the last 120 prepared app-preview intervals in Native and timed modes, including slow E Ink updates and idle gaps. Count cached Native drag motion. Exclude unchanged UI repaints and layout retries. Base the FPS readout on the latest interval. The cap applies only to simulated preview updates.
- These metrics cannot establish GPU presentation timing or physical panel latency. Use the [verification guide](testing.md) to check both paths.
