use super::*;
use lichess_ink::{Page, navigation};

fn frame(lab: &mut Lab, ctx: &Context, events: Vec<Event>) -> FullOutput {
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 1000.))),
            events,
            ..Default::default()
        },
        |ctx| lab.draw(ctx),
    )
}

fn settle(lab: &mut Lab, ctx: &Context) {
    let start = Instant::now();
    loop {
        frame(lab, ctx, vec![]);
        if !lab.dirty
            && !lab.display.workers.saturated()
            && lab.display.active.is_none()
            && lab.display.waiting.is_none()
            && lab.display.ready()
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn click(lab: &mut Lab, ctx: &Context, x: usize) -> FullOutput {
    let screen = lab.screen();
    click_preview(lab, ctx, (x, navigation::bounds(screen).center().1))
}

fn preview_pos(lab: &Lab, (x, y): Point) -> Pos2 {
    let screen = lab.screen();
    let rect = lab.display.preview_rect();
    rect.min
        + rect.size()
            * vec2(
                x as f32 / screen.width as f32,
                y as f32 / screen.height as f32,
            )
}

fn click_preview(lab: &mut Lab, ctx: &Context, point: Point) -> FullOutput {
    let pos = preview_pos(lab, point);
    click_at(lab, ctx, pos)
}

fn sign_in_cancel_point(lab: &Lab) -> Point {
    let screen = lab.screen();
    let unit = |n| n * screen.width.min(screen.height) / 1264;
    (screen.width / 2, screen.height - unit(44) - unit(70) / 2)
}

fn pointer_button(lab: &mut Lab, ctx: &Context, pos: Pos2, pressed: bool) -> FullOutput {
    frame(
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
    )
}

fn click_at(lab: &mut Lab, ctx: &Context, pos: Pos2) -> FullOutput {
    let mut last = None;
    for pressed in [true, false] {
        last = Some(frame(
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
        ));
    }
    last.unwrap()
}

fn expected(lab: &Lab) -> Surface {
    let mut surface = Surface::default();
    if lab.app.navigation.shows_analysis() {
        surface.analysis(
            lab.app.navigation.clone(),
            &lab.app.analysis.view(),
            lab.screen(),
            true,
            |_| {},
        );
    } else {
        surface.menu(lab.app.navigation.clone(), lab.screen(), |_| {});
    }
    surface
}

fn interactive_lab(interval: u16) -> (Lab, Context, Screen) {
    let ctx = Context::default();
    let mut lab = Lab {
        device: Device::Libra2,
        ..Default::default()
    };
    lab.status_preview.enabled = false;
    let mut eink = Preset::Libra2.eink();
    eink.interval = interval;
    eink.ghost = 20;
    eink.partial = 100;
    eink.full = 900;
    lab.display.eink = eink;
    lab.display.performance.workers = 0;
    let screen = lab.screen();
    let id = queue_lab_menu(&mut lab, &ctx, screen);
    present_lab_menu(&mut lab, &ctx, screen, id, true);
    (lab, ctx, screen)
}

fn queue_lab_menu(lab: &mut Lab, ctx: &Context, screen: Screen) -> u64 {
    let id = lab.display.workers.next_frame_id();
    lab.display.queue(
        ctx,
        workers::Request {
            content: workers::Content::Menu(lab.app.navigation.clone()),
            dragging: false,
            screen,
            phase: 0,
            tap: lab.tap.take(),
        },
    );
    id
}

fn present_lab_menu(lab: &mut Lab, ctx: &Context, screen: Screen, id: u64, full: bool) {
    let mut menu_frame = super::tests::frame(255);
    menu_frame.id = id;
    menu_frame.surface = Surface::default();
    menu_frame
        .surface
        .menu(lab.app.navigation.clone(), screen, |_| {});
    lab.display.size = [screen.width, screen.height];
    lab.display.waiting = Some(menu_frame);
    lab.display.schedule(Instant::now());
    let refresh = lab.display.active.take().unwrap();
    assert_eq!(refresh.full, full);
    assert_eq!(
        refresh.end - refresh.start,
        Duration::from_millis(if full { 900 } else { 100 })
    );
    let mut refresh = Some(refresh);
    let _ = ctx.run(Default::default(), |ctx| {
        if let Some(refresh) = refresh.take() {
            lab.display.present(ctx, refresh);
        }
    });
    lab.dirty = false;
    lab.tap = None;
    // Restore preview hit targets for the next real pointer event.
    let _ = frame(lab, ctx, vec![]);
}

fn expected_previous(lab: &Lab) -> Vec<u8> {
    let lut = gray_lut(lab.display.eink.levels);
    expected(lab)
        .pixels()
        .iter()
        .map(|&value| lut[value as usize])
        .collect()
}

#[test]
fn resize_grip_reuses_texture_and_commits_custom_resolution_on_release() {
    for timed in [false, true] {
        let ctx = Context::default();
        let mut lab = Lab {
            device: Device::Clara,
            ..Default::default()
        };
        if timed {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let rect = lab.display.preview_rect();
        let start = rect.max + Vec2::splat(5.);
        let hover = frame(&mut lab, &ctx, vec![Event::PointerMoved(start)]);
        assert_eq!(hover.platform_output.cursor_icon, CursorIcon::ResizeNwSe);
        let end = start - vec2(50., 80.);
        click_at(&mut lab, &ctx, start);
        assert_eq!(lab.device, Device::Clara);
        pointer_button(&mut lab, &ctx, start, true);
        frame(&mut lab, &ctx, vec![Event::PointerMoved(end)]);
        assert_eq!(lab.device, Device::Custom);
        frame(&mut lab, &ctx, vec![Event::PointerGone]);
        assert_eq!(lab.device, Device::Clara);
        pointer_button(&mut lab, &ctx, end, false);
        pointer_button(&mut lab, &ctx, start, true);
        let output = frame(&mut lab, &ctx, vec![Event::PointerMoved(end)]);
        assert!(
            output
                .textures_delta
                .set
                .iter()
                .all(|(id, _)| *id != lab.display.texture.as_ref().unwrap().id())
        );
        assert_eq!(lab.device, Device::Custom);
        assert!(lab.screen().width < 1072 && lab.screen().height < 1448);
        pointer_button(&mut lab, &ctx, end, false);
        settle(&mut lab, &ctx);
        let resized = lab.display.preview_rect();
        assert!(resized.min.distance(rect.min) < 1.);
        assert!(resized.max.distance(rect.max + (end - start)) < 1.);
        assert_eq!(lab.app.navigation.page(), Page::Home);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        let start = resized.max + Vec2::splat(4.);
        let wider = start + vec2(65., -190.);
        pointer_button(&mut lab, &ctx, start, true);
        pointer_button(&mut lab, &ctx, wider, false);
        settle(&mut lab, &ctx);
        assert!(lab.display.preview_rect().width() > resized.width());
        assert_eq!(lab.screen().height, lab.screen().width + 1);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    }
}

#[test]
fn navigation_uses_the_same_native_and_timed_surface() {
    for device in [Device::Libra2, Device::Clara] {
        for timed in [false, true] {
            for status in [false, true] {
                let ctx = Context::default();
                let mut lab = Lab {
                    device,
                    ..Default::default()
                };
                lab.status_preview.enabled = status;
                if timed {
                    lab.display.performance.fps = 120;
                }
                let fen = lab.board.fen();
                settle(&mut lab, &ctx);
                assert_eq!(lab.app.navigation.page(), Page::Home);
                assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
                let screen = lab.screen();
                assert!(screen.width < screen.height);
                let unit = |n| n * screen.width.min(screen.height) / 1264;
                let content = navigation::content_bounds(screen);
                assert!(
                    content
                        .rows(screen.width)
                        .all(|row| lab.display.surface.pixels()[row].iter().all(|&v| v == 255))
                );
                click(&mut lab, &ctx, unit(16 + 119));
                settle(&mut lab, &ctx);
                assert_eq!(lab.app.navigation.page(), Page::Play);
                assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
                assert!(
                    lab.display
                        .regions
                        .iter()
                        .all(|r| r.y >= navigation::bounds(screen).y
                            || r.contains(content.center().0, content.center().1))
                );
                let actions = screen.width - unit(16) - unit(360);
                let targets = [230, 345, 455, 604, 750].map(|x| unit(16) + unit(x));
                #[cfg(feature = "development")]
                let pages = [
                    Page::Puzzles,
                    Page::Learn,
                    Page::Watch,
                    Page::Community,
                    Page::Tools,
                ];
                #[cfg(not(feature = "development"))]
                let pages = [Page::Play; 5];
                for (x, page) in targets.into_iter().zip(pages) {
                    click(&mut lab, &ctx, x);
                    assert_eq!(lab.app.navigation.page(), page);
                    #[cfg(feature = "development")]
                    {
                        settle(&mut lab, &ctx);
                        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
                        if page == Page::Tools {
                            let (x, y) = content.center();
                            let row =
                                &lab.display.surface.pixels()[y * screen.width..][..screen.width];
                            assert!(row[..x / 2].iter().all(|&v| v == 255));
                            assert!(row[x / 2..x + x / 2].contains(&0));
                        } else {
                            assert!(content.rows(screen.width).all(|row| {
                                lab.display.surface.pixels()[row].iter().all(|&v| v == 255)
                            }));
                            assert!(lab.display.regions.contains(&navigation::bounds(screen)));
                            assert_eq!(
                                lab.display.regions.len(),
                                if page == Page::Puzzles { 2 } else { 1 }
                            );
                        }
                    }
                    assert!(!lab.dirty);
                }
                let active = lab.app.navigation.page();
                let id = lab.display.texture.as_ref().unwrap().id();
                for x in [actions + unit(108), screen.width - unit(8)] {
                    let out = click(&mut lab, &ctx, x);
                    assert_eq!(lab.app.navigation.page(), active);
                    assert!(!lab.dirty);
                    assert!(!close_requested(&out));
                    assert!(out.textures_delta.set.iter().all(|(key, _)| *key != id));
                }
                click(&mut lab, &ctx, unit(16 + 36));
                settle(&mut lab, &ctx);
                assert_eq!(lab.app.navigation.page(), Page::Home);
                assert_eq!(lab.board.fen(), fen);
                assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
                // Repainting unchanged UI does not resubmit the device texture.
                let out = frame(&mut lab, &ctx, vec![]);
                let id = lab.display.texture.as_ref().unwrap().id();
                assert!(out.textures_delta.set.iter().all(|(key, _)| *key != id));

                click(&mut lab, &ctx, unit(16 + 119));
                settle(&mut lab, &ctx);
                let quit = actions + unit(320);
                let out = click_preview(
                    &mut lab,
                    &ctx,
                    (quit, navigation::bounds(screen).y - unit(42)),
                );
                assert!(!close_requested(&out));
                assert_eq!(lab.app.navigation.page(), Page::Play);
                click(&mut lab, &ctx, unit(16 + 119));
                settle(&mut lab, &ctx);
                assert_eq!(lab.app.navigation.page(), Page::Play);
                assert_eq!(lab.screen(), screen);
                assert_eq!(lab.display.fast_path(), !timed);
                assert!(lab.display.surface.pixels() == expected(&lab).pixels());
                let pos = preview_pos(&lab, (quit, navigation::bounds(screen).center().1));
                pointer_button(&mut lab, &ctx, pos, true);
                settle(&mut lab, &ctx);
                assert!(lab.display.surface.pixels() == expected(&lab).pixels());
                // Quit discards in-flight work, including the release frame.
                let out = pointer_button(&mut lab, &ctx, pos, false);
                assert!(!close_requested(&out));
                assert!(lab.paused.is_none());
                assert!(lab.quit);
                assert!(lab.display.active.is_none());
                assert!(lab.display.waiting.is_none());
                assert!(!lab.display.input.pending());
                assert_eq!(
                    lab.log
                        .iter()
                        .filter(|line| line.ends_with("App closed"))
                        .count(),
                    1
                );
            }
        }
    }
}

#[cfg(feature = "development")]
#[test]
fn tools_opens_standalone_analysis() {
    use shakmaty::{Position, Role, Square};
    for device in [Device::Libra2, Device::Clara, Device::Sage] {
        for (timed, status) in [(false, false), (false, true), (true, false), (true, true)] {
            exercise(device, timed, status);
        }
    }

    fn exercise(device: Device, timed: bool, status: bool) {
        let ctx = Context::default();
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        lab.status_preview.enabled = status;
        if timed {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let s = lab.screen();
        let tools = 766 * s.width / 1264;
        let tab = preview_pos(&lab, (tools, navigation::bounds(s).center().1));
        let home = lab.display.surface.pixels().to_vec();
        pointer_button(&mut lab, &ctx, tab, true);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), home);
        pointer_button(&mut lab, &ctx, tab, false);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Tools);
        let open = navigation::content_bounds(s).center();
        let layout = s.for_analysis();
        let design = |n| n * s.width.min(s.height) / 1264;
        let content = s.content_bounds();
        let engine = std::ops::Range {
            start: content.y,
            end: content.y + design(58),
        };
        let empty = (s.width / 12, content.bottom - design(39));
        let menu_button = (s.width * 11 / 12, content.bottom - design(39));
        let menu_width = design(360).min(content.width());
        let menu_border = design(2).max(1);
        let menu_height = design(240);
        let footer_top = content.bottom - design(78);
        let menu_bottom = footer_top
            .saturating_sub(design(8))
            .max(content.y + menu_height);
        let panel_y = menu_bottom.saturating_sub(menu_height).max(content.y);
        let inner_y = panel_y + menu_border;
        let inner_height = menu_height - 2 * menu_border;
        let exit_point = (
            s.width
                .saturating_sub(design(16))
                .min(content.right)
                .saturating_sub(menu_width)
                + menu_width / 2,
            inner_y + inner_height * 5 / 6,
        );
        click_preview(&mut lab, &ctx, open);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Analysis);
        assert!(lab.display.surface.menu_bounds().is_none());
        let board = Board::default().render(&layout);
        for row in layout.board_bounds().rows(s.width) {
            assert_eq!(&lab.display.surface.pixels()[row.clone()], &board[row]);
        }
        let toggle = preview_pos(&lab, (design(60), content.y + design(28)));
        for enabled in [true, false] {
            let before = lab.display.surface.pixels().to_vec();
            pointer_button(&mut lab, &ctx, toggle, true);
            settle(&mut lab, &ctx);
            assert_eq!(lab.display.surface.pixels(), before);
            assert_eq!(lab.app.analysis.engine_enabled(), enabled);
            pointer_button(&mut lab, &ctx, toggle, false);
            settle(&mut lab, &ctx);
            assert_eq!(lab.app.analysis.engine_enabled(), !enabled);
            assert_ne!(lab.display.surface.pixels(), before);
            assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        }
        let tile = |sq| layout.square(sq).center();
        let annotate = (s.width / 8, content.bottom - design(39));
        click_preview(&mut lab, &ctx, annotate);
        settle(&mut lab, &ctx);
        assert!(lab.app.analysis.annotating());
        let unmarked = lab.display.surface.pixels().to_vec();
        click_preview(&mut lab, &ctx, tile(Square::E2));
        settle(&mut lab, &ctx);
        assert!(lab.display.surface.pixels() != unmarked);
        let circled = lab.display.surface.pixels().to_vec();
        let start = preview_pos(&lab, tile(Square::E2));
        let end = preview_pos(&lab, tile(Square::E4));
        pointer_button(&mut lab, &ctx, start, true);
        frame(&mut lab, &ctx, vec![Event::PointerMoved(end)]);
        settle(&mut lab, &ctx);
        assert!(lab.app.analysis.board().drag_sprite().is_none());
        assert!(lab.display.surface.pixels() != circled);
        pointer_button(&mut lab, &ctx, end, false);
        settle(&mut lab, &ctx);
        assert!(lab.display.surface.pixels() != circled);
        assert!(lab.display.surface.pixels() == expected(&lab).pixels());
        assert_eq!(lab.app.analysis.board().progress(), (0, 0));
        click_preview(&mut lab, &ctx, annotate);
        settle(&mut lab, &ctx);
        assert!(!lab.app.analysis.annotating());
        for sq in [Square::E2, Square::E5, Square::E2, Square::E4] {
            click_preview(&mut lab, &ctx, tile(sq));
            settle(&mut lab, &ctx);
            assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
            assert!(lab.display.regions.iter().all(|r| {
                r.y >= layout.board_bounds().y || engine.contains(&r.y) && r.bottom <= engine.end
            }));
        }
        assert_eq!(
            lab.app
                .analysis
                .board()
                .position()
                .board()
                .role_at(Square::E4),
            Some(Role::Pawn)
        );
        let from = preview_pos(&lab, tile(Square::E7));
        let mid = preview_pos(&lab, tile(Square::E6));
        let to = preview_pos(&lab, tile(Square::E5));
        pointer_button(&mut lab, &ctx, from, true);
        frame(&mut lab, &ctx, vec![Event::PointerMoved(mid)]);
        settle(&mut lab, &ctx);
        assert!(lab.app.analysis.board().drag_sprite().is_some());
        let motion = frame(&mut lab, &ctx, vec![Event::PointerMoved(to)]);
        if !timed {
            let id = lab.display.texture.as_ref().unwrap().id();
            assert!(motion.textures_delta.set.iter().all(|(key, _)| *key != id));
        }
        pointer_button(&mut lab, &ctx, to, false);
        settle(&mut lab, &ctx);
        assert_eq!(
            lab.app
                .analysis
                .board()
                .position()
                .board()
                .role_at(Square::E5),
            Some(Role::Pawn)
        );
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        for (button, cursor) in [(1, 0), (3, 1), (4, 2), (2, 1), (3, 2)] {
            let point = (s.width * (2 * button + 1) / 12, s.height - s.width / 24);
            let pos = preview_pos(&lab, point);
            let before = lab.display.surface.pixels().to_vec();
            pointer_button(&mut lab, &ctx, pos, true);
            settle(&mut lab, &ctx);
            assert_ne!(lab.display.surface.pixels(), &before[..]);
            assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
            pointer_button(&mut lab, &ctx, pos, false);
            settle(&mut lab, &ctx);
            assert_eq!(lab.app.analysis.board().progress(), (cursor, 2));
            assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        }
        click_preview(&mut lab, &ctx, tile(Square::A2));
        click_preview(&mut lab, &ctx, empty);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Analysis);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        click_preview(&mut lab, &ctx, menu_button);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Analysis);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        click_preview(&mut lab, &ctx, exit_point);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Tools);
        assert_eq!(
            lab.display.surface.menu_bounds(),
            Some(navigation::bounds(s))
        );
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        click_preview(&mut lab, &ctx, open);
        settle(&mut lab, &ctx);
        assert!(lab.display.surface.selection().is_none());
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
    }
}

