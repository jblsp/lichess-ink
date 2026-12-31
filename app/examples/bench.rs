use lichess_ink::{Board, Gesture, Page, Screen, Surface, Theme};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
struct Meter;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
// SAFETY: all allocation operations delegate unchanged to the system allocator.
// Counters use no heap storage. Only this single-threaded benchmark installs it.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static M: Meter = Meter;

fn menus() {
    let screen = Screen::new(1264, 1680).with_status(lichess_ink::StatusLine {
        time: Some((9, 15)),
        battery: Some(87),
        ..Default::default()
    });
    let mut surface = Surface::default();
    let start = Instant::now();
    surface.menu(Page::Home, screen, |_| {});
    println!("First menu draw including artwork: {:?}", start.elapsed());
    sample("menu/switch", |i| {
        let mut bytes = 0;
        let mut regions = 0;
        surface.menu(
            if i % 2 == 0 { Page::Play } else { Page::Home },
            screen,
            |r| {
                bytes += r.width() * r.height();
                regions += 1;
            },
        );
        black_box(surface.pixels());
        (bytes, regions)
    });
    sample("menu/unchanged", |_| {
        let mut bytes = 0;
        let mut regions = 0;
        surface.menu(Page::Home, screen, |r| {
            bytes += r.width() * r.height();
            regions += 1;
        });
        black_box(surface.pixels());
        (bytes, regions)
    });
}
fn status_strip() {
    let readings = lichess_ink::StatusLine {
        time: Some((9, 15)),
        battery: Some(87),
        wifi: Some(75),
        cellular: Some(60),
    };
    let screen = Screen::new(1264, 1680).with_status(readings);
    let mut surface = Surface::default();
    let start = Instant::now();
    surface.chart(screen);
    println!(
        "First status draw including framebuffer initialization: {:?}",
        start.elapsed()
    );
    surface.menu(Page::Home, screen, |_| {});
    sample("status/clock", |i| {
        let tick = screen.with_status(lichess_ink::StatusLine {
            time: Some((9, ((i + 16) % 60) as u8)),
            ..readings
        });
        let mut bytes = 0;
        let mut count = 0;
        surface.menu(Page::Home, tick, |r| {
            bytes += r.width() * r.height();
            count += 1;
        });
        black_box(surface.pixels());
        (bytes, count)
    });
    surface.menu(Page::Home, screen, |_| {});
    sample("status/indicators", |i| {
        let next = screen.with_status(lichess_ink::StatusLine {
            battery: Some((i % 101) as u8),
            wifi: Some((i % 101) as u8),
            cellular: Some(((i * 3) % 101) as u8),
            ..readings
        });
        let mut bytes = 0;
        let mut count = 0;
        surface.menu(Page::Home, next, |r| {
            bytes += r.width() * r.height();
            count += 1;
        });
        black_box(surface.pixels());
        (bytes, count)
    });
}

const SAMPLES: usize = 120;

