use eframe::egui::{self, *};
use ink_protocol::{DEVICES, Device, Frame, Input, Panel, Performance, Preset, Request, Settings};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    process::Command,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
mod controls;
mod icons;
mod metrics;
mod session;
const APP_NAME: &str = "Lichess Ink Developer Tools";
const EXPORT_CLOSE_GRACE: Duration = Duration::from_secs(2);
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}
struct Build {
    generation: u64,
    result: Receiver<Result<(), String>>,
}

#[derive(Default)]
struct Tools {
    ui: controls::SettingsUi,
    samples: Option<ink_protocol::Samples>,
    app: Option<session::Session>,
    stopping: Option<session::Exit>,
    build: Option<Build>,
    generation: u64,
    restart: bool,
    closing: Option<Instant>,
    reason: String,
    log: VecDeque<String>,
    textures: HashMap<u64, TextureHandle>,
    frame: Frame,
    sent: Option<(Settings, [f32; 2], bool)>,
    revision: u64,
    contact: bool,
    // The first revision that can acknowledge this PNG request.
    export: Option<u64>,
}
impl Tools {
    fn event(&mut self, msg: impl Into<String>) {
        self.log.push_front(msg.into());
        self.log.truncate(100);
    }
    fn stop(&mut self, reason: impl Into<String>) {
        self.generation += 1;
        self.restart = false;
        if self.export.take().is_some() {
            self.event("PNG export was not confirmed before the preview stopped");
        }
        self.reason = reason.into();
        self.event(self.reason.clone());
        if let Some(app) = self.app.take() {
            self.stopping = Some(app.stop());
        }
        self.frame = Frame {
            stats: std::mem::take(&mut self.frame.stats),
            intervals: std::mem::take(&mut self.frame.intervals),
            ..Default::default()
        };
        self.textures.clear();
        self.sent = None;
        self.contact = false;
        self.ui.events.clear();
        self.ui.settings.paused = false;
    }
    fn run(&mut self, ctx: &Context) {
        if self.export.is_some() || self.build.is_some() || self.closing.is_some() {
            return;
        }
        if self.app.is_some() {
            self.stop("Restarting Lichess Ink");
        }
        self.restart = self.stopping.is_some();
        if !self.restart {
            match session::launch(ctx.clone()) {
                Ok(app) => {
                    self.frame = Frame::default();
                    self.app = Some(app);
                    self.event("Started Lichess Ink");
                }
                Err(e) => self.stop(format!("Could not launch Lichess Ink. {e}")),
            }
        }
    }
    fn rebuild(&mut self, ctx: Context) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.build = Some(Build {
            generation: self.generation,
            result: rx,
        });
        self.event("Building Lichess Ink…");
        std::thread::spawn(move || {
            let result = Command::new("mise")
                .args(["run", "rebuild"])
                .current_dir(root())
                .status()
                .map_err(|e| e.to_string())
                .and_then(|s| {
                    if s.success() {
                        Ok(())
                    } else {
                        Err(format!("Build failed ({s}). See terminal for details."))
                    }
                });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context) {
        // Process Quit and export completion before any competing rebuild.
        self.poll_frames(ctx);
        if let Some(rx) = &self.stopping {
            let exit = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(std::io::Error::other("preview supervisor disconnected")),
                Ok(exit) => exit,
            };
            self.stopping = None;
            match exit {
                Ok(status) if !status.success() => {
                    self.event(format!("Preview exited with {status}"))
                }
                Ok(_) => {}
                Err(error) => self.stop(format!("Could not reap Lichess Ink. {error}")),
            }
            if self.restart {
                self.run(ctx);
            }
        }
        if self.export.is_some() || self.closing.is_some() {
            return;
        }
        let Some(build) = &self.build else { return };
        let result = match build.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Build interrupted".into()),
            Ok(result) => result,
        };
        let current = build.generation == self.generation;
        self.build = None;
        match result {
            Ok(()) if current => self.run(ctx),
            Ok(()) => self.event("Build completed after the preview stopped"),
            Err(message) => {
                if current && self.app.is_none() {
                    self.reason = message.clone();
                }
                self.event(message);
            }
        }
    }
    fn poll_frames(&mut self, ctx: &Context) {
        for _ in 0..3 {
            let Some(app) = &self.app else { break };
            let (mut frame, images) = match app.frames.try_recv() {
                Ok(Ok(f)) => f,
                Err(mpsc::TryRecvError::Empty) => break,
                Ok(Err(e)) => {
                    self.stop(format!("Lichess Ink disconnected. {e}"));
                    break;
                }
                Err(_) => {
                    self.stop("Lichess Ink exited unexpectedly");
                    break;
                }
            };
            for line in frame.log.drain(..) {
                self.event(line);
            }
            if frame.exporting {
                self.export.get_or_insert(frame.revision);
            } else if self
                .export
                .is_some_and(|revision| frame.revision >= revision)
            {
                self.export = None;
            }
            if frame.quit && !frame.exporting {
                self.stop("Lichess Ink stopped");
                break;
            }
            // The texture stream is incremental within a session. Even older
            // settings revisions can supply the base for a current patch.
            for (p, image) in frame.patches.drain(..).zip(images) {
                if let Some(pos) = p.pos {
                    let Some(t) = self.textures.get_mut(&p.id).filter(|t| {
                        let [w, h] = t.size();
                        pos[0] <= w
                            && pos[1] <= h
                            && image.size[0] <= w - pos[0]
                            && image.size[1] <= h - pos[1]
                    }) else {
                        self.stop("Invalid preview patch. Run the app again.");
                        break;
                    };
                    t.set_partial(pos, image, TextureOptions::LINEAR);
                } else {
                    self.textures.insert(
                        p.id,
                        ctx.load_texture("preview", image, TextureOptions::LINEAR),
                    );
                }
            }
            if self.app.is_none() {
                break;
            }
            for id in &frame.free {
                self.textures.remove(id);
            }
            if let Some(samples) = frame.samples {
                self.samples = Some(samples);
            }
            if frame.revision != self.revision {
                continue;
            }
            if let Some((device, custom)) = frame.resolution {
                self.ui.settings.device = device;
                self.ui.settings.custom = custom;
                if let Some((s, _, _)) = &mut self.sent {
                    s.device = device;
                    s.custom = custom;
                }
            }
            if let Some(text) = frame.calibration.take() {
                self.ui.calibration = text;
            }
            self.frame = frame;
        }
    }
    fn busy(&self) -> bool {
        self.build.is_some()
            || self.stopping.is_some()
            || self.export.is_some()
            || self.closing.is_some()
    }
    fn can_export(&self) -> bool {
        self.app.is_some() && !self.frame.images.is_empty() && !self.busy()
    }
    fn closing_window(&mut self, ctx: &Context) -> bool {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if requested {
            self.restart = false;
            self.closing
                .get_or_insert_with(|| Instant::now() + EXPORT_CLOSE_GRACE);
        }
        self.poll(ctx);
        let Some(deadline) = self.closing else {
            return false;
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if self.export.is_some() && !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
        } else if self.app.is_some() {
            self.stop("Closing Lichess Ink");
        }
        if self.app.is_some() || self.stopping.is_some() {
            if requested {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        } else if !requested {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        true
    }
    fn toolbar(&mut self, ui: &mut Ui) {
        let running = self.app.is_some();
        let busy = self.busy();
        let pause = if self.ui.settings.paused {
            "Play"
        } else {
            "Pause"
        };
        let build = if self.build.is_some() {
            "Rebuilding…"
        } else {
            "Rebuild"
        };
        let labels: &[&str] = if running {
            &[pause, "Restart", "Stop", build]
        } else {
            &["Run", build]
        };
        let width = labels
            .iter()
            .map(|l| {
                WidgetText::from(*l)
                    .into_galley(
                        ui,
                        Some(TextWrapMode::Extend),
                        f32::INFINITY,
                        TextStyle::Button,
                    )
                    .size()
                    .x
                    + 2. * ui.spacing().button_padding.x
            })
            .sum::<f32>()
            + (labels.len() - 1) as f32 * ui.spacing().item_spacing.x;
        ui.add_space(((ui.available_width() - width) * 0.5).max(0.));
        if running {
            if ui.button(pause).clicked() {
                self.ui.settings.paused ^= true;
            }
            if ui.add_enabled(!busy, Button::new("Restart")).clicked() {
                self.run(ui.ctx());
            }
            if ui
                .add_enabled(self.export.is_none(), Button::new("Stop"))
                .clicked()
            {
                self.stop("Lichess Ink stopped");
            }
        } else if ui.add_enabled(!busy, Button::new("Run")).clicked() {
            self.run(ui.ctx());
        }
        if ui
            .add_enabled(!busy, Button::new(build))
            .on_hover_text("Build and run Lichess Ink")
            .clicked()
        {
            self.rebuild(ui.ctx().clone());
        }
    }
    fn preview(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let Some(app) = &self.app else {
            self.ui.events.clear();
            ui.centered_and_justified(|ui| {
                ui.label(if self.build.is_some() {
                    "Building Lichess Ink…"
                } else {
                    &self.reason
                })
            });
            return;
        };
        let size = [area.width(), area.height()];
        let focused = ui.input(|i| i.focused);
        let state = (self.ui.settings, size, focused);
        let changed = self.sent != Some(state);
        let initial = self.sent.is_none();
        if changed || self.ui.events.iter().any(|e| matches!(e, Input::Export)) {
            self.revision += 1;
            self.sent = Some(state);
        }
        let keys = !ui.ctx().wants_keyboard_input();
        ui.input(|i| {
            for event in &i.events {
                let local = |pos: Pos2| [pos.x - area.min.x, pos.y - area.min.y];
                match *event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        ..
                    } if (pressed && area.contains(pos)) || (!pressed && self.contact) => {
                        self.contact = pressed;
                        self.ui.events.push(Input::Button(local(pos), pressed));
                    }
                    Event::PointerMoved(pos) if self.contact => {
                        self.ui.events.push(Input::Move(local(pos)))
                    }
                    Event::PointerGone => {
                        self.contact = false;
                        self.ui.events.push(Input::Gone);
                    }
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                        repeat,
                        ..
                    } if keys => match key {
                        Key::ArrowLeft | Key::ArrowRight => {
                            self.ui.events.push(Input::Arrow(key == Key::ArrowRight))
                        }
                        Key::Escape if !repeat => self.ui.events.push(Input::Escape),
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
        if changed || !self.ui.events.is_empty() {
            let q = Request {
                samples: if initial { self.samples } else { None },
                settings: state.0,
                size,
                focused,
                events: std::mem::take(&mut self.ui.events),
                revision: self.revision,
            };
            if app.requests.try_send(q).is_err() {
                self.stop("Preview stopped responding");
                return;
            }
        }
        if self.frame.images.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    self.frame
                        .message
                        .as_deref()
                        .unwrap_or("Starting Lichess Ink…"),
                )
            });
            return;
        }
        let rect = |r: [f32; 4]| {
            Rect::from_min_max(area.min + vec2(r[0], r[1]), area.min + vec2(r[2], r[3]))
        };
        for layer in &self.frame.images {
            if let Some(t) = self.textures.get(&layer.id) {
                ui.painter_at(rect(layer.clip)).image(
                    t.id(),
                    rect(layer.rect),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
        }
        if let Some(r) = self.frame.flash {
            ui.painter().rect_filled(rect(r), 0., Color32::BLACK);
        }
        if let Some(r) = self.frame.grip {
            let p = rect(r).min;
            if ui.rect_contains_pointer(Rect::from_min_size(p - Vec2::splat(2.), Vec2::splat(16.)))
            {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
            }
            for d in [4., 8., 12.] {
                ui.painter().line_segment(
                    [p + vec2(d, 0.), p + vec2(0., d)],
                    Stroke::new(1_f32, ui.visuals().text_color()),
                );
            }
        }
    }
}
impl eframe::App for Tools {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.closing_window(ctx) {
            return;
        }
        SidePanel::left("lab").default_width(285.).show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                self.ui
                    .sidebar(ui, self.app.is_some(), self.frame.signed_in);
                controls::section(ui, "Export", |ui| {
                    if ui
                        .add_enabled(
                            self.can_export(),
                            Button::new(if self.export.is_some() {
                                "Exporting…"
                            } else {
                                "Export native PNG"
                            }),
                        )
                        .clicked()
                    {
                        self.ui.events.push(Input::Export);
                        self.export = Some(self.revision + 1);
                    }
                });
            })
        });
        TopBottomPanel::bottom("diagnostics")
            .resizable(true)
            .default_height(110.)
            .min_height(64.)
            .show(ctx, |ui| {
                ui.strong("Diagnostics");
                ScrollArea::vertical().id_salt("metrics").show(ui, |ui| {
                    metrics::show(&self.frame.intervals, ui);
                    for (label, msg) in ["Input and preview", "Cleaning", "Board uploads"]
                        .iter()
                        .zip(&self.frame.stats)
                    {
                        controls::section(ui, label, |ui| {
                            ui.monospace(msg);
                        });
                    }
                });
            });
        TopBottomPanel::bottom("events")
            .resizable(true)
            .default_height(110.)
            .min_height(64.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Event log");
                    if ui.small_button("Clear").clicked() {
                        self.log.clear();
                    }
                });
                ScrollArea::vertical().id_salt("events").show(ui, |ui| {
                    for line in &self.log {
                        ui.monospace(line);
                    }
                });
            });
        TopBottomPanel::top("playback").show(ctx, |ui| {
            ui.add_space(4.);
            ui.horizontal(|ui| self.toolbar(ui));
            ui.add_space(4.);
        });
        CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| self.preview(ui));
    }
}
fn main() -> eframe::Result {
    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_inner_size([980., 1000.])
                .with_icon(icons::dev_tools_icon()),
            ..Default::default()
        },
        Box::new(|cc| {
            let mut tools = Tools::default();
            if std::env::args().any(|a| a == "--build") {
                tools.rebuild(cc.egui_ctx.clone())
            } else {
                tools.run(&cc.egui_ctx)
            }
            Ok(Box::new(tools))
        }),
    )
}

#[cfg(test)]
mod tests;