#[test]
fn signed_in_offline_toggle_updates_dot_in_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        lab.app.navigation.signed_in("LichessInkTester".into());
        lab.app.navigation.set_online(true);
        lab.display.session_boundary();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        let online = lab.display.surface.pixels().to_vec();

        lab.set_offline(true);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        let offline = lab.display.surface.pixels();
        assert_ne!(offline, &online[..]);
        let screen = lab.screen();
        let bar = navigation::bounds(screen);
        let mut changed = 0;
        for (i, (&a, &b)) in online.iter().zip(offline).enumerate() {
            if a != b {
                let (x, y) = (i % screen.width, i / screen.width);
                assert!(y >= bar.y && x >= screen.width - 300, "{x},{y}");
                changed += 1;
            }
        }
        assert!(changed > 4 && changed < 300, "{changed}");

        lab.set_offline(false);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), &online[..]);
    }
}

#[test]
fn navbar_and_action_menu_buttons_invert_while_pressed_in_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let screen = lab.screen();
        let unit = |n| n * screen.width.min(screen.height) / 1264;
        let bar = navigation::bounds(screen);
        let content = navigation::content_bounds(screen);
        let y = bar.center().1;
        let baseline = lab.display.surface.pixels().to_vec();

        let preferences = (screen.width - unit(183), y);
        let pos = preview_pos(&lab, preferences);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &baseline[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.preferences_open());
        assert!(lab.display.surface.pixels() == expected(&lab).pixels());
        let display = lab.display.surface.pixels().to_vec();
        let about = (unit(200), content.y + content.height() / 12 + unit(180));
        click_preview(&mut lab, &ctx, about);
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.preferences_open());
        assert!(lab.display.surface.pixels() != display);
        assert!(lab.display.surface.pixels() == expected(&lab).pixels());
        click_preview(&mut lab, &ctx, (unit(12), screen.height / 2));
        settle(&mut lab, &ctx);
        assert!(!lab.app.navigation.preferences_open());
        assert_eq!(lab.display.surface.pixels(), &baseline[..]);
        assert_eq!(lab.app.navigation.page(), Page::Home);

        let sign_in = (screen.width - unit(324), y);
        let pos = preview_pos(&lab, sign_in);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &baseline[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        assert_ne!(lab.display.surface.pixels(), &baseline[..]);

        let cancel = sign_in_cancel_point(&lab);
        click_preview(&mut lab, &ctx, cancel);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), &baseline[..]);

        let quit = (screen.width - unit(56), y);
        let pos = preview_pos(&lab, quit);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &baseline[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        assert!(lab.log.iter().any(|line| line.ends_with("App closed")));
        assert!(lab.quit);
        lab.quit = false;
        lab.app.navigation.return_home();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), &baseline[..]);

        lab.app.navigation.signed_in("LichessInkTester".into());
        lab.app.navigation.set_online(true);
        lab.display.session_boundary();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        let closed = lab.display.surface.pixels().to_vec();
        let trigger = (screen.width - unit(128), y);
        let pos = preview_pos(&lab, trigger);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &closed[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        let opened = lab.display.surface.pixels().to_vec();
        assert_ne!(opened, closed);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        let menu_quit = (trigger.0, content.bottom - unit(38));
        let pos = preview_pos(&lab, menu_quit);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &opened[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        assert!(lab.log.iter().any(|line| line.ends_with("App closed")));
        assert!(lab.quit);
        lab.quit = false;
        lab.app.navigation.return_home();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), &closed[..]);

        click_preview(&mut lab, &ctx, trigger);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), &opened[..]);
        let sign_out = (trigger.0, content.bottom - unit(102));
        let pos = preview_pos(&lab, sign_out);
        pointer_button(&mut lab, &ctx, pos, true);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &opened[..]);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        pointer_button(&mut lab, &ctx, pos, false);
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.username().is_none());
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    }
}

