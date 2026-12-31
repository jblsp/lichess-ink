use super::*;
use crate::StatusLine;

fn screens() -> impl Iterator<Item = Screen> {
    [(1264, 1680), (1072, 1448), (1440, 1920)]
        .into_iter()
        .flat_map(|(w, h)| [(w, h), (h, w)])
        .flat_map(|(w, h)| {
            [
                Screen::new(w, h),
                Screen::new(w, h).with_status(StatusLine {
                    battery: Some(75),
                    ..StatusLine::EMPTY
                }),
            ]
        })
}

#[test]
fn home_is_default_and_taps_report_only_page_changes() {
    let screen = Screen::new(1264, 1680);
    let bar = bounds(screen);
    let mut nav = Navigation::default();
    assert_eq!(nav.page(), Page::Home);
    assert_eq!(nav.gesture(&screen, Gesture::Tap((16, bar.y))), None);
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap((88, bar.y))),
        Some(NavigationAction::PageChanged)
    );
    assert_eq!(nav.page(), Page::Play);
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap((182, bar.bottom - 1))),
        None
    );
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap((87, bar.bottom - 1))),
        Some(NavigationAction::PageChanged)
    );
    assert_eq!(nav.page(), Page::Home);
}

#[cfg(feature = "development")]
#[test]
fn tools_link_activates_inside_its_button_and_analysis_exits_from_its_menu() {
    for screen in screens().filter(|s| s.height > s.width) {
        let mut nav = Navigation::from(Page::Tools);
        let area = nav.link_bounds(screen).unwrap();
        for point in [(area.x, area.bottom), (area.right, area.bottom - 1)] {
            assert_eq!(nav.gesture(&screen, Gesture::Tap(point)), None);
            assert_eq!(nav.page(), Page::Tools);
        }
        for point in [(area.x, area.y), (area.right - 1, area.bottom - 1)] {
            let mut nav = Navigation::from(Page::Tools);
            assert!(!nav.analysis_input(screen, Gesture::Tap(point)));
            assert!(nav.press(&screen, point));
            assert_eq!(nav.gesture(&screen, Gesture::Cancel), None);
            assert_eq!(nav.page(), Page::Tools);
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(point)),
                Some(NavigationAction::PageChanged)
            );
            assert_eq!(nav.page(), Page::Analysis);
        }
        let mut nav = Navigation::from(Page::Analysis);
        assert!(nav.link_bounds(screen).is_none());
        assert_eq!(nav.exit_analysis(), Some(NavigationAction::PageChanged));
        assert_eq!(nav.page(), Page::Tools);
    }
}

#[test]
fn page_targets_and_underlines_include_both_edges() {
    let targets = [
        (Page::Home, 0, 72),
        (Page::Play, 72, 167),
        #[cfg(feature = "development")]
        (Page::Puzzles, 167, 293),
        #[cfg(feature = "development")]
        (Page::Learn, 293, 398),
        #[cfg(feature = "development")]
        (Page::Watch, 398, 511),
        #[cfg(feature = "development")]
        (Page::Community, 511, 698),
        #[cfg(feature = "development")]
        (Page::Tools, 698, 803),
    ];
    for screen in screens() {
        let layout = Layout::new(screen);
        let mut pixels = vec![255; screen.width * screen.height];
        for (page, start, end) in targets {
            let unit = |n| scaled(layout.short, n);
            let origin = unit(16);
            let range = origin + unit(start)..origin + unit(end);
            for y in [layout.bar.y, layout.bar.bottom - 1] {
                for x in [range.start, range.end - 1] {
                    let mut nav = Navigation::default();
                    if page == Page::Home {
                        assert_eq!(
                            nav.gesture(&screen, Gesture::Tap((origin + unit(72), y))),
                            Some(NavigationAction::PageChanged)
                        );
                    }
                    assert_eq!(
                        nav.gesture(&screen, Gesture::Tap((x, y))),
                        Some(NavigationAction::PageChanged)
                    );
                    assert_eq!(nav.page(), page);
                    assert_eq!(nav.gesture(&screen, Gesture::Tap((x, y))), None);
                }
            }
            paint(&page.into(), screen, &mut pixels);
            let bottom = &pixels[(screen.height - 1) * screen.width..];
            assert!(
                bottom
                    .iter()
                    .enumerate()
                    .all(|(x, &p)| { p == if range.contains(&x) { 0 } else { 255 } })
            );
        }
    }
}

#[test]
fn margins_and_blank_content_do_nothing() {
    for screen in screens() {
        let layout = Layout::new(screen);
        let y = layout.bar.y;
        let unit = |n| scaled(layout.short, n);
        let right = layout.actions().x;
        let points = [
            (0, y),
            (layout.left - 1, y),
            (layout.left + unit(803), y),
            (screen.width - 1, y),
            (screen.width, y),
            (layout.left, y - 1),
            (layout.left, screen.height),
            (0, content_bounds(screen).center().1),
            (right - 1, y),
            #[cfg(not(feature = "development"))]
            (layout.left + unit(167), y),
            #[cfg(not(feature = "development"))]
            (layout.left + unit(803) - 1, y),
        ];
        let mut nav = Navigation::default();
        for active in [Page::Home, Page::Play] {
            if active == Page::Play {
                assert_eq!(
                    nav.gesture(&screen, Gesture::Tap((layout.left + unit(72), y))),
                    Some(NavigationAction::PageChanged)
                );
            }
            for point in points {
                assert!(
                    nav.gesture(&screen, Gesture::Tap(point)).is_none(),
                    "{screen:?} {point:?}",
                );
                assert_eq!(nav.page(), active);
            }
        }
    }
}

