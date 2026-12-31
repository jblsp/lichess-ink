mod remote;
use super::*;
use workers::{Frame, Workers};
mod input;
mod metrics;
mod native;
#[cfg(test)]
mod navigation_tests;
mod optics;
#[cfg(test)]
mod optics_tests;
mod panel;
mod preview;
use preview::{ResizeDrag, paint_grip, preview};
#[cfg(test)]
mod refresh_tests;
use lichess_ink::{ColorOutput, RefreshDamage, RefreshPolicy, Region, Surface, UiScene};
fn selection_color(surface: &Surface, output: ColorOutput) -> Option<Color32> {
    surface
        .selection_rgb(output)
        .map(|[r, g, b]| Color32::from_rgb(r, g, b))
}

// Match Chessground's brown theme over our grayscale squares. Keep this
// pass out of monochrome presentation and leave foreground artwork intact.
fn tint_board(
    output: ColorOutput,
    surface: &Surface,
    r: Region,
    image: &mut ColorImage,
    lut: &[u8; 256],
) {
    let selected = selection_color(surface, output);
    surface.restore_arrow_base_pixels(r, lut, |x, y, gray| {
        let p = &mut image[(x - r.x, y - r.y)];
        *p = if let Some(color) = selected
            && surface.selection().is_some_and(|area| area.contains(x, y))
            && surface.pixel_without_arrows(x, y) == lichess_ink::SELECTED_GRAY
        {
            color
        } else {
            Color32::from_gray(gray)
        };
    });
    surface.last_move_pixels(output, r, |x, y, [red, g, b]| {
        let p = &mut image[(x - r.x, y - r.y)];
        if p.r() == p.g() {
            *p = Color32::from_rgb(red, g, b);
        }
    });
    surface.check_pixels(output, r, |x, y, [red, g, b]| {
        let p = &mut image[(x - r.x, y - r.y)];
        if p.r() == p.g() || Some(*p) == selected || p.g() > p.r() {
            *p = Color32::from_rgb(red, g, b);
        }
    });
    let visible = surface.board_ink_visible();
    surface.marker_spans(r, |y, xs, bg, capture| {
        let [red, g, b] = output.move_marker(bg, capture);
        let tint = Color32::from_rgb(red, g, b);
        for x in xs {
            let p = &mut image.pixels[(y - r.y) * r.width() + x - r.x];
            if visible(x, y)
                && surface.pixel_without_arrows(x, y) == lichess_ink::MARKER_GRAY
                && p.r() == p.g()
            {
                *p = tint;
            }
        }
    });
    surface.online_pixels(output, r, |x, y, [red, g, b]| {
        let p = &mut image[(x - r.x, y - r.y)];
        if p.r() == p.g() && p.g() == p.b() {
            *p = Color32::from_rgb(red, g, b);
        }
    });
    surface.engine_accent_pixels(output, r, |x, y, [red, g, b]| {
        let p = &mut image[(x - r.x, y - r.y)];
        if p.r() == p.g() && p.g() == p.b() {
            *p = Color32::from_rgb(red, g, b);
        }
    });
    // Chessground draws arrows over pieces and square highlights, with the
    // brush color and brush opacity inside a 60%-opaque shapes layer.
    surface.arrow_color_pixels(r, |x, y, [red, g, b], alpha| {
        let p = &mut image[(x - r.x, y - r.y)];
        let mix = |channel: u8, target: u8| {
            (f32::from(channel) * (1.0 - alpha) + f32::from(target) * alpha)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        *p = Color32::from_rgb(mix(p.r(), red), mix(p.g(), g), mix(p.b(), b));
    });
}

// Test chart: grayscale above, color samples below, moving vertical bar.
pub fn ramp(screen: &Screen, phase: usize, pixels: &mut [u8]) {
    let w = screen.width;
    let (row, rest) = pixels.split_at_mut(w);
    for (x, p) in row.iter_mut().enumerate() {
        *p = ((x * 16 / w) * 17) as u8
    }
    if phase > 0 {
        let x = (phase - 1) % 60 * (w - w / 20) / 59;
        row[x..x + w / 20].fill(0);
    }
    for line in rest.chunks_exact_mut(w) {
        line.copy_from_slice(row)
    }
}

use ink_protocol::{EInk, Panel, Performance};
trait Output {
    fn color_output(self) -> Option<ColorOutput>;
}
impl Output for Panel {
    fn color_output(self) -> Option<ColorOutput> {
        (self.supports_color())
            .then(|| lichess_ink::Panel::Color.color_output())
            .flatten()
    }
}
pub(crate) trait Budget {
    fn costs(self) -> Option<cpu::Costs>;
}
impl Budget for Performance {
    fn costs(self) -> Option<cpu::Costs> {
        (self.clock_mhz != Self::UNLIMITED).then(|| cpu::BASELINE.at_clock_mhz(self.clock_mhz))
    }
}
#[cfg(test)]
use ink_protocol::Preset;
struct Refresh {
    frame: Frame,
    start: Instant,
    end: Instant,
    full: bool,
}
struct CleanBoundary {
    first: u64,
    game_start: bool,
}
#[derive(Default)]
pub struct Display {
    pub calibration: cpu::Calibration,
    input: input::Input,
    texture: Option<TextureHandle>,
    native: native::Native,
    viewport: Option<Rect>,
    manual: Option<Rect>,
    resize: Option<ResizeDrag>,
    size: [usize; 2],
    surface: Surface,
    regions: Vec<Region>,
    debug_regions: Vec<Region>,
    frame_start: Option<Instant>,
    metrics: metrics::Metrics,
    input_ms: f32,
    queue_ms: f32,
    process_ms: f32,
    panel_ms: f32,
    // Displayed simulated shade and the last quantized panel target.
    previous: Vec<u8>,
    targets: Vec<u8>,
    // Real presentation damage before debug/desktop expansion.
    damage_regions: Vec<Region>,
    optics_size: [usize; 2],
    optics_levels: u16,
    optics_ghost: u8,
    workers: Workers,
    active: Option<Refresh>,
    waiting: Option<Frame>,
    last: Option<Instant>,
    cleaning: RefreshPolicy,
    // First render sequence eligible for this one-shot cleaning opportunity.
    boundary: Option<CleanBoundary>,
    // Most recently requested UI scene. None covers non-menu frames and no request.
    requested_scene: Option<UiScene>,
    // One-shot settled UI opportunity: cutoff frame sequence and destination.
    ui_opportunity: Option<(u64, UiScene)>,
    // Invalidate presentation pixels without requesting a cleaning waveform.
    redraw: bool,
    performance: Performance,
    eink: EInk,
    highlight: bool,
    animate: bool,
    chart: bool,
    phase: usize,
    tick: Option<Instant>,
    render_ms: f32,
    cpu_ms: f32,
    tap_ms: Option<f32>,
    dirty_pct: f32,
    upload_bytes: usize,
    upload_count: usize,
}
impl Lab {
    pub(super) fn handle_escape(&mut self, ctx: &Context) {
        if self.display.resize.is_none()
            && !self.chart
            && !self.fixture_active()
            && !ctx.wants_keyboard_input()
            && ctx.input_mut(|i| i.focused && i.consume_key(Modifiers::NONE, Key::Escape))
            && let Some(action) = self.app.dismiss_overlay()
        {
            self.apply_menu_action(action);
            if action == NavigationAction::PageChanged {
                self.refresh_session();
            }
            self.invalidate_pending();
            self.display.suppress_history_contact(ctx);
            self.dirty = true;
        }
    }
}

impl Display {
    pub fn begin_frame(&mut self, ctx: &Context) {
        // Layout retries share the original input receipt timestamp.
        if ctx.output(|o| o.num_completed_passes) == 0 {
            self.frame_start = Some(Instant::now());
            // There may have been no preview to read the previous release.
            if self.input.suppress_until_release
                && ctx.input(|i| !i.focused || i.pointer.primary_pressed())
            {
                self.input.suppress_until_release = false;
            }
        }
    }
    pub fn preview_ready(&mut self, received: Instant) {
        self.tap_ms = Some(received.elapsed().as_secs_f32() * 1000.);
    }
    fn record_uploads(&mut self, area: usize, count: usize) {
        self.dirty_pct = 100. * area as f32 / (self.size[0] * self.size[1]).max(1) as f32;
        self.upload_bytes = area * std::mem::size_of::<Color32>();
        self.upload_count = count;
    }

    #[cfg(test)]
    pub fn preview_rect(&self) -> Rect {
        self.viewport.expect("preview has been laid out")
    }
    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.texture.is_some()
    }
    pub fn suppress_history_contact(&mut self, ctx: &Context) {
        // egui can still produce a click even before a drag has an origin.
        self.input.suppress_until_release =
            ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
    }
    pub fn cancel_input(&mut self) {
        self.input.invalidate();
    }
    pub fn session_boundary(&mut self) {
        self.invalidate_pending();
        if self.workers.failed {
            self.workers.reset();
        }
        self.untimed_boundary();
    }
    pub fn untimed_boundary(&mut self) {
        // Preserve queued gestures and in-flight presentation. Older frames
        // must neither use nor consume this post-move opportunity.
        self.boundary = Some(CleanBoundary {
            first: self.workers.next_frame_id(),
            game_start: false,
        });
    }
    pub fn game_started(&mut self) {
        // Clean even with routine cleaning disabled, but only while the
        // opening board is still safe to present (no newer gesture).
        self.boundary = Some(CleanBoundary {
            first: self.workers.next_frame_id(),
            game_start: true,
        });
    }
    pub fn resume(&mut self) {
        self.cleaning.request_clean();
    }
    #[cfg(test)]
    pub fn board_uploads(&self) -> (usize, usize) {
        (self.upload_count, self.upload_bytes)
    }
    pub fn record_input(&mut self, elapsed: Duration) {
        self.input_ms = elapsed.as_secs_f32() * 1000.;
        self.record_uploads(0, 0);
        self.cpu_ms = self.input_ms;
        self.render_ms = 0.;
        self.process_ms = 0.;
    }
    pub fn pause(&mut self) -> Paused {
        self.invalidate_pending();
        self.last = None;
        self.frame_start = None;
        self.metrics.reset();
        // Retain the last upload even if a settings change clears the live display.
        Paused(self.texture.clone(), self.manual)
    }
    pub fn invalidate_pending(&mut self) {
        self.boundary = None;
        self.ui_opportunity = None;
        self.requested_scene = None;
        self.cancel_input();
        self.workers.invalidate();
        if let Some(old) = self.waiting.take() {
            self.workers.recycle(old.surface)
        }
        if let Some(active) = self.active.take() {
            self.workers.recycle(active.frame.surface)
        }
    }
    // Optical state follows the displayed image, not cache lifetime. Keep
    // compatibility across navigation and invalidation; reset only on first
    // presentation, dimension or quantizer changes and Native switches.
    pub(super) fn reset_optics(&mut self) {
        self.previous.clear();
        self.targets.clear();
        self.optics_size = [0, 0];
        self.optics_levels = 0;
        self.optics_ghost = 0;
    }
    pub fn clear(&mut self) {
        self.cancel_input();
        self.workers.reset();
        // Cache invalidation is not panel cleaning. Retain the last displayed
        // surface, residue and debt so unchanged redraws remain unchanged.
        // queue() resets simulated residue when framebuffer dimensions change.
        self.debug_regions.clear();
        self.input_ms = 0.;
        self.queue_ms = 0.;
        self.process_ms = 0.;
        self.panel_ms = 0.;
        self.texture = None;
        self.viewport = None;
        self.native = Default::default();
        self.active = None;
        self.waiting = None;
        self.last = None;
        self.boundary = None;
        self.ui_opportunity = None;
        self.requested_scene = None;
        self.redraw = false;
        self.phase = 0;
        self.tick = None;
        self.frame_start = None;
        self.metrics.reset();
        self.tap_ms = None;
        self.render_ms = 0.;
        self.cpu_ms = 0.;
        self.record_uploads(0, 0);
    }
    pub fn animation(&mut self, ctx: &Context, chart: bool) -> bool {
        self.chart = chart;
        if !chart || !self.animate {
            self.phase = 0;
            self.tick = None;
            return false;
        }
        let now = Instant::now();
        let ready = self.tick.is_none_or(|t| now >= t);
        if ready {
            self.phase = self.phase % 60 + 1;
            self.tick = Some(now + Duration::from_millis(16))
        }
        ctx.request_repaint_after(self.tick.unwrap().saturating_duration_since(now));
        ready
    }
    pub fn queue(&mut self, ctx: &Context, request: workers::Request) {
        let size = [request.screen.width, request.screen.height];
        if self.size != size {
            self.reset_optics();
        }
        self.size = size;
        let scene = match &request.content {
            workers::Content::Menu(menu)
            | workers::Content::Game(_, menu)
            | workers::Content::Analysis(_, menu) => Some(menu.ui_scene()),
            workers::Content::Board(_) | workers::Content::Chart => None,
        };
        let previous_scene = self.requested_scene;
        if previous_scene != scene {
            self.ui_opportunity = match (previous_scene, scene) {
                (Some(previous), Some(next)) if previous.safe_transition_to(next) => {
                    Some((self.workers.next_frame_id(), next))
                }
                _ => None,
            };
            self.requested_scene = scene;
        }
        self.workers.costs = self.performance.costs();
        self.workers.overshoot = self.calibration.overshoot();
        self.workers.submit(
            workers::Request {
                phase: self.phase,
                ..request
            },
            ctx,
        );
    }
    fn schedule(&mut self, now: Instant) {
        if self.active.is_some() {
            return;
        }
        let Some(frame) = self.waiting.take() else {
            return;
        };
        let s = self.eink;
        // This is the simulated panel submission boundary. Required entry,
        // resume and manual cleaning bypass routine maintenance deferral.
        let eligible = self.boundary.as_ref().filter(|b| frame.id >= b.first);
        let ui_eligible = self.ui_opportunity.is_some_and(|(first, scene)| {
            frame.id >= first
                && frame.surface.ui_scene() == Some(scene)
                && self
                    .surface
                    .ui_scene()
                    .is_some_and(|previous| previous.safe_transition_to(scene))
        });
        let full = eligible.is_some_and(|b| b.game_start)
            || self
                .cleaning
                .should_clean(s.interval, eligible.is_some() || self.chart)
            || (self.cleaning.ui_due(s.interval) && ui_eligible);
        let delay = Duration::from_millis(if full { s.full } else { s.partial });
        let mut end = now + delay;
        if self.performance.fps > 0
            && let Some(last) = self.last
        {
            end = end.max(last + Duration::from_secs_f64(1. / self.performance.fps as f64))
        }
        self.active = Some(Refresh {
            frame,
            start: end - delay,
            end,
            full,
        });
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
    ) -> Option<(Instant, Gesture, Option<lichess_ink::InputToken>)> {
        self.workers.count = self.performance.workers;
        if let Some(frame) = self.workers.poll()
            && let Some(old) = self.waiting.replace(frame)
        {
            self.workers.recycle(old.surface)
        }
        if self.workers.failed {
            ui.centered_and_justified(|ui| ui.label("Rendering failed twice. Restart to retry."));
            return None;
        }
        // Read raw pointer state as well as delayed gestures before deciding to
        // clean. A pause in input is never itself a safe cleaning opportunity.
        let board_pointer = self.viewport.is_some_and(|rect| {
            ui.input(|i| {
                let pointer = &i.pointer;
                let inside = pointer.interact_pos().is_some_and(|pos| rect.contains(pos))
                    || pointer.press_origin().is_some_and(|pos| rect.contains(pos));
                inside && (pointer.any_down() || pointer.any_pressed() || pointer.any_released())
            })
        });
        if board_pointer || self.input.pending() {
            self.boundary = None;
            self.ui_opportunity = None;
        }
        let now = Instant::now();
        self.schedule(now);
        if self.active.as_ref().is_some_and(|a| now >= a.end) {
            let ready = self.active.take().unwrap();
            self.present(ui.ctx(), ready);
            if board_pointer || self.input.pending() {
                self.boundary = None;
                self.ui_opportunity = None;
            }
            self.schedule(Instant::now());
        }
        let mut flashing = false;
        if let Some(a) = &self.active {
            let mut wake = a.end;
            if self.eink.flash && a.full {
                let until = a.start + (a.end - a.start) / 3;
                if now < a.start {
                    wake = a.start
                } else if now < until {
                    flashing = true;
                    wake = until
                }
            }
            ui.ctx()
                .request_repaint_after(wake.saturating_duration_since(now));
        }
        let Some(texture) = self.texture.as_ref() else {
            ui.centered_and_justified(|ui| ui.label("Rendering preview…"));
            return None;
        };
        let response = preview(ui, texture, Sense::click_and_drag(), self.manual);
        let rect = response.rect;
        self.viewport = Some(rect);
        if flashing {
            ui.painter().rect_filled(rect, 0., Color32::BLACK);
        }
        paint_grip(ui, rect);
        if self.chart {
            return None;
        }
        self.input.cpu_busy =
            self.performance.clock_mhz != Performance::UNLIMITED && self.workers.saturated();
        let gesture = self.input.read(ui);
        if gesture.is_some() {
            self.boundary = None;
            self.ui_opportunity = None;
        }
        gesture
    }
    pub fn export(&self, jobs: &mut Background, ctx: &Context) -> Result<(), String> {
        let Some(texture) = &self.texture else {
            return Err("Wait for preview".into());
        };
        // Only an explicit export copies the framebuffer. The renderer can
        // immediately reuse or resize its live surface after this point.
        let pixels = self.surface.pixels().to_vec();
        let size = texture.size();
        jobs.start(ctx.clone(), move || {
            write_png(size, &pixels).map_err(|e| format!("Export failed: {e}"))
        })
    }
}

