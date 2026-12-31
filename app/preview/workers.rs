use super::*;
use lichess_ink::Surface;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

// Requests live on the UI thread and are cloned into a worker lane once per
// presented frame. Keeping the analysis snapshot inline avoids an allocation
// on the reader's input/render path; the variant is still only a few hundred
// bytes and the whole request is moved or cloned together.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum Content {
    Board(BoardView),
    Analysis(lichess_ink::AnalysisView, Navigation),
    Game(lichess_ink::GameView, Navigation),
    Menu(Navigation),
    Chart,
}

#[derive(Clone)]
pub struct Request {
    pub content: Content,
    pub dragging: bool,
    pub screen: Screen,
    pub phase: usize,
    pub tap: Option<(Instant, Duration)>,
}
pub struct Frame {
    pub surface: Surface,
    pub measured: Duration,
    pub simulated: Duration,
    pub input: Duration,
    pub queued: Duration,
    pub tap: Option<Instant>,
    pub id: u64,
}
#[derive(Clone)]
struct Job {
    request: Request,
    id: u64,
    costs: Option<cpu::Costs>,
    cold: bool,
    overshoot: Duration,
    context: Context,
    submitted: Instant,
    retry: bool,
}
impl Job {
    fn execute(&self, mut surface: Surface, promotion_side: &mut Option<usize>) -> Frame {
        let start = Instant::now();
        let r = &self.request;
        let was_dimmed = surface.dimmed_board().is_some();
        match &r.content {
            Content::Board(board) => surface.draw(board, r.screen, true, |_| {}),
            Content::Game(game, menu) => surface.game(menu.clone(), game, r.screen, true, |_| {}),
            Content::Analysis(board, menu) => {
                surface.analysis(menu.clone(), board, r.screen, true, |_| {})
            }
            Content::Menu(menu) => surface.menu(menu.clone(), r.screen, |_| {}),
            Content::Chart => display::ramp(&r.screen, r.phase, surface.chart(r.screen)),
        }
        let input = r.tap.map_or(Duration::ZERO, |(_, t)| t);
        let measured = start.elapsed();
        let elapsed = measured + input;
        // Sprite caches belong to the rendering thread and depend on tile size.
        let side = surface.screen().side();
        if *promotion_side != Some(side) {
            *promotion_side = None;
        }
        let first_promotion =
            surface.dimmed_board().is_some() && promotion_side.replace(side).is_none();
        let simulated = self.costs.map_or(elapsed, |costs| {
            use cpu::Work;
            let work = if matches!(r.content, Content::Menu(_) | Content::Chart) {
                Work::Copy
            } else if self.cold {
                Work::Cold
            } else if r.dragging {
                Work::Drag
            } else if first_promotion {
                Work::FirstPromotion
            } else if was_dimmed || surface.dimmed_board().is_some() {
                Work::Promotion
            } else {
                Work::Board
            };
            let rules = if r.tap.is_some() {
                costs.target(Work::Input, r.screen)
            } else {
                Duration::ZERO
            };
            costs.target(work, r.screen) + rules
        });
        let wait = cpu::remaining(simulated, elapsed, self.overshoot);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        Frame {
            surface,
            measured,
            simulated,
            input,
            queued: start - self.submitted,
            tap: r.tap.map(|(t, _)| t),
            id: self.id,
        }
    }
}
struct Lane {
    send: Sender<(Job, Surface)>,
    receive: Receiver<Frame>,
    running: Option<Job>,
}
impl Lane {
    fn new() -> Self {
        let (send, jobs) = mpsc::channel::<(Job, Surface)>();
        let (results, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut promotion_side = None;
            while let Ok((job, surface)) = jobs.recv() {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    job.execute(surface, &mut promotion_side)
                }));
                match result {
                    Ok(frame) => {
                        if results.send(frame).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        drop(results);
                        job.context.request_repaint();
                        break;
                    }
                }
                job.context.request_repaint();
            }
        });
        Self {
            send,
            receive,
            running: None,
        }
    }
}
pub struct Workers {
    lanes: Vec<Lane>,
    pending: Option<Job>,
    // Monotonic IDs double as a generation barrier on reset.
    next: u64,
    accepted: u64,
    pool: Vec<Surface>,
    pub count: usize,
    pub costs: Option<cpu::Costs>,
    pub overshoot: Duration,
    cold: bool,
    pub failed: bool,
}
impl Default for Workers {
    fn default() -> Self {
        Self {
            lanes: vec![],
            pending: None,
            next: 0,
            accepted: 0,
            pool: vec![],
            count: 1,
            costs: None,
            overshoot: Duration::ZERO,
            cold: true,
            failed: false,
        }
    }
}
impl Workers {
    pub fn next_frame_id(&self) -> u64 {
        self.next + 1
    }
    pub fn invalidate(&mut self) {
        self.pending = None;
        self.accepted = self.next;
    }
    pub fn reset(&mut self) {
        self.invalidate();
        self.failed = false;
        self.pool.clear();
        self.cold = true;
    }
    pub fn recycle(&mut self, s: Surface) {
        if !s.pixels().is_empty() && self.pool.len() < self.count + 3 {
            self.pool.push(s)
        }
    }
    pub fn submit(&mut self, request: Request, context: &Context) {
        if self.failed {
            return;
        }
        self.next += 1;
        self.pending = Some(Job {
            request,
            context: context.clone(),
            costs: self.costs,
            overshoot: self.overshoot,
            cold: self.cold,
            id: self.next,
            submitted: Instant::now(),
            retry: false,
        });
    }
    pub fn saturated(&self) -> bool {
        self.pending.is_some()
            || self
                .lanes
                .iter()
                .filter_map(|l| l.running.as_ref())
                .filter(|job| job.id > self.accepted)
                .count()
                >= self.count
    }
    pub fn busy(&self) -> usize {
        self.lanes.iter().filter(|l| l.running.is_some()).count()
    }
    fn failed_job(&mut self, mut job: Job) {
        if job.id != self.next || job.id <= self.accepted || self.failed {
            return;
        }
        job.context.request_repaint();
        if job.retry {
            self.failed = true;
            self.pending = None;
            self.accepted = self.next;
        } else {
            job.retry = true;
            self.pending = Some(job);
        }
    }
    fn accept(&mut self, frame: Frame, latest: &mut Option<Frame>) {
        if frame.id > self.accepted {
            self.accepted = frame.id;
            if let Some(old) = latest.replace(frame) {
                self.recycle(old.surface)
            }
        } else {
            self.recycle(frame.surface)
        }
    }
    pub fn poll(&mut self) -> Option<Frame> {
        let mut latest = None;
        for i in (0..self.lanes.len()).rev() {
            match self.lanes[i].receive.try_recv() {
                Ok(frame) => {
                    self.lanes[i].running = None;
                    self.accept(frame, &mut latest)
                }
                Err(TryRecvError::Disconnected) => {
                    if let Some(job) = self.lanes.swap_remove(i).running {
                        self.failed_job(job)
                    }
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        while self.lanes.len() > self.count {
            let Some(i) = self.lanes.iter().position(|l| l.running.is_none()) else {
                break;
            };
            self.lanes.swap_remove(i);
        }
        self.pool.truncate(self.count + 3);
        if self.pending.is_some() && self.lanes.len() < self.count {
            self.lanes.push(Lane::new())
        }
        if self.busy() < self.count
            && let Some(lane) = self.lanes.iter_mut().find(|l| l.running.is_none())
            && let Some(job) = self.pending.take()
        {
            let surface = self.pool.pop().unwrap_or_default();
            if lane.send.send((job.clone(), surface)).is_ok() {
                self.cold = false;
                lane.running = Some(job)
            } else {
                self.failed_job(job)
            }
        }
        latest
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_workers_reset_and_cpu_budget() {
        let mut pool = Workers {
            count: 2,
            costs: Some(cpu::BASELINE),
            ..Default::default()
        };
        let ctx = Context::default();
        let submit = |pool: &mut Workers| {
            pool.submit(
                Request {
                    content: Content::Chart,
                    dragging: false,
                    screen: Screen::new(32, 32),
                    phase: 0,
                    tap: Some((Instant::now(), Duration::from_millis(10))),
                },
                &ctx,
            );
        };
        for _ in 0..2 {
            submit(&mut pool);
            pool.poll();
        }
        assert_eq!(pool.lanes.len(), 2);
        submit(&mut pool);
        assert!(pool.saturated());
        pool.reset();
        assert!(!pool.saturated());
        pool.count = 1;
        submit(&mut pool);
        let start = Instant::now();
        loop {
            if let Some(f) = pool.poll() {
                assert_eq!(f.id, 4);
                assert_eq!(
                    f.simulated,
                    cpu::BASELINE.target(cpu::Work::Copy, Screen::new(32, 32))
                        + Duration::from_micros(80)
                );
                assert_eq!(pool.lanes.len(), 1);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod recovery {
    use super::*;
    fn request() -> Request {
        Request {
            screen: Screen::new(80, 80),
            content: Content::Board(Board::default().view()),
            dragging: false,
            phase: 0,
            tap: None,
        }
    }
    #[test]
    fn disconnected_lane_retries_once_and_reset_recovers() {
        let mut pool = Workers::default();
        pool.submit(request(), &Context::default());
        let (_, rx) = mpsc::channel();
        let (tx, _) = mpsc::channel();
        pool.lanes.push(Lane {
            send: tx,
            receive: rx,
            running: pool.pending.take(),
        });
        assert!(pool.poll().is_none());
        let retry = pool.lanes[0].running.take().unwrap();
        assert!(retry.retry);
        pool.failed_job(retry);
        assert!(pool.failed);
        pool.submit(request(), &Context::default());
        assert!(pool.pending.is_none());
        pool.reset();
        pool.submit(request(), &Context::default());
        assert!(pool.pending.is_some() && !pool.failed);
    }
    #[test]
    fn reordered_and_invalidated_results_never_replace_newer_frames() {
        let mut pool = Workers::default();
        let ctx = Context::default();
        let mut jobs = Vec::new();
        for _ in 0..3 {
            pool.submit(request(), &ctx);
            jobs.push(pool.pending.take().unwrap());
        }
        let mut latest = None;
        for index in [1, 0] {
            pool.accept(
                jobs[index].execute(Surface::default(), &mut None),
                &mut latest,
            )
        }
        assert_eq!(latest.unwrap().id, 2);
        pool.invalidate();
        latest = None;
        pool.accept(jobs[2].execute(Surface::default(), &mut None), &mut latest);
        assert!(latest.is_none());
    }
}