#[test]
fn only_taps_in_the_quit_button_request_exit() {
    for screen in screens() {
        let layout = Layout::new(screen);
        let quit = layout.quit();
        let sign_in = layout.sign_in().center();
        let mut nav = Navigation::from(Page::Play);
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(sign_in)),
            Some(NavigationAction::SignIn)
        );
        nav = Navigation::from(Page::Play);
        for x in [quit.x, quit.right - 1] {
            for y in [quit.y, quit.bottom - 1] {
                assert_eq!(
                    nav.gesture(&screen, Gesture::Tap((x, y))),
                    Some(NavigationAction::Quit)
                );
            }
        }
        for point in [
            (quit.x - 1, quit.y),
            (quit.right, quit.y),
            (quit.x, quit.y - 1),
            (quit.x, quit.bottom),
        ] {
            assert_eq!(nav.gesture(&screen, Gesture::Tap(point)), None);
        }
        let at = quit.center();
        assert_eq!(
            nav.gesture(&screen, Gesture::Drag { from: sign_in, at }),
            None
        );
        assert_eq!(
            nav.gesture(&screen, Gesture::Drop { from: sign_in, at }),
            None
        );
        assert_eq!(nav.gesture(&screen, Gesture::Cancel), None);
        assert_eq!(nav.page(), Page::Play);
    }
}

#[test]
fn preferences_button_opens_the_dialog_across_its_cell() {
    for screen in screens() {
        let layout = Layout::new(screen);
        let preferences = layout.preferences();
        for point in [
            preferences.center(),
            (preferences.x, preferences.y),
            (preferences.right - 1, preferences.bottom - 1),
        ] {
            let mut nav = Navigation::from(Page::Play);
            assert!(nav.press(&screen, point));
            assert_eq!(nav.pressed(), Some(Pressed::Preferences));
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(point)),
                Some(NavigationAction::OverlayChanged)
            );
            assert!(nav.preferences_open());
            assert_eq!(nav.pressed(), None);
            assert_eq!(nav.page(), Page::Play);
            assert_eq!(nav.overlay, None);
        }
    }
}

#[test]
fn dragging_dropping_and_cancel_never_activate_tabs() {
    let screen = Screen::new(1264, 1680);
    let home = (16, bounds(screen).y);
    let play = (88, bounds(screen).y);
    let content = content_bounds(screen).center();
    let mut nav = Navigation::default();
    for target in [Page::Home, Page::Play] {
        if target == Page::Play {
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(play)),
                Some(NavigationAction::PageChanged)
            );
        }
        for from in [home, play, content] {
            for at in [home, play, content] {
                assert_eq!(nav.gesture(&screen, Gesture::Drag { from, at }), None);
                assert_eq!(nav.gesture(&screen, Gesture::Drop { from, at }), None);
                assert_eq!(nav.page(), target);
            }
        }
        assert_eq!(nav.gesture(&screen, Gesture::Cancel), None);
        assert_eq!(nav.page(), target);
    }
}

#[test]
fn scaled_regions_do_not_overlap_and_rotation_preserves_size() {
    for screen in screens().chain([
        Screen::new(0, 0),
        Screen::new(1, 1),
        Screen::new(13, 17),
        Screen::new(600, 800),
        Screen::new(801, 803),
    ]) {
        let layout = Layout::new(screen);
        let content = content_bounds(screen);
        assert_eq!(content.y, screen.status_height());
        assert_eq!(content.bottom, layout.bar.y);
        assert!(content.y <= content.bottom);
        assert_eq!(layout.bar.bottom, screen.height);
        assert!(layout.left + scaled(layout.short, PLAY_END) <= layout.actions().x);
        assert!(layout.left + scaled(layout.short, PLAY_END) <= layout.auth_actions().x);
        #[cfg(feature = "development")]
        assert!(layout.left + scaled(layout.short, LEFT_END) <= layout.actions().x);
        #[cfg(feature = "development")]
        assert!(layout.left + scaled(layout.short, LEFT_END) <= layout.auth_actions().x);
        assert_eq!(
            layout.bar.height(),
            bounds(Screen::new(screen.height, screen.width)).height(),
        );
    }
}

