use lichess_ink::{Board, Gesture, Region, Screen, Surface};

#[test]
fn skipped_frames_and_clipped_sprites() {
    for s in [Screen::new(318, 411), Screen::new(411, 318)] {
        let mut b = Board::default();
        let mut shown = Surface::default();
        let mut next = Surface::default();
        shown.draw(&b.view(), s, true, |_| {});
        let mut actual = shown.pixels().to_vec();
        let mut damage = vec![];
        let a = s.tile(0, 6);
        let origin = (a.x, a.y);
        let mut seed = 37u32;
        for i in 0..100 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let at = (seed as usize % s.width, (seed >> 16) as usize % s.height);
            b.gesture(
                &s,
                if i % 11 == 0 {
                    Gesture::Cancel
                } else {
                    Gesture::Drag { from: origin, at }
                },
            );
            next.draw(&b.view(), s, true, |_| {});
            assert_eq!(next.pixels(), b.render(&s));
            if i % 3 != 0 {
                continue;
            }
            next.damage_since(&shown, &mut damage);
            for &r in &damage {
                for row in r.rows(s.width) {
                    actual[row.clone()].copy_from_slice(&next.pixels()[row])
                }
            }
            assert_eq!(actual, next.pixels());
            std::mem::swap(&mut shown, &mut next);
        }
    }
}
#[test]
fn complete_surfaces_and_damage_survive_navigation() {
    let mut s = Screen::new(320, 400);
    let mut next = Surface::default();
    let mut damage = Vec::new();
    let mut check = |b: &Board, s: Screen| {
        next.draw(&b.view(), s, true, |_| {});
        assert_eq!(b.render(&s), next.pixels());
        next.damage_since(&next, &mut damage);
        assert!(damage.is_empty());
    };
    for (fen, from, at) in [
        (
            "4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1",
            s.tile(4, 7).center(),
            s.tile(2, 7).center(),
        ),
        (
            "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2",
            s.tile(4, 3).center(),
            s.tile(3, 2).center(),
        ),
        (
            "1r5k/P7/8/8/8/8/8/K7 w - - 0 1",
            s.tile(0, 1).center(),
            s.tile(1, 0).center(),
        ),
    ] {
        let mut b = Board::from_fen(fen).unwrap();
        check(&b, s);
        b.gesture(&s, Gesture::Drop { from, at });
        check(&b, s);
        if b.progress().0 == 0 {
            b.tap(&s, at.0, at.1);
            check(&b, s)
        }
        assert_eq!(b.progress().0, 1);
        b.step(-1);
        check(&b, s);
        b.step(1);
        b.flipped = true;
        check(&b, s);
        std::mem::swap(&mut s.width, &mut s.height);
        check(&b, s);
        std::mem::swap(&mut s.width, &mut s.height);
    }
}
fn highlights(b: &Board, s: Screen, expected: &[shakmaty::Square]) {
    let mut surface = Surface::default();
    surface.draw(&b.view(), s, true, |_| {});
    let mut actual: Vec<_> = surface.last_move_squares().map(|(r, _)| r).collect();
    let mut expected: Vec<_> = expected
        .iter()
        .map(|&sq| s.square(if b.flipped { sq.rotate_180() } else { sq }))
        .collect();
    actual.sort_by_key(|r| (r.y, r.x));
    expected.sort_by_key(|r| (r.y, r.x));
    assert_eq!(actual, expected);
    for (r, bg) in surface.last_move_squares() {
        assert_eq!(surface.pixels()[r.y * s.width + r.x], bg);
    }
    assert_eq!(surface.pixels(), b.render(&s));
}

#[test]
fn last_move_follows_history_branch_selection_and_cancel() {
    use shakmaty::Square::*;
    for s in [Screen::new(318, 411), Screen::new(411, 318)] {
        for flipped in [false, true] {
            let mut b = Board::default();
            b.flipped = flipped;
            let point = |sq: shakmaty::Square| {
                let r = s.square(if flipped { sq.rotate_180() } else { sq });
                // Exercise the shared mapping at the square edge.
                (r.right - 1, r.bottom - 1)
            };
            highlights(&b, s, &[]);
            for (from, to, expected) in [(E2, E4, [E2, E4]), (C7, C5, [C7, C5])] {
                b.gesture(
                    &s,
                    Gesture::Drop {
                        from: point(from),
                        at: point(to),
                    },
                )
                .unwrap();
                highlights(&b, s, &expected);
            }
            b.step(-1);
            highlights(&b, s, &[E2, E4]);
            b.step(-1);
            highlights(&b, s, &[]);
            b.step(1);
            b.gesture(
                &s,
                Gesture::Drop {
                    from: point(E7),
                    at: point(E5),
                },
            )
            .unwrap();
            assert_eq!(b.progress(), (2, 2));
            highlights(&b, s, &[E7, E5]);
            let before = b.render(&s);
            let at = point(E4);
            b.tap(&s, at.0, at.1);
            highlights(&b, s, &[E7, E5]);
            b.gesture(
                &s,
                Gesture::Drag {
                    from: at,
                    at: point(D4),
                },
            );
            b.gesture(&s, Gesture::Cancel);
            assert_eq!(b.render(&s), before);
            b.gesture(
                &s,
                Gesture::Drop {
                    from: point(D2),
                    at: point(D5),
                },
            );
            highlights(&b, s, &[E7, E5]);
        }
    }
}

