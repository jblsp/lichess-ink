use super::setup::Side;
use super::*;
use crate::keyboard::Key::{Backspace, Char, Done};
use crate::{Application, Page, StatusLine, Surface};
use shakmaty::Square::{self, *};

fn start_game(game: &mut OverTheBoard, s: Screen, now: Instant) {
    let layout = setup::Layout::new(s, game.setup.unwrap());
    assert_eq!(
        game.gesture(s, Gesture::Tap(layout.start.center()), now).1,
        Some(BoardAction::GameStarted)
    );
    assert!(game.started && game.setup.is_none());
}

fn play(game: &mut OverTheBoard, s: Screen, now: Instant, from: Square, to: Square) {
    let point = |sq| s.for_game().square(sq).center();
    let event = game
        .gesture(
            s,
            Gesture::Drop {
                from: point(from),
                at: point(to),
            },
            now,
        )
        .0;
    assert!(matches!(event, Some(MoveEvent::Played(..))));
}
fn button(game: &mut OverTheBoard, s: Screen, now: Instant, i: usize) {
    game.gesture(
        s,
        Gesture::Tap(analysis::Layout::new(s).button(i).center()),
        now,
    );
}
fn setup_tap(game: &mut OverTheBoard, s: Screen, t: Instant, action: SetupHit) {
    let layout = setup::Layout::new(s, game.setup.unwrap());
    let point = layout.button(action).unwrap().target.center();
    assert_eq!(game.capture(s, point).0, Hit::Setup(action));
    game.gesture(s, Gesture::Tap(point), t);
}

#[test]
fn dismissing_setup_keeps_the_board_and_only_start_replaces_a_game() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut app = Application {
        navigation: Page::Play.into(),
        ..Default::default()
    };
    let open = Gesture::Tap(crate::navigation::content_bounds(s).center());
    app.gesture(&s, open);
    assert!(app.game.needs_setup());
    let layout = setup::Layout::new(s, app.game.setup.unwrap());
    assert_eq!(
        app.gesture(&s, Gesture::Tap(layout.frame.close.target.center())),
        crate::Interaction::Game(None)
    );
    assert!(app.navigation.shows_game());
    assert!(app.game.setup.is_none());
    for sq in [A8, H8, A1, H1, E4] {
        let at = s.for_game().square(sq).center();
        let press = app.begin_press(s, at);
        assert!(!press.token.is_board());
        app.deliver(&s, press.token, Gesture::Tap(at));
        assert!(app.game.setup.is_some());
        assert_eq!(app.game.board.progress(), (0, 0));
        app.gesture(&s, Gesture::Tap(layout.frame.close.target.center()));
    }
    button(&mut app.game, s, t, 6);
    assert_eq!(app.game.overlay(), Some(Overlay::Menu { can_draw: false }));
    app.gesture(&s, Gesture::Tap(render::short_menu(s).rows()[3].center()));
    assert_eq!(app.navigation.page(), Page::Play);
    assert_eq!(app.game.save_revision, 0);
    app.gesture(&s, open);
    assert!(app.game.setup.is_some());
    let game = &mut app.game;
    use SetupHit::*;
    for action in [
        Toggle,
        Minutes(true),
        Minutes(true),
        Minutes(false),
        Increment(true),
        Increment(true),
        Increment(false),
    ] {
        setup_tap(game, s, t, action);
    }
    start_game(game, s, t);
    let base = Duration::from_secs(660);
    assert_eq!(game.times, [base; 2]);
    assert_eq!(game.control.increment, 1);
    play(game, s, t, E2, E4);
    play(game, s, t, D7, D5);
    assert_eq!(game.times, [base; 2]);
    let t = t + Duration::from_millis(3250);
    play(game, s, t, E4, D5);
    assert_eq!(game.times, [base - Duration::from_millis(2250), base]);
    let pos = game.board.fen();
    button(game, s, t, 6);
    let new_game = Gesture::Tap(render::menu(s).rows()[0].center());
    game.gesture(s, new_game, t);
    assert_eq!(game.setup, Some(Draft::new(game.control, false)));
    assert!(game.wait(t).is_none());
    setup_tap(game, s, t, Toggle);
    setup_tap(game, s, t, SetupHit::Side(setup::Side::Black));
    let t = t + START * 3;
    setup_tap(game, s, t, Close);
    assert_eq!(game.board.fen(), pos);
    assert!(!game.board.flipped);
    assert!(game.control.enabled);
    assert_eq!(game.times[1], base);
    assert!(game.wait(t).is_some());
    button(game, s, t, 1);
    assert_eq!(game.times, [base; 2]);
    button(game, s, t, 6);
    game.gesture(s, new_game, t);
    setup_tap(game, s, t, Toggle);
    start_game(game, s, t);
    assert_eq!(game.board.progress(), (0, 0));
    assert!(!game.view().info.timed);
    play(game, s, t, E2, E4);
    play(game, s, t, D7, D5);
    assert!(game.wait(t).is_none());
    assert!(!game.tick(t + START * 100));
    play(game, s, t + START * 100, E4, D5);
    assert!(!game.finished());
}

