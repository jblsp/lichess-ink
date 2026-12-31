use super::*;
use std::collections::VecDeque;

const WINDOW: usize = 120;

pub(super) struct Metrics {
    last: Option<(u64, Instant)>,
    intervals: VecDeque<f32>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            last: None,
            intervals: VecDeque::with_capacity(WINDOW),
        }
    }
}

impl Display {
    pub(super) fn preview_updated(&mut self, ctx: &Context, now: Instant) {
        // A board patch, drag overlay and layout retries share one app frame.
        let frame = ctx.cumulative_pass_nr() - ctx.output(|o| o.num_completed_passes as u64);
        self.metrics.record(frame, now);
        // A patch may follow the image widget in this pass. Repaint its overlay once.
        ctx.request_repaint();
    }
}

impl Metrics {
    pub fn reset(&mut self) {
        self.last = None;
        self.intervals.clear();
    }

    fn record(&mut self, frame: u64, now: Instant) {
        if self.last.is_some_and(|(previous, _)| previous == frame) {
            return;
        }
        let Some((_, last)) = self.last.replace((frame, now)) else {
            return;
        };
        let gap = now.saturating_duration_since(last);
        if gap.is_zero() {
            return;
        }
        if self.intervals.len() == WINDOW {
            self.intervals.pop_front();
        }
        // Slow e-ink refreshes and idle gaps are real preview intervals too.
        self.intervals.push_back(gap.as_secs_f32() * 1000.);
    }

    pub(super) fn samples(&self) -> Vec<f32> {
        self.intervals.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cadence_includes_slow_frames_and_coalesces_layout_passes() {
        let mut metrics = Metrics::default();
        let start = Instant::now();
        metrics.record(0, start);
        metrics.record(0, start + Duration::from_millis(1));
        metrics.record(1, start + Duration::from_millis(500));
        metrics.record(1, start + Duration::from_millis(501));
        metrics.record(2, start + Duration::from_millis(1500));
        assert_eq!(metrics.intervals, [500., 1000.]);
        for frame in 3..=WINDOW as u64 + 3 {
            metrics.record(frame, start + Duration::from_secs(frame));
        }
        assert_eq!(metrics.intervals.len(), WINDOW);
        assert!(metrics.intervals.iter().all(|&ms| ms == 1000.));
        metrics.reset();
        metrics.record(200, start + Duration::from_secs(200));
        assert!(metrics.intervals.is_empty());
    }

    #[test]
    fn native_cadence_counts_cached_drag_motion_not_ui_repaints() {
        let ctx = Context::default();
        let screen = Screen::new(320, 400);
        let mut display = Display::default();
        let mut board = Board::default();
        let render = |display: &mut Display, board: &Board| {
            let _ = ctx.run(Default::default(), |ctx| {
                display.begin_frame(ctx);
                display.patch_board(ctx, board, &screen, false);
                CentralPanel::default().show(ctx, |ui| {
                    display.show(ui);
                    display.paint_drag(ui, board);
                });
            });
        };
        render(&mut display, &board);
        render(&mut display, &board);
        assert!(display.metrics.intervals.is_empty());
        let from = screen.tile(4, 6).center();
        let at = screen.tile(4, 4).center();
        board.gesture(&screen, Gesture::Drag { from, at: from });
        render(&mut display, &board);
        assert_eq!(display.metrics.intervals.len(), 1);
        board.gesture(&screen, Gesture::Drag { from, at });
        render(&mut display, &board);
        assert_eq!(display.board_uploads(), (0, 0));
        assert_eq!(display.metrics.intervals.len(), 2);
        render(&mut display, &board);
        assert_eq!(display.metrics.intervals.len(), 2);
        display.pause();
        assert!(display.metrics.intervals.is_empty());
    }

    #[test]
    fn timed_cadence_counts_presented_frames_not_ui_repaints() {
        let ctx = Context::default();
        let mut display = Display {
            size: [2, 4],
            ..Default::default()
        };
        for id in 0..2 {
            let mut frame = Some(super::super::tests::frame(id));
            let _ = ctx.run(Default::default(), |ctx| {
                if let Some(frame) = frame.take() {
                    let now = Instant::now();
                    display.present(
                        ctx,
                        Refresh {
                            frame,
                            start: now,
                            end: now,
                            full: true,
                        },
                    );
                }
            });
            assert_eq!(display.metrics.intervals.len(), id as usize);
            for _ in 0..3 {
                let _ = ctx.run(Default::default(), |ctx| {
                    CentralPanel::default().show(ctx, |ui| ui.label("Diagnostics"));
                });
            }
            assert_eq!(display.metrics.intervals.len(), id as usize);
        }
        display.clear();
        assert!(display.metrics.intervals.is_empty());
    }
}
