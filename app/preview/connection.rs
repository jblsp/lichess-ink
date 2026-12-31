use super::*;
use crate::display::Budget;
use ink_protocol::{Frame, Image as Layer, Input, Patch, Request, Settings};
use std::{
    io::{self, Write},
    sync::mpsc,
    thread,
};
fn rect(r: Rect) -> [f32; 4] {
    [r.min.x, r.min.y, r.max.x, r.max.y]
}
impl Lab {
    fn configure(&mut self, s: Settings, clean: bool) {
        let old = self.screen();
        if self.device != s.device || self.custom_size != s.custom {
            self.display.reset_preview_size();
        }
        self.device = s.device;
        self.custom_size = s.custom;
        if self.status_preview.time != s.clock || self.status_preview.enabled != s.status {
            self.clock_due = Instant::now();
        }
        self.status_preview.enabled = s.status;
        self.status_preview.time = s.clock;
        if !s.clock {
            self.readings.time = None;
        }
        [
            self.readings.cellular,
            self.readings.wifi,
            self.readings.battery,
        ] = s.levels;
        self.update_layout(old);
        self.set_offline(s.offline);
        self.set_chart(s.chart);
        if self.display.configure(s, clean) {
            self.app.cancel_contact();
            self.invalidate_pending();
            self.dirty = true;
        }
        if s.paused != self.paused.is_some() {
            self.toggle_playback();
        }
    }
}
pub fn run() -> io::Result<()> {
    let ctx = Context::default();
    let current = thread::current();
    let wake = current.clone();
    ctx.set_request_repaint_callback(move |r| {
        if r.delay.is_zero() {
            wake.unpark()
        }
    });
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        let mut r = io::stdin().lock();
        while let Ok(q) = ink_protocol::read::<Request>(&mut r) {
            if tx.send(q).is_err() {
                return;
            }
            current.unpark();
        }
        drop(tx);
        current.unpark();
    });
    let mut lab = Lab::default();
    let mut store =
        match lichess_ink::GameStore::load(workspace_root().join("target/over-the-board.json")) {
            Ok((store, game)) => {
                lab.app.game = game;
                Some(store)
            }
            Err(err) => {
                lab.event(format!("Game storage unavailable: {err}"));
                None
            }
        };
    let mut w = io::BufWriter::new(io::stdout().lock());
    // This context prepares patches for the host, including custom tall panels.
    let mut raw = RawInput {
        max_texture_side: Some(ink_protocol::MAX_HEIGHT),
        ..Default::default()
    };
    let mut revision = 0;
    let mut last_layers = Vec::new();
    let mut last_flash = None;
    let mut last_signed_in = false;
    let mut started = false;
    let mut reported_clock = None;
    let mut configured = None;
    loop {
        let received = rx.try_recv();
        let idle = received.is_err();
        match received {
            Ok(q) => {
                revision = q.revision;
                raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, q.size.into()));
                raw.focused = q.focused;
                // A Mock event in this batch must also isolate startup and
                // any simultaneous change from offline to online.
                let mock = q.events.iter().any(|event| matches!(event, Input::Mock(_)));
                if mock && started {
                    lab.enter_mock_account();
                }
                let clean = q.events.iter().any(|e| matches!(e, Input::Clean));
                if configured != Some(q.settings) || clean {
                    lab.configure(q.settings, clean);
                    configured = Some(q.settings);
                }
                if !started {
                    if let Some(samples) = q.samples {
                        lab.display.calibration.samples = Some(samples);
                    } else {
                        lab.display.calibration.start(&ctx);
                    }
                    if !mock {
                        lab.start_account(&ctx);
                    }
                    #[cfg(unix)]
                    {
                        lab.local_context = Some(ctx.clone());
                    }
                    started = true;
                }
                for event in q.events {
                    raw.events.push(match event {
                        Input::Move(p) => Event::PointerMoved(p.into()),
                        Input::Button(p, pressed) => Event::PointerButton {
                            pos: p.into(),
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                        Input::Gone => Event::PointerGone,
                        Input::Escape | Input::Arrow(_) => Event::Key {
                            key: match event {
                                Input::Arrow(true) => Key::ArrowRight,
                                Input::Arrow(false) => Key::ArrowLeft,
                                _ => Key::Escape,
                            },
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        },
                        Input::Mock(value) => {
                            if value {
                                lab.mock_sign_in()
                            } else {
                                lab.mock_sign_out()
                            }
                            continue;
                        }
                        Input::Export => {
                            if let Err(e) = lab.display.export(&mut lab.background, &ctx) {
                                lab.event(e)
                            }
                            continue;
                        }
                        Input::Clean => continue,
                    });
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
            Err(_) if !started => {
                thread::park();
                continue;
            }
            Err(_) => {}
        }
        let before = (lab.device, lab.custom_size);
        let out = ctx.run(raw.take(), |ctx| lab.update(ctx));
        if let Some(store) = &mut store
            && let Err(err) = store.poll(&lab.app.game)
        {
            lab.event(format!("Game save failed: {err}"));
        }
        let mut f = Frame {
            revision,
            quit: lab.quit,
            signed_in: lab.app.navigation.username().is_some(),
            exporting: lab.background.active(),
            log: lab.log.drain(..).rev().collect(),
            ..Default::default()
        };
        if before != (lab.device, lab.custom_size) {
            f.resolution = Some((lab.device, lab.custom_size));
        }
        let clock = configured.map(|s| s.performance.clock_mhz);
        if reported_clock != clock && lab.display.calibration.samples.is_some() {
            f.samples = lab.display.calibration.samples;
            f.calibration = lab
                .display
                .calibration
                .report(configured.and_then(|s| s.performance.costs()));
            reported_clock = clock;
        }

        for shape in out.shapes {
            match shape.shape {
                Shape::Mesh(m) => {
                    if let TextureId::Managed(id @ 1..) = m.texture_id {
                        f.images.push(Layer {
                            id,
                            rect: rect(m.calc_bounds()),
                            clip: rect(shape.clip_rect),
                        });
                    }
                }
                Shape::Rect(r) if r.brush.is_some() => {
                    if let TextureId::Managed(id @ 1..) = r.fill_texture_id() {
                        f.images.push(Layer {
                            id,
                            rect: rect(r.rect),
                            clip: rect(shape.clip_rect),
                        });
                    }
                }
                Shape::Text(text) => f.message = Some(text.galley.text().to_owned()),
                Shape::Rect(r) if r.fill == Color32::BLACK => f.flash = Some(rect(r.rect)),
                Shape::LineSegment { points, .. } => {
                    f.grip = Some(rect(Rect::from_two_pos(points[0], points[1])))
                }
                _ => {}
            }
        }
        f.free = out
            .textures_delta
            .free
            .iter()
            .filter_map(|id| match id {
                TextureId::Managed(n) => Some(*n),
                _ => None,
            })
            .collect();
        let mut buffers = vec![];
        for (id, d) in out.textures_delta.set {
            if let (TextureId::Managed(id @ 1..), ImageData::Color(img)) = (id, d.image) {
                f.patches.push(Patch {
                    id,
                    size: img.size,
                    pos: d.pos,
                });
                buffers.push(img);
            }
        }
        // egui may run extra layout passes after a gesture. Only forward a
        // spontaneous wakeup when it changes the preview or reports a result.
        if !idle
            || !f.patches.is_empty()
            || !f.free.is_empty()
            || f.images != last_layers
            || f.flash != last_flash
            || f.signed_in != last_signed_in
            || f.samples.is_some()
            || !f.log.is_empty()
            || f.quit
            || f.resolution.is_some()
            || f.message.is_some()
        {
            lab.display.report(&mut f);
            ink_protocol::send(&mut w, &f)?;
            for img in buffers {
                w.write_all(img.as_raw())?;
            }
            w.flush()?;
            last_layers = f.images;
            last_flash = f.flash;
            last_signed_in = f.signed_in;
        }
        if lab.quit && !f.exporting {
            break;
        }
        if idle {
            let mut wait = out.viewport_output[&ViewportId::ROOT].repaint_delay;
            if store.as_ref().is_some_and(|s| s.pending()) {
                wait = wait.min(Duration::from_millis(50));
            }
            if wait == Duration::MAX {
                thread::park()
            } else if !wait.is_zero() {
                thread::park_timeout(wait)
            }
        }
    }

    if let Some(mut store) = store {
        if lab.app.navigation.shows_game() {
            lab.app.game.suspend(true, Instant::now());
        }
        store.retry();
        let end = Instant::now() + Duration::from_secs(1);
        store.poll(&lab.app.game)?;
        while store.pending() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
            store.poll(&lab.app.game)?;
        }
    }
    Ok(())
}
