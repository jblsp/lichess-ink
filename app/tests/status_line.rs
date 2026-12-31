use lichess_ink::{Board, Gesture, Screen, StatusLine, Surface};
const ALL: StatusLine = StatusLine {
    time: Some((20, 9)),
    cellular: Some(80),
    wifi: Some(50),
    battery: Some(100),
};
#[test]
fn absence_and_out_of_range_are_blank() {
    let base = Screen::new(400, 320);
    let bad = StatusLine {
        time: Some((24, 60)),
        battery: Some(101),
        wifi: Some(255),
        cellular: Some(101),
    };
    assert_eq!(base.with_status(bad), base);
    assert_eq!(base.status_height(), 0);
    assert_eq!(base.content_bounds(), base.bounds());
    assert_eq!(base.side(), 40);
}
#[test]
fn optional_fields_pack_right_and_stale_digits_disappear() {
    let mut surface = Surface::default();
    let b = Board::default();
    let base = Screen::new(640, 800);
    let mut last = Vec::new();
    for n in [100, 87, 0] {
        let s = base.with_status(StatusLine {
            battery: Some(n),
            ..StatusLine::EMPTY
        });
        surface.draw(&b.view(), s, true, |_| {});
        let bar = &surface.pixels()[..s.width * s.status_height().saturating_sub(1)];
        assert!(
            bar.chunks(s.width)
                .all(|row| row[..580].iter().all(|&c| c == 255))
        );
        assert!(bar.contains(&0));
        assert_ne!(bar, last);
        last = bar.to_vec();
        assert_eq!(surface.pixels(), b.render(&s));
    }
    for bits in 0..16 {
        let s = base.with_status(StatusLine {
            time: (bits & 1 != 0).then_some((23, 59)),
            battery: (bits & 2 != 0).then_some(80),
            wifi: (bits & 4 != 0).then_some(75),
            cellular: (bits & 8 != 0).then_some(25),
        });
        surface.draw(&b.view(), s, true, |_| {});
        assert_eq!(surface.pixels(), b.render(&s));
        assert_eq!(
            s.content_bounds(),
            if bits == 0 {
                base.bounds()
            } else {
                base.with_status(ALL).content_bounds()
            }
        );
        let bar = &surface.pixels()[..s.width * s.status_height().saturating_sub(1)];
        let ink = |range: std::ops::Range<usize>| {
            bar.chunks_exact(s.width)
                .any(|row| row[range.clone()].iter().any(|&p| p < 128))
        };
        assert_eq!(ink(0..320), bits & 1 != 0);
        assert_eq!(ink(320..640), bits & 14 != 0);
    }
}
#[test]
fn status_damage_survives_skipped_frames() {
    let base = Screen::new(640, 800);
    let a = base.with_status(ALL);
    let b = Board::default();
    let mut shown = Surface::default();
    let mut next = Surface::default();
    shown.draw(&b.view(), a, true, |_| {});
    let mut damage = vec![];
    for minute in [10, 11] {
        let s = base.with_status(StatusLine {
            time: Some((20, minute)),
            wifi: None,
            ..ALL
        });
        next.draw(&b.view(), s, true, |_| {});
        next.draw(&b.view(), s, true, |_| panic!("unchanged frame"));
    }
    next.damage_since(&shown, &mut damage);
    assert_eq!(damage.len(), 2);
    assert_eq!(damage[0].x, 0);
    assert_eq!(damage[1].right, a.width);
    assert_eq!(damage[0].bottom, a.status_height() - 1);
    assert!(damage[0].width() < a.width / 2);
    let mut updated = shown.pixels().to_vec();
    for row in damage.iter().flat_map(|r| r.rows(a.width)) {
        updated[row.clone()].copy_from_slice(&next.pixels()[row]);
    }
    assert_eq!(updated, next.pixels());
    next.draw(&b.view(), base, true, |_| {});
    assert_eq!(next.pixels(), b.render(&base));
}
#[test]
fn top_edge_and_drag_clip_share_the_layout() {
    for (w, h) in [(1264, 1680), (1680, 1264), (1072, 1448), (1448, 1072)] {
        let base = Screen::new(w, h);
        for s in [base, base.with_status(ALL)] {
            assert!(s.tile(0, 0).y >= s.status_height());
            let mut b = Board::default();
            let mut surface = Surface::default();
            let from = s.tile(0, 6);
            let to = s.tile(0, 4);
            b.tap(&s, from.x, from.bottom - 1);
            b.tap(&s, to.x, to.y);
            assert_eq!(b.progress(), (1, 1));
            let pawn = s.tile(7, 1);
            let n = s.status_height() * w;
            let before = b.render(&s);
            b.gesture(
                &s,
                Gesture::Drag {
                    from: (pawn.right - 1, pawn.y),
                    at: (w - 40, s.status_height()),
                },
            );
            surface.draw(&b.view(), s, true, |_| {});
            assert_eq!(&surface.pixels()[..n], &before[..n]);
            assert_eq!(surface.pixels(), b.render(&s));
        }
    }
}