#[test]
fn timeout_replaces_global_preferences_and_cancels_held_input() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        game: OverTheBoard::configured(TimeControl {
            enabled: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    play(&mut app.game, s, t, E2, E4);
    play(&mut app.game, s, t, D7, D5);
    button(&mut app.game, s, t, 6);
    app.gesture(&s, Gesture::Tap(render::menu(s).rows()[2].center()));
    assert!(app.tick_game(t + Duration::from_secs(1)));
    assert!(app.navigation.preferences_open());
    let point = s.content_bounds().center();
    let press = app.begin_press(s, point);
    assert!(!press.token.is_board());
    assert!(app.tick_game(t + START));
    assert!(!app.navigation.preferences_open());
    assert!(!app.press_valid(s, &press.token));
    assert_eq!(
        app.game.overlay(),
        Some(Overlay::Result(Finish::Timeout(Color::Black)))
    );
}

fn key_tap(game: &mut OverTheBoard, s: Screen, t: Instant, key: keyboard::Key) {
    let panel = keyboard::Keyboard::number_pad().panel(s);
    let point = panel.key_region(key).unwrap().center();
    assert_eq!(game.capture(s, point).0, Hit::Key(key));
    game.gesture(s, Gesture::Tap(point), t);
}

#[test]
fn keypad_validates_both_fields_and_starts_with_the_visible_values() {
    use SetupHit::{Field, Start};
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    let mut game = OverTheBoard::default();
    assert_eq!(
        game.control,
        TimeControl {
            enabled: false,
            minutes: 10,
            increment: 0
        }
    );
    assert_eq!(game.setup.unwrap().label(), "Start Game");
    setup_tap(&mut game, s, t, SetupHit::Toggle);
    assert_eq!(game.setup.unwrap().label(), "Start Rapid Game");
    setup_tap(&mut game, s, t, Field(setup::Field::Minutes));
    key_tap(&mut game, s, t, Backspace);
    let layout = setup::Layout::new(s, game.setup.unwrap());
    assert!(layout.button(Start).is_none());
    game.gesture(s, Gesture::Tap(layout.start.center()), t);
    assert!(!game.started);
    key_tap(&mut game, s, t, Char('0'));
    assert!(game.setup.unwrap().value().is_none());
    key_tap(&mut game, s, t, Char('1'));
    assert_eq!(game.setup.unwrap().label(), "Start Bullet Game");
    let layout = setup::Layout::new(s, game.setup.unwrap());
    assert!(layout.button(SetupHit::Minutes(false)).is_none());
    key_tap(&mut game, s, t, Char('0'));
    assert_eq!(game.setup.unwrap().label(), "Start Rapid Game");

    setup_tap(&mut game, s, t, Field(setup::Field::Increment));
    for _ in 0..3 {
        key_tap(&mut game, s, t, Char('9'));
    }
    assert!(game.setup.unwrap().value().is_none());
    key_tap(&mut game, s, t, Backspace);
    assert_eq!(game.setup.unwrap().label(), "Start Classical Game");
    start_game(&mut game, s, t);
    assert_eq!(game.times, [Duration::from_secs(600); 2]);
    assert_eq!(game.control.increment, 99);
}

#[test]
fn side_selects_the_bottom_player_only_at_start_and_resuming_keeps_the_seats() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut game = OverTheBoard::default();
    assert_eq!(game.setup.unwrap().side, Side::White);
    for side in [Side::Black, Side::White, Side::Random] {
        let before = game.board.flipped;
        setup_tap(&mut game, s, t, SetupHit::Side(side));
        assert_eq!(game.setup.unwrap().side, side);
        assert_eq!(game.board.flipped, before);
        start_game(&mut game, s, t);
        let flipped = game.board.flipped;
        if side != Side::Random {
            assert_eq!(flipped, side == Side::Black);
        }
        assert_eq!(game.board.position().turn(), Color::White);
        game.exit();
        game.open(t);
        assert_eq!(game.board.flipped, flipped);
        button(&mut game, s, t, 6);
        game.gesture(s, Gesture::Tap(render::menu(s).rows()[0].center()), t);
        assert_eq!(
            game.setup.unwrap().side,
            if flipped { Side::Black } else { Side::White }
        );
    }
}

#[test]
fn side_buttons_cancel_when_a_press_crosses_to_a_neighbor() {
    let s = Screen::new(758, 1024);
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        ..Default::default()
    };
    let layout = setup::Layout::new(s, app.game.setup.unwrap());
    let black = layout.side_button(Side::Black);
    let edge = (black.x, black.bottom - 1);
    let mut press = app.begin_press(s, edge);
    assert_eq!(
        app.game.pressed,
        Some(Hit::Setup(SetupHit::Side(Side::Black)))
    );
    let random = layout.side_button(Side::Random).center();
    assert!(!app.update_press(s, &mut press, Some(random)));
    assert!(!app.update_press(s, &mut press, Some(edge)));
    app.deliver(&s, press.token, Gesture::Tap(edge));
    assert_eq!(app.game.setup.unwrap().side, Side::White);
}

#[test]
fn tapping_the_active_field_closes_the_pad_and_commits_only_valid_input() {
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    let mut game = OverTheBoard::default();
    setup_tap(&mut game, s, t, SetupHit::Toggle);
    for field in [setup::Field::Minutes, setup::Field::Increment] {
        for key in [Char('7'), Backspace] {
            setup_tap(&mut game, s, t, SetupHit::Field(field));
            key_tap(&mut game, s, t, key);
            setup_tap(&mut game, s, t, SetupHit::Field(field));
            assert!(game.overlay().unwrap().keyboard(s).is_none());
        }
    }
    start_game(&mut game, s, t);
    assert_eq!((game.control.minutes, game.control.increment), (7, 7));
}

