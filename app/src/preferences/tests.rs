use super::*;
use crate::{Application, Gesture, Interaction, Page, StatusLine, Surface, account, analysis};

fn tap(app: &mut Application, s: Screen, point: Point) {
    let press = app.begin_press(s, point);
    assert!(press.button.is_some());
    let outcome = app.deliver(&s, press.token, Gesture::Tap(point));
    assert_ne!(outcome.interaction, Interaction::Ignored);
    assert!(!outcome.session_changed);
}

#[test]
fn system_requires_a_device_theme_and_follows_it_until_overridden() {
    let s = Screen::new(758, 1024);
    let mut app = Application::default();
    app.navigation.set_theme(Theme::System);
    assert_eq!(app.navigation.theme(), Theme::Light);
    assert_eq!(app.navigation.prefs.modes(), [Theme::Dark, Theme::Light]);
    app.navigation.set_system_dark(Some(true));
    assert_eq!(app.navigation.theme(), Theme::System);
    assert!(app.navigation.prefs.dark());
    app.navigation.set_system_dark(Some(false));
    assert!(!app.navigation.prefs.dark());

    app.navigation.open_preferences();
    let select = Layout::new(s, app.navigation.prefs).select;
    tap(&mut app, s, select.field.center());
    tap(&mut app, s, select.row(0).center());
    app.navigation.set_system_dark(Some(true));
    app.navigation.set_system_dark(Some(false));
    assert_eq!(app.navigation.theme(), Theme::Dark);
    assert!(app.navigation.prefs.dark());
    tap(&mut app, s, select.field.center());
    tap(&mut app, s, select.row(2).center());
    assert_eq!(app.navigation.theme(), Theme::System);
    assert!(!app.navigation.prefs.dark());

    tap(&mut app, s, select.field.center());
    let press = app.begin_press(s, select.row(0).center());
    app.navigation.set_system_dark(None);
    assert!(!app.press_valid(s, &press.token));
    assert_eq!(app.navigation.prefs.dialog, Some(Dialog::default()));
    assert_eq!(app.navigation.theme(), Theme::Light);
}

#[test]
fn account_and_analysis_open_the_same_modal_and_cancel_departed_presses() {
    let s = Screen::new(1264, 1680);
    let mut app = Application::default();
    app.navigation.signed_in("Reader".into());
    tap(&mut app, s, (1164, 1632));
    tap(&mut app, s, account::account_menu(s).rows()[0].center());
    assert!(app.navigation.preferences_open());
    let layout = Layout::new(s, app.navigation.prefs);
    let field = layout.select.field.center();
    tap(&mut app, s, field);
    let dark = layout.select.row(0).center();
    let mut press = app.begin_press(s, dark);
    assert!(!app.update_press(s, &mut press, Some(layout.select.row(1).center())));
    assert!(!app.update_press(s, &mut press, Some(dark)));
    assert_eq!(
        app.deliver(&s, press.token, Gesture::Tap(dark)).interaction,
        Interaction::Ignored
    );
    assert_eq!(app.navigation.theme(), Theme::Light);
    tap(&mut app, s, dark);
    tap(&mut app, s, layout.frame.close.target.center());
    assert!(!app.navigation.preferences_open());

    app.navigation.change_page(Page::Analysis);
    tap(&mut app, s, (1214, 1641));
    tap(&mut app, s, analysis::menu_layout(s).rows()[1].center());
    assert!(app.navigation.preferences_open());
    assert_eq!(app.navigation.theme(), Theme::Dark);
    assert!(app.analysis.modal_open());
    assert!(!app.history_enabled());
    app.navigation.signed_out();
    app.reset_input();
    assert!(app.analysis.modal_open());
    tap(&mut app, s, field);
    app.dismiss_overlay();
    assert_eq!(app.navigation.prefs.dialog, Some(Dialog::default()));
    app.dismiss_overlay();
    assert!(app.history_enabled());
    assert_eq!(app.navigation.page(), Page::Analysis);
}

#[test]
fn retained_theme_changes_preserve_the_board_and_repaint_only_damaged_pixels() {
    for (w, h) in [(758, 1024), (1081, 1433), (1264, 1680)] {
        let s = Screen::new(w, h).with_status(StatusLine {
            battery: Some(76),
            ..Default::default()
        });
        let mut nav = Navigation::from(Page::Analysis);
        let view = crate::Analysis::default().view();
        let mut retained = Surface::default();
        retained.analysis(nav.clone(), &view, s, true, |_| {});
        let light = retained.pixels().to_vec();
        let mut shown = light.clone();
        let mut compare = |nav: &Navigation| {
            let mut regions = Vec::new();
            retained.analysis(nav.clone(), &view, s, true, |r| regions.push(r));
            for r in regions {
                for row in r.rows(w) {
                    shown[row.clone()].copy_from_slice(&retained.pixels()[row]);
                }
            }
            let mut fresh = Surface::default();
            fresh.analysis(nav.clone(), &view, s, true, |_| {});
            assert!(shown == fresh.pixels());
            assert!(retained.pixels() == fresh.pixels());
        };
        nav.open_preferences();
        let layout = Layout::new(s, nav.prefs);
        compare(&nav);
        for point in [
            layout.select.field.center(),
            layout.about.center(),
            layout.tab.center(),
            layout.select.field.center(),
            layout.select.row(0).center(),
            layout.frame.close.target.center(),
        ] {
            nav.press(&s, point);
            compare(&nav);
            nav.gesture(&s, Gesture::Tap(point));
            compare(&nav);
        }
        assert!(nav.prefs.dark() && !nav.preferences_open());
        assert_ne!(light[0], shown[0]);
        for row in s.for_analysis().board_bounds().rows(w) {
            assert!(light[row.clone()] == shown[row]);
        }
        nav.set_theme(Theme::Light);
        retained.analysis(nav, &view, s, true, |_| {});
        assert!(light == retained.pixels());
    }
}

#[test]
fn about_hides_theme_controls_and_cancels_departed_presses() {
    for (w, h) in [(600, 800), (1081, 1433), (1264, 1680), (1860, 2480)] {
        let s = Screen::new(w, h);
        let mut app = Application::default();
        app.navigation.open_preferences();
        let layout = Layout::new(s, app.navigation.prefs);
        let about = layout.about.center();
        let mut press = app.begin_press(s, about);
        assert!(!app.update_press(s, &mut press, Some(layout.tab.center())));
        assert!(!app.update_press(s, &mut press, Some(about)));
        assert_eq!(
            app.deliver(&s, press.token, Gesture::Tap(about))
                .interaction,
            Interaction::Ignored
        );
        tap(&mut app, s, about);
        assert!(app.navigation.prefs.dialog.unwrap().about);
        assert!(
            app.navigation
                .prefs
                .hit(s, layout.select.field.center())
                .is_none()
        );
        tap(&mut app, s, layout.tab.center());
        assert_eq!(app.navigation.prefs.dialog, Some(Dialog::default()));
    }
}
