use super::*;

fn panel() -> Display {
    Display {
        performance: Performance {
            fps: 0,
            ..Default::default()
        },
        eink: EInk {
            interval: 1,
            ghost: 20,
            partial: 100,
            full: 900,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn board_frame(board: &Board, screen: Screen) -> Frame {
    let mut frame = super::tests::frame(0);
    frame.id = 1;
    frame.surface.draw(&board.view(), screen, true, |_| {});
    frame
}

fn menu_frame(nav: &Navigation, screen: Screen, id: u64) -> Frame {
    let mut frame = super::tests::frame(255);
    frame.id = id;
    frame.surface = Surface::default();
    frame.surface.menu(nav.clone(), screen, |_| {});
    frame
}

fn queue_menu(display: &mut Display, ctx: &Context, nav: &Navigation, screen: Screen) -> u64 {
    let id = display.workers.next_frame_id();
    display.queue(
        ctx,
        workers::Request {
            content: workers::Content::Menu(nav.clone()),
            dragging: false,
            screen,
            phase: 0,
            tap: None,
        },
    );
    id
}

fn start_menu_with(nav: &Navigation, screen: Screen, interval: u16) -> (Display, Context) {
    let ctx = Context::default();
    let mut display = panel();
    display.eink.interval = interval;
    let id = queue_menu(&mut display, &ctx, nav, screen);
    present(&mut display, &ctx, menu_frame(nav, screen, id), true);
    (display, ctx)
}

fn start_menu(screen: Screen, interval: u16) -> (Display, Context, Navigation) {
    let nav = Navigation::default();
    let (display, ctx) = start_menu_with(&nav, screen, interval);
    (display, ctx, nav)
}

fn present(display: &mut Display, ctx: &Context, frame: Frame, full: bool) {
    let screen = frame.surface.screen();
    display.size = [screen.width, screen.height];
    display.waiting = Some(frame);
    display.schedule(Instant::now());
    let refresh = display.active.take().unwrap();
    assert_eq!(refresh.full, full);
    assert_eq!(
        refresh.end - refresh.start,
        Duration::from_millis(if full {
            display.eink.full
        } else {
            display.eink.partial
        })
    );
    let mut refresh = Some(refresh);
    let _ = ctx.run(Default::default(), |ctx| {
        if let Some(refresh) = refresh.take() {
            display.present(ctx, refresh);
        }
    });
}

#[test]
fn merged_updates_count_only_changed_squares_and_status() {
    let ctx = Context::default();
    let screen = Screen::new(327, 407).with_status(lichess_ink::StatusLine {
        time: Some((9, 0)),
        ..Default::default()
    });
    let mut display = panel();
    display.eink.levels = 16;
    display.eink.ghost = 0;
    display.eink.panel = Panel::Monochrome;
    // Chart surfaces always report full-screen damage. Change one pixel per
    // square so any attribution to a neighbor or the strip is observable.
    let chart = |count: usize, value: u8| {
        let mut frame = super::tests::frame(0);
        let pixels = frame.surface.chart(screen);
        pixels.fill(255);
        for i in 0..count {
            let r = screen.tile(i % 8, i / 8);
            pixels[(r.bottom - 1 - screen.status_height()) * screen.width + r.right - 1] = value;
        }
        frame
    };
    present(&mut display, &ctx, chart(0, 0), true);
    for count in 1..=64 {
        present(&mut display, &ctx, chart(count, 0), false);
        assert_eq!(display.cleaning.peak_updates(), 1);
        assert_eq!(display.cleaning.status_updates(), 0);
    }
    // Both inputs quantize to black, so the display still hasn't changed.
    present(&mut display, &ctx, chart(64, 1), false);
    assert_eq!(display.cleaning.peak_updates(), 1);
    present(&mut display, &ctx, chart(0, 0), false);
    assert_eq!(display.cleaning.peak_updates(), 2);
    assert_eq!(display.cleaning.status_updates(), 0);
}

#[test]
fn level_changes_rebuild_output_without_cleaning_or_charging_unchanged_content() {
    let ctx = Context::default();
    let mut display = panel();
    let screen = Screen::new(320, 400);
    let mut board = Board::default();
    present(&mut display, &ctx, board_frame(&board, screen), true);
    board.gesture(&screen, Gesture::Tap(screen.tile(4, 6).center()));
    present(&mut display, &ctx, board_frame(&board, screen), false);
    assert!(display.cleaning.due(1));
    for levels in [2, 16] {
        let settings = ink_protocol::Settings {
            eink: EInk {
                levels,
                ..display.eink
            },
            performance: display.performance,
            ..Default::default()
        };
        assert!(display.configure(settings, false));
        present(&mut display, &ctx, board_frame(&board, screen), false);
        assert_eq!(display.cleaning.peak_updates(), 1);
        let lut = gray_lut(levels);
        assert_eq!(display.previous.len(), display.surface.pixels().len());
        assert!(
            display
                .previous
                .iter()
                .zip(display.surface.pixels())
                .all(|(pixel, &raw)| *pixel == lut[raw as usize])
        );
    }
}

#[test]
fn native_patches_invalidate_the_chart_buffer_even_without_settings_changes() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let mut display = Display::default();
    assert!(display.fast_path());
    let mut chart = super::tests::frame(255);
    chart.surface.chart(screen).fill(255);
    present(&mut display, &ctx, chart, true);
    // Chart rendering always uses the simulated panel, even in Native mode.
    display.patch_board(&ctx, &Board::default(), &screen, false);
    let mut chart = super::tests::frame(0);
    chart
        .surface
        .chart(screen)
        .copy_from_slice(display.surface.pixels());
    present(&mut display, &ctx, chart, false);
    assert!(display.previous == display.surface.pixels());
    assert_eq!(display.cleaning.peak_updates(), 0);
}

#[test]
fn active_selection_drag_promotion_and_live_play_retain_due_debt() {
    for (width, height) in [(320, 400), (400, 320)] {
        let screen = Screen::new(width, height);
        let ctx = Context::default();
        let mut display = panel();
        let mut board = Board::default();
        present(&mut display, &ctx, board_frame(&board, screen), true);
        let from = screen.tile(4, 6).center();
        let at = screen.tile(4, 4).center();
        for gesture in [
            Gesture::Tap(from),
            Gesture::Drag { from, at: from },
            Gesture::Drag { from, at },
            Gesture::Drop { from, at },
        ] {
            board.gesture(&screen, gesture);
            present(&mut display, &ctx, board_frame(&board, screen), false);
        }
        assert!(display.cleaning.due(1));
        // Live play never opens a boundary, irrespective of whose turn it is
        // or how long the clocks have left. Repeated updates cannot force one.
        for _ in 0..20 {
            present(&mut display, &ctx, board_frame(&board, screen), false);
        }
        assert!(display.cleaning.due(1));
        let mut promotion = Board::from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
        promotion.tap(&screen, screen.tile(0, 1).x, screen.tile(0, 1).y);
        promotion.tap(&screen, screen.tile(0, 0).x, screen.tile(0, 0).y);
        let frame = board_frame(&promotion, screen);
        assert!(frame.surface.dimmed_board().is_some());
        present(&mut display, &ctx, frame, false);
        assert!(display.cleaning.due(1));
    }
}

#[test]
fn navigation_keeps_residue_and_cleans_only_at_a_due_boundary() {
    let ctx = Context::default();
    let mut lab = Lab {
        display: panel(),
        ..Default::default()
    };
    lab.display.eink.interval = 50;
    let screen = Screen::new(320, 400);
    present(
        &mut lab.display,
        &ctx,
        board_frame(&lab.board, screen),
        true,
    );
    let (x, y) = screen.tile(4, 6).center();
    lab.board.tap(&screen, x, y);
    present(
        &mut lab.display,
        &ctx,
        board_frame(&lab.board, screen),
        false,
    );
    let residue = lab.display.previous.clone();
    let peak = lab.display.cleaning.peak_updates();
    let texture = lab.display.texture.as_ref().unwrap().id();
    assert!(peak > 0);
    lab.puzzle_fixture();
    assert_eq!(lab.display.previous, residue);
    assert_eq!(lab.display.cleaning.peak_updates(), peak);
    assert_eq!(lab.display.texture.as_ref().unwrap().id(), texture);
    present(
        &mut lab.display,
        &ctx,
        board_frame(&lab.board, screen),
        false,
    );
    assert!(lab.display.boundary.is_none());
    assert!(lab.display.cleaning.peak_updates() >= peak);
    lab.display.eink.interval = 1;
    lab.board = Board::default();
    lab.reset_analysis_page();
    present(
        &mut lab.display,
        &ctx,
        board_frame(&lab.board, screen),
        true,
    );
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
    assert!(lab.display.boundary.is_none());
    present(
        &mut lab.display,
        &ctx,
        board_frame(&lab.board, screen),
        false,
    );
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
}

#[test]
fn redraw_is_not_cleaning_and_cancellation_does_not_spend_debt() {
    let ctx = Context::default();
    let mut display = panel();
    present(&mut display, &ctx, super::tests::frame(255), true);
    present(&mut display, &ctx, super::tests::frame(0), false);
    // First white-to-black transition at 20% strength; held updates keep it.
    let residue = optics::displayed(256, 20, 255, 255, 0, 0);
    assert_eq!(residue, 51);
    assert_eq!(display.previous[4..], [residue; 4]);
    display.redraw = true;
    present(&mut display, &ctx, super::tests::frame(0), false);
    assert_eq!(display.previous[4..], [residue; 4]);
    assert_eq!(display.board_uploads(), (1, 2 * 4 * 4));
    display.session_boundary();
    // These tiny chart frames have no board squares, so use an explicit request.
    display.cleaning.request_clean();
    display.waiting = Some(super::tests::frame(0));
    display.schedule(Instant::now());
    assert!(display.active.as_ref().unwrap().full);
    display.invalidate_pending();
    assert_eq!(display.previous[4..], [residue; 4]);
    assert!(display.cleaning.should_clean(0, false));
    present(&mut display, &ctx, super::tests::frame(0), true);
    assert_eq!(display.previous[4..], [0; 4]);
    display.clear();
    present(&mut display, &ctx, super::tests::frame(0), false);
    // Cache invalidation did not manufacture a new cleaning request.
    assert!(!display.cleaning.should_clean(0, false));
}

#[test]
fn cache_resets_preserve_debt_and_do_not_count_unchanged_repaints() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let mut display = panel();
    let mut board = Board::default();
    present(&mut display, &ctx, board_frame(&board, screen), true);
    let (x, y) = screen.tile(4, 6).center();
    board.tap(&screen, x, y);
    present(&mut display, &ctx, board_frame(&board, screen), false);
    let peak = display.cleaning.peak_updates();
    let residue = display.previous.clone();
    assert!(peak > 0);
    display.clear();
    assert_eq!(display.cleaning.peak_updates(), peak);
    present(&mut display, &ctx, board_frame(&board, screen), false);
    assert_eq!(display.cleaning.peak_updates(), peak);
    assert_eq!(display.previous, residue);
    assert_eq!(display.board_uploads(), (1, 320 * 400 * 4));
}

#[test]
fn resume_and_manual_refresh_work_when_routine_cleaning_is_disabled() {
    let ctx = Context::default();
    let mut display = panel();
    display.eink.interval = 0;
    present(&mut display, &ctx, super::tests::frame(255), true);
    present(&mut display, &ctx, super::tests::frame(0), false);
    display.pause();
    display.resume();
    present(&mut display, &ctx, super::tests::frame(0), true);
    present(&mut display, &ctx, super::tests::frame(255), false);
    display.configure(
        ink_protocol::Settings {
            eink: display.eink,
            performance: display.performance,
            ..Default::default()
        },
        true,
    );
    present(&mut display, &ctx, super::tests::frame(255), true);
    assert_eq!(display.previous[4..], [255; 4]);
}

#[test]
fn timed_status_ticks_do_not_damage_or_clean_the_board() {
    for (width, height) in [(320, 400), (400, 320)] {
        let ctx = Context::default();
        let mut display = panel();
        let board = Board::default();
        for minute in 0..20 {
            let screen = Screen::new(width, height).with_status(lichess_ink::StatusLine {
                time: Some((9, minute)),
                ..Default::default()
            });
            present(&mut display, &ctx, board_frame(&board, screen), minute == 0);
            if minute > 0 {
                assert!(
                    display
                        .regions
                        .iter()
                        .all(|r| r.bottom <= screen.status_height())
                );
            }
        }
        assert_eq!(display.cleaning.peak_updates(), 0);
        assert_eq!(display.cleaning.status_updates(), 19);
    }
}

// Feed the real event loop, but complete its panel snapshots synchronously so
// these tests do not depend on worker scheduling or wall-clock refresh delays.
fn lab_frame(lab: &mut Lab, ctx: &Context, events: Vec<Event>) -> FullOutput {
    lab.dirty = false;
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 800.))),
            events,
            ..Default::default()
        },
        |ctx| lab.draw(ctx),
    )
}