fn sample(name: &str, mut run: impl FnMut(usize) -> (usize, usize)) -> usize {
    let mut times = [std::time::Duration::ZERO; SAMPLES];
    let mut regions = 0;
    let mut written = 0;
    let calls = CALLS.load(Relaxed);
    let bytes = BYTES.load(Relaxed);
    for (i, t) in times.iter_mut().enumerate() {
        let start = Instant::now();
        let (size, count) = run(i);
        written += size;
        regions += count;
        *t = start.elapsed()
    }
    let allocations = CALLS.load(Relaxed) - calls;
    times.sort_unstable();
    println!(
        "{name}: median {:?}, p95 {:?}, {} allocations ({} B), {} grayscale B in {regions} reported regions / {SAMPLES} samples",
        times[SAMPLES / 2],
        times[SAMPLES * 95 / 100 - 1],
        allocations,
        BYTES.load(Relaxed) - bytes,
        written
    );
    allocations
}
#[cfg(feature = "development")]
fn analysis_updates() {
    use lichess_ink::{Application, Interaction, cloud::LocalSync, merge};

    // The host clock is diagnostic. Warm allocation counts and damage limits
    // are deterministic here and catch repeated FEN conversion or dispatch.
    fn warm(name: &str, run: impl FnMut(usize) -> (usize, usize)) {
        assert_eq!(sample(name, run), 0, "{name} allocated after warm-up");
    }

    let screen = Screen::new(1264, 1680);
    let board = screen.for_analysis();
    let square = board.side().pow(2);
    let mut app = Application {
        navigation: Page::Analysis.into(),
        ..Default::default()
    };
    let mut surface = Surface::default();
    let mut damage = Vec::with_capacity(8);
    let mut draw = |app: &mut Application, expect_search: bool| {
        // Follow the reader's offline path with an accepting, silent engine.
        app.analysis.dispatch_cloud(false, |_, _| unreachable!());
        let mut sent = false;
        app.analysis.dispatch_local(|target| {
            assert!(matches!(target, LocalSync::Analyze(_)));
            sent = true;
            true
        });
        assert_eq!(sent, expect_search, "unexpected local search dispatch");
        damage.clear();
        surface.analysis(
            app.navigation.clone(),
            &app.analysis.view(),
            screen,
            true,
            |r| merge(&mut damage, r),
        );
        black_box(surface.pixels());
        let bytes: usize = damage.iter().map(|r| r.width() * r.height()).sum();
        (bytes, damage.len())
    };

    // Preserve the original gesture workloads and the two cold value labels.
    draw(&mut app, true);
    warm("analysis/unchanged", |_| {
        let damage = draw(&mut app, false);
        assert_eq!(damage, (0, 0));
        damage
    });
    let e2 = board.tile(4, 6).center();
    warm("analysis/selection", |_| {
        app.analysis.gesture(&screen, Gesture::Tap(e2));
        let damage = draw(&mut app, false);
        assert!((1..=3 * square).contains(&damage.0));
        damage
    });
    let cog = (1218, 24);
    let slider = |i: usize| (if i.is_multiple_of(2) { 790 } else { 525 }, 810);
    app.analysis.gesture(&screen, Gesture::Tap(cog));
    assert!(app.analysis.engine().settings_open);
    draw(&mut app, false);
    let cold_allocations = sample("analysis/search-time", |i| {
        let before = app.analysis.settings().search_secs;
        app.analysis.gesture(&screen, Gesture::Tap(slider(i)));
        assert_ne!(before, app.analysis.settings().search_secs);
        let damage = draw(&mut app, true);
        assert!((1..=screen.width * 64).contains(&damage.0));
        damage
    });

    assert!(cold_allocations < SAMPLES, "slider allocated on every tap");

    // Repeat through the contact API after 1. e4 e5, with a nonempty history.
    // Board touches paint on release. Buttons also paint their pressed state.
    app.analysis.gesture(&screen, Gesture::Tap((0, 0)));
    for (from, at) in [
        (e2, board.tile(4, 4).center()),
        (board.tile(4, 1).center(), board.tile(4, 3).center()),
    ] {
        let press = app.begin_press(screen, from);
        assert!(
            app.deliver(&screen, press.token, Gesture::Drop { from, at })
                .position_changed
        );
        draw(&mut app, true);
    }
    let mut tap = |point, search: bool| {
        let mut press = app.begin_press(screen, point);
        let (bytes, regions) = if press.button.is_some() {
            draw(&mut app, false)
        } else {
            (0, 0)
        };
        assert!(app.update_press(screen, &mut press, Some(point)));
        let outcome = app.deliver(&screen, press.token, Gesture::Tap(point));
        assert_ne!(outcome.interaction, Interaction::Ignored);
        let (released, count) = draw(&mut app, search);
        (bytes + released, regions + count)
    };
    let knight = board.tile(6, 7).center();
    warm("application/selection", |_| {
        let damage = tap(knight, false);
        assert!((1..=4 * square).contains(&damage.0));
        damage
    });
    tap(cog, false);
    // Warm both labels explicitly so this assertion is independent of cache
    // eviction while loading the new position and its notation.
    tap(slider(0), true);
    tap(slider(1), true);
    warm("application/search-time", |i| {
        let damage = tap(slider(i), true);
        assert!((2..=2 * screen.width * 64).contains(&damage.0));
        assert_eq!(damage.1, 2);
        damage
    });
}

