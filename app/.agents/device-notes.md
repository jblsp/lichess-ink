# Device knowledge base

This is an evidence record for Kobo hardware, firmware, Nickel and other target devices.
See [architecture](architecture.md#kobo-handoff-keys-and-recovery) for required behavior
and [hardware validation](testing.md#hardware-validation) for acceptance checks.
Where the current implementation differs from policy, record the gap here.

## How to use this file

- Record facts with a code path, documentation, hardware run or other source.
  Mark unverified claims as **unverified** or **inference**.
- Include exact firmware/model when the fact depends on it. Never record serial numbers,
  credentials, account data or identifying network details.
- Update or remove a fact when hardware proves it wrong. Do not keep stale claims.
- Cross-check against code before trusting a note; if code and note disagree, fix the note.

## Kobo context

- See [product and release](../AGENTS.md#product-and-release) for the hardware baseline.
- Kobo devices run embedded Linux. **Nickel** is Kobo's proprietary, closed-source stock
  reading application / UI layer on top of Linux; it owns the e-ink display. Kobo
  publishes only GPL-mandated components (kernel, bootloader, busybox, etc.). Nickel's
  behavior cannot be read from source and must be reverse-engineered or probed.

## Display and panel

- Framebuffer: `/dev/fb0` via Linux fbdev, using the 32-bit `fb.h` ABI
  (`app/src/kobo/panel.rs`). Reads existing mode with `FBIOGET_VSCREENINFO` (0x4600) and
  `FBIOGET_FSCREENINFO` (0x4602). App never sets a mode; it uses the existing portrait
  mode and saves/restores the original framebuffer on exit.
- Refresh submission uses the MXCFB ioctl `0x4048462e` with a 72-byte
  `mxcfb_update_data` structure (`app/src/kobo/panel.rs`).
- **Completion remains unverified.** For Libra 2 firmware 4.38.23852, `Panel::refresh`
  in `app/src/kobo/panel.rs` submits without a marker. Its source warns that the wait
  ioctl can hang. The adapter submits entry and restore cleans. In `app/src/kobo/main.rs`,
  pairing-screen exit and game entry before the clocks start request a full clean
  when touch input is clear.
  The adapter cannot confirm physical completion or account for routine board
  cleaning debt. The [release requirement](rendering.md#panel-cleaning) remains open.
- A hardware tester reported setup dialog residue after Start Game and a lingering Analysis
  Board button on entry on real hardware (model and firmware not supplied for this run).
  Host tests reconstruct the opening game framebuffer from transferred regions without
  residue. Panel timing is a hypothesis. The Kobo loop now submits the board as a
  partial first and schedules a full clean 450 ms later on both transitions. This delay
  is uncalibrated. New input or mapping changes cancel it. Check the two opening
  board submission logs, residue and immediate taps on a reader with exact firmware
  recorded before tuning the delay. Neither log confirms physical completion.
- Original framebuffer contents are snapshotted before drawing and restored on exit;
  recovery is owned by a separate supervisor process, not the UI process
  (`app/src/kobo/handoff.rs`, `app/src/kobo/framebuffer.rs`).
- Libra 2 firmware 4.38.23852 launch log (hardware run, older build): framebuffer mode
  `stride 5120, bytes 4`, 8,601,600-byte snapshot, snapshot copy 69 ms, splash write
  19 ms. Splash preparation took 25 ms and `Input::open` 84 ms in that run. The current
  build prefaults the snapshot buffer in a helper thread while Wi-Fi settles, to shorten
  the post-pause snapshot wait. It also presents Home as the first frame with the entry
  clean refresh (no launch splash); hardware timing not yet re-measured.

## Input

- Touch/input found under `/dev/input`; capabilities probed through evdev ioctls such as
  `0x80084523`, `0x80204521`, `0x40044590` (`app/src/kobo/touch.rs`).
- Firmware 4.38.23852: `libnickel`'s `PowerKeyFilter` starts a 750 ms timer for a hardware
  key press (`app/src/kobo/touch.rs`). Hardware keys and power/sleep-cover events influence
  return to Nickel; USB connections are ignored while Lichess Ink runs.
  Reverse-engineered from `libnickel.so.1.0.0` (`PowerKeyFilter::filter` at
  `0xebab60`, `buttonTimeout` at `0xebaa28`); not hardware-verified for timing precision.
- Firmware 4.38.23852 `libkeys.so` configures `%0::keymap=keys/device.qmap::grab=1` and
  calls `EVIOCGRAB`. While Nickel is paused, `KEY_POWER` events remain queued on Nickel's
  grabbed evdev client; `touch::Input` polls `EVIOCGKEY` because another client's grab
  prevents reading them from our fd (source inspection; hardware behavior inferred).
- A short `KEY_POWER` press exits the app and resumes Nickel immediately so it consumes
  that press/release pair and sleeps. The app does not open a cancellable confirmation
  from the power key, because extra queued pairs cannot be removed from Nickel's grabbed
  input client while Nickel is paused.
- The Libra 2 adapter polls power every 20 ms independently of the 80 ms minimum
  interval for gauge animation (`app/src/kobo/touch.rs` and `app/src/kobo/main.rs`).
  These are adapter settings. Physical panel timings remain unverified.

### Hardware keys

- The Libra 2 adapter maps KEY_F23 (193, upper) to previous and KEY_F24 (194, lower)
  to next, consistent with KOReader/Cobalt's RPgBack and RPgFwd. Hardware verification
  of the physical mapping is pending. A tester reports that both directions work in
  Analysis (model and firmware unspecified). Host fixtures cover Analysis and
  over-the-board review. Only a history change cancels pending touches. Check
  over-the-board review on the Libra 2 with the exact firmware recorded.
- On Libra 2 firmware 4.38.23852, the libkeys grab may also suppress page events
  on a shared key node (inferred, no device log yet). `app/src/kobo/touch.rs`
  probes EVIOCGRAB at handoff and logs the selected path. EBUSY selects EVIOCGKEY
  rising edges on the 20 ms poll. A press entirely between samples can be missed.
  Check both directions, rapid taps during refresh and queued presses after return.
- `Devices::add`, `Input::activity` and `Input::poll_keys` detect cover codes
  59 and 35 on combined or separate nodes. Preflight checks kernel key state
  as well as readable events. Handoff requires an identifiable power input.
  Source and host fixtures only. Verify actual node routing, held-state semantics
  and exclusive grabs on Libra 2 firmware 4.38.23852.

## Nickel handoff and watchdog

- Nickel is located via `/bin/pidof nickel`. The supervisor checks the process name
  and start time in `/proc/<pid>/stat` to guard against PID reuse. It accepts
  `S`, `R` or `D` before pausing and verifies `T` after SIGSTOP
  (`app/src/kobo/handoff.rs`).
- Nickel is paused with SIGSTOP (process-level, never process group) after model,
  firmware, Nickel process identity, NickelMenu startup state and watchdog heartbeat are
  validated. On unavailable handoff: fail without drawing.
- Kobo watchdog is pinged over D-Bus:
  `--dest=com.kobo.watchdog.Sickel` / `com.kobo.watchdog.Sickel.Ping`. Leave the watchdog
  enabled; heartbeat calls are bounded and independent of the event loop.
- `watch` in `app/src/kobo/handoff.rs` checks event-loop progress independently
  of Nickel identity and Sickel. Idle polls report progress every two seconds
  without drawing. Five missed intervals end the session. The supervisor
  bounds the UI reap and runs restore in a time-limited helper. Host socket
  and child-process fixtures exercise the deadlines. The ten-second stall
  threshold, restoration and intact return to Nickel require hardware validation.
- `bounded_panel_io` limits the read-only startup snapshot and the UI's emergency
  restore after supervisor loss to two seconds each. A late driver return skips
  subsequent transfers and refresh submission. Host tests simulate blocked I/O.
  Check startup and emergency recovery on Libra 2 firmware 4.38.23852.
- Power-off path interacts with Nickel (see `power_off` in `app/src/kobo/handoff.rs`):
  Nickel is resumed if power-off fails.
- Lichess Ink ignores USB data connections. The old `plugged_in()` prelaunch
  cancellation and runtime `Update::Usb` exit were removed. The status monitor keeps sampling while
  externally powered. Hardware verification is still needed that connecting a host
  during a session exposes no storage and that Nickel handles the already-connected
  cable after quit.
  Upstream reference (not used): KOReader's KoboUSBMS distinguishes
  `/devices/platform/usb_host` (computer) from `/devices/platform/usb_plug` (plain
  power) and on Mk7+ uses a `charger_type` sysfs attribute (`SDP`/`SDP_PC`/`CDP`
  vs `DCP`/`SDP_ADPT`); its source lists Libra 2 as Mk7 and following CDP behavior.
  Sources: `koreader/KoboUSBMS` `usbms.h` and `usbms.c`, KOReader
  `frontend/device/kobo/device.lua`.

## Networking

- Wi-Fi state comes from interface operstate, route and signal probing, and
  NickelMenu's silent reconnect (`app/src/kobo/wifi.rs`). Never override airplane mode or
  saved networks. Distinguish link/signal from usable route from verified Internet
  access. Log transitions without network identifiers.
- The worker in `app/src/account_io/worker.rs` rechecks a restored account on a
  routed connection and every 30 seconds while connected, subject to backoff.
  A 401 invalidates the in-memory session even if removing the file fails.
  A server error makes the account appear offline without deleting it. Host
  tests use controlled responses. Recheck reconnect and expiry on the reader.
- Firmware 4.38.23852 reverse engineering: `WirelessWorkflowManager::connectWirelessSilently`
  returns after starting the asynchronous wireless workflow; Nickel's `network_initialized`
  path enables networks and invokes a shell command starting `dhcpcd -d -z %0 &`, while
  `wpa_supplicant` is started with `-i <interface> ... -B`.
- **Relaunch lesson (reported on device, cause not yet confirmed with logs):** pausing
  Nickel before the wireless workflow reached a route could leave its wireless state
  inconsistent for a later launch (including a stuck NickelMenu `nickel_wifi` action).
  `app/src/kobo/wifi.rs` was restored to wait for a route before handoff; do not pause Nickel
  mid-connect without hardware validation of the subsequent launch.

## Logging and deployment

- Host build and fixture verification only (`app/src/kobo/device.rs`, `tools/kobo.py`):
  both `libra2` and `generic-linux` use ARMv7 Linux musl and accept only Libra 2 model 388
  on firmware 4.38.23852. `generic-linux` enables color code but has no validated color device.
  Staging strips symbols from the USB copies and retains host artifacts. Hardware
  launch, engine operation and handoff after stripping remain unverified.

- `tools/kobo/nickelmenu.conf` requests a “Starting Lichess Ink…” toast before
  silent reconnect. Both reconnect and the quiet launch of
  `/bin/sh /mnt/onboard/.adds/lichess-ink/launch.sh` use `chain_always` so either
  preceding action can fail. [Upstream NickelMenu](https://github.com/pgaskin/NickelMenu/blob/master/src/nickelmenu.cc#L704-L710)
  requests a 1.5 s toast. Verify visibility during reconnect and absence
  of stale feedback on return to Nickel on Libra 2 firmware 4.38.23852.
  [NickelMenu's documentation](https://github.com/pgaskin/NickelMenu/blob/master/res/doc)
  specifies that `cmd_spawn` starts in `/`; the launcher changes to its own directory.
  This script handoff still needs validation on the Libra 2.
- [NickelMenu's `nickel_wifi` action](https://github.com/pgaskin/NickelMenu/blob/master/src/action_cc.cc#L643-L662)
  calls `WirelessWorkflowManager::connectWirelessSilently` inside Nickel, not a shell
  command. [NickelDBus](https://shermp.github.io/NickelDBus/ndb-ndbdbus.html#wfmConnectWirelessSilently)
  documents a script-callable alternative (`qndb -m wfmConnectWirelessSilently`), but
  requires a separate mod. Upstream sources only; not tested on the Libra 2.
- `tools/kobo/launch.sh` discards raw stdout and stderr. Only the development binary
  writes `.adds/lichess-ink/launch.log` and rotates the prior session to `previous.log`.
  Rotation failure preserves existing bytes and appends within 64 KiB if at least
  512 bytes remain. Logging failure does not block launch.
- In `app/src/kobo/diagnostics.rs` the supervisor collects bounded, nonblocking
  messages and checkpoints before handoff and after return. Poweroff checkpoints
  inside its bounded helper. Saturation can drop events and losing the supervisor
  can lose data since the last checkpoint. Host fixtures cover rotation, size
  limits and launch failures. Check capture after handoff on Libra 2 4.38.23852.
- `mise run deploy-kobo` copies only the app, launcher, bundled engine binaries and
  NickelMenu entry; leaves logs, settings and other entries untouched.
  Host discovery checks `/Volumes` and direct or per-user mounts under `/media`
  and `/run/media`. With multiple readers, set `KOBO_MOUNT` or pass the mount
  path to `mise run deploy-kobo`. If macOS ejection fails after copying, eject
  manually before disconnecting.

## Local engine builds

- `tools/engines.py` builds static ARMv7 musl binaries for
  Clockwork (low-128-bit fallback patch) and Stockfish 19 SmallNet (embedded
  `nn-61e7af4bb97d.nnue`) into `target/engines/kobo`. `mise run build-kobo` stages them
  under `.adds/lichess-ink/engines/`; the Kobo binary resolves that directory relative to
  its executable.
- Lichess Cloud is always used first while the analysis engine is on. A single local
  engine setting (Stockfish 19 SmallNet by default, or Clockwork) is used whenever Cloud
  fails, is offline, or has no evaluation for the position. Without a Wi-Fi route the
  reader falls back immediately. A restored route allows a failed Cloud lookup to retry.
- The Libra 2 adapter (`app/src/kobo/device.rs`) selects one search thread.
  Unspecified models fall back to one. A valid saved setting of 1–4 takes precedence.
  Host tests cover these defaults and overrides. Hardware timings remain open.
  See [per-device defaults](architecture.md#analysis-engines).
- Host probes through `app/src/local.rs` exercised Clockwork and Stockfish with
  two lines and a 250 ms search. A one-second offline search with each engine
  through `Analysis` also verified cached reuse after switching back to Stockfish.
  Fake engines cover initialization, cancellation,
  lost output and replacement after exit. UCI and ready phases each allow 10 s,
  timed searches allow 2 s grace and stopping allows 1.2 s. Verify these bounds,
  launch, search latency, animation cadence, memory and thermal behavior on hardware.

## Settings and credentials

- Adapter contract (source and host fixtures, not verified on hardware): on first launch
  create `.adds/lichess-ink/settings.toml` on the USB volume. Edit `[display]`, `[engine]`,
  `[analysis]` and `[otb]` while the app is closed, eject and relaunch. Invalid fields default
  individually; malformed, oversized (>16 KiB) or unsafe files stay untouched.
  Only the private account store creates `/usr/local/lichess-ink` (0700) and its
  `session.json` (0600). Credentials never belong in USB preferences.
- [Kobo documents Dark Mode as a reading preference](https://help.kobo.com/hc/en-us/articles/360062231213-About-Dark-mode).
  No device-wide theme source is verified for Libra 2 on 4.38.23852. The adapter
  offers Light (default) and Dark. The `[display]` theme round trip is covered by
  host fixtures. Physical appearance and persistence still need a reader check.
- The first settings edit starts a dedicated writer in `app/src/kobo/settings.rs`.
  Only one snapshot can be outstanding. Ordinary Quit allows up to two seconds
  for the latest edit, independently of network work. Power, cover and supervisor
  loss take priority. Host fixtures cover these paths with temporary files.
  Interruptions, slow or failed storage can still leave edits unsaved.

## Still to determine (record answers here)

- Exact model/firmware combinations validated on hardware.
- Real panel refresh timings, waveform capabilities and cleaning behavior on Libra 2.
- Hardware touch orientation/mapping, ghosting, refresh latency, safe return to Nickel.
- Memory headroom and peak RSS under stress on hardware.
- Behavior of other target readers (capabilities, display/input adapters).

## Over-the-board saves

- Adapter source and host fixtures only, unverified on Libra 2 firmware 4.38.23852. The adapter loads `.adds/lichess-ink/over-the-board.json` during preflight. The bounded writer in `app/src/otb/store.rs` replaces it after moves, takebacks, flips, Exit Game and ten-second clock checkpoints. Invalid saves remain untouched. Ordinary Quit shares the settings grace period. Power and cover exits still take priority and may lose an outstanding write. Verify persistence, clock legibility and ghosting during sustained play on the reader.