#[test]
fn account_menu_opens_from_the_actions_cell_and_dismisses_outside() {
    for screen in screens() {
        let layout = Layout::new(screen);
        let actions = layout.actions().center();
        let mut nav = Navigation::default();
        nav.signed_in(Arc::from("LichessInkTester"));
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(actions)),
            Some(NavigationAction::OverlayChanged)
        );
        assert_eq!(nav.overlay, Some(Overlay::Account));

        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(content_bounds(screen).center())),
            Some(NavigationAction::OverlayChanged)
        );
        assert_eq!(nav.overlay, None);
        assert_eq!(nav.username(), Some("LichessInkTester"));

        nav.gesture(&screen, Gesture::Tap(actions));
        let [_, sign_out, quit] = account::account_menu(screen).rows();
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(sign_out.center())),
            Some(NavigationAction::SignOut)
        );
        nav.signed_in(Arc::from("LichessInkTester"));
        nav.gesture(&screen, Gesture::Tap(actions));
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(quit.center())),
            Some(NavigationAction::Quit)
        );
    }
}

#[test]
fn online_dot_paints_a_gray_fill_inside_a_black_ring_and_limits_damage() {
    for screen in screens() {
        let mut offline = Navigation::default();
        offline.signed_in(Arc::from("LichessInkTester"));
        let mut online = offline.clone();
        online.set_online(true);
        assert!(online.online());
        let dot = online_dot_bounds(screen).unwrap();
        let (cx, cy) = dot.center();
        let mut a = vec![255; screen.width * screen.height];
        let mut b = a.clone();
        paint(&offline, screen, &mut a);
        paint(&online, screen, &mut b);
        assert_eq!(a[cy * screen.width + cx], 255, "{screen:?}");
        assert_eq!(b[cy * screen.width + cx], ONLINE_FILL_GRAY, "{screen:?}");
        assert_eq!(a[cy * screen.width + dot.x], 0, "{screen:?}");
        assert_eq!(b[cy * screen.width + dot.x], 0, "{screen:?}");
        for y in 0..screen.height {
            for x in 0..screen.width {
                let i = y * screen.width + x;
                if a[i] != b[i] {
                    assert!(dot.contains(x, y), "{screen:?} at {x},{y}");
                }
            }
        }
        let mut regions = Vec::new();
        damage(&offline, &online, screen, |r| regions.push(r));
        assert_eq!(regions, vec![dot], "{screen:?}");
        online.signed_out();
        assert!(!online.online());
    }
}

#[test]
fn tab_press_and_cancel_leave_the_current_page_unchanged() {
    let s = Screen::new(1072, 1448);
    let layout = Layout::new(s);
    let mut nav = Navigation::default();
    for (_, tab) in layout.tabs() {
        assert!(!nav.press(&s, (tab.start, layout.bar.bottom - 1)));
        nav.gesture(&s, Gesture::Cancel);
        assert_eq!(nav, Navigation::default());
    }
}

#[test]
fn navbar_action_buttons_invert_while_pressed_and_clear_on_tap() {
    for screen in screens() {
        let layout = Layout::new(screen);
        for (control, target, expected) in [
            (
                Pressed::SignIn,
                layout.sign_in(),
                Some(NavigationAction::SignIn),
            ),
            (
                Pressed::Preferences,
                layout.preferences(),
                Some(NavigationAction::OverlayChanged),
            ),
            (Pressed::Quit, layout.quit(), Some(NavigationAction::Quit)),
        ] {
            let point = target.center();
            let plain = Navigation::from(Page::Play);
            let mut pressed = plain.clone();
            assert!(pressed.press(&screen, point));
            assert_eq!(pressed.pressed(), Some(control));
            let mut a = vec![255; screen.width * screen.height];
            let mut b = a.clone();
            paint(&plain, screen, &mut a);
            paint(&pressed, screen, &mut b);
            let region = pressed_region(control, screen, &plain).unwrap();
            assert!(
                region.x > target.x
                    && region.right < target.right
                    && region.y > target.y
                    && region.bottom < target.bottom,
                "{control:?} highlight should hug its artwork"
            );
            let mut changed = 0;
            let mut background = false;
            let mut glyph = false;
            for y in 0..screen.height {
                for x in 0..screen.width {
                    let i = y * screen.width + x;
                    if a[i] != b[i] {
                        assert!(region.contains(x, y), "{screen:?} at {x},{y}");
                        changed += 1;
                        background |= a[i] == 255 && b[i] == 0;
                        glyph |= a[i] == 0 && b[i] == 255;
                    }
                }
            }
            assert!(changed > 10 && background && glyph, "{screen:?}");
            let corner = region.y * screen.width + region.x;
            assert_eq!(
                a[corner], b[corner],
                "borderless press should round the corner"
            );
            let mut regions = Vec::new();
            damage(&plain, &pressed, screen, |r| regions.push(r));
            assert_eq!(regions, vec![region], "{screen:?}");
            assert_eq!(pressed.gesture(&screen, Gesture::Tap(point)), expected);
            assert_eq!(pressed.pressed(), None);
            assert_eq!(pressed.page(), Page::Play);
            if control == Pressed::Preferences {
                assert_eq!(pressed.overlay, None);
            }
        }
    }
}