fn close_requested(out: &FullOutput) -> bool {
    out.viewport_output[&ViewportId::ROOT]
        .commands
        .contains(&ViewportCommand::Close)
}

#[test]
fn binary_panel_renders_navbar_actions_in_both_builds() {
    let ctx = Context::default();
    let screen = Screen::new(1264, 1680);
    let mut display = Display {
        size: [screen.width, screen.height],
        eink: EInk {
            levels: 2,
            panel: Panel::Monochrome,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut surface = Surface::default();
    surface.menu(Page::Home, screen, |_| {});
    let source = surface.pixels().to_vec();
    let mut frame = Some(Frame {
        surface,
        measured: Duration::ZERO,
        simulated: Duration::ZERO,
        input: Duration::ZERO,
        queued: Duration::ZERO,
        tap: None,
        id: 1,
    });
    let out = ctx.run(Default::default(), |ctx| {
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
    let id = display.texture.as_ref().unwrap().id();
    let (_, delta) = out
        .textures_delta
        .set
        .iter()
        .find(|(key, _)| *key == id)
        .unwrap();
    let ImageData::Color(image) = &delta.image;
    let top = navigation::bounds(screen).y + 16;
    let development = cfg!(feature = "development");
    for (left, right, has_artwork) in [
        (183, 309, development),
        (309, 414, development),
        (414, 527, development),
        (527, 714, development),
        (714, 819, development),
        (819, 888, false),
        (888, 996, true),
        (998, 1166, true),
        (1168, 1248, true),
    ] {
        if has_artwork {
            let ink = (top..top + 64)
                .flat_map(|y| y * screen.width + left..y * screen.width + right)
                .filter(|&i| source[i] == 0 && image.pixels[i] == Color32::BLACK)
                .count();
            assert!(ink > 10, "black artwork in cell {left}..{right}");
        } else {
            for y in top..top + 64 {
                let row = y * screen.width;
                assert!(source[row + left..row + right].iter().all(|&v| v == 255));
                assert!(
                    image.pixels[row + left..row + right]
                        .iter()
                        .all(|&color| color == Color32::WHITE)
                );
            }
        }
    }
    let center = (navigation::bounds(screen).y + 48) * screen.width;
    for divider in [996, 1166] {
        let inked = [center, center + screen.width].into_iter().any(|row| {
            image.pixels[row + divider - 2..row + divider + 4].contains(&Color32::BLACK)
        });
        assert!(inked, "divider at {divider}");
    }
}

#[test]
fn menu_clock_ticks_patch_only_the_status_strip() {
    let ctx = Context::default();
    let mut display = Display::default();
    let screen = Screen::new(1264, 1680).with_status(lichess_ink::StatusLine {
        time: Some((9, 15)),
        battery: Some(87),
        ..Default::default()
    });
    display.patch_menu(&ctx, Page::Home.into(), &screen, false);
    let next = screen.with_status(lichess_ink::StatusLine {
        time: Some((9, 16)),
        battery: Some(87),
        ..Default::default()
    });
    display.patch_menu(&ctx, Page::Home.into(), &next, false);
    assert_eq!(display.regions.len(), 1);
    assert!(display.regions[0].bottom <= next.status_height());
    let mut fresh = Surface::default();
    fresh.menu(Page::Home, next, |_| {});
    assert_eq!(display.surface.pixels(), fresh.pixels());
}

#[test]
fn escape_dismisses_account_menu_and_sign_in_in_native_and_timed_previews() {
    for timed in [false, true] {
        let mut lab = Lab::default();
        lab.status_preview.enabled = !timed;
        if timed {
            lab.display.performance.fps = 120;
        }
        let ctx = Context::default();
        for offset in [324, 128] {
            if offset == 128 {
                lab.mock_sign_in();
            }
            settle(&mut lab, &ctx);
            let before = lab.display.surface.pixels().to_vec();
            let width = lab.screen().width;
            click(&mut lab, &ctx, width - width * offset / 1264);
            settle(&mut lab, &ctx);
            assert!(lab.display.surface.pixels() != before);
            frame(
                &mut lab,
                &ctx,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            settle(&mut lab, &ctx);
            assert!(lab.display.surface.pixels() == before);
            assert!(!lab.quit);
        }
    }
}

#[test]
fn account_sign_in_and_quit_match_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let screen = lab.screen();
        let unit = |n| n * screen.width.min(screen.height) / 1264;
        let sign_in = screen.width - unit(324);
        let account = screen.width - unit(128);
        let content = navigation::content_bounds(screen);

        click(&mut lab, &ctx, sign_in);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        let cancel = sign_in_cancel_point(&lab);
        click_preview(&mut lab, &ctx, cancel);
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.username().is_none());
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        lab.app.navigation.signed_in("LichessInkTester".into());
        lab.app.navigation.set_online(true);
        lab.display.session_boundary();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.username(), Some("LichessInkTester"));
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        click(&mut lab, &ctx, account);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        click_preview(&mut lab, &ctx, (account, content.bottom - unit(38)));
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.username(), Some("LichessInkTester"));
        assert!(lab.log.iter().any(|message| message.contains("App closed")));
        assert!(lab.quit);
        lab.quit = false;
        lab.app.navigation.return_home();
        lab.dirty = true;
        settle(&mut lab, &ctx);

        click(&mut lab, &ctx, account);
        click_preview(&mut lab, &ctx, (account, content.bottom - unit(102)));
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.username().is_none());
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    }
}

