# Shared UI and E Ink rendering

Use the same geometry and interaction rules on the reader, in Native and in timed previews. See [verification](testing.md#ui-and-presentation) for the test matrix and [developer tools](developer-tools.md) for simulation settings.

## Layout and controls

- Design for black and white first. Preserve every cue without color. Treat 1264 as a design reference. Support typical portrait e-reader proportions with `ui::unit` scaling. Lay out each component within the actual space its parent assigns after status, navigation, padding and shadows.
- Size controls from available space and measured content. Wrap text and adapt spacing before sacrificing legibility or touch targets. Use one layout for painting, clipping, damage and hit testing. Recompute on geometry changes. Keep sizing independent of model and panel color.
- Defer narrow phone-like reader layouts until those devices enter scope. When needed, adapt arrangements to available space and content fit while keeping the same components and behavior.
- Check existing controls before adding one. When a pattern repeats, share its layout, drawing, hit testing and press feedback. The caller owns screen-specific actions. Keep shared controls synchronous, independent of hardware and developer tools, and allocation-free during pointer motion.

| Use | Component and feedback |
| --- | --- |
| Buttons | `ui::Button`. Use `ui::Button::borderless` with rounded `ui::highlight` feedback. Preserve the full touch target independently of the highlight. |
| Action menus | `ui::ActionMenu` with square-corner row inversion inside the border and divider. |
| Stacked dialog actions | `dialog::Dialog::button` provides rectangular row feedback and preserves the dividers and frame. |
| Modal chrome | `ui::DialogFrame` |
| Labeled sections, checkbox rows, selects and sliders | `ui::form` |
| Whole-number entry | `keyboard::Keyboard::number_pad().panel(screen)` owns the separate bottom panel, key layout and hit regions. Keep the dialog stationary. The field owns selection and validation. |
| Navbar page tabs and evaluation switch | Show only the selected tab or checked state. No press highlight. |

The account, Analysis and OTB action menus and the signed-out Preferences button open the same global dialog. Use `ui::form::Select` for dropdowns such as Theme and engine selection. Offer and default to System only when an adapter supplies a device-wide setting through `Navigation::set_system_dark`. Otherwise default to Light.

Capture a control once on contact with `Application::begin_press`. Feed motion and release positions through `ButtonPress::update` or `Application::update_press`. Leaving the target or losing contact cancels feedback immediately and suppresses activation until the next press, even on re-entry. Never transfer the press to a neighbor. Keep the original `InputToken` with delayed gestures and revalidate it in `Application::deliver`. Cancel a changed suggestion or overlay action. Preserve a press when only the score, depth or status readings change.

## Retained drawing

- Register reader SVGs in `app/build/artwork.rs`. Keep them to solid fills and undashed strokes on outlined paths and simple shapes. Build-time conversion and the pixel comparisons against resvg must pass. Keep SVG parsing out of reader binaries.
- Render on changes and sleep while idle. Reuse grayscale buffers and cached artwork. Prefer changing only affected regions on routine updates. A moved drag sprite should reuse the board and piece. On drop, update all affected squares, including special moves and disappearing highlights.
- Keep unrelated content intact during status, control and dialog updates. Repaint exposed content when an overlay closes. Explain cache keys, invalidation and non-obvious tradeoffs near the code.
- Analysis freezes one logical background when a dialog opens. All render workers use that snapshot, including workers that skipped the opening frame. Keep status and dialog controls live. Restore the current analysis on close.
- Keep the retained base image in its original shades. Dark mode and the global Preferences dialog use one additional grayscale buffer per active surface (about 2 MiB on Libra 2). Compose damage only, preserving the board, evaluation gauge and QR code. Clip board accents against every overlay before color or binary presentation.
- Compute presentation damage against the last displayed image. Account for skipped results and avoid unnecessary full-screen work. A full redraw, cache invalidation or full-size texture upload must never implicitly request a flashing waveform.

## Color

- Keep grayscale rendering and interaction independent of RGB. Omit the Cargo `color` feature from the default library. Enable it for color targets and through `preview` for live switching. Compile out color-only modules, assets and dependencies in monochrome builds.
- In color-capable builds, use `Panel::supports_color()` for feature visibility and `Panel::color_output()` for drawing. Check once per operation outside pixel loops. Unknown panels default to monochrome. Never infer color from resolution.
- Scope color presentation to damage and invalidate the preview on mode changes. Preserve monochrome markers. Show check behind the king with a red radial glow on color panels and a hollow grayscale halo on binary panels. Follow the [Chessground theme](https://github.com/lichess-org/chessground/blob/master/assets/chessground.brown.css) for color and geometry.

## Typography

- Use bundled **Noto Sans** for app text. **Noto Sans Mono** is allowed for URLs, codes and similar technical text. Developer-only controls may retain egui typography. Use pinned data or outlines and keep rendering shared. Never depend on host fonts or substitute typefaces.
- The navbar uses Lichess's Noto Sans Regular 400 outlines. The pairing URL uses a Mono subset. See [font sources and licenses](../assets/navigation/NOTICE.txt). Verify the subset covers any new text.
- Keep only required outlines for fixed labels. Add dynamic rendering only for dynamic content. Subset to necessary weights, styles and characters while preserving supported languages, shaping data and user-provided text.
- Use bounded grayscale glyph or text caches at target size. Include face, weight, size and content in keys as appropriate. Reuse unchanged artwork and replace only affected entries. Avoid thin strokes and never shrink text to save bytes. Measure [font costs](testing.md#performance-and-size) separately.

## Status line

- Support `Screen::new(width, height).with_status(readings)` and `Screen::new(width, height)` on every target. Hide the entire strip and separator when disabled or when no readings are valid. Zero is valid. Reserve the strip and separator for any valid reading and omit unavailable values, including absent radios.
- Anchor local time left. Group cellular signal, Wi-Fi and battery on the right in that order. Align visible top and bottom edges. Draw numeric charge inside the battery. Keep original battery and radio artwork consistent with the navbar's rounded outline style.
- Use the Noto Sans Regular 400 outlines in `app/assets/status/text.svg` for digits, colon and AM/PM, assembled by `app/build/status.rs` with advances from `app/src/status_line/glyphs.rs`. Follow the [pinned source and license](../assets/status/NOTICE.txt). Extract only needed outlines. Keep fixed digit advances, natural AM/PM spacing and battery digits at 82% of clock size. Scale uniformly and cache the strip at target resolution. No runtime font loading or extraction.
- Center app content within `Screen::content_bounds()` and use those bounds for layout, input and clipping. When strip visibility changes, cancel pending gestures and frames, invalidate layout caches and repaint the new geometry while preserving game progress. When visibility stays fixed, preserve geometry and pending input. A clock tick damages only the status area.
- Keep platform queries outside input and rendering. Only device adapters read real battery and radio data. See [simulated status controls](developer-tools.md#controls).

## Panel cleaning

**First-release requirement.** Verify safe physical completion and working routine cleaning on supported reader hardware before release. The [current Kobo path](device-notes.md#display-and-panel) confirms submission only. Do not acknowledge completion from submission or enable a potentially hanging wait. Follow the [hardware validation procedure](testing.md#hardware-validation).

### Accounting

- Shared synchronous `RefreshPolicy` owns bounded cleaning debt. The event loop owns eligibility. The adapter owns supported waveforms and completion. Do not add a runtime, worker or extra pixel scan solely for cleaning.
- Count only completed, actually changed presentations per board square. Track the status strip separately. Coalesce overlaps once per update. Input events, discarded worker results, unchanged repaints and elapsed time add no debt. Status-only changes must never trigger a board clean.
- Debt and explicit cleaning requests survive navigation, reset, cancellation and cache invalidation. Acknowledge cleaning only after successful completion. Keep deferred debt until a safe boundary, with no forced flash after a hard update count.

### Eligibility

- Establish a clean display on entry and resume. Keep an explicit manual full-refresh action. A threshold of zero disables routine cleaning only. See [preview defaults](developer-tools.md#timing-and-display-simulation) for the uncalibrated thresholds.
- Routine cleaning must be due and have an explicit safe opportunity. Eligible boundaries are a completed untimed move, puzzle completion or replacement, leaving play and game over. Display test may clean when due because no game is in progress. Inactivity and the opponent's turn are never sufficient.
- Bind each opportunity to the first render sequence for that move or puzzle. Older frames must neither trigger nor consume it. Consume it after its first eligible presentation. Preserve queued gestures and in-flight presentation. Revoke eligibility when a gesture or delayed input begins, on a newer selection, drag or promotion, and on session or mapping cancellation.
- Never clean automatically during selection, dragging, promotion or active timed play, including time scrambles. Clean before timed play starts and protect the entire live game by default. Keep authoritative clocks advancing independently of display updates.
- Recheck eligibility immediately before submission. Never assume a submitted hardware refresh can be interrupted. Regional clock cleaning requires hardware validation. Document measured tradeoffs between responsiveness and legibility before changing policy.
