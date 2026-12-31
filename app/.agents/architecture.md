# Architecture and reader integration

These rules describe intended ownership. Check the implementation before assuming a guarantee is in place. See [device notes](device-notes.md) for evidence and [testing](testing.md) for validation.

## Shared behavior and adapters

- Keep the shared Rust library synchronous and usable without a runtime. The portable core must remain usable by a future web demo without native processes, reader integrations or developer dependencies. Defer web-specific work until requested.
- Keep shared state, workflows, UI, input, layout, rendering, text entry and chess behavior independent of the reader. The shared `Application` owns navigation and analysis decisions. Keep one source of truth for position, history and move validation in `Board`. Apply user and worker actions sequentially. Give shared decisions one owner across the preview and readers.
- One reader event loop owns the live board, game or puzzle session, input, layout, rendering and presentation. Workers never mutate live state. Only [timed desktop previews](developer-tools.md#host-and-preview) may render snapshots on workers. Measure single-core Libra 2 responsiveness before changing the reader's rendering model.
- Implement app interactions in shared grayscale UI with bundled assets and a shared keyboard. Do not delegate text entry, dialogs or Wi-Fi interaction to Nickel, a launcher or a system UI.
- Keep device code under feature-gated adapters such as `app/src/kobo/`. They own display access and timing, touch and key input, power, sleep, USB, connectivity, storage, logging, launch and device packaging. Expose capabilities and status to the core. Map physical events to shared actions. Keep screens, workflows and tests reusable on readers without Kobo, Nickel or NickelMenu.
- Trace changes for accidental system assumptions. Document each new assumption, gate optional integrations and provide a portable fallback or explicit unavailable state. Never generalize a model's features or thresholds without validation.

## Workers, storage and networking

- Keep blocking I/O, long-running work and worker joins off the input path, including during shutdown. Use owned inputs and results, bounded queues, timeouts and cancellation. Wake the event loop on completion and drain without blocking. Never take a shared game-state lock in the input path.
- Reject obsolete session and position results after navigation, replacement, logout and reset. Resolve accepted work on success, failure or cancellation, including worker loss. Distinguish disposable previews from durable side effects. Apply results on the event loop before changing visible state or initiating a restart.
- Serialize Lichess requests through one bounded executor with shared rate-limit handling. Give interactive work priority over downloads. Avoid monopolizing the worker while waiting between pairing polls. Distinguish signal, route, service reachability and authenticated account validity.
- Durable settings may use a separate bounded writer so slow requests cannot delay a save past normal Quit. Coalesce edits to the latest snapshot, track confirmed writes separately and keep unsaved changes pending across temporary queue congestion. Preserve responsive power handling and avoid retry loops on persistent errors. Keep credentials out of USB-accessible settings and logs.
- Bound background CPU and memory use. Start workers only for real work. Do not introduce a runtime, idle workers or speculative infrastructure for future features.

## Analysis engines

- Shared analysis owns source selection, fallback, cache validity and cancellation. While enabled, prefer Lichess Cloud. Use the selected local engine when offline, on failure or when Cloud has no evaluation. Keep native process control and blocking engine I/O on a dedicated worker. Keep the engine idle outside searches.
- **Choose the default search thread count per device.** Supply validated model-specific defaults through the adapter or build configuration. Respect a saved user selection within supported limits. Use one search thread when no higher default is validated. The current selectable range is 1–4. Require physical measurements on the affected model before raising its default or expanding the range. Keep preview render workers independent of engine search threads.
- Bound memory, initialization, normal search time, cancellation and shutdown. Only an explicit **Go deeper** may remove the search time limit. Cancel it on Stop or any change of engine, position, settings or session. Never carry the exception into a replacement search.
- Keep the current search distinct from the latest requested one. Match replies to their originating work. If a process exits during replacement, resume or explicitly fail the replacement.

## Generic and targeted builds

- Define feature sets in `app/Cargo.toml`. Keep desktop tooling and development diagnostics independent of device capabilities. Use one generic configuration per OS containing every compatible adapter and reader capability. Build for each required CPU ABI and include the architecture in distribution filenames.
- Select hardware at runtime using validated evidence. Unknown optional capabilities default to unavailable. Refuse unsafe display handoffs. A generic package alone establishes no hardware support.
- Targeted builds use the same core and adapters. Compile out unsupported features, assets and dependencies, including color on monochrome devices. Keep tuning inside adapters or build configuration. Never fork screens or workflows by model. Follow the [separate build checks](testing.md#device-builds).

## Kobo handoff, keys and recovery

- Use the same exclusive handoff in development and production. Validate model, firmware, Nickel identity, NickelMenu startup state and watchdog heartbeat before pausing Nickel. Leave the watchdog enabled. If ownership is unavailable, fail without drawing. Never compete with Nickel by polling or repainting over it.
- Request NickelMenu's silent Wi-Fi reconnect before handoff. Respect airplane mode and saved networks. Never override radio settings. Allow a bounded window for association and DHCP before grabbing input or pausing Nickel. Preserve offline launch and cancel pending takeover on user activity.
- Keep status live after handoff. An initial Wi-Fi reading cannot establish permanent disconnection. Follow the [status layout rules](rendering.md#status-line) when readings change.
- Preserve the original framebuffer and mode. Recovery must remain independent of UI progress. Bound watchdog calls and restore control on errors, crashes, hangs, termination signals, power and sleep-cover events. Keep short-press sleep, long-press power-off and cover handling separate from navigation.
- **Page keys** step one ply backward or forward on the active board, including Analysis and over-the-board review. Consume them at history limits, under dialogs and off the board without changing the position. Cancel pending touches only on an actual history change. They never quit the app.
- Ignore USB data connections while running. The user quits before a USB transfer. Keep launcher, NickelMenu, reconnect, log capture, installation and updater packaging inside the Kobo integration.

## Reader diagnostics

- All reader development builds, including optimized untagged builds, must leave a diagnostic log by default. Preserve it through launcher, packaging and updater changes. Keep symbols and development tools on the host. Production must exclude development diagnostics.
- Record model, exact firmware, startup milestones and elapsed times, capabilities, relevant transitions, failures, recovery and return to Nickel. Separate framebuffer transfers, driver submission and confirmed completion. Exclude serial numbers, credentials, account data, network identifiers and private content.
- Bound log growth. Avoid per-pixel, per-motion and idle logging or blocking flushes on the input path. Preserve the current and previous sessions without relying on SSH, a debugger or an attached host. See [Kobo logging and deployment](device-notes.md#logging-and-deployment) for paths and rotation.

## Lichess behavior

Before implementing or changing chess behavior, read the relevant upstream implementation. Match it and cover the behavior with tests. Document and test intentional deviations. Check licenses before reusing code or assets.

- For rules, interaction and puzzle validation, start with the [web client](https://github.com/lichess-org/lila/tree/master/ui), [chessops](https://github.com/niklasf/chessops) and [Chessground](https://github.com/lichess-org/chessground).
- For offline puzzles, synchronization and native engine integration, consult [Lichess Mobile V2](https://github.com/lichess-org/mobile). Compare both clients for shared puzzle behavior.
- Use the [official API](https://lichess.org/api) for server contracts. The Lichess server is authoritative for online games.

### Over-the-board play

- Rotate the top player's pieces, drag sprite and promotion choices to face that player. Flipping the board swaps which color is rotated. Side sets the bottom player's color and defaults to the current orientation (White on a fresh board). Resolve Random only on Start and save the resulting orientation with the game. White always moves first. Flip pieces after move turns all pieces toward the player to move without changing the seats, grid or touch mapping. Blindfold hides pieces and drag sprites while leaving promotion choices visible. Keep analysis and puzzles upright.
- Dismissing setup stays on the board. Until a game starts, any board tap reopens setup and the action menu offers New Game, OTB Settings, Preferences and Exit Game. Dismissing setup during play resumes the existing game.
- Timed game labels follow [Lichess clockToSpeed](https://github.com/lichess-org/lila/blob/master/ui/lib/src/game/index.ts#L92-L102). Estimate seconds per player as initial seconds plus 40 increments. The shared classifier includes UltraBullet below 30 seconds. Local games keep a one-minute minimum.
- `Application::game` uses a separate standard `Board`. Before a fresh game, show setup with time control disabled and 10+0 preselected. Allow untimed play or 1–180 minutes per side and 0–180 seconds of increment. Setup pauses any existing game and only Start Game replaces it. Follow [scalachess Game.applyClock](https://github.com/lichess-org/scalachess/blob/master/core/src/main/scala/Game.scala) and [Clock.step](https://github.com/lichess-org/scalachess/blob/master/core/src/main/scala/Clock.scala). Both opening moves are untimed and earn no increment. Credit subsequent non-terminal moves before recording the clocks. No online no-show countdown applies locally. Charge monotonic elapsed time independently of painting, including during review and while the menu is open.
- Unlike Mobile's implicit takebacks, review is read-only. The dedicated undo control removes one live ply and restores the previous clock pair. Exit Game pauses at the live position. Reopening resumes an unfinished game or starts fresh after a result. No claim dialog is provided. Fifty moves per side without a capture or pawn move and fivefold repetition automatically draw.
- All results stop both clocks and open a dismissible dialog. A board tap reopens it during review. The final Exit Game action returns to Play. Continue Game after Call Draw restores the live position and frozen times. Take Back and Continue for every other result removes the final live ply and restores the preceding clock pair. Analysis Board transfers the whole line at its final ply into the existing analysis session and retains engine and display preferences.
- The preview uses `target/over-the-board.json`. Test saves in a temporary directory and keep them independent of accounts and analysis preferences.