#[test]
fn offline_sign_in_retries_pairing_in_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let screen = lab.screen();
        let unit = |n| n * screen.width.min(screen.height) / 1264;
        let sign_in = screen.width - unit(324);
        lab.set_offline(true);
        click(&mut lab, &ctx, sign_in);
        settle(&mut lab, &ctx);
        let error = lab.display.surface.pixels().to_vec();
        lab.set_offline(false);
        let retry = (screen.width / 2 - unit(200), screen.height - unit(79));
        click_preview(&mut lab, &ctx, retry);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), &error[..]);
        let mut pairing = Navigation::default();
        pairing.pairing(lichess_ink::account::PairingCard::new("K0B0123ABC").unwrap());
        assert_eq!(lab.app.navigation.ui_scene(), pairing.ui_scene());
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    }
}

#[test]
fn mock_account_controls_match_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        lab.mock_sign_in();
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.username(), Some("LichessInkTester"));
        assert!(lab.app.navigation.online());
        assert!(
            lab.log
                .iter()
                .any(|message| message.contains("Mock sign in"))
        );
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        lab.mock_sign_out();
        settle(&mut lab, &ctx);
        assert!(lab.app.navigation.username().is_none());
        assert!(
            lab.log
                .iter()
                .any(|message| message.contains("Mock sign out"))
        );
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    }
}

