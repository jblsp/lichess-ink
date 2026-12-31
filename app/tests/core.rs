use lichess_ink::{Board, Gesture, Screen};
const S: Screen = Screen::new(800, 800);
fn play(b: &mut Board, from: (usize, usize), at: (usize, usize)) {
    b.gesture(&S, Gesture::Drop { from, at }).unwrap();
}
#[test]
fn free_hint_is_unavailable() {
    let mut b = Board::default();
    play(&mut b, (450, 650), (450, 450));
    let before = b.fen();
    b.hint();
    assert_eq!(before, b.fen());
    assert!(!b.assisted());
}
#[test]
fn no_moves_after_game_over() {
    let mut b = Board::from_fen("7k/8/8/8/8/8/8/K7 w - - 0 1").unwrap();
    let before = b.fen();
    b.gesture(
        &S,
        Gesture::Drop {
            from: (50, 750),
            at: (50, 650),
        },
    );
    assert_eq!(before, b.fen());
}

use lichess_ink::{ResultKind, Score, Status};
fn win(b: &Board, rated: bool) {
    assert_eq!(b.status(), Status::Solved);
    assert_eq!(
        b.score(),
        Some(Score {
            result: ResultKind::Win,
            eligible_for_rating: rated
        })
    );
}
#[test]
fn puzzle_assistance_and_review() {
    let puzzle = || {
        Board::puzzle(
            "q3k1nr/1pp1nQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 b k - 0 17",
            "e8d7 a2e6 d7d8 f7f8",
        )
        .unwrap()
    };
    let mut b = puzzle();
    assert!(b.hint());
    play(&mut b, (50, 650), (450, 250));
    b.step(-1);
    let before = b.fen();
    assert!(!b.hint());
    assert!(!b.reveal());
    b.tap(&S, 350, 150);
    assert_eq!(before, b.fen());
    assert_eq!(b.status(), Status::Review);
    b.step(1);
    play(&mut b, (550, 150), (550, 50));
    win(&b, false);
    assert!(!b.hint());
    assert!(!b.reveal());
    let mut b = puzzle();
    play(&mut b, (50, 650), (150, 550));
    let first = b.score();
    assert_eq!(
        first,
        Some(Score {
            result: ResultKind::Loss,
            eligible_for_rating: true
        })
    );
    assert!(b.hint());
    assert!(b.reveal());
    assert_eq!(first, b.score());
    assert_eq!(b.status(), Status::FinishedAfterFailure);
    let mut b = puzzle();
    assert!(b.reveal());
    assert_eq!(b.score(), first);
}
#[test]
fn alternate_mate_and_castling_encodings() {
    // The supplied line ends with Qg7#. Qh6# must also win.
    let mut b = Board::puzzle("7k/5K2/6Q1/8/8/8/p7/8 b - - 0 1", "a2a1n g6g7").unwrap();
    play(&mut b, (650, 250), (750, 250));
    win(&b, true);
    let mut b = Board::puzzle("4k3/p7/8/8/8/8/8/4K2R b K - 0 1", "a7a6 e1h1").unwrap();
    play(&mut b, (450, 750), (650, 750));
    win(&b, true);
}
#[test]
fn puzzle_underpromotion_and_cancel() {
    let mut b = Board::puzzle("7k/P6p/8/8/8/8/8/K7 b - - 0 1", "h7h6 a7a8n").unwrap();
    b.tap(&S, S.tile(0, 1).x, S.tile(0, 1).y);
    b.tap(&S, S.tile(0, 0).x, S.tile(0, 0).y);
    assert_eq!(b.score(), None);
    b.tap(&S, 200, 200);
    assert_eq!(b.score(), None);
    b.tap(&S, S.tile(0, 1).x, S.tile(0, 1).y);
    b.tap(&S, S.tile(0, 0).x, S.tile(0, 0).y);
    b.tap(&S, S.tile(0, 1).x, S.tile(0, 1).y);
    win(&b, true);
}
#[test]
fn long_history_snapshot_and_branch() {
    let mut b = Board::default();
    let initial = b.view();
    for _ in 0..125 {
        for (from, to) in [
            ((650, 750), (550, 550)),
            ((650, 50), (550, 250)),
            ((550, 550), (650, 750)),
            ((550, 250), (650, 50)),
        ] {
            play(&mut b, from, to);
        }
    }
    assert_eq!(b.progress(), (500, 500));
    assert_eq!(
        std::mem::size_of_val(&b.view()),
        std::mem::size_of_val(&initial)
    );
    assert!(!std::mem::needs_drop::<lichess_ink::BoardView>());
    assert_eq!(
        initial.render(&S),
        Board::from_fen(&b.fen()).unwrap().render(&S)
    );
    assert_ne!(initial.render(&S), b.view().render(&S));
    b.step(-2);
    b.tap(&S, 450, 650);
    b.tap(&S, 450, 350);
    assert_eq!(b.progress(), (498, 500));
    play(&mut b, (450, 650), (450, 450));
    assert_eq!(b.progress(), (499, 499));
}