fn click_lab(lab: &mut Lab, ctx: &Context, pos: Pos2) {
    for pressed in [true, false] {
        lab_frame(
            lab,
            ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

fn tap_square(lab: &mut Lab, ctx: &Context, col: usize, row: usize) {
    let screen = lab.screen();
    let (x, y) = screen.tile(col, row).center();
    let rect = lab.display.preview_rect();
    let pos = rect.min
        + rect.size()
            * vec2(
                x as f32 / screen.width as f32,
                y as f32 / screen.height as f32,
            );
    click_lab(lab, ctx, pos);
}

fn complete_lab(lab: &mut Lab, ctx: &Context, full: bool) {
    let frame = board_frame(&lab.board, lab.screen());
    present(&mut lab.display, ctx, frame, full);
    // The synthetic completion has no UI shapes. Restore the preview's hit
    // targets before the next pointer press, as the real event loop does.
    lab_frame(lab, ctx, vec![]);
}

fn untimed_lab(device: Device) -> (Lab, Context) {
    let ctx = Context::default();
    let mut lab = Lab {
        device,
        fixture: true,
        display: panel(),
        ..Default::default()
    };
    lab.display.eink.interval = Preset::Libra2.eink().interval;
    complete_lab(&mut lab, &ctx, true);
    lab_frame(&mut lab, &ctx, vec![]);
    lab_frame(&mut lab, &ctx, vec![]);
    (lab, ctx)
}

#[test]
fn untimed_move_cleans_due_debt_but_selection_does_not() {
    for device in [Device::Libra2, Device::Sage] {
        let (mut lab, ctx) = untimed_lab(device);
        // Repeated selection/deselection reaches the preset threshold without
        // a move. None of these interactions may clean while the piece is held.
        for _ in 0..3 {
            tap_square(&mut lab, &ctx, 4, 6);
            complete_lab(&mut lab, &ctx, false);
        }
        assert!(lab.display.cleaning.due(lab.display.eink.interval));
        tap_square(&mut lab, &ctx, 4, 4);
        assert_eq!(lab.board.progress(), (1, 1));
        complete_lab(&mut lab, &ctx, true);
        assert_eq!(lab.display.cleaning.peak_updates(), 0);
        assert_eq!(lab.display.previous, lab.board.render(&lab.screen()));
        assert!(lab.display.boundary.is_none());
        complete_lab(&mut lab, &ctx, false);
    }
}

#[test]
fn untimed_moves_do_not_clean_below_threshold_or_when_disabled() {
    for threshold in [0, Preset::Colour.eink().interval] {
        let (mut lab, ctx) = untimed_lab(Device::Libra2);
        lab.display.eink.interval = threshold;
        tap_square(&mut lab, &ctx, 4, 6);
        complete_lab(&mut lab, &ctx, false);
        tap_square(&mut lab, &ctx, 4, 4);
        complete_lab(&mut lab, &ctx, false);
        assert_eq!(lab.board.progress(), (1, 1));
        assert!(lab.display.cleaning.peak_updates() > 0);
        assert!(lab.display.boundary.is_none());
    }
}

#[test]
fn puzzle_completion_cleans_but_wrong_moves_do_not() {
    for wrong in [false, true] {
        let (mut lab, ctx) = untimed_lab(Device::Libra2);
        lab.display.eink.interval = 1;
        lab.puzzle_fixture();
        complete_lab(&mut lab, &ctx, false);
        lab_frame(&mut lab, &ctx, vec![]);
        if wrong {
            tap_square(&mut lab, &ctx, 0, 6); // a2
            complete_lab(&mut lab, &ctx, false);
            tap_square(&mut lab, &ctx, 1, 5); // b3: legal but incorrect
            assert_eq!(lab.board.status(), Status::Retry);
            complete_lab(&mut lab, &ctx, false);
            assert!(lab.display.boundary.is_none());
        }
        tap_square(&mut lab, &ctx, 0, 6); // a2
        complete_lab(&mut lab, &ctx, false);
        tap_square(&mut lab, &ctx, 4, 2); // e6, with automatic opponent reply
        complete_lab(&mut lab, &ctx, true);
        tap_square(&mut lab, &ctx, 5, 1); // f7
        complete_lab(&mut lab, &ctx, false);
        tap_square(&mut lab, &ctx, 5, 0); // f8, puzzle complete
        assert_eq!(
            lab.board.status(),
            if wrong {
                Status::FinishedAfterFailure
            } else {
                Status::Solved
            }
        );
        complete_lab(&mut lab, &ctx, true);
        assert_eq!(lab.display.cleaning.peak_updates(), 0);
        assert_eq!(lab.display.previous, lab.board.render(&lab.screen()));
    }
}

#[test]
fn revealed_puzzle_can_clean_at_completion() {
    let (mut lab, ctx) = untimed_lab(Device::Libra2);
    lab.display.eink.interval = 1;
    lab.puzzle_fixture();
    complete_lab(&mut lab, &ctx, false);
    assert!(lab.board.reveal());
    lab.display.untimed_boundary();
    lab.dirty = true;
    assert_eq!(lab.board.status(), Status::FinishedAfterFailure);
    complete_lab(&mut lab, &ctx, true);
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
}

#[test]
fn promotion_waits_for_a_choice_before_cleaning() {
    let (mut lab, ctx) = untimed_lab(Device::Libra2);
    lab.display.eink.interval = 1;
    lab.board = Board::from_fen("7k/P7/8/8/8/8/7p/K7 w - - 0 1").unwrap();
    lab.reset_analysis_page();
    lab.dirty = true;
    complete_lab(&mut lab, &ctx, false);
    lab_frame(&mut lab, &ctx, vec![]);
    tap_square(&mut lab, &ctx, 0, 1);
    complete_lab(&mut lab, &ctx, false);
    tap_square(&mut lab, &ctx, 0, 0);
    assert_eq!(lab.board.progress(), (0, 0));
    complete_lab(&mut lab, &ctx, false);
    assert!(lab.display.surface.dimmed_board().is_some());
    tap_square(&mut lab, &ctx, 0, 1); // knight promotion
    assert_eq!(lab.board.progress(), (1, 1));
    complete_lab(&mut lab, &ctx, true);
    assert!(lab.display.surface.dimmed_board().is_none());
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
}

#[test]
fn a_queued_next_selection_is_preserved_and_revokes_post_move_cleaning() {
    let (mut lab, ctx) = untimed_lab(Device::Libra2);
    lab.display.eink.interval = 1;
    tap_square(&mut lab, &ctx, 4, 6);
    complete_lab(&mut lab, &ctx, false);
    tap_square(&mut lab, &ctx, 4, 4);
    let at = lab.screen().tile(4, 1).center();
    lab.display
        .input
        .push(Gesture::Tap(at), Instant::now(), Duration::ZERO);
    // Reopening an untimed opportunity must not clear the queued tap.
    lab.display.untimed_boundary();
    lab_frame(&mut lab, &ctx, vec![]);
    assert!(lab.display.boundary.is_none());
    let frame = board_frame(&lab.board, lab.screen());
    assert_eq!(frame.surface.selection(), Some(lab.screen().tile(4, 1)));
    present(&mut lab.display, &ctx, frame, false);
    assert!(lab.display.cleaning.due(1));
}

#[test]
fn old_waiting_and_in_flight_frames_cannot_use_or_consume_an_untimed_opportunity() {
    for in_flight in [false, true] {
        let ctx = Context::default();
        let screen = Screen::new(320, 400);
        let mut display = panel();
        let mut board = Board::default();
        present(&mut display, &ctx, board_frame(&board, screen), true);
        let (x, y) = screen.tile(4, 6).center();
        board.tap(&screen, x, y);
        present(&mut display, &ctx, board_frame(&board, screen), false);
        display.queue(
            &ctx,
            workers::Request {
                content: workers::Content::Board(board.view()),
                dragging: false,
                screen,
                phase: 0,
                tap: None,
            },
        );
        display.waiting = Some(board_frame(&board, screen));
        if in_flight {
            display.schedule(Instant::now());
        }
        display.untimed_boundary();
        display.schedule(Instant::now());
        let refresh = display.active.take().unwrap();
        assert!(!refresh.full);
        let mut refresh = Some(refresh);
        let _ = ctx.run(Default::default(), |ctx| {
            if let Some(refresh) = refresh.take() {
                display.present(ctx, refresh);
            }
        });
        let (x, y) = screen.tile(4, 4).center();
        board.tap(&screen, x, y);
        let mut frame = board_frame(&board, screen);
        frame.id = display.workers.next_frame_id();
        present(&mut display, &ctx, frame, true);
        assert_eq!(display.cleaning.peak_updates(), 0);
    }
}

#[test]
fn settled_page_change_cleans_due_ui_debt_once() {
    use lichess_ink::{Page, navigation};
    let screen = Screen::new(1264, 1680);
    let (mut display, ctx, mut nav) = start_menu(screen, 3);
    let bar = navigation::bounds(screen);
    let preferences = (screen.width - 183, bar.center().1);
    for step in 0..3 {
        if step % 2 == 0 {
            assert!(nav.press(&screen, preferences));
        } else {
            assert!(nav.release_pressed());
        }
        let id = queue_menu(&mut display, &ctx, &nav, screen);
        present(&mut display, &ctx, menu_frame(&nav, screen, id), false);
    }
    assert_eq!(display.cleaning.peak_updates(), 0);
    assert!(display.cleaning.ui_due(3));
    let residue = display.previous.clone();
    let play = Navigation::from(Page::Play);
    let id = queue_menu(&mut display, &ctx, &play, screen);
    assert!(display.ui_opportunity.is_some());
    present(&mut display, &ctx, menu_frame(&play, screen, id), true);
    assert_eq!(display.cleaning.ui_peak_updates(), 0);
    assert_eq!(display.cleaning.peak_updates(), 0);
    assert_eq!(display.cleaning.status_updates(), 0);
    assert!(display.ui_opportunity.is_none());
    assert_eq!(
        display.previous,
        menu_frame(&play, screen, 0).surface.pixels()
    );
    assert_ne!(residue, display.previous);
    // A second identical settled scene does not renew or repeat the clean.
    let id = queue_menu(&mut display, &ctx, &play, screen);
    present(&mut display, &ctx, menu_frame(&play, screen, id), false);
}

#[test]
fn repeated_pairing_and_clock_updates_keep_ui_debt() {
    use lichess_ink::{StatusLine, navigation};
    let screen = Screen::new(1264, 1680);
    let mut nav = Navigation::default();
    let (mut display, ctx) = start_menu_with(&nav, screen, 1);
    for code in ["K0B0123ABC", "ABCD123456", "ABCDEF1234"] {
        nav.pairing(lichess_ink::account::PairingCard::new(code).unwrap());
        let id = queue_menu(&mut display, &ctx, &nav, screen);
        present(&mut display, &ctx, menu_frame(&nav, screen, id), false);
    }
    assert_eq!(display.cleaning.peak_updates(), 0);
    assert!(display.cleaning.ui_due(1));
    let peak = display.cleaning.ui_peak_updates();
    nav.pairing(lichess_ink::account::PairingCard::new("12345ABCDE").unwrap());
    let id = queue_menu(&mut display, &ctx, &nav, screen);
    present(&mut display, &ctx, menu_frame(&nav, screen, id), false);
    assert!(display.cleaning.ui_peak_updates() >= peak);
    assert!(display.cleaning.ui_due(1));

    let timed = |minute| {
        Screen::new(1264, 1680).with_status(StatusLine {
            time: Some((9, minute)),
            ..Default::default()
        })
    };
    let (mut display, ctx, mut nav) = start_menu(timed(0), 1);
    let bar = navigation::bounds(screen);
    let preferences = (screen.width - 183, bar.center().1);
    assert!(nav.press(&screen, preferences));
    let id = queue_menu(&mut display, &ctx, &nav, timed(0));
    present(&mut display, &ctx, menu_frame(&nav, timed(0), id), false);
    assert!(nav.release_pressed());
    let id = queue_menu(&mut display, &ctx, &nav, timed(0));
    present(&mut display, &ctx, menu_frame(&nav, timed(0), id), false);
    assert!(display.cleaning.ui_due(1));
    let peak = display.cleaning.ui_peak_updates();
    let id = queue_menu(&mut display, &ctx, &nav, timed(1));
    present(&mut display, &ctx, menu_frame(&nav, timed(1), id), false);
    assert_eq!(display.cleaning.ui_peak_updates(), peak);
    assert_eq!(display.cleaning.status_updates(), 1);
    assert!(display.cleaning.ui_due(1));
}

#[test]
fn skipped_round_trip_stale_frame_and_cancellation_do_not_flash() {
    use lichess_ink::{Page, navigation};
    let screen = Screen::new(1264, 1680);
    let bar = navigation::bounds(screen);
    let preferences = (screen.width - 183, bar.center().1);
    let (mut display, ctx, mut nav) = start_menu(screen, 1);
    assert!(nav.press(&screen, preferences));
    let id = queue_menu(&mut display, &ctx, &nav, screen);
    present(&mut display, &ctx, menu_frame(&nav, screen, id), false);
    assert!(display.cleaning.ui_due(1));
    let peak = display.cleaning.ui_peak_updates();
    // Home -> Play -> Home before any intermediate frame is displayed: the
    // destination matches the last displayed scene, so no flash is eligible.
    let play = Navigation::from(Page::Play);
    let first = queue_menu(&mut display, &ctx, &play, screen);
    let home = Navigation::default();
    let _second = queue_menu(&mut display, &ctx, &home, screen);
    assert!(display.ui_opportunity.is_some());
    // The older Play frame is below the cutoff and neither uses nor consumes it.
    present(&mut display, &ctx, menu_frame(&play, screen, first), false);
    assert!(display.ui_opportunity.is_some());
    assert!(display.cleaning.ui_peak_updates() >= peak);
    // A cancelled eligible frame leaves debt and drops the opportunity.
    let id = queue_menu(&mut display, &ctx, &home, screen);
    display.waiting = Some(menu_frame(&home, screen, id));
    display.schedule(Instant::now());
    assert!(display.active.as_ref().unwrap().full);
    display.invalidate_pending();
    assert!(display.ui_opportunity.is_none());
    assert!(display.requested_scene.is_none());
    assert!(display.cleaning.ui_peak_updates() >= peak);
    assert!(display.cleaning.ui_due(1));
    // After invalidation the same destination is not a menu-to-menu transition.
    let id = queue_menu(&mut display, &ctx, &home, screen);
    assert!(display.ui_opportunity.is_none());
    present(&mut display, &ctx, menu_frame(&home, screen, id), false);
    assert!(display.cleaning.ui_peak_updates() >= peak);

    // A cache-invalidating redraw of unchanged menu pixels adds no UI debt.
    let (mut display, ctx, nav) = start_menu(screen, 1);
    display.redraw = true;
    present(&mut display, &ctx, menu_frame(&nav, screen, 1), false);
    assert_eq!(display.cleaning.ui_peak_updates(), 0);
    assert_eq!(display.cleaning.peak_updates(), 0);
}

#[test]
fn raw_and_queued_input_revoke_ui_cleaning_before_submission() {
    use lichess_ink::Page;
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let home = Navigation::default();
    let play = Navigation::from(Page::Play);
    for delayed in [false, true] {
        let (mut display, _) = start_menu_with(&home, screen, 1);
        let mut damage = RefreshDamage::default();
        damage.include_ui_cell(63);
        display.cleaning.presented(damage, false);
        let id = queue_menu(&mut display, &ctx, &play, screen);
        assert!(display.ui_opportunity.is_some());
        display.waiting = Some(menu_frame(&play, screen, id));
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(320., 400.));
        display.viewport = Some(rect);
        let pos = rect.center();
        if delayed {
            display
                .input
                .push(Gesture::Tap((4, 4)), Instant::now(), Duration::from_secs(1));
        }
        let events = if delayed {
            vec![]
        } else {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        let _ = ctx.run(
            RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    display.show(ui);
                });
            },
        );
        assert!(display.ui_opportunity.is_none());
        assert!(!display.active.as_ref().unwrap().full);
        assert!(display.cleaning.ui_due(1));
        display.invalidate_pending();
    }
}