#[test]
fn long_username_account_menu_and_outside_dismiss_match_native_and_timed_previews() {
    for (device, native) in [(Device::Libra2, true), (Device::Clara, false)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = native;
        if !native {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let screen = lab.screen();
        let username: std::sync::Arc<str> = "WWWWWWWWWWWWWWWWWWWW".into();
        lab.app.navigation.signed_in(username.clone());
        lab.display.session_boundary();
        lab.dirty = true;
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
        let closed = lab.display.surface.pixels().to_vec();

        let actions = screen.width - screen.width.min(screen.height) * 179 / 1264;
        click(&mut lab, &ctx, actions);
        settle(&mut lab, &ctx);
        assert_ne!(lab.display.surface.pixels(), closed);
        assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());

        let center = navigation::content_bounds(screen).center();
        click_preview(&mut lab, &ctx, center);
        settle(&mut lab, &ctx);
        assert_eq!(lab.display.surface.pixels(), closed);
        assert_eq!(lab.app.navigation.username(), Some(&*username));
    }
}

#[test]
fn timed_page_controls_clean_settled_ui_changes_once() {
    let (mut lab, ctx, screen) = interactive_lab(3);
    let unit = |n: usize| n * screen.width.min(screen.height) / 1264;
    let bar = lichess_ink::navigation::bounds(screen);
    let preferences = preview_pos(&lab, (screen.width - unit(183), bar.center().1));
    let outside = preview_pos(&lab, (screen.width / 2, screen.height / 2));
    for step in 0..3 {
        let id = lab.display.workers.next_frame_id();
        // Cancel the first press so the three updates stay on the same page.
        let pressed = step % 2 == 0;
        pointer_button(
            &mut lab,
            &ctx,
            if pressed { preferences } else { outside },
            pressed,
        );
        present_lab_menu(&mut lab, &ctx, screen, id, false);
    }
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
    assert!(lab.display.cleaning.ui_due(3));

    click(&mut lab, &ctx, unit(16 + 119));
    assert_eq!(lab.app.navigation.page(), Page::Play);
    let id = queue_lab_menu(&mut lab, &ctx, screen);
    present_lab_menu(&mut lab, &ctx, screen, id, true);
    assert_eq!(lab.app.navigation.page(), Page::Play);
    assert_eq!(lab.display.cleaning.ui_peak_updates(), 0);
    assert_eq!(lab.display.cleaning.peak_updates(), 0);
    assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
    assert_eq!(lab.display.previous, expected_previous(&lab));

    click(&mut lab, &ctx, unit(16 + 36));
    assert_eq!(lab.app.navigation.page(), Page::Home);
    let id = queue_lab_menu(&mut lab, &ctx, screen);
    present_lab_menu(&mut lab, &ctx, screen, id, false);
    assert!(!lab.display.cleaning.ui_due(3));
    assert!(lab.display.cleaning.ui_peak_updates() > 0);
}