#[test]
fn last_move_handles_special_moves_and_puzzle_replies() {
    use shakmaty::Square::*;
    let s = Screen::new(320, 400);
    for (fen, from, to) in [
        ("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1", E1, G1),
        ("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1", E1, C1),
        ("r3k2r/8/8/8/8/8/8/4K3 b kq - 0 1", E8, G8),
        ("r3k2r/8/8/8/8/8/8/4K3 b kq - 0 1", E8, C8),
        ("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2", E5, D6),
        ("1r5k/P7/8/8/8/8/8/K7 w - - 0 1", A7, B8),
    ] {
        let mut b = Board::from_fen(fen).unwrap();
        b.gesture(
            &s,
            Gesture::Drop {
                from: s.square(from).center(),
                at: s.square(to).center(),
            },
        );
        if b.progress().0 == 0 {
            highlights(&b, s, &[]);
            let (x, y) = s.square(to).center();
            b.tap(&s, x, y).unwrap();
        }
        assert_eq!(b.progress().0, 1);
        highlights(&b, s, &[from, to]);
    }
    let mut b = Board::puzzle(
        "q3k1nr/1pp1nQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 b k - 0 17",
        "e8d7 a2e6 d7d8 f7f8",
    )
    .unwrap();
    highlights(&b, s, &[E8, D7]);
    b.gesture(
        &s,
        Gesture::Drop {
            from: s.square(A2).center(),
            at: s.square(E6).center(),
        },
    )
    .unwrap();
    highlights(&b, s, &[D7, D8]);
    b.step(-1);
    highlights(&b, s, &[A2, E6]);
    b.step(-1);
    highlights(&b, s, &[E8, D7]);
    b.step(2);
    assert!(b.reveal());
    highlights(&b, s, &[F7, F8]);
}

#[test]
fn replacing_last_move_damages_old_squares_without_piece_changes() {
    let s = Screen::new(320, 400);
    let mut b = Board::default();
    b.gesture(
        &s,
        Gesture::Drop {
            from: s.tile(4, 6).center(),
            at: s.tile(4, 4).center(),
        },
    );
    let mut old = Surface::default();
    let mut next = Surface::default();
    old.draw(&b.view(), s, true, |_| {});
    next.draw(&b.view(), s, true, |_| {});
    b.gesture(
        &s,
        Gesture::Drop {
            from: s.tile(2, 1).center(),
            at: s.tile(2, 3).center(),
        },
    );
    let mut damage = vec![];
    next.draw(&b.view(), s, true, |r| damage.push(r));
    assert_eq!(
        damage.iter().map(|r| r.width() * r.height()).sum::<usize>(),
        4 * s.side().pow(2)
    );
    next.damage_since(&old, &mut damage);
    let mut patched = old.pixels().to_vec();
    for r in damage {
        for row in r.rows(s.width) {
            patched[row.clone()].copy_from_slice(&next.pixels()[row]);
        }
    }
    assert_eq!(patched, b.render(&s));
}

#[test]
fn a_to_c_includes_missed_b() {
    let s = Screen::new(320, 400);
    let mut b = Board::default();
    let mut a = Surface::default();
    let mut c = Surface::default();
    a.draw(&b.view(), s, true, |_| {});
    b.gesture(
        &s,
        Gesture::Drop {
            from: s.tile(4, 6).center(),
            at: s.tile(4, 4).center(),
        },
    );
    c.draw(&b.view(), s, true, |_| {});
    b.gesture(
        &s,
        Gesture::Drop {
            from: s.tile(4, 1).center(),
            at: s.tile(4, 3).center(),
        },
    );
    c.draw(&b.view(), s, true, |_| {});
    let mut damage: Vec<Region> = vec![];
    c.damage_since(&a, &mut damage);
    assert_eq!(
        damage.iter().map(|r| r.width() * r.height()).sum::<usize>(),
        4 * s.side().pow(2)
    );
    for row in [1, 3, 4, 6] {
        let (x, y) = s.tile(4, row).center();
        assert!(damage.iter().any(|r| r.contains(x, y)))
    }
}
