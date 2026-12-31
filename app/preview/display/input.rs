use super::*;
use lichess_ink::{InputToken, Press};
use std::collections::VecDeque;

const CAPACITY: usize = 64;

struct Pending {
    time: Instant,
    due: Instant,
    event: Gesture,
    token: Option<InputToken>,
}

struct Contact {
    origin: Point,
    start: Pos2,
    // Only the isolated board test fixture bypasses Application.
    press: Option<Press>,
    dragging: bool,
}

#[derive(Default)]
pub(super) struct Input {
    pub cpu_busy: bool,
    pub(super) suppress_until_release: bool,
    contact: Option<Contact>,
    queue: VecDeque<Pending>,
}

impl Input {
    pub fn pending(&self) -> bool {
        self.contact.is_some() || !self.queue.is_empty()
    }

    pub fn invalidate(&mut self) {
        self.contact = None;
        self.queue.clear();
    }

    #[cfg(test)]
    pub(super) fn make_ready(&mut self) {
        let now = Instant::now();
        for item in &mut self.queue {
            item.due = now;
        }
    }

    #[cfg(test)]
    pub(super) fn push(&mut self, event: Gesture, time: Instant, delay: Duration) {
        self.enqueue(event, None, time, delay);
    }

    pub(super) fn enqueue(
        &mut self,
        mut event: Gesture,
        token: Option<InputToken>,
        time: Instant,
        delay: Duration,
    ) {
        // Keep the first due time when replacing motion, so a continuous
        // stream cannot postpone all visible feedback until release.
        if let Gesture::Drag { from, .. } = event
            && let Some(last) = self.queue.back_mut()
            && matches!(last.event,Gesture::Drag{from:f,..} if f==from)
        {
            last.event = event;
            last.time = time;
            last.token = token;
            return;
        }
        if self.queue.len() >= CAPACITY {
            if let Some(i) = self
                .queue
                .iter()
                .position(|p| matches!(p.event, Gesture::Drag { .. }))
            {
                self.queue.remove(i);
            } else if matches!(event, Gesture::Drop { .. } | Gesture::Cancel) {
                self.invalidate();
                event = Gesture::Cancel;
            } else {
                return;
            }
        }
        self.queue.push_back(Pending {
            time,
            due: time + delay,
            event,
            token,
        });
    }
    fn pop(&mut self, now: Instant) -> Option<(Instant, Gesture, Option<InputToken>)> {
        if self.queue.front()?.due > now {
            return None;
        }
        self.queue.pop_front().map(|p| (p.time, p.event, p.token))
    }

    fn cancel_contact(&mut self, app: &mut Application) -> bool {
        let Some(contact) = self.contact.take() else {
            return false;
        };
        if contact.dragging {
            // Motion is coalesced. Only the trailing drag belongs to the
            // interrupted contact. Earlier taps and drops must still run.
            if self
                .queue
                .back()
                .is_some_and(|item| matches!(item.event, Gesture::Drag { .. }))
            {
                self.queue.pop_back();
            }
            if contact.press.is_none() {
                self.enqueue(Gesture::Cancel, None, Instant::now(), Duration::ZERO);
            }
        }
        app.cancel_contact();
        true
    }

    fn revalidate(&mut self, app: &mut Application, screen: Screen) -> bool {
        self.queue.retain(|item| {
            item.token
                .as_ref()
                .is_none_or(|token| app.press_valid(screen, token))
        });
        if self
            .contact
            .as_ref()
            .and_then(|c| c.press.as_ref())
            .is_some_and(|press| !app.press_valid(screen, &press.token))
        {
            return self.cancel_contact(app);
        }
        false
    }

    pub fn read(&mut self, ui: &Ui) -> Option<(Instant, Gesture, Option<InputToken>)> {
        if !ui.input(|i| i.focused) {
            self.suppress_until_release = false;
            let cancel = self.pending();
            self.invalidate();
            return cancel.then(|| (Instant::now(), Gesture::Cancel, None));
        }
        if self.cpu_busy {
            return None;
        }
        let now = Instant::now();
        let result = self.pop(now);
        if let Some(p) = self.queue.front() {
            ui.ctx()
                .request_repaint_after(p.due.saturating_duration_since(now))
        }
        result
    }
}

impl Display {
    pub(crate) fn revalidate_input(&mut self, app: &mut Application, screen: Screen) -> bool {
        self.input.revalidate(app, screen)
    }