#[test]
fn action_menu_rows_and_account_trigger_invert_while_pressed() {
    let screen = Screen::new(1264, 1680);
    let layout = Layout::new(screen);
    let actions = layout.actions().center();
    let mut nav = Navigation::default();
    nav.signed_in(Arc::from("LichessInkTester"));
    let mut open = nav.clone();
    assert_eq!(
        open.gesture(&screen, Gesture::Tap(actions)),
        Some(NavigationAction::OverlayChanged)
    );
    let [_, sign_out, quit] = account::account_menu(screen).rows();
    for (point, control, action) in [
        (
            sign_out.center(),
            Pressed::ActionMenuRow(1),
            NavigationAction::SignOut,
        ),
        (
            quit.center(),
            Pressed::ActionMenuRow(2),
            NavigationAction::Quit,
        ),
    ] {
        let mut pressed = open.clone();
        assert!(pressed.press(&screen, point));
        assert_eq!(pressed.pressed(), Some(control));
        let mut a = vec![255; screen.width * screen.height];
        let mut b = a.clone();
        paint(&open, screen, &mut a);
        paint(&pressed, screen, &mut b);
        paint_overlay(&open, screen, &mut a);
        paint_overlay(&pressed, screen, &mut b);
        let region = pressed_region(control, screen, &pressed).unwrap();
        assert_eq!(b[region.y * screen.width + region.x], 0);
        let mut inverted = false;
        for y in 0..screen.height {
            for x in 0..screen.width {
                let i = y * screen.width + x;
                if a[i] != b[i] {
                    assert!(region.contains(x, y), "{control:?} at {x},{y}");
                    inverted |= a[i] == 255 && b[i] == 0;
                }
            }
        }
        assert!(inverted, "{control:?}");
        assert_eq!(pressed.gesture(&screen, Gesture::Tap(point)), Some(action));
        assert_eq!(pressed.pressed(), None);
    }

    let mut pressed = nav.clone();
    assert!(pressed.press(&screen, actions));
    assert_eq!(pressed.pressed(), Some(Pressed::Account));
    let region = pressed_region(Pressed::Account, screen, &pressed).unwrap();
    let mut a = vec![255; screen.width * screen.height];
    let mut b = a.clone();
    paint(&nav, screen, &mut a);
    paint(&pressed, screen, &mut b);
    let mut changed = 0;
    for y in 0..screen.height {
        for x in 0..screen.width {
            let i = y * screen.width + x;
            if a[i] != b[i] {
                assert!(region.contains(x, y));
                changed += 1;
            }
        }
    }
    assert!(changed > 10);
}

#[test]
fn action_menu_arrow_points_up_to_the_left_of_the_username() {
    for (width, height) in [(1264, 1680), (1072, 1448)] {
        let screen = Screen::new(width, height);
        let layout = Layout::new(screen);
        let account = layout.account("LichessInkTester");
        let text_width = measure(
            screen,
            "LichessInkTester",
            ACCOUNT_FONT,
            account.text.width(),
        );
        let mut pixels = vec![255; screen.width * screen.height];
        let region = draw_action_menu_arrow(
            screen,
            &layout,
            account.profile,
            account.arrow_x,
            text_width,
            &mut pixels,
        )
        .unwrap();
        let text_x = account.text.right - text_width;
        assert_eq!(
            text_x - region.right,
            scaled(layout.short, ACTION_MENU_ARROW_GAP)
        );
        assert!(region.right < text_x);
        let span = |y: usize| {
            let xs: Vec<_> = (region.x..region.right)
                .filter(|&x| pixels[y * screen.width + x] == 0)
                .collect();
            xs.last().unwrap() - xs.first().unwrap() + 1
        };
        assert!(span(region.y) > 0, "{screen:?}");
        assert!(span(region.bottom - 1) > span(region.y), "{screen:?}");
    }
}

#[test]
fn online_green_fill_edges_stay_tangent_to_the_profile_circle() {
    for (width, height) in [(1264, 1680), (1072, 1448), (1440, 1920)] {
        let screen = Screen::new(width, height);
        let layout = Layout::new(screen);
        let icon = layout.profile_icon();
        let raster = Raster::icon(crate::artwork::PROFILE, PROFILE_ICON, layout.short);
        let (mut right, mut bottom) = (0, 0);
        for y in 0..raster.height {
            for x in 0..raster.width {
                if raster.pixels[y * raster.width + x] < 128 {
                    right = right.max(x);
                    bottom = bottom.max(y);
                }
            }
        }
        let circle_right = (icon.x + right) as isize;
        let circle_bottom = (icon.y + bottom) as isize;
        for radius in [3isize, 6, 9] {
            let (cx, cy) = online_dot_center(icon, radius);
            assert_eq!(cx + radius, circle_right, "{screen:?} radius {radius}");
            assert_eq!(cy + radius, circle_bottom, "{screen:?} radius {radius}");
        }
    }
}

