use lichess_ink::{Board, Page, Screen, StatusLine, Surface, navigation};

#[test]
fn retained_pages_clear_experiments_and_survive_layout_changes() {
    for (width, height) in [(1264, 1680), (1072, 1448), (1440, 1920)] {
        let (w, h) = (width, height);
        let mut surface = Surface::default();
        let board = Board::default();
        for enabled in [false, true, false] {
            let base = Screen::new(w, h);
            let screen = if enabled {
                base.with_status(StatusLine {
                    time: Some((9, 15)),
                    battery: Some(0),
                    ..Default::default()
                })
            } else {
                base
            };
            surface.draw(&board.view(), screen, true, |_| {});
            for page in [
                Page::Home,
                Page::Play,
                #[cfg(feature = "development")]
                Page::Puzzles,
                Page::Home,
            ] {
                surface.menu(page, screen, |_| {});
                let content = navigation::content_bounds(screen);
                assert_eq!(
                    content
                        .rows(w)
                        .any(|row| surface.pixels()[row].contains(&0)),
                    page == Page::Play
                );
                let mut fresh = Surface::default();
                fresh.menu(page, screen, |_| {});
                assert_eq!(surface.pixels(), fresh.pixels());
                assert!(surface.selection().is_none());
                assert!(surface.dimmed_board().is_none());
                assert_eq!(surface.last_move_squares().count(), 0);
                let mut changed = vec![];
                surface.menu(page, screen, |r| changed.push(r));
                assert!(changed.is_empty());
            }
            // The return path must erase the bar, including after a size change.
            let next = Screen::new(w + 8, h + 16);
            surface.draw(&board.view(), next, true, |_| {});
            assert_eq!(surface.pixels(), board.render(&next));
            assert!(surface.menu_bounds().is_none());
            let mut changed = vec![];
            surface.draw(&board.view(), next, true, |r| changed.push(r));
            assert!(changed.is_empty());
        }
    }
}