fn game_clock(screen: Screen, theme: Theme, label: &str) {
    use lichess_ink::Application;
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        ..Default::default()
    };
    app.navigation.set_theme(theme);
    let (x, y) = lichess_ink::navigation::content_bounds(screen).center();
    app.gesture(&screen, Gesture::Tap((x, y - 88 * screen.width / 1264)));
    app.gesture(&screen, Gesture::Tap((x, y + 216 * screen.width / 1264)));
    let board = screen.for_game();
    for (from, to) in [(6, 4), (1, 3)] {
        app.gesture(
            &screen,
            Gesture::Drop {
                from: board.tile(4, from).center(),
                at: board.tile(4, to).center(),
            },
        );
    }
    let mut surface = Surface::default();
    surface.game(
        app.navigation.clone(),
        &app.game.view(),
        screen,
        true,
        |_| {},
    );
    let start = Instant::now();
    let calls = sample(label, |i| {
        assert!(app.tick_game(start + std::time::Duration::from_secs(i as u64 + 1)));
        let mut bytes = 0;
        let mut regions = 0;
        surface.game(
            app.navigation.clone(),
            &app.game.view(),
            screen,
            true,
            |r| {
                bytes += r.width() * r.height();
                regions += 1;
            },
        );
        assert_eq!(regions, 1);
        (bytes, regions)
    });
    assert_eq!(calls, 0);
}
fn main() {
    if std::env::args().any(|arg| arg == "--status") {
        status_strip();
        return;
    }
    if std::env::args().any(|arg| arg == "--menu") {
        menus();
        return;
    }
    let readings = lichess_ink::StatusLine {
        time: Some((8, 0)),
        battery: Some(73),
        wifi: Some(75),
        cellular: None,
    };
    let s = Screen::new(1264, 1680).with_status(readings);
    let from = s.tile(4, 6).center();
    let mut board = Board::default();
    let t = Instant::now();
    let mut surface = Surface::default();
    surface.draw(&board.view(), s, true, |_| {});
    println!("First draw {:?}", t.elapsed());
    sample("select/full", |_| {
        board.tap(&s, from.0, from.1);
        (black_box(board.render(&s)).len(), 1)
    });
    let mut draw = |board: &Board| {
        let mut regions = 0;
        let mut written = 0;
        surface.draw(&board.view(), s, true, |r| {
            regions += 1;
            written += r.width() * r.height()
        });
        black_box(surface.pixels());
        (written, regions)
    };
    sample("select/retained", |_| {
        board.tap(&s, from.0, from.1);
        draw(&board)
    });
    board.gesture(&s, Gesture::Drag { from, at: from });
    draw(&board);
    sample("drag/composited", |i| {
        board.gesture(
            &s,
            Gesture::Drag {
                from,
                at: (from.0, from.1 - i * 5),
            },
        );
        draw(&board)
    });
    board.cancel_drag();
    board.gesture(
        &s,
        Gesture::Drop {
            from,
            at: s.tile(4, 4).center(),
        },
    );
    draw(&board);
    sample("move/review", |i| {
        board.step(if i % 2 == 0 { -1 } else { 1 });
        draw(&board)
    });
    let mut promo = Board::from_fen("1r5k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
    draw(&promo);
    let mut toggle = |i: usize| {
        if i.is_multiple_of(2) {
            promo.gesture(
                &s,
                Gesture::Drop {
                    from: s.tile(0, 1).center(),
                    at: s.tile(1, 0).center(),
                },
            );
        } else {
            promo.tap(&s, 700, 700);
        }
        draw(&promo)
    };
    let cold = Instant::now();
    toggle(0);
    println!(
        "First promotion open including sprite creation {:?}",
        cold.elapsed()
    );
    toggle(1);
    sample("promotion/open-cancel", toggle);
    #[cfg(feature = "development")]
    {
        let mut analysis = lichess_ink::Analysis::default();
        analysis.gesture(&s, Gesture::Tap((s.width / 8, s.height - 39)));
        assert!(analysis.annotating());
        let layout = s.for_analysis();
        let origin = layout.tile(4, 6).center();
        let mut preview = |i: usize| {
            let target = layout.tile(4, 3 + i % 2).center();
            assert!(analysis.preview_annotation(&s, origin, target));
            let mut written = 0;
            let mut regions = 0;
            surface.analysis(Page::Analysis.into(), &analysis.view(), s, true, |r| {
                written += r.width() * r.height();
                regions += 1;
            });
            black_box(surface.pixels());
            (written, regions)
        };
        preview(1);
        preview(0);
        preview(1);
        sample("annotation/preview", preview);
        analysis_updates();
    }
    surface.draw(&board.view(), s, true, |_| {});
    sample("status/minute", |i| {
        let tick = s.with_status(lichess_ink::StatusLine {
            time: Some((8, ((i + 1) % 60) as u8)),
            ..readings
        });
        let mut bytes = 0;
        let mut count = 0;
        surface.draw(&board.view(), tick, true, |r| {
            bytes += r.width() * r.height();
            count += 1;
        });
        black_box(surface.pixels());
        (bytes, count)
    });
    sample("render request", |_| {
        black_box(board.view());
        (0, 0)
    });
    game_clock(s, Theme::Light, "game/clock");
    game_clock(s, Theme::Dark, "game/clock-dark");
}