#[test]
fn signed_in_icon_is_large_and_centered_with_the_username() {
    for (width, height) in [(1264, 1680), (1072, 1448)] {
        let screen = Screen::new(width, height);
        let layout = Layout::new(screen);
        let account = layout.account("LichessInkTester");
        let text_width = measure(
            screen,
            "LichessInkTester",
            ACCOUNT_FONT,
            account.text.width(),
        );
        let mut nav = Navigation::default();
        nav.signed_in(Arc::from("LichessInkTester"));
        let mut pixels = vec![255; screen.width * screen.height];
        paint(&nav, screen, &mut pixels);
        let rows = layout.action_rows();
        let ink_y = |x0: usize, x1: usize| {
            let (mut top, mut bottom) = (usize::MAX, 0);
            for y in rows.y..rows.bottom {
                for x in x0..x1 {
                    if pixels[y * screen.width + x] < 128 {
                        top = top.min(y);
                        bottom = bottom.max(y);
                    }
                }
            }
            (top, bottom)
        };
        let center = (account.profile.y + account.profile.bottom) as f32 / 2.0;
        let icon = ink_y(
            account.profile.x,
            account.profile.x + account.profile.width() / 2,
        );
        assert!(
            (icon.0 + icon.1) as f32 / 2.0 - center <= 1.5
                && center - (icon.0 + icon.1) as f32 / 2.0 <= 1.5,
            "{screen:?}"
        );
        assert!(
            icon.1 - icon.0 + 1 >= account.profile.height() - 4,
            "{screen:?} icon fills its box"
        );
        let text = ink_y(account.text.right - text_width, account.text.right);
        assert!(
            (text.0 + text.1) as f32 / 2.0 - center <= 1.5
                && center - (text.0 + text.1) as f32 / 2.0 <= 1.5,
            "{screen:?}"
        );
    }
}

#[test]
fn signed_in_navbar_uses_free_space_before_the_tabs() {
    for (width, height) in [(1264, 1680), (1072, 1448), (1440, 1920)] {
        let screen = Screen::new(width, height);
        let layout = Layout::new(screen);
        let account = layout.account("LichessInkTester");
        let text_width = measure(
            screen,
            "LichessInkTester",
            ACCOUNT_FONT,
            account.text.width(),
        );
        let needed = measure(screen, "LichessInkTester", ACCOUNT_FONT, usize::MAX / 4);
        assert_eq!(text_width, needed, "{screen:?}");
        let left_limit =
            layout.left + scaled(layout.short, TABS_END) + scaled(layout.short, ACCOUNT_GAP);
        assert!(account.arrow_x >= left_limit, "{screen:?}");
        assert!(account.arrow_x < layout.actions().x, "{screen:?}");
        assert_eq!(
            account.text.right,
            account.profile.x - scaled(layout.short, PROFILE_MARGIN)
        );
        let y = layout.action_rows().center().1;
        let hit = account.hit;
        assert!(hit.contains(account.arrow_x, y), "{screen:?}");
        assert!(hit.contains(account.text.right - text_width, y));
        assert!(hit.contains(account.profile.center().0, account.profile.center().1));
        let mut nav = Navigation::default();
        nav.signed_in(Arc::from("LichessInkTester"));
        assert!(nav.press(&screen, (account.arrow_x, y)));
        assert_eq!(nav.pressed(), Some(Pressed::Account));
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap((account.arrow_x, y))),
            Some(NavigationAction::OverlayChanged)
        );
    }
}

#[test]
fn full_page_sign_in_hides_and_restores_the_navbar() {
    let screen = Screen::new(1264, 1680);
    let layout = Layout::new(screen);
    let sign_in = layout.sign_in().center();
    let mut surface = crate::Surface::default();
    surface.menu(Navigation::default(), screen, |_| {});
    let baseline = surface.pixels().to_vec();
    let mut nav = Navigation::default();
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap(sign_in)),
        Some(NavigationAction::SignIn)
    );
    let connecting = Overlay::Connecting;
    assert_eq!(
        account::bounds(screen, &connecting),
        Some(page_bounds(screen))
    );
    surface.menu(nav.clone(), screen, |_| {});
    let underline = (scaled(layout.short, 40), screen.height - 2);
    let index = underline.1 * screen.width + underline.0;
    assert_eq!(baseline[index], 0);
    assert_eq!(surface.pixels()[index], 255);
    let cancel = account::buttons(screen, &connecting).unwrap().0.center();
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap(cancel)),
        Some(NavigationAction::CancelSignIn)
    );
    assert!(nav.overlay.is_none());
    surface.menu(nav, screen, |_| {});
    assert_eq!(surface.pixels(), &baseline[..]);
}

#[test]
fn pairing_uses_full_pages_and_sign_in_notices_retry() {
    let screen = Screen::new(1264, 1680);
    let page = page_bounds(screen);
    for overlay in [
        Overlay::Connecting,
        Overlay::Pairing(PairingCard::new("K0B0123ABC").unwrap()),
        Overlay::Finishing,
        Overlay::SignInNotice(AccountNotice::Expired),
    ] {
        assert_eq!(account::bounds(screen, &overlay), Some(page));
    }
    for overlay in [
        Overlay::Notice(AccountNotice::Revocation),
        Overlay::Notice(AccountNotice::RevocationSkipped),
        Overlay::SigningOut,
    ] {
        let bounds = account::bounds(screen, &overlay).unwrap();
        assert!(content_bounds(screen).contains(bounds.center().0, bounds.center().1));
        assert!(bounds.bottom <= content_bounds(screen).bottom);
    }

    let mut nav = Navigation::default();
    nav.pairing(PairingCard::new("K0B0123ABC").unwrap());
    nav.notice(AccountNotice::Expired);
    assert!(matches!(
        nav.overlay,
        Some(Overlay::SignInNotice(AccountNotice::Expired))
    ));
    let overlay = nav.overlay.clone().unwrap();
    let (retry, _) = account::buttons(screen, &overlay).unwrap();
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap(retry.center())),
        Some(NavigationAction::SignIn)
    );
    assert!(matches!(nav.overlay, Some(Overlay::Connecting)));

    let mut nav = Navigation::default();
    nav.pairing(PairingCard::new("K0B0123ABC").unwrap());
    nav.notice(AccountNotice::Expired);
    let overlay = nav.overlay.clone().unwrap();
    let (_, cancel) = account::buttons(screen, &overlay).unwrap();
    assert_eq!(
        nav.gesture(&screen, Gesture::Tap(cancel.center())),
        Some(NavigationAction::OverlayChanged)
    );
    assert!(nav.overlay.is_none());
}