#[test]
fn timed_pairing_dismissal_cleans() {
    let (mut lab, ctx, screen) = interactive_lab(1);
    let unit = |n: usize| n * screen.width.min(screen.height) / 1264;
    let bar = lichess_ink::navigation::bounds(screen);
    click_preview(&mut lab, &ctx, (screen.width - unit(324), bar.center().1));
    let id = queue_lab_menu(&mut lab, &ctx, screen);
    present_lab_menu(&mut lab, &ctx, screen, id, false);
    let cancel = sign_in_cancel_point(&lab);
    click_preview(&mut lab, &ctx, cancel);
    let id = queue_lab_menu(&mut lab, &ctx, screen);
    present_lab_menu(&mut lab, &ctx, screen, id, true);
    assert_eq!(lab.display.cleaning.ui_peak_updates(), 0);
    assert_eq!(lab.display.surface.pixels(), expected(&lab).pixels());
}

#[test]
fn queued_navigation_gestures_survive_earlier_actions() {
    let ctx = Context::default();
    let mut lab = Lab::default();
    settle(&mut lab, &ctx);
    let bar = navigation::bounds(lab.screen());
    let now = Instant::now();
    for x in [100, 20] {
        let at = (x, bar.center().1);
        let token = lab.app.begin_press(lab.screen(), at).token;
        lab.app.release_pressed();
        lab.display
            .input
            .enqueue(Gesture::Tap(at), Some(token), now, Duration::ZERO);
    }
    frame(&mut lab, &ctx, vec![]);
    assert_eq!(lab.app.navigation.page(), Page::Play);
    assert!(lab.display.input.pending());
    frame(&mut lab, &ctx, vec![]);
    assert_eq!(lab.app.navigation.page(), Page::Home);
}

