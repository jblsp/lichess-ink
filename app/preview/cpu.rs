//! Desktop-only CPU budgets. Absolute microseconds at Libra resolution, seeded
//! from rounded release bench timings and the former 8x Libra 2 estimate. Input
//! is a separate provisional allowance. Replace these estimates with reader medians.
use super::*;
use lichess_ink::Surface;
use std::sync::mpsc::{self, Receiver};

pub use ink_protocol::{Samples, Work};
#[derive(Clone, Copy)]
pub struct Costs([u64; 7]);
// Nominal clock for the estimated Libra 2 timing model, not CPU emulation.
pub const BASELINE_MHZ: u16 = 1000;
pub const BASELINE: Costs = Costs([80, 64000, 80, 460, 15400, 1100, 2500]);

impl Costs {
    pub fn at_clock_mhz(self, clock_mhz: u16) -> Self {
        let clock = u64::from(clock_mhz.max(1));
        Self(
            self.0
                .map(|us| (us * u64::from(BASELINE_MHZ) + clock / 2) / clock),
        )
    }

    pub fn target(self, work: Work, screen: Screen) -> Duration {
        let us = self.0[work as usize];
        let scale = match work {
            Work::Input => 1.,
            Work::Copy => (screen.width * screen.height) as f64 / (1264. * 1680.),
            _ => (screen.side() as f64 / 158.).powi(2),
        };
        Duration::from_secs_f64(us as f64 * scale / 1e6)
    }
}

// Live calibration uses actual elapsed work, including any host contention.
// Startup workload samples predict headroom. Only timer bias is carried
// forward. Limit the correction so a noisy calibration cannot erase a delay.
pub fn remaining(target: Duration, elapsed: Duration, overshoot: Duration) -> Duration {
    let wait = target.saturating_sub(elapsed);
    wait - overshoot.min(wait / 4)
}

fn benchmark() -> Samples {
    let s = Screen::new(1264, 1680);
    let from = s.tile(4, 6).center();
    let mut board = Board::default();
    let mut surface = Surface::default();
    let start = Instant::now();
    surface.draw(&board.view(), s, true, |_| {});
    let cold = start.elapsed();
    let median = |run: &mut dyn FnMut()| {
        let mut times = [Duration::ZERO; 9];
        for time in &mut times {
            let start = Instant::now();
            run();
            *time = start.elapsed();
        }
        times.sort_unstable();
        times[4]
    };
    let input = median(&mut || {
        let mut b = Board::default();
        std::hint::black_box(b.gesture(
            &s,
            Gesture::Drop {
                from,
                at: s.tile(4, 4).center(),
            },
        ));
    });
    let mut draw = |board: &Board| {
        surface.draw(&board.view(), s, true, |_| {});
        std::hint::black_box(surface.pixels());
    };
    let selection = median(&mut || {
        board.tap(&s, from.0, from.1);
        draw(&board);
    });
    let mut y = from.1;
    let drag = median(&mut || {
        y -= 5;
        board.gesture(
            &s,
            Gesture::Drag {
                from,
                at: (from.0, y),
            },
        );
        draw(&board);
    });
    let mut promo = Board::from_fen("1r5k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
    draw(&promo);
    let start = Instant::now();
    promo.gesture(
        &s,
        Gesture::Drop {
            from: s.tile(0, 1).center(),
            at: s.tile(1, 0).center(),
        },
    );
    draw(&promo);
    let first_promotion = start.elapsed();
    let mut open = true;
    let promotion = median(&mut || {
        if open {
            promo.tap(&s, 700, 700);
        } else {
            promo.gesture(
                &s,
                Gesture::Drop {
                    from: s.tile(0, 1).center(),
                    at: s.tile(1, 0).center(),
                },
            );
        }
        open = !open;
        draw(&promo);
    });
    let pixels = surface.chart(s);
    let copy = median(&mut || {
        display::ramp(&s, 1, pixels);
        std::hint::black_box(&*pixels);
    });
    let delay = Duration::from_micros(250);
    let overshoot = median(&mut || std::thread::sleep(delay)).saturating_sub(delay);
    Samples {
        overshoot,
        workloads: [
            (Work::Input, input),
            (Work::Cold, cold),
            (Work::Board, selection),
            (Work::Drag, drag),
            (Work::FirstPromotion, first_promotion),
            (Work::Promotion, promotion),
            (Work::Copy, copy),
        ],
    }
}

#[derive(Default)]
pub struct Calibration {
    pending: Option<Receiver<Samples>>,
    pub samples: Option<Samples>,
}
impl Calibration {
    pub fn start(&mut self, ctx: &Context) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        self.samples = None;
        if std::thread::Builder::new()
            .spawn(move || {
                if let Ok(samples) = std::panic::catch_unwind(benchmark) {
                    let _ = tx.send(samples);
                }
                drop(tx);
                ctx.request_repaint();
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }
    pub fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(samples) => self.samples = Some(samples),
                Err(mpsc::TryRecvError::Empty) => {
                    return;
                }
                Err(_) => (),
            }
            self.pending = None;
        }
    }
    pub fn overshoot(&self) -> Duration {
        self.samples
            .as_ref()
            .map_or(Duration::ZERO, |s| s.overshoot)
    }
    pub fn report(&self, costs: Option<Costs>) -> Option<String> {
        let samples = self.samples.as_ref()?;
        let mut text = format!("Timer overshoot  {:.2?}", samples.overshoot);
        for (work, time) in samples.workloads {
            text.push_str(&format!("\n{work:?}  {time:.2?}"));
            if let Some(c) = costs {
                text.push_str(&format!(
                    " / {:.2?} target",
                    c.target(work, Screen::new(1264, 1680))
                ));
            }
        }
        Some(text)
    }
}

#[test]
fn budgets_compensate_for_host_speed() {
    let screen = Screen::new(1264, 1680);
    for clock_mhz in [100, 500, 1000, 1350, 2000] {
        let costs = BASELINE.at_clock_mhz(clock_mhz);
        for work in [
            Work::Cold,
            Work::Input,
            Work::Board,
            Work::Drag,
            Work::FirstPromotion,
            Work::Promotion,
            Work::Copy,
        ] {
            let target = costs.target(work, screen);
            for elapsed in [target / 10, target / 2, target, target * 2] {
                assert_eq!(
                    elapsed + remaining(target, elapsed, Duration::ZERO),
                    target.max(elapsed)
                );
            }
        }
    }
}

#[test]
fn host_samples_and_timer_correction() {
    let samples = benchmark();
    eprintln!(
        "Host samples {:?}, timer overshoot {:?}",
        samples.workloads, samples.overshoot
    );
    let us = Duration::from_micros;
    assert_eq!(remaining(us(200), us(100), us(5)), us(95));
    assert_eq!(remaining(us(200), us(100), us(300)), us(75));
    assert_eq!(remaining(us(200), us(300), us(5)), Duration::ZERO);
}