#[test]
fn oauth_starts_and_retries_directly_and_cancel_preserves_page() {
    for screen in screens() {
        let mut nav = Navigation::from(Page::Play);
        let sign_in = Layout::new(screen).sign_in();
        for point in [
            (sign_in.x, sign_in.y),
            (sign_in.right - 1, sign_in.bottom - 1),
        ] {
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(point)),
                Some(NavigationAction::SignIn)
            );
            for error in [
                AccountNotice::Unavailable,
                AccountNotice::Denied,
                AccountNotice::Expired,
            ] {
                assert_eq!(nav.overlay, Some(Overlay::Connecting));
                nav.notice(error);
                let retry = account::buttons(screen, nav.overlay.as_ref().unwrap())
                    .unwrap()
                    .0;
                assert_eq!(
                    nav.gesture(&screen, Gesture::Tap(retry.center())),
                    Some(NavigationAction::SignIn)
                );
            }
            nav.pairing(PairingCard::new("K0B0123ABC").unwrap());
            let cancel = account::buttons(screen, nav.overlay.as_ref().unwrap())
                .unwrap()
                .0;
            assert_eq!(
                nav.gesture(&screen, Gesture::Tap(cancel.center())),
                Some(NavigationAction::CancelSignIn)
            );
            assert_eq!(nav, Navigation::from(Page::Play));
        }
    }
}
#[test]
fn full_page_sign_in_controls_invert_while_pressed() {
    let screen = Screen::new(1264, 1680);
    for overlay in [
        Overlay::SignInNotice(AccountNotice::Expired),
        Overlay::Connecting,
        Overlay::Pairing(PairingCard::new("K0B0123ABC").unwrap()),
    ] {
        let (first, second) = account::buttons(screen, &overlay).unwrap();
        let base = Navigation {
            overlay: Some(overlay.clone()),
            ..Default::default()
        };
        for point in [first.center(), second.center()] {
            let Some(account::OverlayHit::Button(which)) =
                account::hit(screen, &overlay, point.0, point.1)
            else {
                panic!("{overlay:?} at {point:?}");
            };
            let mut pressed = base.clone();
            assert!(pressed.press(&screen, point));
            assert_eq!(pressed.pressed(), Some(Pressed::DialogButton(which)));
            let mut a = vec![255; screen.width * screen.height];
            let mut b = a.clone();
            paint_overlay(&base, screen, &mut a);
            paint_overlay(&pressed, screen, &mut b);
            let region = pressed_region(Pressed::DialogButton(which), screen, &pressed).unwrap();
            let mut inverted = false;
            for y in 0..screen.height {
                for x in 0..screen.width {
                    let i = y * screen.width + x;
                    if a[i] != b[i] {
                        assert!(region.contains(x, y), "{overlay:?} at {x},{y}");
                        inverted |= a[i] == 255 && b[i] == 0;
                    }
                }
            }
            assert!(inverted, "{overlay:?} at {point:?}");
        }
    }
}

#[test]
fn selecting_a_tab_bolds_its_label_and_moves_the_thicker_underline() {
    for screen in screens() {
        let layout = Layout::new(screen);
        let bar = layout.bar;
        let top = bar.bottom - scaled(layout.short, 5);
        let tabs: Vec<_> = layout.tabs().collect();
        let home_range = &tabs[0].1;
        let mut pixels = vec![37; screen.width * screen.height];
        paint(&Page::Home.into(), screen, &mut pixels);
        assert!(pixels[..bar.y * screen.width].iter().all(|&p| p == 37));
        assert!(
            pixels[bar.y * screen.width..(bar.y + 1) * screen.width]
                .iter()
                .all(|&p| p == 96)
        );
        let home = pixels.clone();
        for (page, range) in tabs.iter().skip(1) {
            paint(&(*page).into(), screen, &mut pixels);
            let mut regular_ink = 0;
            let mut selected_ink = 0;
            let label_top = bar.y + scaled(layout.short, LABEL_ROWS.start);
            let label_bottom = bar.y + scaled(layout.short, LABEL_ROWS.end);
            assert_eq!(
                &pixels[..bar.y * screen.width],
                &home[..bar.y * screen.width]
            );
            for y in bar.y..screen.height {
                let row = y * screen.width;
                for x in 0..screen.width {
                    let i = row + x;
                    if (label_top..label_bottom).contains(&y) && range.contains(&x) {
                        regular_ink += usize::from(255 - home[i]);
                        selected_ink += usize::from(255 - pixels[i]);
                    } else if y >= top && range.contains(&x) {
                        assert_eq!(pixels[i], 0);
                        assert_eq!(home[i], 255);
                    } else if y >= top && home_range.contains(&x) {
                        assert_eq!(pixels[i], 255);
                        assert_eq!(home[i], 0);
                    } else {
                        assert_eq!(pixels[i], home[i], "{screen:?} {page:?} at {x},{y}");
                    }
                }
            }
            assert!(selected_ink > regular_ink, "{screen:?} {page:?}");
        }
        paint(&Page::Home.into(), screen, &mut pixels);
        assert_eq!(pixels, home);
        #[cfg(not(feature = "development"))]
        for y in bar.y + 1..bar.bottom {
            let row = y * screen.width;
            assert!(
                pixels[row + tabs[1].1.end..row + layout.auth_actions().x]
                    .iter()
                    .all(|&p| p == 255)
            );
        }
    }
}