#[test]
fn leaving_a_button_cancels_feedback_and_release_in_both_previews() {
    for (device, timed) in [(Device::Libra2, false), (Device::Clara, true)] {
        let mut lab = Lab {
            device,
            ..Default::default()
        };
        let ctx = Context::default();
        lab.status_preview.enabled = !timed;
        if timed {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let s = lab.screen();
        let unit = |n| n * s.width / 1264;
        let bar = navigation::bounds(s);
        let baseline = lab.display.surface.pixels().to_vec();
        for offset in [183, 56] {
            let x = s.width - unit(offset);
            let start = preview_pos(&lab, (x, bar.y + unit(21)));
            let outside = preview_pos(&lab, (x, bar.y + unit(10)));
            pointer_button(&mut lab, &ctx, start, true);
            settle(&mut lab, &ctx);
            assert!(lab.display.surface.pixels() != baseline);
            frame(&mut lab, &ctx, vec![Event::PointerMoved(outside)]);
            settle(&mut lab, &ctx);
            assert!(
                lab.display.surface.pixels() == baseline,
                "stale highlight at {offset}"
            );
            let quit = preview_pos(&lab, (s.width - unit(56), bar.center().1));
            frame(&mut lab, &ctx, vec![Event::PointerMoved(quit)]);
            settle(&mut lab, &ctx);
            assert!(lab.display.surface.pixels() == baseline);
            pointer_button(&mut lab, &ctx, quit, false);
            settle(&mut lab, &ctx);
            assert!(!lab.log.iter().any(|line| line.ends_with("App closed")));
        }
    }
}

#[cfg(feature = "development")]
#[test]
fn crossing_analysis_menu_rows_cancels_instead_of_exiting() {
    for timed in [false, true] {
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        if timed {
            lab.display.performance.fps = 120;
        }
        let ctx = Context::default();
        settle(&mut lab, &ctx);
        let s = lab.screen();
        let unit = |n| n * s.width / 1264;
        click_preview(&mut lab, &ctx, (s.width - unit(80), s.height - unit(39)));
        settle(&mut lab, &ctx);
        let open = lab.display.surface.pixels().to_vec();
        let x = s.width - unit(190);
        let split = s.height - unit(78) - unit(8) - unit(240).div_ceil(3);
        let from = preview_pos(&lab, (x, split - 3));
        let to = preview_pos(&lab, (x, split + 3));
        pointer_button(&mut lab, &ctx, from, true);
        settle(&mut lab, &ctx);
        assert!(lab.display.surface.pixels() != open);
        frame(&mut lab, &ctx, vec![Event::PointerMoved(to)]);
        settle(&mut lab, &ctx);
        assert!(lab.display.surface.pixels() == open);
        pointer_button(&mut lab, &ctx, to, false);
        settle(&mut lab, &ctx);
        assert_eq!(lab.app.navigation.page(), Page::Analysis);
        assert!(lab.display.surface.pixels() == open);
    }
}

#[cfg(feature = "development")]
#[test]
fn focus_loss_restores_the_board_before_a_delayed_drop() {
    use shakmaty::Square::{E2, E4};
    for timed in [true, false] {
        let mut lab = Lab::default();
        lab.app.navigation = Page::Analysis.into();
        lab.display.performance.input = 10_000;
        if timed {
            lab.display.performance.fps = 120;
        }
        let ctx = Context::default();
        settle(&mut lab, &ctx);
        let board = lab.screen().for_analysis();
        let from = preview_pos(&lab, board.square(E2).center());
        let to = preview_pos(&lab, board.square(E4).center());
        pointer_button(&mut lab, &ctx, from, true);
        frame(&mut lab, &ctx, vec![Event::PointerMoved(to)]);
        lab.display.input.make_ready();
        settle(&mut lab, &ctx);
        assert!(lab.app.analysis.board().drag_sprite().is_some());
        pointer_button(&mut lab, &ctx, to, false);
        assert!(lab.display.input.pending());
        let _ = ctx.run(
            RawInput {
                focused: false,
                ..Default::default()
            },
            |ctx| lab.draw(ctx),
        );
        settle(&mut lab, &ctx);
        assert!(!lab.display.input.pending());
        assert!(lab.app.analysis.board().drag_sprite().is_none());
        assert_eq!(lab.app.analysis.board().progress(), (0, 0));
        assert!(
            lab.display.surface.pixels() == expected(&lab).pixels(),
            "timed={timed}"
        );
    }
}

#[cfg(feature = "development")]
#[test]
fn one_batch_keeps_board_taps_and_a_reply_drop_in_order() {
    use shakmaty::Square::{E2, E4, E5, E7};
    for timed in [false, true] {
        let mut lab = Lab::default();
        lab.app.navigation = Page::Analysis.into();
        let ctx = Context::default();
        if timed {
            lab.display.performance.fps = 120;
            lab.display.performance.input = 10_000;
        }
        settle(&mut lab, &ctx);
        let position =
            |square| preview_pos(&lab, lab.screen().for_analysis().square(square).center());
        let button = |square, pressed| Event::PointerButton {
            pos: position(square),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = vec![
            button(E2, true),
            button(E2, false),
            button(E4, true),
            button(E4, false),
            button(E7, true),
            Event::PointerMoved(position(E5)),
            button(E5, false),
        ];
        frame(&mut lab, &ctx, events);
        assert!(lab.display.input.pending());
        lab.display.input.make_ready();
        for _ in 0..4 {
            frame(&mut lab, &ctx, vec![]);
        }
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
        assert!(!lab.display.input.pending());
    }
}

#[cfg(feature = "development")]
#[test]
fn changed_engine_line_cancels_held_and_delayed_taps_even_if_it_returns() {
    use lichess_ink::cloud::{CloudEval, LocalUpdate};
    for queued in [false, true] {
        let mut lab = Lab::default();
        lab.status_preview.enabled = false;
        lab.app.navigation = Page::Analysis.into();
        let screen = lab.screen();
        let fen = lab.app.analysis.sync_cloud().unwrap();
        let settings = lab.app.analysis.settings();
        lab.app
            .analysis
            .apply_cloud(fen.clone(), 1, CloudResult::NotFound);
        let info = |line| LocalUpdate::Info {
            fen: fen.clone(),
            source: settings.local_engine,
            config: settings.local_config(),
            eval: CloudEval::from_uci(&fen, 14, 500, Some(25), None, line)
                .unwrap()
                .into(),
        };
        lab.app.analysis.apply_local(info("e2e4 e7e5"));
        let x = (0..screen.width)
            .step_by(5)
            .find(|&x| {
                lab.app.begin_press(screen, (x, 29));
                lab.app.analysis.engine().pv_pressed == Some((0, 0))
            })
            .unwrap()
            + 5;
        lab.app.release_pressed();
        if queued {
            lab.display.performance.fps = 120;
            lab.display.performance.input = 10_000;
        }
        let ctx = Context::default();
        settle(&mut lab, &ctx);
        let point = preview_pos(&lab, (x, 29));
        pointer_button(&mut lab, &ctx, point, true);
        assert_eq!(lab.app.analysis.engine().pv_pressed, Some((0, 0)));
        if queued {
            pointer_button(&mut lab, &ctx, point, false);
        }
        assert!(lab.display.input.pending());
        lab.app.analysis.apply_local(info("d2d4 d7d5"));
        frame(&mut lab, &ctx, vec![]);
        assert!(!lab.display.input.pending());
        assert_eq!(lab.app.analysis.engine().pv_pressed, None);
        lab.app.analysis.apply_local(info("e2e4 e7e5"));
        pointer_button(&mut lab, &ctx, point, false);
        lab.display.input.make_ready();
        frame(&mut lab, &ctx, vec![]);
        assert_eq!(lab.app.analysis.board().progress(), (0, 0));
    }
}

#[test]
fn replacing_a_pairing_card_invalidates_the_original_cancel_target() {
    use lichess_ink::account::PairingCard;
    for timed in [false, true] {
        let mut lab = Lab::default();
        let ctx = Context::default();
        lab.app
            .navigation
            .pairing(PairingCard::new("K0B0123ABC").unwrap());
        if timed {
            lab.display.performance.fps = 120;
            lab.display.performance.input = 10_000;
        }
        settle(&mut lab, &ctx);
        let at = preview_pos(&lab, sign_in_cancel_point(&lab));
        pointer_button(&mut lab, &ctx, at, true);
        if timed {
            pointer_button(&mut lab, &ctx, at, false);
        }
        assert!(lab.display.input.pending());
        lab.app
            .navigation
            .pairing(PairingCard::new("ABCD123XYZ").unwrap());
        let replacement = lab.app.navigation.clone();
        frame(&mut lab, &ctx, vec![]);
        assert!(!lab.display.input.pending());
        pointer_button(&mut lab, &ctx, at, false);
        lab.display.input.make_ready();
        frame(&mut lab, &ctx, vec![]);
        assert_eq!(lab.app.navigation, replacement);
    }
}

#[cfg(feature = "development")]
#[test]
fn switching_to_a_mock_account_cancels_the_previous_drag_and_release() {
    use shakmaty::Square::{E2, E4};
    let mut lab = Lab::default();
    lab.app.navigation = Page::Analysis.into();
    let ctx = Context::default();
    settle(&mut lab, &ctx);
    let board = lab.screen().for_analysis();
    let from = preview_pos(&lab, board.square(E2).center());
    let at = preview_pos(&lab, board.square(E4).center());
    pointer_button(&mut lab, &ctx, from, true);
    frame(&mut lab, &ctx, vec![Event::PointerMoved(at)]);
    assert!(lab.app.analysis.board().drag_sprite().is_some());
    lab.mock_sign_in();
    assert!(lab.app.analysis.board().drag_sprite().is_none());
    assert!(!lab.display.input.pending());
    pointer_button(&mut lab, &ctx, at, false);
    assert_eq!(lab.app.analysis.board().progress(), (0, 0));
}

#[test]
fn over_the_board_in_native_and_timed_previews() {
    use shakmaty::Square::*;
    for timed in [false, true] {
        let ctx = Context::default();
        let mut lab = Lab::default();
        if timed {
            lab.display.performance.fps = 120;
        }
        settle(&mut lab, &ctx);
        let screen = lab.screen();
        let unit = |n| n * screen.width / 1264;
        click(&mut lab, &ctx, unit(135));
        settle(&mut lab, &ctx);
        let open = navigation::content_bounds(screen).center();
        let tap = |lab: &mut Lab, p| {
            click_preview(lab, &ctx, p);
            settle(lab, &ctx);
        };
        tap(&mut lab, open);
        assert!(lab.app.navigation.shows_game());
        assert!(!lab.app.game.timed());
        tap(&mut lab, (open.0 + unit(350), open.1 - unit(168)));
        assert!(lab.app.navigation.shows_game());
        tap(&mut lab, screen.for_game().square(A8).center());
        tap(&mut lab, (open.0, open.1 - unit(88)));
        // Type 10+3, switching fields with the number pad open.
        use lichess_ink::keyboard::{
            Key::{Char, Done},
            Keyboard,
        };
        let panel = Keyboard::number_pad().panel(screen);
        let key = |k| panel.key_region(k).unwrap().center();
        let field_x = open.0 + unit(208);
        tap(&mut lab, (field_x, open.1 - unit(96)));
        tap(&mut lab, key(Char('1')));
        tap(&mut lab, key(Char('0')));
        tap(&mut lab, (field_x, open.1 - unit(8)));
        tap(&mut lab, key(Char('3')));
        tap(&mut lab, key(Done));
        let sides = open.1 + unit(100);
        tap(&mut lab, (open.0 + unit(80), sides)); // Random
        tap(&mut lab, (open.0 + unit(260), sides)); // Black
        tap(&mut lab, (open.0 - unit(100), sides)); // White
        lab.display.eink.interval = 0;
        if timed {
            assert!(lab.display.cleaning.peak_updates() > 0);
        }
        tap(&mut lab, (open.0, open.1 + unit(216)));
        if timed {
            assert_eq!(lab.display.cleaning.peak_updates(), 0);
            assert!(lab.display.boundary.is_none());
        }
        assert!(lab.app.game.timed());
        let center = screen.content_bounds().center();
        tap(
            &mut lab,
            (screen.width - unit(50), screen.height - unit(39)),
        );
        tap(
            &mut lab,
            (screen.width - unit(50), screen.height - unit(367)),
        );
        tap(&mut lab, (center.0, center.1 + unit(10)));
        assert!(lab.app.game.preferences.flip_pieces_after_move);
        tap(&mut lab, (center.0, center.1 + unit(74)));
        assert!(lab.app.game.preferences.blindfold);
        tap(&mut lab, (center.0 + unit(350), center.1 - unit(107)));
        assert!(lab.display.surface.pieces_hidden());
        for sq in [E2, E4, D7, D5, E4, D5] {
            tap(&mut lab, screen.for_game().square(sq).center());
        }
        assert_eq!(lab.app.game.board().progress(), (3, 3));
        assert_eq!(lab.app.analysis.board().progress(), (0, 0));
        assert!(lab.display.boundary.is_none());
        let mut fresh = Surface::default();
        fresh.game(
            lab.app.navigation.clone(),
            &lab.app.game.view(),
            screen,
            true,
            |_| {},
        );
        assert!(fresh.pixels() == lab.display.surface.pixels());
        tap(&mut lab, (screen.width / 8, screen.height - unit(39)));
        assert_eq!(lab.app.game.board().progress(), (2, 2));
        tap(&mut lab, (screen.width * 11 / 12, screen.height - unit(39)));
        tap(
            &mut lab,
            (screen.width - unit(170), screen.height - unit(125)),
        );
        assert_eq!(lab.app.navigation.page(), Page::Play);
        tap(&mut lab, open);
        assert_eq!(lab.app.game.board().progress(), (2, 2));
        let menu = (screen.width * 11 / 12, screen.height - unit(39));
        let call = (screen.width - unit(50), screen.height - unit(207));
        tap(&mut lab, menu);
        tap(
            &mut lab,
            (screen.width - unit(50), screen.height - unit(447)),
        );
        tap(&mut lab, (open.0, open.1 - unit(176)));
        tap(&mut lab, (open.0 + unit(260), open.1 + unit(12)));
        tap(&mut lab, (open.0 + unit(350), open.1 - unit(168)));
        assert_eq!(lab.app.game.board().progress(), (2, 2));
        assert!(lab.app.game.timed());
        let actions =
            [lichess_ink::dialog::Action::new("", lichess_ink::dialog::ActionStyle::Quiet); 4];
        let dialog = lichess_ink::dialog::Dialog::new("Draw").actions(&actions);
        let action = |i| dialog.action_bounds(screen, i).unwrap().center();
        tap(&mut lab, menu);
        tap(&mut lab, call);
        assert!(lab.app.game.finished());
        tap(&mut lab, dialog.close_bounds(screen).unwrap().center());
        tap(&mut lab, screen.for_game().square(A8).center());
        tap(&mut lab, action(2));
        assert!(!lab.app.game.finished());
        assert_eq!(lab.app.game.board().progress(), (2, 2));
        tap(&mut lab, menu);
        tap(&mut lab, call);
        tap(&mut lab, action(3));
        assert_eq!(lab.app.navigation.page(), Page::Play);
        tap(&mut lab, open);
        assert_eq!(lab.app.game.board().progress(), (0, 0));
        assert!(!lab.app.game.timed());
        tap(&mut lab, (open.0, open.1 + unit(128)));
        for sq in [E2, E4, D7, D5] {
            tap(&mut lab, screen.for_game().square(sq).center());
        }
        tap(&mut lab, menu);
        tap(&mut lab, call);
        tap(&mut lab, action(1));
        assert!(!lab.display.surface.pieces_hidden());
        assert!(lab.app.navigation.shows_analysis());
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
        fresh.analysis(
            lab.app.navigation.clone(),
            &lab.app.analysis.view(),
            screen,
            true,
            |_| {},
        );
        assert!(fresh.pixels() == lab.display.surface.pixels());
    }
}