#[test]
fn strip_visibility_changes_repaint_the_whole_layout() {
    let mut surface = Surface::default();
    let b = Board::default();
    for (w, h) in [(1264, 1680), (1680, 1264), (1072, 1448), (1440, 1920)] {
        let base = Screen::new(w, h);
        let s = base.with_status(ALL);
        assert!(s.status_height() <= w.min(h) / 25);
        let end = w * s.status_height();
        surface.draw(&b.view(), s, true, |_| {});
        assert!(
            surface.pixels()[end - 2 * w..end]
                .iter()
                .all(|&gray| gray == 96)
        );
        let mut shown = Surface::default();
        shown.draw(&b.view(), s, true, |_| {});
        for screen in [base, s, base] {
            let mut damage = vec![];
            surface.draw(&b.view(), screen, true, |r| damage.push(r));
            assert!(damage.contains(&screen.bounds()));
            assert_eq!(surface.pixels(), b.render(&screen));
            surface.damage_since(&shown, &mut damage);
            if screen == base {
                assert_eq!(damage, vec![screen.bounds()]);
            }
        }
    }
}

#[test]
fn scaled_readings_fit_their_damage_regions_in_both_orientations() {
    let mut surface = Surface::default();
    for short in [600, 800, 1072, 1197, 1264, 1440, 1610, 2160] {
        let long = short * 4 / 3;
        for (w, h) in [(short, long), (long, short)] {
            let screen = Screen::new(w, h).with_status(ALL);
            surface.chart(screen);
            let height = screen.status_height();
            assert_eq!(height, Screen::new(h, w).with_status(ALL).status_height());
            let strip = &surface.pixels()[..height * w];
            let rule = strip
                .chunks_exact(w)
                .position(|row| row.iter().all(|&p| p == 96))
                .unwrap();
            let rows = strip[..rule * w].chunks_exact(w);
            for region in [0..3 * rule, w - 5 * rule..w] {
                assert!(rows.clone().any(|row| row[region.clone()].contains(&0)));
            }
            assert!(
                rows.clone()
                    .all(|row| row[3 * rule..w - 5 * rule].iter().all(|&v| v == 255))
            );
            let changed = screen.with_status(StatusLine {
                time: Some((11, 58)),
                battery: Some(9),
                cellular: Some(0),
                wifi: Some(100),
            });
            surface.chart(changed);
            let mut clean = Surface::default();
            clean.chart(changed);
            assert_eq!(
                &surface.pixels()[..height * w],
                &clean.pixels()[..height * w]
            );
        }
    }
}

#[test]
fn board_is_centered_and_edge_taps_work_with_and_without_status() {
    for (w, h) in [(1264, 1680), (1072, 1448), (1440, 1920), (801, 803)] {
        for (width, height) in [(w, h), (h, w)] {
            let base = Screen::new(width, height);
            for screen in [base, base.with_status(ALL)] {
                let first = screen.tile(0, 0);
                let last = screen.tile(7, 7);
                assert!((first.y - screen.status_height()).abs_diff(height - last.bottom) <= 1);
                assert!(first.x.abs_diff(width - last.right) <= 1);
                let mut board = Board::default();
                let pawn = screen.tile(7, 6);
                let dest = screen.tile(7, 4);
                board.tap(&screen, pawn.right - 1, pawn.bottom - 1);
                if screen.status_height() > 0 {
                    board.tap(&screen, pawn.x, screen.status_height() - 1);
                }
                assert!(board.tap(&screen, dest.right - 1, dest.y).is_some());
                assert_eq!(board.progress(), (1, 1));
            }
        }
    }
}