#[test]
fn ui_scene_tracks_structural_changes_only() {
    let screen = Screen::new(1264, 1680);
    let home = Navigation::default();
    let home_scene = home.ui_scene();
    let play = Navigation::from(Page::Play);
    let play_scene = play.ui_scene();
    assert_ne!(home_scene, play_scene);
    assert!(home_scene.safe_transition_to(play_scene));
    assert!(!home_scene.dense_exit_to(play_scene));
    assert!(!home_scene.safe_transition_to(home_scene));

    let mut signed = Navigation::default();
    signed.signed_in("Reader".into());
    let signed_scene = signed.ui_scene();
    signed.set_online(true);
    signed.pressed = Some(Pressed::Quit);
    assert_eq!(signed.ui_scene(), signed_scene);

    // Pairing QR, notices and full-page overlays.
    let mut qr = Navigation::default();
    qr.pairing(PairingCard::new("K0B0123ABC").unwrap());
    let pairing = qr.ui_scene();
    assert!(home_scene.safe_transition_to(pairing));
    assert!(!home_scene.dense_exit_to(pairing));
    assert!(pairing.dense_exit_to(home_scene));
    assert!(!pairing.dense_exit_to(pairing));
    qr.pairing(PairingCard::new("ABCD123456").unwrap());
    assert_eq!(qr.ui_scene(), pairing);
    qr.clear_overlay();
    assert_eq!(qr.ui_scene(), home_scene);
    let mut notice = Navigation::default();
    notice.notice(AccountNotice::Unavailable);
    let inline_notice = notice.ui_scene();
    notice.notice(AccountNotice::Expired);
    assert_eq!(notice.ui_scene(), inline_notice);
    notice.pairing(PairingCard::new("K0B0123ABC").unwrap());
    notice.notice(AccountNotice::Expired);
    assert_ne!(notice.ui_scene(), inline_notice);
    let mut others = Navigation::default();
    for overlay in [
        Overlay::Account,
        Overlay::Connecting,
        Overlay::Finishing,
        Overlay::SigningOut,
    ] {
        others.overlay = Some(overlay);
        assert_ne!(others.ui_scene(), home_scene);
    }

    let mut surface = crate::Surface::default();
    assert_eq!(surface.ui_scene(), None);
    surface.menu(home, screen, |_| {});
    assert_eq!(surface.ui_scene(), Some(home_scene));
    surface.chart(screen);
    assert_eq!(surface.ui_scene(), None);
}

#[test]
fn close_press_preserves_the_dialog_outline() {
    for screen in [Screen::new(758, 1024), Screen::new(1264, 1680)] {
        let mut nav = Navigation::default();
        nav.notice(AccountNotice::Unavailable);
        let close = account::hit_region(
            screen,
            nav.overlay.as_ref().unwrap(),
            account::OverlayHit::Close,
        )
        .unwrap();
        let mut before = vec![255; screen.width * screen.height];
        let mut after = before.clone();
        paint_overlay(&nav, screen, &mut before);
        assert!(nav.press(&screen, (close.x, close.y)));
        paint_overlay(&nav, screen, &mut after);
        let (cx, cy) = close.center();
        assert_ne!(
            before[cy * screen.width + cx],
            after[cy * screen.width + cx]
        );
        for y in close.y..=close.bottom {
            for x in close.x..close.right {
                if x == close.x || x == close.right - 1 || y == close.y || y == close.bottom {
                    assert_eq!(after[y * screen.width + x], 0);
                }
            }
        }
    }
}