#[test]
fn ui_grid_handles_bottom_right_odd_sizes_and_status_separately() {
    use lichess_ink::{StatusLine, navigation};
    for status in [false, true] {
        let base = Screen::new(321, 401);
        let screen = if status {
            base.with_status(StatusLine {
                time: Some((9, 0)),
                ..Default::default()
            })
        } else {
            base
        };
        let (mut display, ctx, mut nav) = start_menu(screen, 3);
        let bar = navigation::bounds(screen);
        let quit = (
            screen.width - screen.width.min(screen.height) * 56 / 1264,
            bar.center().1,
        );
        for step in 0..3 {
            if step % 2 == 0 {
                assert!(nav.press(&screen, quit));
            } else {
                assert!(nav.release_pressed());
            }
            let id = queue_menu(&mut display, &ctx, &nav, screen);
            present(&mut display, &ctx, menu_frame(&nav, screen, id), false);
        }
        assert_eq!(display.cleaning.peak_updates(), 0);
        assert_eq!(display.cleaning.ui_peak_updates(), 3);
        assert!(display.cleaning.ui_due(3));
        if status {
            let next = base.with_status(StatusLine {
                time: Some((9, 1)),
                ..Default::default()
            });
            let id = queue_menu(&mut display, &ctx, &nav, next);
            present(&mut display, &ctx, menu_frame(&nav, next, id), false);
            assert_eq!(display.cleaning.ui_peak_updates(), 3);
            assert_eq!(display.cleaning.status_updates(), 1);
        }
    }
}