fn write_png(
    [w, h]: [usize; 2],
    pixels: &[u8],
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let path = workspace_root().join(format!("target/preview-{stamp}.png"));
    let file = std::fs::File::create_new(&path)?;
    let mut png = png::Encoder::new(file, w as u32, h as u32);
    png.set_color(png::ColorType::Grayscale);
    let result = png.write_header().and_then(|mut writer| {
        writer.write_image_data(pixels)?;
        writer.finish()
    });
    if let Err(error) = result {
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}

pub struct Paused(Option<TextureHandle>, Option<Rect>);

impl Paused {
    pub fn show(&self, ui: &mut Ui) {
        if let Some(texture) = &self.0 {
            preview(ui, texture, Sense::hover(), self.1);
        } else {
            ui.centered_and_justified(|ui| ui.label("Paused"));
        }
    }
}

fn gray_lut(levels: u16) -> [u8; 256] {
    let steps = levels as usize - 1;
    std::array::from_fn(|i| (((i * steps + 127) / 255) * 255 / steps) as u8)
}
// Keep grayscale detail at full resolution. Sample color at half linear
// resolution with 4 bits per channel and a muted, illustrative palette.
fn chart_color(x: usize, width: usize, gray: u8) -> Color32 {
    let hue = (x / 2) * 6 / (width / 2);
    let high = gray / 17 * 17;
    let low = high / 34 * 17;
    let [r, g, b] = match hue {
        0 => [high, low, low],
        1 => [high, high, low],
        2 => [low, high, low],
        3 => [low, high, high],
        4 => [low, low, high],
        _ => [high, low, high],
    };
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn frame(value: u8) -> Frame {
        let mut surface = Surface::default();
        surface.chart(Screen::new(2, 4)).fill(value);
        Frame {
            surface,
            input: Duration::ZERO,
            queued: Duration::ZERO,
            measured: Duration::ZERO,
            simulated: Duration::ZERO,
            tap: None,
            id: 0,
        }
    }
    #[test]
    fn history_step_discards_delayed_input_and_stale_frames_without_cleaning() {
        let mut lab = Lab {
            fixture: true,
            ..Default::default()
        };
        let screen = lab.screen();
        let from = screen.tile(4, 6).center();
        let at = screen.tile(4, 4).center();
        lab.board.gesture(&screen, Gesture::Drop { from, at });
        let now = Instant::now();
        lab.tap = Some((now, Duration::ZERO));
        lab.display
            .input
            .push(Gesture::Drop { from, at }, now, Duration::from_secs(1));
        let mut damage = RefreshDamage::default();
        damage.include(screen, screen.tile(4, 6));
        lab.display
            .cleaning
            .presented(RefreshDamage::default(), true);
        lab.display.cleaning.presented(damage, false);
        lab.display.waiting = Some(frame(1));
        lab.display.schedule(now);
        lab.display.waiting = Some(frame(2));
        lab.dirty = false;

        assert!(!lab.step_history(1));
        assert!(lab.tap.is_some() && lab.display.input.pending());
        assert!(lab.display.active.is_some() && lab.display.waiting.is_some());
        assert!(!lab.dirty);
        assert!(lab.step_history(-1));
        assert!(lab.tap.is_none() && !lab.display.input.pending());
        assert!(lab.display.active.is_none() && lab.display.waiting.is_none());
        assert!(lab.dirty && lab.display.cleaning.due(1));
        assert!(lab.display.boundary.is_none());

        // The unplayed solution isn't history. Forward must not cancel input.
        lab.puzzle_fixture();
        lab.display
            .input
            .push(Gesture::Tap(from), now, Duration::ZERO);
        assert!(!lab.step_history(1));
        assert!(lab.display.input.pending());
    }

    fn history_frame(lab: &mut Lab, ctx: &Context, events: Vec<Event>) {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 1000.))),
                events,
                ..Default::default()
            },
            |ctx| {
                lab.display.begin_frame(ctx);
                lab.handle_arrow_keys(ctx);
                lab.draw(ctx);
            },
        );
    }

    fn preview_point(lab: &Lab, (x, y): Point) -> Pos2 {
        let rect = lab.display.preview_rect();
        let s = lab.screen();
        rect.min + rect.size() * vec2(x as f32 / s.width as f32, y as f32 / s.height as f32)
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn back() -> Event {
        Event::Key {
            key: Key::ArrowLeft,
            physical_key: Some(Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn history_step_cancels_drag_and_accepts_the_next_contact() {
        let mut lab = Lab {
            fixture: true,
            ..Default::default()
        };
        let ctx = Context::default();
        let screen = lab.screen();
        for (a, b) in [(6, 4), (1, 3)] {
            lab.board.gesture(
                &screen,
                Gesture::Drop {
                    from: screen.tile(4, a).center(),
                    at: screen.tile(4, b).center(),
                },
            );
        }
        history_frame(&mut lab, &ctx, vec![]);
        let from = preview_point(&lab, screen.tile(6, 7).center());
        let at = preview_point(&lab, screen.tile(5, 5).center());
        for interrupted in [true, false] {
            history_frame(
                &mut lab,
                &ctx,
                vec![Event::PointerMoved(from), button(from, true)],
            );
            history_frame(&mut lab, &ctx, vec![Event::PointerMoved(at)]);
            assert!(lab.board.drag_sprite().is_some());
            if interrupted {
                history_frame(&mut lab, &ctx, vec![back()]);
                assert!(lab.board.drag_sprite().is_none());
                history_frame(&mut lab, &ctx, vec![back()]);
            }
            history_frame(&mut lab, &ctx, vec![button(at, false)]);
            assert_eq!(
                lab.board.progress(),
                if interrupted { (0, 2) } else { (1, 1) }
            );
        }
    }

    #[cfg(feature = "development")]
    #[test]
    fn history_step_suppresses_held_analysis_controls_and_same_frame_release() {
        use lichess_ink::Page;
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        let ctx = Context::default();
        let screen = lab.screen();
        let layout = screen.for_analysis();
        for (a, b) in [(6, 4), (1, 3)] {
            lab.app.analysis.gesture(
                &screen,
                Gesture::Drop {
                    from: layout.tile(4, a).center(),
                    at: layout.tile(4, b).center(),
                },
            );
        }
        history_frame(&mut lab, &ctx, vec![]);
        let target = (screen.width * 9 / 12, screen.height - screen.width / 24);
        let last = preview_point(&lab, target);
        let press = || vec![Event::PointerMoved(last), button(last, true)];
        history_frame(&mut lab, &ctx, press());
        lab.display
            .input
            .push(Gesture::Tap(target), Instant::now(), Duration::from_secs(1));
        history_frame(&mut lab, &ctx, vec![back()]);
        assert!(!lab.display.input.pending());
        assert!(
            !lab.app.analysis.release(),
            "held control was pressed again"
        );
        history_frame(&mut lab, &ctx, vec![button(last, false)]);
        assert_eq!(lab.app.analysis.board().progress(), (1, 2));

        history_frame(&mut lab, &ctx, press());
        history_frame(&mut lab, &ctx, vec![back(), button(last, false)]);
        assert_eq!(lab.app.analysis.board().progress(), (0, 2));

        // Back at the limit must not swallow an independent click.
        history_frame(&mut lab, &ctx, press());
        history_frame(&mut lab, &ctx, vec![back(), button(last, false)]);
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));

        // Chart releases never reach Input::read. On re-entry the first
        // independent click must work without an intervening idle frame.
        history_frame(&mut lab, &ctx, press());
        history_frame(&mut lab, &ctx, vec![back()]);
        lab.set_chart(true);
        history_frame(&mut lab, &ctx, vec![button(last, false)]);
        lab.set_chart(false);
        assert_eq!(lab.app.analysis.board().progress(), (1, 2));
        history_frame(&mut lab, &ctx, press());
        history_frame(&mut lab, &ctx, vec![button(last, false)]);
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
    }

    #[test]
    fn performance_uses_one_scale_independent_of_preset() {
        let screen = Screen::new(1264, 1680);
        for preset in [Preset::Native, Preset::Libra2, Preset::Colour] {
            let mut perf = preset.performance();
            for clock_mhz in [100, 500, 1000, 1250, 2000] {
                perf.clock_mhz = clock_mhz;
                assert_eq!(
                    perf.costs().unwrap().target(cpu::Work::Cold, screen),
                    Duration::from_micros(64_000_000 / u64::from(clock_mhz))
                );
            }
            perf.clock_mhz = Performance::UNLIMITED;
            assert!(perf.costs().is_none());
        }
    }

    #[test]
    fn preset_limits() {
        for (preset, clock_mhz, workers, color, levels) in [
            (Preset::Native, Performance::UNLIMITED, 1, true, 256),
            (Preset::Libra2, 1000, 1, false, 16),
            (Preset::Colour, 2000, 2, true, 16),
        ] {
            let perf = preset.performance();
            let panel = preset.eink();
            assert_eq!((perf.clock_mhz, perf.workers), (clock_mhz, workers));
            assert_eq!(
                (panel.panel.supports_color(), panel.levels),
                (color, levels)
            );
        }
        assert!(Display::default().fast_path());
        let lut = gray_lut(16);
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        assert!(lut.iter().all(|v| v % 17 == 0));
        assert_eq!(chart_color(100, 1264, 255), chart_color(101, 1264, 255));
        assert_ne!(chart_color(100, 1264, 255), Color32::WHITE);
    }
    #[test]
    fn serial_panel_and_fps_cap() {
        let t = Instant::now();
        let mut d = Display {
            performance: Performance {
                fps: 2,
                ..Default::default()
            },
            eink: EInk {
                partial: 100,
                full: 900,
                interval: 1,
                ..Default::default()
            },
            last: Some(t),
            waiting: Some(frame(1)),
            ..Default::default()
        };
        d.cleaning.presented(RefreshDamage::default(), true);
        d.schedule(t);
        let deadline = t + Duration::from_millis(500);
        assert_eq!(d.active.as_ref().unwrap().end, deadline);
        d.waiting = Some(frame(2));
        d.schedule(t);
        assert_eq!(d.active.take().unwrap().frame.surface.pixels()[4], 1);
        let mut damage = RefreshDamage::default();
        let screen = Screen::new(320, 400);
        damage.include(screen, screen.tile(0, 0));
        d.cleaning.presented(damage, false);
        d.boundary = Some(CleanBoundary {
            first: 0,
            game_start: false,
        });
        d.last = Some(deadline);
        d.schedule(deadline);
        let next = d.active.unwrap();
        assert!(next.full);
        assert_eq!(next.end - deadline, Duration::from_millis(900));
        assert_eq!(next.frame.surface.pixels()[4], 2);
    }
    #[test]
    fn full_refresh_removes_residue() {
        let ctx = Context::default();
        let mut d = Display {
            size: [2, 4],
            eink: EInk {
                ghost: 20,
                levels: 16,
                panel: Panel::Monochrome,
                ..Default::default()
            },
            ..Default::default()
        };
        // Independently calculated from the transition recurrence:
        // white -> black: +0.20 * 255 = +51;
        // black -> white: 0.5 * 51 + 0.20 * (-255) = -25.5 -> -26 (229);
        // white -> black: 0.5 * -26 + 0.20 * 255 = +38.
        // Repeating the same target is held without recovery.
        for (value, full, expected) in [
            (255, true, 255),
            (0, false, 51),
            (0, false, 51),
            (255, false, 229),
            (0, false, 38),
            (0, true, 0),
        ] {
            let now = Instant::now();
            d.present(
                &ctx,
                Refresh {
                    frame: frame(value),
                    full,
                    start: now,
                    end: now,
                },
            );
            assert_eq!(d.previous[4..], [expected; 4]);
        }
    }

    #[test]
    fn online_tint_keeps_damage_highlight() {
        let screen = Screen::new(1264, 1680);
        let mut nav = lichess_ink::Navigation::default();
        nav.signed_in("LichessInkTester".into());
        nav.set_online(true);
        let mut surface = Surface::default();
        surface.menu(nav, screen, |_| {});
        let output = Panel::Color.color_output().unwrap();
        let mut white = ColorImage::filled([screen.width, screen.height], Color32::WHITE);
        tint_board(
            output,
            &surface,
            screen.bounds(),
            &mut white,
            &gray_lut(256),
        );
        let green = Color32::from_rgb(52, 168, 83);
        assert!(white.pixels.contains(&green));
        let highlight = Color32::from_rgb(230, 100, 40);
        let mut marked = ColorImage::filled([screen.width, screen.height], highlight);
        tint_board(
            output,
            &surface,
            screen.bounds(),
            &mut marked,
            &gray_lut(256),
        );
        assert!(marked.pixels.iter().all(|&pixel| pixel == highlight));
    }
}

#[test]
fn selection_preview() {
    for (color, levels) in [(true, 256), (false, 16), (false, 2)] {
        let ctx = Context::default();
        let mut panel = Display {
            size: [320, 400],
            eink: EInk {
                panel: if color {
                    Panel::Color
                } else {
                    Panel::Monochrome
                },
                levels,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = Screen::new(320, 400);
        let mut board = Board::from_fen("7k/8/8/8/8/1p6/P7/7K w - - 0 1").unwrap();
        let top = screen.tile(0, 0).y;
        board.tap(&screen, 20, top + 260);
        let mut frame = tests::frame(0);
        frame.surface.draw(&board.view(), screen, true, |_| {});
        let mut next = Some(frame);
        let output = ctx.run(Default::default(), |ctx| {
            if let Some(frame) = next.take() {
                let now = Instant::now();
                panel.present(
                    ctx,
                    Refresh {
                        frame,
                        full: true,
                        start: now,
                        end: now,
                    },
                );
            }
        });
        let id = panel.texture.unwrap().id();
        let (_, delta) = output
            .textures_delta
            .set
            .iter()
            .find(|(key, _)| *key == id)
            .unwrap();
        let ImageData::Color(image) = &delta.image;
        let dot = image[(20, top + 220)];
        let corner = image[(40, top + 200)];
        if color {
            assert_eq!(dot, Color32::from_rgb(95, 128, 100));
            assert_eq!(corner, Color32::from_rgb(185, 204, 179));
        } else {
            let expected = Color32::from_gray(if levels == 2 { 0 } else { 51 });
            assert_eq!(dot, expected);
            assert_eq!(corner, expected);
        }
        assert_eq!(image[(60, top + 200)], Color32::WHITE);
        let bg = image[(0, top + 240)];
        if color {
            assert_eq!(bg, Color32::from_rgb(138, 170, 143))
        } else if levels == 16 {
            assert_eq!(bg, Color32::from_gray(102))
        } else {
            assert_ne!(bg, image[(1, top + 240)])
        }
        assert_eq!(image[(20, top + 260)], Color32::WHITE);
    }
}

#[cfg(all(test, feature = "color", feature = "development"))]
mod arrow_color_tests {
    use super::*;
    use lichess_ink::cloud::{CloudEval, CloudResult, EngineSource, LocalSync, LocalUpdate};
    use lichess_ink::{Analysis, Navigation, Page, Surface};
    use shakmaty::Square;
    use std::sync::Arc;

    #[test]
    fn enabled_switch_uses_lichess_green_and_deeper_glyph_uses_blue() {
        let s = Screen::new(1264, 1680);
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let fen = a.board().fen();
        assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
        assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
        let config = a.settings().local_config();
        assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
        let eval =
            Arc::new(CloudEval::from_parts(&fen, 18, 20, Some(35), None, "e2e4 e7e5").unwrap());
        assert!(a.apply_local(LocalUpdate::Info {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            eval,
        }));
        a.apply_local(LocalUpdate::Finished {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
        });
        let mut surface = Surface::default();
        surface.analysis(nav, &a.view(), s, true, |_| {});
        let output = Panel::Color.color_output().unwrap();
        let mut image = ColorImage::from_gray([s.width, s.height], surface.pixels());
        tint_board(output, &surface, s.bounds(), &mut image, &gray_lut(256));
        assert!(
            image.pixels.contains(&Color32::from_rgb(98, 153, 36)),
            "the enabled engine switch must use Lichess green"
        );
        assert!(
            image.pixels.contains(&Color32::from_rgb(54, 146, 231)),
            "the go-deeper glyph must keep the blue accent"
        );
    }

    #[test]
    fn best_move_arrow_uses_lichess_brush_color_in_color_output() {
        let s = Screen::new(1264, 1680);
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let fen = a.board().fen();
        assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
        let eval = CloudEval::from_parts(&fen, 20, 1, Some(30), None, "e2e4 e7e5").unwrap();
        assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
        let mut surface = Surface::default();
        surface.analysis(nav, &a.view(), s, true, |_| {});
        let output = Panel::Color.color_output().unwrap();
        let (x, y) = surface.screen().square(Square::E3).center();
        let raw_base = surface.pixel_without_arrows(x, y);
        assert_ne!(
            surface.pixels()[y * s.width + x],
            raw_base,
            "the grayscale surface still carries the arrow"
        );
        for levels in [256u16, 16] {
            let mut image = ColorImage::from_gray([s.width, s.height], surface.pixels());
            let lut = gray_lut(levels);
            tint_board(output, &surface, s.bounds(), &mut image, &lut);
            let base = lut[raw_base as usize];
            // Pale blue #003088 at chessground brush opacity 0.4 inside the
            // 0.6-opacity shapes layer, blended over the restored square gray.
            let expected = [0u8, 48, 136].map(|channel| {
                (f32::from(base) * (1.0 - 0.24) + f32::from(channel) * 0.24).round() as u8
            });
            assert_eq!(
                image[(x, y)],
                Color32::from_rgb(expected[0], expected[1], expected[2]),
                "levels {levels}"
            );
        }
    }
}