#[test]
fn dismissing_the_pad_discards_the_edit_and_keeps_setup_open() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        ..Default::default()
    };
    setup_tap(&mut app.game, s, t, SetupHit::Toggle);
    let original = app.game.setup;
    setup_tap(&mut app.game, s, t, SetupHit::Field(setup::Field::Minutes));
    let panel = keyboard::Keyboard::number_pad().panel(s);
    let one = panel.key_region(Char('1')).unwrap().center();
    let mut press = app.begin_press(s, one);
    assert!(!app.update_press(s, &mut press, Some(panel.bounds.center())));
    assert!(!app.update_press(s, &mut press, Some(one)));
    app.deliver(&s, press.token, Gesture::Tap(one));
    assert_eq!(app.game.setup.unwrap().value().unwrap().minutes, 10);
    key_tap(&mut app.game, s, t, Char('2'));
    assert_eq!(app.game.setup.unwrap().value().unwrap().minutes, 2);
    let stale = app.begin_press(s, one);
    assert_eq!(
        app.dismiss_overlay(),
        Some(crate::NavigationAction::OverlayChanged)
    );
    assert!(app.navigation.shows_game());
    assert!(!app.press_valid(s, &stale.token));
    assert_eq!(app.game.setup, original);
    assert_eq!(
        app.dismiss_overlay(),
        Some(crate::NavigationAction::OverlayChanged)
    );
    assert!(app.navigation.shows_game());
    assert!(app.game.overlay().is_none());
}

#[test]
fn setup_limits_and_long_clocks_fit_the_player_strip() {
    for (minutes, increment, up) in [(1, 0, false), (180, 180, true)] {
        let control = TimeControl {
            enabled: true,
            minutes,
            increment,
        };
        for (w, h) in [
            (758, 1024),
            (800, 930),
            (1081, 1433),
            (1264, 1680),
            (1440, 1920),
        ] {
            let s = Screen::new(w, h).with_status(StatusLine {
                battery: Some(90),
                ..Default::default()
            });
            let layout = setup::Layout::new(s, Draft::new(control, false));
            assert!(layout.button(SetupHit::Minutes(up)).is_none());
            assert!(layout.button(SetupHit::Increment(up)).is_none());
            let mut game = OverTheBoard::configured(control);
            game.times[0] = Duration::from_secs(60 * 1234 + 56);
            let mut frame = Surface::default();
            frame.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
            let board = s.for_game().board_bounds();
            let unit = |n| crate::ui::unit(s, n);
            let footer = analysis::Layout::new(s).footer;
            let x = unit(52);
            for (cx, cy) in [
                (x, (s.status_height() + board.y) / 2),
                (w - x, (board.bottom + footer.y) / 2),
            ] {
                let area = Region {
                    x: cx - unit(25),
                    right: cx + unit(25),
                    y: cy - unit(36),
                    bottom: cy + unit(36),
                };
                assert!(
                    area.rows(w).any(|r| frame.pixels()[r].contains(&0)),
                    "{w}, {minutes}"
                );
            }
        }
    }
}