#[test]
fn pointer_and_delayed_input_revoke_a_boundary_before_submission() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let board = Board::default();
    let mut display = panel();
    present(&mut display, &ctx, board_frame(&board, screen), true);
    let mut selected = Board::default();
    let (x, y) = screen.tile(4, 6).center();
    selected.tap(&screen, x, y);
    present(&mut display, &ctx, board_frame(&selected, screen), false);
    for delayed in [false, true] {
        display.session_boundary();
        display.waiting = Some(board_frame(&board, screen));
        let rect = Rect::from_min_size(pos2(10., 10.), vec2(320., 400.));
        display.viewport = Some(rect);
        let pos = rect.center();
        if delayed {
            display
                .input
                .push(Gesture::Tap((x, y)), Instant::now(), Duration::from_secs(1));
        }
        let events = if delayed {
            vec![]
        } else {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        let _ = ctx.run(
            RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    display.show(ui);
                });
            },
        );
        assert!(display.boundary.is_none());
        assert!(!display.active.as_ref().unwrap().full);
        display.invalidate_pending();
        assert!(display.cleaning.due(1));
    }
    display.session_boundary();
    display.waiting = Some(board_frame(&board, screen));
    display.schedule(Instant::now());
    assert!(display.active.as_ref().unwrap().full);
    display.invalidate_pending();
    assert!(display.cleaning.due(1));
    display.session_boundary();
    present(&mut display, &ctx, board_frame(&board, screen), true);
    assert_eq!(display.cleaning.peak_updates(), 0);
}