    /// Capture every physical contact in the batch before delayed delivery.
    /// Feedback follows the live finger even while the simulated CPU is busy.
    pub(crate) fn collect_input(
        &mut self,
        ui: &Ui,
        screen: Screen,
        app: &mut Application,
        fixture: bool,
    ) -> bool {
        let Some(rect) = self.viewport else {
            return false;
        };
        let mut changed = self.revalidate_input(app, screen);
        if ui.ctx().output(|o| o.num_completed_passes) != 0 {
            return changed;
        }
        let received = self.frame_start.unwrap_or_else(Instant::now);
        let delay = Duration::from_millis(self.performance.input);
        let threshold = ui
            .ctx()
            .options(|options| options.input_options.max_click_dist);
        let map = |pos: Pos2| {
            let uv = (pos - rect.min) / rect.size();
            (
                (uv.x * screen.width as f32) as usize,
                (uv.y * screen.height as f32) as usize,
            )
        };
        let input = &mut self.input;
        ui.input(|i| {
            if !i.focused || input.suppress_until_release {
                input.suppress_until_release = i.focused && i.pointer.primary_down();
                return changed | input.cancel_contact(app);
            }
            for event in &i.events {
                let (pos, released) = match event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        ..
                    } => {
                        changed |= input.cancel_contact(app);
                        if rect.contains(*pos) {
                            let origin = map(*pos);
                            let press = (!fixture).then(|| app.begin_press(screen, origin));
                            changed |= press.as_ref().is_some_and(|p| p.button.is_some());
                            input.contact = Some(Contact {
                                origin,
                                start: *pos,
                                press,
                                dragging: false,
                            });
                        }
                        continue;
                    }
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: false,
                        ..
                    } => (*pos, true),
                    Event::PointerMoved(pos) => (*pos, false),
                    Event::PointerGone => {
                        changed |= input.cancel_contact(app);
                        continue;
                    }
                    _ => continue,
                };
                let Some(contact) = &mut input.contact else {
                    continue;
                };
                let at = rect.contains(pos).then(|| map(pos));
                if let Some(press) = &mut contact.press
                    && !app.update_press(screen, press, at)
                {
                    changed |= input.cancel_contact(app);
                    continue;
                }
                let Some(at) = at else {
                    changed |= input.cancel_contact(app);
                    continue;
                };
                let board = contact.press.as_ref().is_none_or(|p| p.token.is_board());
                contact.dragging |= board && contact.start.distance(pos) > threshold;
                let from = contact.origin;
                let gesture = match (contact.dragging, released) {
                    (false, false) => continue,
                    (true, false) => Gesture::Drag { from, at },
                    (true, true) => Gesture::Drop { from, at },
                    (false, true) => Gesture::Tap(at),
                };
                let token = if released {
                    changed |= app.release_pressed();
                    input.contact.take().unwrap().press.map(|p| p.token)
                } else {
                    contact.press.as_ref().map(|p| p.token.clone())
                };
                input.enqueue(gesture, token, received, delay);
            }
            if !i.pointer.primary_down() {
                changed |= input.cancel_contact(app);
            }
            changed
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_motion_keeps_deadline_and_order() {
        let mut input = Input::default();
        let now = Instant::now();
        let delay = Duration::from_millis(30);
        input.push(Gesture::Tap((1, 2)), now, delay);
        for i in 0..100 {
            input.push(
                Gesture::Drag {
                    from: (1, 2),
                    at: (i, 3),
                },
                now + Duration::from_micros(i as u64),
                delay,
            )
        }
        assert!(input.pop(now).is_none());
        assert!(matches!(
            input.pop(now + delay),
            Some((_, Gesture::Tap(_), _))
        ));
        assert!(matches!(
            input.pop(now + delay),
            Some((_, Gesture::Drag { at: (99, 3), .. }, _))
        ));
        input.push(
            Gesture::Drop {
                from: (1, 2),
                at: (4, 5),
            },
            now,
            delay,
        );
        input.invalidate();
        assert!(input.pop(now + delay).is_none());
    }
    #[test]
    fn busy_cpu_defers_ready_gestures_and_reset_discards_them() {
        let mut input = Input::default();
        let ctx = Context::default();
        let now = Instant::now();
        let read = |input: &mut Input, busy| {
            input.cpu_busy = busy;
            let mut result = None;
            let _ = ctx.run(Default::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    result = input.read(ui);
                });
            });
            result
        };
        input.push(Gesture::Tap((1, 2)), now, Duration::ZERO);
        assert!(read(&mut input, true).is_none());
        assert!(matches!(read(&mut input,false),Some((t, Gesture::Tap((1,2)), _)) if t == now));
        input.push(Gesture::Tap((3, 4)), now, Duration::ZERO);
        assert!(read(&mut input, true).is_none());
        input.invalidate();
        assert!(read(&mut input, false).is_none());
    }
    #[test]
    fn focus_loss_cancels_delayed_release_once() {
        let mut input = Input::default();
        input.push(
            Gesture::Drop {
                from: (4, 4),
                at: (5, 5),
            },
            Instant::now(),
            Duration::from_secs(1),
        );
        let ctx = Context::default();
        let mut cancellations = 0;
        let _ = ctx.run(
            RawInput {
                focused: false,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    if let Some((_, event, _)) = input.read(ui) {
                        assert!(matches!(event, Gesture::Cancel));
                        cancellations += 1;
                    }
                });
            },
        );
        assert_eq!(cancellations, 1);
        assert!(input.pop(Instant::now() + Duration::from_secs(2)).is_none());
    }
    #[test]
    fn saturated_queue_cancels_safely() {
        let mut input = Input::default();
        let now = Instant::now();
        for _ in 0..100 {
            input.push(Gesture::Tap((0, 0)), now, Duration::ZERO)
        }
        assert_eq!(input.queue.len(), CAPACITY);
        input.push(
            Gesture::Drop {
                from: (1, 2),
                at: (4, 5),
            },
            now,
            Duration::ZERO,
        );
        assert!(matches!(input.pop(now), Some((_, Gesture::Cancel, _))));
        assert!(input.queue.is_empty());
    }
}