#[test]
fn page_keys_review_the_active_game_without_taking_back_or_pausing() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        game: OverTheBoard::configured(TimeControl {
            enabled: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    app.game.open(t);
    play(&mut app.game, s, t, E2, E4);
    play(&mut app.game, s, t, D7, D5);
    let press = app.begin_press(s, s.for_game().square(G1).center());
    assert!(!app.step_history(1));
    assert!(app.press_valid(s, &press.token));
    assert!(app.step_history(-1));
    assert_eq!(app.game.board.progress(), (1, 2));
    assert_eq!(
        app.game.hit(s, s.for_game().square(D7).center()).0,
        Hit::Outside
    );
    app.game.tick(t + Duration::from_secs(3));
    assert_eq!(app.game.view().info.seconds, [597, 600]);
    assert!(app.step_history(1));
    assert!(!app.press_valid(s, &press.token));
    assert_eq!(app.game.board.progress(), (2, 2));
    assert_eq!(app.analysis.board().progress(), (0, 0));

    app.game.finish(Finish::CalledDraw);
    assert!(!app.history_enabled());
    assert!(!app.step_history(-1));
    app.dismiss_overlay();
    assert!(app.step_history(-1));
    assert!(app.game.finished());
    assert_eq!(app.game.board.progress(), (1, 2));
}

#[test]
fn clocks_start_after_both_openers_follow_live_play_and_pause_on_exit() {
    let mut game = OverTheBoard::configured(TimeControl {
        enabled: true,
        ..Default::default()
    });
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    game.open(t);
    play(&mut game, s, t, E2, E4);
    assert_eq!(game.wait(t), None);
    let t = t + START;
    play(&mut game, s, t, D7, D5);
    assert_eq!(game.times, [START; 2]);
    assert_eq!(game.wait(t), Some(Duration::from_secs(1)));
    let t = t + Duration::from_millis(3456);
    play(&mut game, s, t, E4, D5);
    assert_eq!(game.view().info.material, [0, 0, 0, 0, 1]);
    button(&mut game, s, t, 2);
    assert_eq!(game.board.progress(), (0, 3));
    assert_eq!(
        game.hit(s, s.for_game().square(E2).center()).0,
        Hit::Outside
    );
    let t = t + Duration::from_secs(7);
    game.tick(t);
    assert_eq!(game.view().info.seconds, [597, 593]);
    button(&mut game, s, t, 5);
    button(&mut game, s, t, 6);
    assert_eq!(
        game.gesture(s, Gesture::Tap(render::menu(s).rows()[4].center()), t)
            .1,
        Some(BoardAction::Exit)
    );
    assert!(!game.tick(t + START));
    game.open(t + START);
    assert_eq!(game.view().info.seconds, [597, 593]);
    button(&mut game, s, t + START, 1);
    assert_eq!(game.board.progress(), (2, 2));
    assert_eq!(game.times, [START; 2]);
    assert_eq!(game.view().info.material, [0; 5]);
    game.tick(t + START * 2);
    assert_eq!(game.result, Some(Finish::Timeout(Color::Black)));
    assert!(game.wait(t + START * 2).is_none());
    game.exit();
    game.open(t + START * 3);
    assert_eq!(game.board.progress(), (0, 0));
}
#[test]
fn mate_and_repetition_stop_play() {
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    let mut game = OverTheBoard::configured(TimeControl {
        enabled: true,
        ..Default::default()
    });
    for (a, b) in [(F2, F3), (E7, E5), (G2, G4), (D8, H4)] {
        play(&mut game, s, t, a, b);
    }
    assert!(game.dismiss_overlay());
    assert!(!game.dismiss_overlay());
    assert_eq!(game.result, Some(Finish::Win(Color::Black)));
    assert!(game.running.is_none());
    game.exit();
    game.open(t);
    start_game(&mut game, s, t);
    for _ in 0..4 {
        for (a, b) in [(G1, F3), (G8, F6), (F3, G1), (F6, G8)] {
            play(&mut game, s, t, a, b);
        }
    }
    assert_eq!(game.result, Some(Finish::Draw));
    let undo = Finish::Draw.dialog().action_bounds(s, 2).unwrap().center();
    game.gesture(s, Gesture::Tap(undo), t);
    assert_eq!(game.board.progress(), (15, 15));
    assert!(!game.finished());
}
#[test]
fn take_back_and_continue_undoes_the_live_move_after_mate_or_timeout() {
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    for timeout in [false, true] {
        let mut game = OverTheBoard::configured(TimeControl {
            increment: 3,
            enabled: true,
            ..Default::default()
        });
        play(&mut game, s, t, F2, F3);
        play(&mut game, s, t, E7, E5);
        let t = t + Duration::from_secs(8);
        play(&mut game, s, t, G2, G4);
        let before = game.board.fen();
        let times = game.times;
        let t = t + Duration::from_secs(4);
        if timeout {
            play(&mut game, s, t, D8, E7);
            game.tick(t + START);
            assert_eq!(game.result, Some(Finish::Timeout(Color::Black)));
        } else {
            play(&mut game, s, t, D8, H4);
            assert_eq!(game.result, Some(Finish::Win(Color::Black)));
        }
        let t = t + START * 2;
        let dialog = game.result.unwrap().dialog();
        game.gesture(s, Gesture::Tap(dialog.close_bounds(s).unwrap().center()), t);
        button(&mut game, s, t, 2);
        assert_eq!(game.board.progress(), (0, 4));
        game.gesture(s, Gesture::Tap(s.for_game().square(E1).center()), t);
        game.gesture(
            s,
            Gesture::Tap(dialog.action_bounds(s, 2).unwrap().center()),
            t,
        );
        assert_eq!(game.board.progress(), (3, 3));
        assert_eq!(game.board.fen(), before);
        assert_eq!(game.times, times);
        assert!(game.wait(t).is_some() && !game.finished());
        play(&mut game, s, t, D8, H4);
        assert_eq!(game.result, Some(Finish::Win(Color::Black)));
        let exit = game
            .result
            .unwrap()
            .dialog()
            .action_bounds(s, 3)
            .unwrap()
            .center();
        assert_eq!(
            game.gesture(s, Gesture::Tap(exit), t).1,
            Some(BoardAction::Exit)
        );
        game.open(t);
        assert!(game.needs_setup() && game.setup.is_some());
        assert_eq!(game.board.progress(), (0, 0));
    }
}

#[test]
fn called_draw_resumes_live_position_and_clocks_after_review() {
    let s = Screen::new(1264, 1680);
    let mut game = OverTheBoard::configured(TimeControl {
        enabled: true,
        ..Default::default()
    });
    let t = Instant::now();
    play(&mut game, s, t, E2, E4);
    play(&mut game, s, t, D7, D5);
    let t = t + Duration::from_millis(3250);
    button(&mut game, s, t, 2);
    button(&mut game, s, t, 6);
    let call = render::menu(s).rows()[3].center();
    game.gesture(s, Gesture::Tap(call), t);
    let dialog = Finish::CalledDraw.dialog();
    assert_eq!(game.overlay(), Some(Overlay::Result(Finish::CalledDraw)));
    assert_eq!(game.board.progress(), (2, 2));
    let times = game.times;
    assert_eq!(times[0], START - Duration::from_millis(3250));
    let t = t + START * 3;
    assert!(!game.tick(t));
    assert!(game.wait(t).is_none());
    button(&mut game, s, t, 2);
    assert_eq!(game.board.progress(), (2, 2));
    game.gesture(s, Gesture::Tap(dialog.close_bounds(s).unwrap().center()), t);
    button(&mut game, s, t, 1);
    assert_eq!(game.board.progress(), (2, 2));
    button(&mut game, s, t, 2);
    assert_eq!(game.board.progress(), (0, 2));
    for sq in [A1, H1, A8, H8, E4] {
        game.gesture(s, Gesture::Tap(s.for_game().square(sq).center()), t);
        assert_eq!(game.overlay(), Some(Overlay::Result(Finish::CalledDraw)));
        if sq != E4 {
            game.gesture(s, Gesture::Tap(dialog.close_bounds(s).unwrap().center()), t);
        }
    }
    game.gesture(
        s,
        Gesture::Tap(dialog.action_bounds(s, 2).unwrap().center()),
        t,
    );
    assert!(!game.finished());
    assert_eq!(game.board.progress(), (2, 2));
    assert_eq!(game.times, times);
    play(&mut game, s, t + Duration::from_secs(5), E4, D5);
    assert_eq!(game.times, [times[0] - Duration::from_secs(5), times[1]]);
}

#[test]
fn timeout_during_release_cannot_activate_new_game_or_leave_a_stale_contact() {
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        game: OverTheBoard::configured(TimeControl {
            enabled: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    play(&mut app.game, s, t, E2, E4);
    play(&mut app.game, s, t, D7, D5);
    let result = Finish::Timeout(Color::Black);
    let d = result.dialog();
    let new_game = d.action_bounds(s, 0).unwrap().center();
    let stale = app.begin_press(s, new_game);
    app.game.gesture(s, Gesture::Tap(new_game), t + START);
    assert_eq!(app.game.overlay(), Some(Overlay::Result(result)));
    assert!(!app.press_valid(s, &stale.token));
    let mut press = app.begin_press(s, new_game);
    assert!(!app.update_press(s, &mut press, Some(d.action_bounds(s, 1).unwrap().center())));
    app.deliver(&s, press.token, Gesture::Tap(new_game));
    assert!(app.game.finished());
    let press = app.begin_press(s, new_game);
    app.deliver(&s, press.token, Gesture::Tap(new_game));
    assert!(app.game.finished());
    start_game(&mut app.game, s, t);
    assert!(!app.game.finished());
    assert_eq!(app.game.board.progress(), (0, 0));
    assert_eq!(app.game.times, [START; 2]);
    assert_eq!(app.game.wait(t), None);
    assert!(!app.press_valid(s, &stale.token));
}

#[test]
fn analysis_receives_the_finished_line_and_preserves_settings() {
    let mut app = Application {
        navigation: Page::OverTheBoard.into(),
        game: OverTheBoard::configured(TimeControl {
            enabled: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let s = Screen::new(1264, 1680);
    let t = Instant::now();
    let mut options = app.analysis.options();
    options.show_best_move_arrows = false;
    app.analysis.set_options(options);
    for sq in [E2, E4, D7, D5, E4, D5, D8, D5] {
        app.analysis
            .gesture(&s, Gesture::Tap(s.for_analysis().square(sq).center()));
    }
    assert_eq!(app.analysis.board().progress(), (4, 4));
    for (a, b) in [(F2, F3), (E7, E5), (G2, G4), (D8, H4)] {
        play(&mut app.game, s, t, a, b);
    }
    let final_fen = app.game.board.fen();
    let dialog = Finish::Win(Color::Black).dialog();
    let p = dialog.action_bounds(s, 1).unwrap().center();
    let press = app.begin_press(s, p);
    let outcome = app.deliver(&s, press.token, Gesture::Tap(p));
    assert!(outcome.session_changed);
    assert!(app.navigation.shows_analysis());
    assert_eq!(app.analysis.options(), options);
    assert_eq!(app.analysis.board().fen(), final_fen);
    assert_eq!(app.analysis.board().progress(), (4, 4));
    assert!(app.step_history(-3));
    assert_eq!(
        app.analysis
            .board()
            .position()
            .board()
            .piece_at(F3)
            .unwrap()
            .color,
        Color::White
    );
    assert!(app.step_history(3));
    assert_eq!(app.analysis.board().fen(), final_fen);
    assert!(app.navigation.exit_analysis().is_some());
    assert!(!app.navigation.shows_board());
}

#[test]
fn flip_pieces_faces_the_turn_without_moving_the_grid_or_clocks() {
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    for flipped in [false, true] {
        let mut game = OverTheBoard::configured(TimeControl {
            enabled: true,
            ..Default::default()
        });
        game.board.flipped = flipped;
        button(&mut game, s, t, 6);
        game.gesture(s, Gesture::Tap(render::menu(s).rows()[1].center()), t);
        let dialog = render::PreferencesLayout::new(s);
        assert_eq!(game.preferences, OtbPreferences::default());
        game.gesture(s, Gesture::Tap(dialog.rows[0].center()), t);
        assert!(game.dismiss_overlay());
        let mut frame = Surface::default();
        let mut check = |game: &OverTheBoard, rotated| {
            let view = game.view();
            assert_eq!(view.info.flipped, flipped);
            assert_eq!(game.board.flipped, flipped);
            frame.game(Page::OverTheBoard.into(), &view, s, true, |_| {});
            for color in [Color::White, Color::Black] {
                assert_eq!(frame.piece_upside_down(color.knight()), rotated);
            }
            let mut fresh = Surface::default();
            fresh.game(Page::OverTheBoard.into(), &view, s, true, |_| {});
            assert!(frame.pixels() == fresh.pixels());
        };
        check(&game, flipped);
        let seat = |sq: Square| if flipped { sq.rotate_180() } else { sq };
        play(&mut game, s, t, seat(E2), seat(E4));
        check(&game, !flipped);
        play(&mut game, s, t, seat(E7), seat(E5));
        check(&game, flipped);
        button(&mut game, s, t, 1);
        check(&game, !flipped);
    }
}

#[test]
fn blindfold_hides_both_armies_and_drag_but_keeps_the_promotion_picker() {
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    let mut game = OverTheBoard::default();
    setup_tap(&mut game, s, t, SetupHit::Close);
    button(&mut game, s, t, 6);
    game.gesture(s, Gesture::Tap(render::short_menu(s).rows()[1].center()), t);
    let layout = render::PreferencesLayout::new(s);
    game.gesture(s, Gesture::Tap(layout.rows[1].center()), t);
    game.gesture(s, Gesture::Tap(layout.frame.close.target.center()), t);
    game.gesture(s, Gesture::Tap(s.for_game().board_bounds().center()), t);
    start_game(&mut game, s, t);
    let mut surface = Surface::default();
    surface.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
    assert!(surface.pieces_hidden());
    let uniform = |surface: &Surface, sq| {
        let tile = s.for_game().square(sq);
        let first = surface.pixels()[tile.y * s.width + tile.x];
        tile.rows(s.width)
            .flatten()
            .all(|i| surface.pixels()[i] == first)
    };
    assert!(uniform(&surface, B1) && uniform(&surface, G8));
    game.board = Board::from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
    let point = |sq| s.for_game().square(sq).center();
    game.gesture(
        s,
        Gesture::Drag {
            from: point(A7),
            at: point(D4),
        },
        t,
    );
    surface.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
    assert!(game.board.drag_sprite().is_some() && uniform(&surface, D4));
    game.gesture(
        s,
        Gesture::Drop {
            from: point(A7),
            at: point(A8),
        },
        t,
    );
    surface.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
    assert!(!uniform(&surface, A8));
    game.gesture(s, Gesture::Tap(point(A8)), t);
    assert_eq!(
        game.board.position().board().role_at(A8),
        Some(shakmaty::Role::Queen)
    );
    surface.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
    assert!(uniform(&surface, A8));
}

#[test]
fn pieces_drags_and_promotions_face_their_player_only_in_local_play() {
    let s = Screen::new(758, 1024);
    let t = Instant::now();
    let board = s.for_game();
    let mut game = OverTheBoard::configured(TimeControl {
        enabled: true,
        ..Default::default()
    });
    let mut surface = Surface::default();
    let mut check = |game: &OverTheBoard, sq: Square, rotated: bool| {
        surface.game(Page::OverTheBoard.into(), &game.view(), s, true, |_| {});
        let upright = game.board.render(&board);
        let tile = board.square(sq);
        let square = |pixels: &[u8]| {
            tile.rows(s.width)
                .flatten()
                .map(|i| pixels[i])
                .collect::<Vec<_>>()
        };
        let mut expected = square(&upright);
        if rotated {
            expected.reverse();
        }
        assert!(
            square(surface.pixels()) == expected,
            "{sq}, rotated={rotated}"
        );
    };
    for _ in 0..2 {
        check(&game, B8, true);
        check(&game, G1, false);
        button(&mut game, s, t, 0);
    }
    game.board = Board::from_fen("7k/8/8/8/8/8/7p/K7 b - - 0 1").unwrap();
    let from = board.square(H2).center();
    game.gesture(
        s,
        Gesture::Drag {
            from,
            at: board.square(D4).center(),
        },
        t,
    );
    assert!(game.board.drag_sprite().is_some());
    check(&game, D4, true);
    game.gesture(
        s,
        Gesture::Drop {
            from,
            at: board.square(H1).center(),
        },
        t,
    );
    assert!(game.board.view().promoting());
    check(&game, H1, true);
}

#[test]
fn retained_clock_menu_flip_and_takeback_match_fresh_frames() {
    for (w, h) in [
        (800, 801),
        (758, 1024),
        (1264, 1680),
        (1440, 1920),
        (1081, 1433),
        (800, 930),
    ] {
        let bare = Screen::new(w, h);
        for s in [
            bare,
            bare.with_status(StatusLine {
                battery: Some(87),
                ..Default::default()
            }),
        ] {
            let mut app = Application {
                navigation: Page::Play.into(),
                ..Default::default()
            };
            let mut frame = Surface::default();
            frame.menu(app.navigation.clone(), s, |_| {});
            let open = crate::navigation::content_bounds(s).center();
            let press = app.begin_press(s, open);
            assert!(
                app.deliver(&s, press.token, Gesture::Tap(open))
                    .session_changed
            );
            let game = &mut app.game;
            let t = Instant::now();
            let paint = |frame: &mut Surface, g: &OverTheBoard| {
                let mut regions = vec![];
                frame.game(Page::OverTheBoard.into(), &g.view(), s, true, |r| {
                    regions.push(r)
                });
                let mut fresh = Surface::default();
                fresh.game(Page::OverTheBoard.into(), &g.view(), s, true, |_| {});
                assert!(frame.pixels() == fresh.pixels(), "{s:?}");
                regions
            };
            paint(&mut frame, game);
            for hit in [
                SetupHit::Toggle,
                SetupHit::Minutes(true),
                SetupHit::Increment(true),
                SetupHit::Side(Side::Random),
                SetupHit::Toggle,
                SetupHit::Side(Side::Black),
                SetupHit::Side(Side::White),
                SetupHit::Toggle,
                SetupHit::Minutes(false),
                SetupHit::Increment(false),
            ] {
                let layout = setup::Layout::new(s, game.setup.unwrap());
                let point = layout.button(hit).unwrap().target.center();
                game.capture(s, point);
                paint(&mut frame, game);
                game.gesture(s, Gesture::Tap(point), t);
                let regions = paint(&mut frame, game);
                if let SetupHit::Side(side) = hit {
                    let selected = layout.side_button(side);
                    assert!(regions.contains(&selected));
                    assert!(
                        regions
                            .iter()
                            .all(|r| r.y == selected.y && r.bottom == selected.bottom)
                    );
                } else if hit != SetupHit::Toggle {
                    assert!(regions.iter().all(|r| {
                        let row = layout.rows[usize::from(matches!(hit, SetupHit::Increment(_)))];
                        row.y <= r.y && r.bottom <= row.bottom
                    }));
                }
            }
            let layout = setup::Layout::new(s, game.setup.unwrap());
            let panel = keyboard::Keyboard::number_pad().panel(s);
            assert!(layout.frame.bounds.bottom < panel.bounds.y);
            assert_eq!(panel.bounds.bottom, h);
            setup_tap(game, s, t, SetupHit::Field(setup::Field::Minutes));
            let changes = paint(&mut frame, game);
            assert!(changes.contains(&panel.bounds));
            assert_eq!(
                setup::Layout::new(s, game.setup.unwrap()).frame.bounds,
                layout.frame.bounds
            );
            for key in [
                Char('1'),
                Char('0'),
                Backspace,
                Backspace,
                Char('1'),
                Char('0'),
                Done,
            ] {
                let target = panel.key_region(key).unwrap();
                let point = target.center();
                assert_eq!(game.capture(s, point).0, Hit::Key(key));
                assert_eq!(paint(&mut frame, game), [target]);
                game.gesture(s, Gesture::Tap(point), t);
                let regions = paint(&mut frame, game);
                if key != Done {
                    assert!(regions.contains(&layout.start));
                    assert!(
                        regions
                            .iter()
                            .all(|r| [target, layout.rows[0], layout.start].contains(r))
                    );
                } else {
                    assert!(regions.contains(&panel.bounds));
                }
            }
            // Reconstruct the reader framebuffer from only the submitted regions.
            game.capture(s, layout.start.center());
            paint(&mut frame, game);
            let mut pixels = frame.pixels().to_vec();
            start_game(game, s, t);
            for region in paint(&mut frame, game) {
                for row in region.rows(w) {
                    pixels[row.clone()].copy_from_slice(&frame.pixels()[row]);
                }
            }
            assert!(pixels == frame.pixels(), "setup residue at {s:?}");
            play(game, s, t, E2, E4);
            play(game, s, t, D7, D5);
            paint(&mut frame, game);
            let mut shown = Surface::default();
            paint(&mut shown, game);
            let t = t + Duration::from_secs(1);
            game.tick(t);
            let changed = paint(&mut frame, game);
            assert_eq!(changed.len(), 1);
            assert!(
                changed[0].width() < w / 8 && changed[0].y >= s.for_game().board_bounds().bottom
            );
            let clock = changed[0];
            let black = clock
                .rows(w)
                .flatten()
                .filter(|&i| frame.pixels()[i] == 0)
                .count();
            assert!(black > clock.width() * clock.height() / 3);
            play(game, s, t, E4, D5);
            paint(&mut frame, game);
            // The capture adds a pawn and +1 below the unchanged name.
            let label = Region {
                x: 0,
                right: clock.x,
                bottom: clock.center().1,
                ..clock
            };
            assert!(
                label
                    .rows(w)
                    .all(|r| frame.pixels()[r.clone()] == shown.pixels()[r])
            );
            let material = Region {
                y: label.bottom,
                bottom: clock.bottom,
                ..label
            };
            assert!(
                material
                    .rows(w)
                    .any(|r| frame.pixels()[r.clone()] != shown.pixels()[r])
            );
            // White's clock switches from solid to outlined in the same bounds.
            let edge = (clock.y + crate::ui::unit(s, 8)) * w + clock.center().0;
            assert_eq!(frame.pixels()[edge], 0);
            assert_eq!(frame.pixels()[edge + crate::ui::unit(s, 4) * w], 255);
            for i in [6, 6, 0, 3, 4, 1] {
                button(game, s, t, i);
                paint(&mut frame, game);
            }
            button(game, s, t, 6);
            paint(&mut frame, game);
            let call = render::menu(s).rows()[3].center();
            game.capture(s, call);
            paint(&mut frame, game);
            let t = t + Duration::from_secs(1);
            game.tick(t);
            paint(&mut frame, game);
            game.gesture(s, Gesture::Tap(call), t);
            paint(&mut frame, game);
            let dialog = Finish::CalledDraw.dialog();
            let close = dialog.close_bounds(s).unwrap().center();
            for point in (0..4)
                .map(|i| dialog.action_bounds(s, i).unwrap().center())
                .chain([close])
            {
                game.capture(s, point);
                let changed = paint(&mut frame, game);
                let [feedback] = changed.as_slice() else {
                    panic!("expected a single press region")
                };
                let pressed = frame.pixels()[feedback.y * w + feedback.x];
                game.release();
                paint(&mut frame, game);
                assert_eq!(pressed, 255 - frame.pixels()[feedback.y * w + feedback.x]);
            }
            game.gesture(s, Gesture::Tap(close), t);
            paint(&mut frame, game);
            button(game, s, t, 6);
            paint(&mut frame, game);
            let board = s.for_game().board_bounds().center();
            game.gesture(s, Gesture::Tap(board), t);
            paint(&mut frame, game);
            game.gesture(s, Gesture::Tap(board), t);
            paint(&mut frame, game);
            let resume = dialog.action_bounds(s, 2).unwrap().center();
            game.capture(s, resume);
            paint(&mut frame, game);
            let mut damage = vec![];
            frame.damage_since(&shown, &mut damage);
            let mut patched = shown.pixels().to_vec();
            for r in damage {
                for row in r.rows(w) {
                    patched[row.clone()].copy_from_slice(&frame.pixels()[row]);
                }
            }
            assert!(patched == frame.pixels());
            game.gesture(s, Gesture::Tap(resume), t);
            paint(&mut frame, game);
            assert!(!game.finished());
            assert!(game.board.flipped);
            let undo = analysis::Layout::new(s).button(1);
            let mut press = app.begin_press(s, undo.center());
            assert!(!app.update_press(s, &mut press, Some((undo.right, undo.y))));
            assert!(!app.update_press(s, &mut press, Some(undo.center())));
            app.deliver(&s, press.token, Gesture::Tap(undo.center()));
            assert_eq!(app.game.board.progress(), (2, 2));
        }
    }
}

#[cfg(any(feature = "preview", feature = "kobo"))]
#[test]
fn saves_coalesce_restore_and_reject_corruption() {
    use std::fs;
    use store::GameStore;
    let dir = std::env::temp_dir().join(format!("ink-game-{}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("game.json");
    let (mut store, mut game) = GameStore::load(path.clone()).unwrap();
    let t = Instant::now();
    setup_tap(&mut game, Screen::new(1264, 1680), t, SetupHit::Toggle);
    start_game(&mut game, Screen::new(1264, 1680), t);
    let s = Screen::new(1264, 1680);
    play(&mut game, s, t, E2, E4);
    store.poll(&game).unwrap();
    play(&mut game, s, t, D7, D5);
    play(&mut game, s, t + Duration::from_secs(7), E4, D5);
    button(&mut game, s, t + Duration::from_secs(9), 0);
    game.exit();
    let end = Instant::now() + Duration::from_secs(3);
    while store.pending() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(2));
        store.poll(&game).unwrap();
    }
    let (_, mut restored) = GameStore::load(path.clone()).unwrap();
    assert_eq!(game.board.fen(), restored.board.fen());
    assert_eq!(game.times, restored.times);
    assert!(restored.board.flipped && restored.running.is_none());
    button(&mut restored, s, t, 1);
    assert_eq!(restored.board.progress(), (2, 2));
    let text = fs::read_to_string(&path).unwrap();
    for invalid in [
        text.replace("e2e4", "e2e5"),
        text.replace("600", "601"),
        "{".into(),
    ] {
        fs::write(&path, &invalid).unwrap();
        assert!(GameStore::load(path.clone()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(any(feature = "preview", feature = "kobo"))]
#[test]
fn failed_save_retries_without_losing_a_move() {
    use std::fs;
    use store::GameStore;
    let dir = std::env::temp_dir().join(format!("ink-retry-{}", getrandom::u64().unwrap()));
    let path = dir.join("game.json");
    let (mut store, mut game) = GameStore::load(path.clone()).unwrap();
    start_game(&mut game, Screen::new(1264, 1680), Instant::now());
    play(&mut game, Screen::new(1264, 1680), Instant::now(), E2, E4);
    let flush = |store: &mut GameStore| {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            store.poll(&game)?;
            if !store.pending() {
                return Ok::<_, std::io::Error>(());
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    assert!(flush(&mut store).is_err());
    fs::create_dir(&dir).unwrap();
    store.retry();
    flush(&mut store).unwrap();
    assert_eq!(
        GameStore::load(path).unwrap().1.board.fen(),
        game.board.fen()
    );
    fs::remove_dir_all(dir).unwrap();
}