#[test]
fn captured_tabs_and_actions_never_transfer_or_rearm_after_contact_loss() {
    use crate::{Application, Interaction};
    for (width, height) in [
        (758, 1024),
        (1072, 1448),
        (1264, 1680),
        (1265, 1681),
        (1440, 1920),
    ] {
        for screen in [
            Screen::new(width, height),
            Screen::new(width, height).with_status(StatusLine {
                time: Some((12, 10)),
                ..StatusLine::EMPTY
            }),
        ] {
            let layout = Layout::new(screen);
            let mut app = Application::default();
            let play = layout
                .tabs()
                .find(|(page, _)| *page == Page::Play)
                .unwrap()
                .1;
            let edge = (play.start, layout.bar.bottom - 1);
            for outside in [
                None,
                Some((play.start - 1, edge.1)),
                Some((play.end, edge.1)),
            ] {
                let mut press = app.begin_press(screen, edge);
                assert!(press.button.is_some());
                assert_eq!(
                    app.navigation.pressed(),
                    None,
                    "tabs have no inverted state"
                );
                assert!(!app.update_press(screen, &mut press, outside));
                assert!(!app.update_press(screen, &mut press, Some(edge)));
                assert_eq!(
                    app.deliver(&screen, press.token, Gesture::Tap(edge))
                        .interaction,
                    Interaction::Ignored
                );
                assert_eq!(app.navigation.page(), Page::Home);
            }
            let sign_in = layout.sign_in().center();
            let quit = layout.quit().center();
            let press = app.begin_press(screen, sign_in);
            assert_eq!(app.navigation.pressed(), Some(Pressed::SignIn));
            assert_eq!(
                app.deliver(&screen, press.token, Gesture::Tap(quit))
                    .interaction,
                Interaction::Ignored
            );
            assert_eq!(app.navigation.pressed(), None);
            let press = app.begin_press(screen, edge);
            let outcome = app.deliver(&screen, press.token, Gesture::Tap(edge));
            assert_eq!(
                outcome.interaction,
                Interaction::Navigation(NavigationAction::PageChanged)
            );
            assert!(!outcome.session_changed);
        }
    }
}

#[test]
fn replaced_dialog_or_account_invalidates_a_queued_action_at_identical_coordinates() {
    use crate::{Application, Interaction};
    let screen = Screen::new(1264, 1680);
    let layout = Layout::new(screen);
    let mut app = Application::default();
    app.gesture(&screen, Gesture::Tap(layout.sign_in().center()));
    let cancel = account::buttons(screen, &Overlay::Connecting)
        .unwrap()
        .0
        .center();
    let press = app.begin_press(screen, cancel);
    app.release_pressed();
    let card = PairingCard::new("K0B0123ABC").unwrap();
    app.navigation.pairing(card.clone());
    assert!(!app.press_valid(screen, &press.token));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(cancel))
            .interaction,
        Interaction::Ignored
    );
    assert_eq!(app.navigation.overlay, Some(Overlay::Pairing(card)));

    app.navigation.notice(AccountNotice::Expired);
    let buttons = account::buttons(screen, app.navigation.overlay.as_ref().unwrap()).unwrap();
    let retry = buttons.0.center();
    let press = app.begin_press(screen, retry);
    app.release_pressed();
    app.navigation.clear_overlay();
    app.navigation.notice(AccountNotice::Expired);
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(retry))
            .interaction,
        Interaction::Ignored
    );
    assert_eq!(
        app.navigation.overlay,
        Some(Overlay::Notice(AccountNotice::Expired))
    );

    let account = layout.actions().center();
    app.navigation.signed_in("Reader".into());
    app.gesture(&screen, Gesture::Tap(account));
    let sign_out = account::account_menu(screen).rows()[1].center();
    let press = app.begin_press(screen, sign_out);
    app.release_pressed();
    app.navigation.signed_out();
    app.navigation.signed_in("Reader".into());
    app.gesture(&screen, Gesture::Tap(account));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(sign_out))
            .interaction,
        Interaction::Ignored
    );
    assert_eq!(app.navigation.overlay, Some(Overlay::Account));
}

#[test]
fn status_content_preserves_contacts_but_mapping_and_session_changes_invalidate_them() {
    use crate::{Application, Interaction};
    let bare = Screen::new(1264, 1680);
    let time = |minute| {
        bare.with_status(StatusLine {
            time: Some((10, minute)),
            ..StatusLine::EMPTY
        })
    };
    let screen = time(5);
    let mut app = Application::default();
    let point = Layout::new(screen).sign_in().center();
    let press = app.begin_press(screen, point);
    assert!(app.press_valid(time(6), &press.token));
    assert!(!app.press_valid(bare, &press.token));
    app.reset_input();
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(point))
            .interaction,
        Interaction::Ignored
    );
    let press = app.begin_press(screen, point);
    assert_eq!(
        app.deliver(&time(6), press.token, Gesture::Tap(point))
            .interaction,
        Interaction::Navigation(NavigationAction::SignIn)
    );
}

#[test]
fn queued_ordinary_tabs_keep_their_original_targets_through_page_changes() {
    use crate::{Application, Interaction};
    let screen = Screen::new(1264, 1680);
    let mut app = Application::default();
    let y = bounds(screen).center().1;
    let queued = [(100, y), (20, y)].map(|point| {
        let press = app.begin_press(screen, point);
        app.release_pressed();
        (press.token, point)
    });
    for ((token, point), page) in queued.into_iter().zip([Page::Play, Page::Home]) {
        let outcome = app.deliver(&screen, token, Gesture::Tap(point));
        assert_eq!(
            outcome.interaction,
            Interaction::Navigation(NavigationAction::PageChanged)
        );
        assert_eq!(app.navigation.page(), page);
        assert!(!outcome.session_changed);
    }
}