#[cfg(feature = "development")]
#[test]
fn tools_restores_its_button_and_analysis_ignores_hidden_navbar_targets() {
    use lichess_ink::{Analysis, Gesture, Navigation, NavigationAction, Region, merge};
    for (w, h) in [(1264, 1680), (1072, 1448)] {
        for status in [
            StatusLine::EMPTY,
            StatusLine {
                time: Some((8, 0)),
                ..Default::default()
            },
        ] {
            let s = Screen::new(w, h).with_status(status);
            let area = navigation::content_bounds(s);
            let mut nav = Navigation::from(Page::Tools);
            nav.signed_in("Tester".into());
            nav.set_online(true);
            let mut board = Analysis::default();
            let mut surface = Surface::default();
            surface.menu(nav.clone(), s, |_| {});
            let tools = surface.pixels().to_vec();
            let open = Gesture::Tap(area.center());
            let account = Gesture::Tap((w - w / 20, navigation::bounds(s).center().1));
            assert_eq!(
                nav.gesture(&s, account),
                Some(NavigationAction::OverlayChanged)
            );
            surface.menu(nav.clone(), s, |_| {});
            assert_ne!(surface.pixels(), tools);
            assert_eq!(
                nav.gesture(&s, open),
                Some(NavigationAction::OverlayChanged)
            );
            surface.menu(nav.clone(), s, |_| {});
            assert_eq!(surface.pixels(), tools);
            assert!(nav.press(&s, area.center()));
            surface.menu(nav.clone(), s, |_| {});
            assert_ne!(surface.pixels(), tools);
            assert_eq!(nav.gesture(&s, open), Some(NavigationAction::PageChanged));
            assert_eq!(nav.page(), Page::Analysis);
            let render = |surface: &mut Surface, nav: &Navigation, board: &Analysis| {
                let mut damage = Vec::new();
                surface.analysis(nav.clone(), &board.view(), s, true, |r| {
                    merge(&mut damage, r)
                });
                damage
            };
            render(&mut surface, &nav, &board);
            let original = surface.pixels().to_vec();
            assert!(surface.menu_bounds().is_none());
            assert_eq!(nav.gesture(&s, account), None);
            let layout = s.for_analysis();
            assert_eq!(
                layout.board_bounds().width(),
                layout.board_bounds().height()
            );
            assert!(layout.board_bounds().right < s.width);
            let from = layout.tile(0, 6);
            let edge = (from.x, from.bottom - 1);
            board.gesture(&s, Gesture::Tap(edge));
            render(&mut surface, &nav, &board);
            assert_eq!(surface.selection(), Some(from));
            let drag = Gesture::Drag {
                from: edge,
                at: (w / 2, h - 1),
            };
            assert!(nav.analysis_input(s, drag));
            board.gesture(&s, drag);
            let damage = render(&mut surface, &nav, &board);
            assert!(
                damage
                    .iter()
                    .all(|r| r.bottom <= layout.board_bounds().bottom)
            );
            assert_eq!(
                &surface.pixels()[layout.board_bounds().bottom * w..],
                &original[layout.board_bounds().bottom * w..]
            );
            board.gesture(&s, Gesture::Cancel);
            render(&mut surface, &nav, &board);
            assert_eq!(surface.pixels(), original);
            assert!(render(&mut surface, &nav, &board).is_empty());
            let unit = |n| n * w.min(h) / 1264;
            let annotation = Region {
                x: w / 12,
                y: s.height - unit(78),
                right: w / 6,
                bottom: s.height,
            };
            let cell = annotation.center();
            assert_eq!(nav.gesture(&s, Gesture::Tap(cell)), None);
            assert_eq!(nav.page(), Page::Analysis);
            assert!(board.press(&s, cell));
            assert_eq!(render(&mut surface, &nav, &board), [annotation]);
            assert!(surface.pixels() != original);
            board.gesture(&s, Gesture::Tap(cell));
            assert!(board.annotating());
            assert!(render(&mut surface, &nav, &board).is_empty());
            board.gesture(&s, Gesture::Tap(cell));
            assert!(!board.annotating());
            render(&mut surface, &nav, &board);
            assert!(surface.pixels() == original);
            assert_eq!(nav.page(), Page::Analysis);
            assert_eq!(nav.exit_analysis(), Some(NavigationAction::PageChanged));
            assert_eq!(nav.page(), Page::Tools);
            surface.menu(nav.clone(), s, |_| {});
            assert_eq!(surface.pixels(), tools);
        }
    }
}

#[test]
fn skipped_pages_and_clock_updates_damage_only_visible_changes() {
    let screen = Screen::new(1264, 1680).with_status(StatusLine {
        time: Some((9, 15)),
        ..Default::default()
    });
    let mut shown = Surface::default();
    let mut worker = Surface::default();
    shown.menu(Page::Home, screen, |_| {});
    worker.menu(Page::Play, screen, |_| {});
    worker.menu(Page::Home, screen, |_| {});
    let mut regions = vec![];
    worker.damage_since(&shown, &mut regions);
    assert!(
        regions.is_empty(),
        "a skipped round trip never reaches the display"
    );
    worker.menu(Page::Play, screen, |_| {});
    worker.damage_since(&shown, &mut regions);
    assert_eq!(regions.len(), 2);
    assert!(regions.contains(&navigation::bounds(screen)));
    let center = navigation::content_bounds(screen).center();
    assert!(regions.iter().any(|r| r.contains(center.0, center.1)));
    for (i, (&a, &b)) in shown.pixels().iter().zip(worker.pixels()).enumerate() {
        if a != b {
            assert!(
                regions
                    .iter()
                    .any(|r| r.contains(i % screen.width, i / screen.width))
            );
        }
    }
    shown.menu(Page::Play, screen, |_| {});
    let next = screen.with_status(StatusLine {
        time: Some((9, 16)),
        ..Default::default()
    });
    worker.menu(Page::Play, next, |_| {});
    worker.damage_since(&shown, &mut regions);
    assert!(!regions.is_empty());
    assert!(regions.iter().all(|r| r.bottom <= next.status_height()));
}
