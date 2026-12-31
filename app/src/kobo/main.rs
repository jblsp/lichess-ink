//! Standalone Libra 2 launcher. Only the guarded session writes the display.
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
macro_rules! diagnostic {
    ($($args:tt)*) => {{
        #[cfg(feature = "development")]
        crate::diagnostics::record(format_args!($($args)*));
    }}
}

#[cfg(unix)]
mod device;
#[cfg(all(unix, feature = "development"))]
mod diagnostics;
#[cfg(unix)]
mod framebuffer;
#[cfg(unix)]
mod handoff;
#[cfg(unix)]
mod panel;
#[cfg(unix)]
mod readings;
#[cfg(unix)]
mod settings;
#[cfg(unix)]
mod touch;
#[cfg(unix)]
mod wifi;

#[cfg(unix)]
fn dense_ui_exit(previous: Option<lichess_ink::UiScene>, next: lichess_ink::UiScene) -> bool {
    previous.is_some_and(|scene| scene.dense_exit_to(next))
}

#[cfg(unix)]
fn page_button_step(code: u16) -> Option<isize> {
    match code {
        touch::KEY_PAGE_PREVIOUS => Some(-1),
        touch::KEY_PAGE_NEXT => Some(1),
        _ => None,
    }
}

#[cfg(unix)]
fn page_button(
    app: &mut lichess_ink::Application,
    input: &mut touch::Input,
    code: u16,
) -> std::io::Result<bool> {
    let Some(delta) = page_button_step(code) else {
        return Ok(false);
    };
    // Page keys are handled even at a history limit or under a dialog.
    if app.step_history(delta) {
        input.discard_pending_touches()?;
    }
    Ok(true)
}

#[cfg(unix)]
fn finish_settings(
    mut game_pending: impl FnMut() -> bool,
    settings: &mut settings::Settings,
    input: &mut touch::Input,
    guard: &std::os::unix::net::UnixStream,
) -> std::io::Result<handoff::Exit> {
    use handoff::Exit;
    use touch::{Event, PowerEvent, Wakeups};

    // Only ordinary Quit gets a grace period. Keep polling power, the cover
    // and the supervisor while the writer acknowledges the latest edit.
    let end = Instant::now() + Duration::from_secs(2);
    let mut retried = false;
    loop {
        if !retried && settings.wake().is_none() {
            // Allow one retry whether a failed acknowledgement arrived
            // before Quit or during the grace period.
            settings.save_if_idle();
            retried = true;
        }
        let saving = game_pending();
        let wake = settings.wake();
        if !saving && wake.is_none() {
            break;
        }
        let now = Instant::now();
        if now >= end {
            diagnostic!("Exit before settings write completed");
            break;
        }
        match input.poll(
            false,
            guard,
            Wakeups {
                settings: wake,
                ..Default::default()
            },
            Some(if saving {
                (end - now).min(Duration::from_millis(20))
            } else {
                end - now
            }),
        )? {
            Some(Event::Settings) => settings.complete(),
            Some(Event::Power(PowerEvent::PowerOff)) => return Ok(Exit::PowerOff),
            Some(Event::Power(PowerEvent::Sleep)) => return Ok(Exit::Sleep),
            Some(Event::Button(code)) if page_button_step(code).is_none() => break,
            _ => {}
        }
    }
    Ok(Exit::Quit)
}

#[cfg(unix)]
fn opening_board(previous: lichess_ink::Page, next: lichess_ink::Page, game_started: bool) -> bool {
    use lichess_ink::Page;
    game_started || (previous != Page::Analysis && next == Page::Analysis)
}

// Present the board before cleaning away the setup dialog or analysis button.
// This uncalibrated Libra 2 delay is not proof of panel completion.
#[cfg(unix)]
#[derive(Default)]
struct OpeningClean(Option<Instant>);

#[cfg(unix)]
impl OpeningClean {
    fn submitted(&mut self, now: Instant) {
        self.0 = Some(now + Duration::from_millis(450));
    }

    fn wait(&self, now: Instant, idle: Duration) -> Duration {
        self.0
            .map_or(idle, |at| idle.min(at.saturating_duration_since(now)))
    }

    fn due(&mut self, now: Instant, event: Option<&touch::Event>) -> bool {
        use touch::Event;
        let Some(at) = self.0 else { return false };
        match event {
            Some(Event::Status) => false,
            None | Some(Event::Account | Event::Settings | Event::Engine) => {
                if now < at {
                    return false;
                }
                self.0 = None;
                true
            }
            Some(_) => {
                // A new gesture or hardware key permanently revokes this opportunity.
                self.0 = None;
                false
            }
        }
    }
}

#[cfg(unix)]
#[derive(Default)]
struct GaugeTimer(Option<Instant>);

#[cfg(unix)]
impl GaugeTimer {
    fn wait(
        &mut self,
        analysis: &mut lichess_ink::Analysis,
        visible: bool,
        now: Instant,
    ) -> Option<Duration> {
        if visible && analysis.modal_open() {
            analysis.advance_bar(now + Duration::from_secs(1));
        }
        let Some(wait) = analysis.bar_frame_wait(now).filter(|_| visible) else {
            self.0 = None;
            return None;
        };
        // Unrelated input and worker wakes don't restart the panel interval.
        let deadline = self
            .0
            .get_or_insert_with(|| now + wait.max(Duration::from_millis(80)));
        Some(deadline.saturating_duration_since(now))
    }

    fn advance(
        &mut self,
        analysis: &mut lichess_ink::Analysis,
        visible: bool,
        now: Instant,
    ) -> bool {
        if !visible || analysis.modal_open() {
            self.0 = None;
            return false;
        }
        if self.0.is_some_and(|deadline| deadline <= now) {
            self.0 = None;
            return analysis.advance_bar(now);
        }
        false
    }
}

#[cfg(unix)]
fn main() -> std::io::Result<()> {
    #[cfg(feature = "development")]
    diagnostics::start();
    let result = run();
    #[cfg(feature = "development")]
    {
        diagnostics::collect();
        diagnostic!(
            "Shutdown: {:?}",
            result.as_ref().map_err(std::io::Error::kind)
        );
        diagnostics::checkpoint();
    }
    result
}

#[cfg(unix)]
fn poll_game(store: &mut Option<lichess_ink::GameStore>, game: &lichess_ink::OverTheBoard) -> bool {
    let Some(store) = store else { return false };
    if let Err(_err) = store.poll(game) {
        diagnostic!("Game save failed: {:?}", _err.kind());
    }
    store.pending()
}

#[cfg(unix)]
fn run() -> std::io::Result<()> {
    use lichess_ink::account_io::{AccountEvent, Worker};
    use lichess_ink::cloud::LocalSync;
    use lichess_ink::local::{EnginePaths, LocalWorker};
    use lichess_ink::{Application, Interaction};
    use lichess_ink::{Gesture, NavigationAction, Surface, merge};
    use readings::Update;
    use std::io::Error;
    use touch::{Event, PowerEvent};

    if !cfg!(all(target_os = "linux", target_arch = "arm")) {
        diagnostic!("Unsupported host");
        return Err(Error::other("Run the ARM build on a Kobo Libra 2"));
    }
    let start = Instant::now();
    diagnostic!("Checking device version");
    let version = std::fs::read_to_string("/mnt/onboard/.kobo/version")?;
    let screen = device::identify(&version)?;

    // Overlap snapshot-buffer preparation with Nickel's silent reconnect.
    // Until handoff, Nickel still owns both the display and the touchscreen.
    // Faulting the snapshot buffer now keeps the first Home frame after Nickel
    // is paused short.
    diagnostic!("Preparing snapshot and input");
    let snapshot = std::thread::spawn(move || {
        let saved = panel::Panel::prefault_snapshot(screen)?;
        let game = lichess_ink::GameStore::load(
            "/mnt/onboard/.adds/lichess-ink/over-the-board.json".into(),
        )
        .inspect_err(|_err| diagnostic!("Game storage unavailable: {:?}", _err.kind()))
        .ok();
        Ok::<_, Error>((saved, settings::Settings::load(), game))
    });
    let input = touch::Input::open()?;
    let mut radio = wifi::Radio::new();
    let prepared = radio.prepare(&input, start)?;
    let (saved, mut settings, game) = snapshot
        .join()
        .map_err(|_| Error::other("snapshot preparation failed"))??;
    if !prepared {
        diagnostic!("Launch cancelled before handoff: input during preflight");
        return Ok(());
    }
    handoff::run(screen, saved, input, move |panel, guard, mut input| {
        diagnostic!("Input ready");
        let (status, routed) = readings::sample(&mut radio);
        diagnostic!("Status sampled: routed {routed}");
        let (mut readings, mut monitor) = Update { status, routed }.start(radio);
        let mut screen = screen.with_status(readings.status);
        let mut app = Application::default();
        let mut store = game.map(|(store, game)| {
            app.game = game;
            store
        });
        settings.apply(&mut app);
        let mut surface = Surface::default();
        surface.menu(app.navigation.clone(), screen, |_| {});
        diagnostic!("Menu rendered");
        panel.home(&surface)?;
        diagnostic!("Home submitted; physical completion unverified");
        input.discard_pending_touches()?;
        let mut account = Worker::start("/usr/local/lichess-ink".into(), readings.routed, || {})
            .inspect_err(|_err| diagnostic!("Account unavailable: {:?}", _err.kind()))
            .ok();
        let mut engine: Option<LocalWorker> = None;
        let mut damage = Vec::with_capacity(4);
        let mut exit = handoff::Exit::Quit;
        let mut gauge = GaugeTimer::default();
        let mut opening = OpeningClean::default();
        let mut progress = handoff::Progress::new();
        loop {
            let saving = poll_game(&mut store, &app.game);
            let previous_page = app.navigation.page();
            let mut game_started = false;
            let now = Instant::now();
            let mut idle = progress.wait(guard, now)?;
            if saving {
                idle = idle.min(Duration::from_millis(50));
            }
            let wait = gauge
                .wait(&mut app.analysis, app.navigation.shows_analysis(), now)
                .unwrap_or(idle)
                .min(idle)
                .min(app.game.wait(now).unwrap_or(idle));
            let event = input.poll(
                panel.inverted(),
                guard,
                touch::Wakeups {
                    status: monitor.as_ref().map(|worker| &worker.wake),
                    account: account.as_ref().map(|worker| &worker.wake),
                    engine: engine.as_ref().map(|worker| &worker.wake),
                    settings: settings.wake(),
                },
                Some(opening.wait(now, wait)),
            )?;
            if opening.due(Instant::now(), event.as_ref())
                && (app.navigation.shows_game() || app.navigation.shows_analysis())
            {
                panel.clean_opening(|| input.safe_for_ui_clean())?;
            }
            let had_event = event.is_some();
            if let Some(event) = event {
                match event {
                    Event::Press(point) => {
                        if !input.begin_press(&mut app, screen, point, panel.inverted()) {
                            continue;
                        }
                    }
                    Event::Drag { from, at } => {
                        if !input.drag(&mut app, screen, from, at) {
                            continue;
                        }
                    }
                    Event::Drop { from, at } => {
                        input.deliver(&mut app, screen, Gesture::Drop { from, at })?;
                    }
                    Event::TouchCancel => input.cancel(&mut app),
                    Event::Tap(point) => {
                        match input.deliver(&mut app, screen, Gesture::Tap(point))? {
                            Interaction::GameStarted => game_started = true,
                            Interaction::Navigation(NavigationAction::Quit) => {
                                diagnostic!("Exit: Quit tapped");
                                if let Some(store) = &mut store {
                                    store.retry();
                                }
                                return finish_settings(
                                    || poll_game(&mut store, &app.game),
                                    &mut settings,
                                    &mut input,
                                    guard,
                                );
                            }
                            Interaction::Navigation(NavigationAction::PageChanged) => {
                                diagnostic!("{:?} selected", app.navigation.page())
                            }
                            Interaction::Navigation(action) => {
                                if let Some(worker) = &mut account {
                                    worker.handle_action(&mut app.navigation, action);
                                } else {
                                    use lichess_ink::account::AccountNotice;
                                    match action {
                                        NavigationAction::SignIn => {
                                            app.navigation.notice(AccountNotice::Unavailable)
                                        }
                                        NavigationAction::SignOut => {
                                            app.navigation.notice(AccountNotice::SignOutStorage)
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Event::Engine => {
                        let mut failure = false;
                        if let Some(worker) = engine.as_mut() {
                            match worker.take() {
                                Ok(Some(update)) => {
                                    #[cfg(feature = "development")]
                                    if let lichess_ink::cloud::LocalUpdate::Failed {
                                        source, ..
                                    } = &update
                                    {
                                        diagnostic!("Engine search failed: {source:?}");
                                    }
                                    app.analysis.apply_local(update);
                                }
                                Ok(None) => {}
                                Err(_err) => {
                                    diagnostic!("Engine worker stopped: {:?}", _err.kind());
                                    failure = true;
                                }
                            }
                        }
                        if failure {
                            app.analysis.release_local();
                            app.analysis.dispatch_local(|_| false);
                            engine = None;
                        }
                    }
                    Event::Settings => {
                        settings.complete();
                        continue;
                    }
                    Event::Account => {
                        let Some(worker) = &mut account else { continue };
                        match worker.take() {
                            Ok(Some(lichess_ink::account_io::Update::CloudEval {
                                fen,
                                multi_pv,
                                result,
                            })) => {
                                #[cfg(feature = "development")]
                                if matches!(result, lichess_ink::cloud::CloudResult::Failed) {
                                    diagnostic!("Cloud evaluation failed");
                                }
                                app.analysis
                                    .receive_cloud(readings.routed, fen, multi_pv, result);
                            }
                            Ok(Some(update)) => match worker.apply(&mut app, update) {
                                Some(AccountEvent::SignedIn) => diagnostic!("Sign-in completed"),
                                Some(AccountEvent::SignedOut) => diagnostic!("Sign-out completed"),
                                Some(AccountEvent::Failed(_notice)) => {
                                    diagnostic!("Account request failed: {_notice:?}")
                                }
                                Some(AccountEvent::Storage) => {
                                    diagnostic!("Account storage update failed")
                                }
                                None => {}
                            },
                            Ok(None) => continue,
                            Err(_err) => {
                                diagnostic!("Account worker stopped: {:?}", _err.kind());
                                worker.disconnected(&mut app.navigation);
                                account = None;
                                app.analysis.cancel_cloud();
                            }
                        }
                    }
                    Event::Status => {
                        let was_routed = readings.routed;
                        readings.refresh(&mut monitor);
                        let Update {
                            status: next,
                            routed,
                        } = readings;
                        let previous = screen.status_height();
                        screen = screen.with_status(next);
                        if previous != screen.status_height() {
                            opening = OpeningClean::default();
                            input.discard_pending_touches()?;
                            app.reset_input();
                        }
                        if routed != was_routed {
                            diagnostic!("Status updated: routed {routed}");
                            if let Some(worker) = &mut account {
                                worker.set_routed(routed, &mut app.navigation);
                            }
                            if routed {
                                app.analysis.retry_cloud();
                            } else {
                                app.analysis.cancel_cloud();
                            }
                        }
                    }
                    Event::Button(code) => {
                        if !page_button(&mut app, &mut input, code)? {
                            diagnostic!("Exit: hardware key {code}");
                            break;
                        }
                    }
                    Event::Power(PowerEvent::Sleep) => {
                        // The resumed Nickel consumes this press to sleep. Do not
                        // keep the reader paused for a cancellable confirmation,
                        // which would leave additional power events queued.
                        diagnostic!("Exit: power button short press");
                        exit = handoff::Exit::Sleep;
                        break;
                    }
                    Event::Power(PowerEvent::PowerOff) => {
                        diagnostic!("Exit: power button held");
                        exit = handoff::Exit::PowerOff;
                        break;
                    }
                }
            }
            let bar_changed = gauge.advance(
                &mut app.analysis,
                app.navigation.shows_analysis(),
                Instant::now(),
            );
            let clock_changed = app.tick_game(Instant::now());
            if !had_event && !bar_changed && !clock_changed {
                continue;
            }
            if app.navigation.shows_analysis() {
                app.analysis.dispatch_cloud(readings.routed, |fen, pv| {
                    account
                        .as_ref()
                        .is_some_and(|worker| worker.cloud_eval(fen, pv))
                });
                app.analysis.dispatch_local(|target| {
                    LocalWorker::sync_or_start(&mut engine, target, || {
                        let dir = std::env::current_exe()
                            .ok()
                            .and_then(|exe| exe.parent().map(|path| path.join("engines")))
                            .unwrap_or_else(|| "/usr/local/lichess-ink/engines".into());
                        LocalWorker::start(EnginePaths::in_dir(dir), || {})
                    })
                    .unwrap_or_else(|_err| {
                        diagnostic!("Engine worker unavailable: {:?}", _err.kind());
                        false
                    })
                });
            } else if engine.is_some() {
                app.analysis.release_local();
                LocalWorker::sync_existing(&mut engine, &LocalSync::Inactive);
            }
            input.revalidate(&mut app, screen);
            settings.observe(&app);
            let dense_exit = dense_ui_exit(surface.ui_scene(), app.navigation.ui_scene());
            let game_entry = previous_page != lichess_ink::Page::OverTheBoard
                && app.navigation.shows_game()
                && app.game.board().progress().1 < 2;
            let opening_board = opening_board(previous_page, app.navigation.page(), game_started);
            if app.navigation.shows_analysis() {
                surface.analysis(
                    app.navigation.clone(),
                    &app.analysis.view(),
                    screen,
                    true,
                    |region| {
                        merge(&mut damage, region);
                    },
                );
            } else if app.navigation.shows_game() {
                surface.game(
                    app.navigation.clone(),
                    &app.game.view(),
                    screen,
                    true,
                    |r| merge(&mut damage, r),
                );
            } else {
                surface.menu(app.navigation.clone(), screen, |region| damage.push(region));
            }
            panel.menu(&surface, &damage, || {
                if !opening_board && (dense_exit || game_entry) {
                    input.safe_for_ui_clean()
                } else {
                    Ok(false)
                }
            })?;
            if opening_board && !damage.is_empty() {
                opening.submitted(Instant::now());
                diagnostic!("Opening board partial submitted");
            }
            damage.clear();
        }
        Ok(exit)
    })
}

#[cfg(not(unix))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::other("Run the ARM build on a Kobo Libra 2"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn clean_on_analysis_entry_and_game_start_only() {
        use lichess_ink::Page::*;
        assert!(opening_board(Play, Analysis, false));
        assert!(opening_board(OverTheBoard, Analysis, false));
        assert!(!opening_board(Analysis, Analysis, false));
        assert!(!opening_board(Analysis, Play, false));
        assert!(!opening_board(Play, OverTheBoard, false));
        assert!(opening_board(OverTheBoard, OverTheBoard, true));
        assert!(!opening_board(OverTheBoard, OverTheBoard, false));
    }

    #[test]
    fn opening_clean_is_one_shot_and_never_follows_new_input() {
        use touch::Event;
        let now = Instant::now();
        let mut clean = OpeningClean::default();
        let idle = Duration::from_secs(2);
        assert_eq!(clean.wait(now, idle), idle);
        clean.submitted(now);
        let delay = clean.wait(now, idle);
        assert!(delay > Duration::ZERO && delay < idle);
        let deadline = now + delay;
        assert!(!clean.due(now, None));
        assert!(!clean.due(now, Some(&Event::Settings)));
        assert_eq!(clean.wait(deadline, idle), Duration::ZERO);
        assert!(clean.due(deadline, None));
        assert!(!clean.due(deadline, None));
        clean.submitted(now);
        assert!(clean.due(deadline, Some(&Event::Engine)));
        assert!(!clean.due(deadline, None));
        for event in [Event::Press((10, 10)), Event::TouchCancel, Event::Button(1)] {
            clean.submitted(now);
            assert!(!clean.due(deadline, Some(&event)));
            assert!(!clean.due(deadline, None));
            assert_eq!(clean.wait(deadline, idle), idle);
        }
    }

    #[test]
    fn offline_and_rejected_cloud_work_fall_back_before_the_next_event() {
        use lichess_ink::{
            Analysis,
            cloud::{CloudResult, LocalSync},
        };
        for routed in [false, true] {
            let mut a = Analysis::default();
            let mut sent = false;
            a.dispatch_cloud(routed, |_, _| {
                sent = true;
                false
            });
            assert_eq!(sent, routed);
            assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
            a.dispatch_cloud(true, |_, _| panic!("wait for explicit recovery"));
            a.retry_cloud();
            let mut pending = None;
            a.dispatch_cloud(true, |fen, pv| {
                pending = Some((fen, pv));
                true
            });
            let (fen, pv) = pending.unwrap();
            a.dispatch_cloud(false, |_, _| panic!("already in flight"));
            assert_eq!(a.sync_local(), LocalSync::Inactive);
            a.receive_cloud(false, fen, pv, CloudResult::NotFound);
            assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
            a.retry_cloud();
            let mut pending = None;
            a.dispatch_cloud(true, |fen, pv| {
                pending = Some((fen, pv));
                true
            });
            let (fen, pv) = pending.expect("an unrouted reply must not cache a miss");
            a.receive_cloud(true, fen, pv, CloudResult::NotFound);
            a.retry_cloud();
            a.dispatch_cloud(true, |_, _| panic!("routed 404 stays cached"));
            assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
        }
    }

    #[test]
    fn offline_route_preserves_cached_cloud_evaluation() {
        use lichess_ink::{
            Analysis,
            cloud::{CloudEval, CloudResult, EngineSource, LocalSync},
        };
        let mut a = Analysis::default();
        let fen = a.sync_cloud().unwrap();
        let eval = CloudEval::from_parts(&fen, 20, 100, Some(15), None, "e2e4").unwrap();
        a.receive_cloud(true, fen, 1, CloudResult::Found(eval.into()));
        a.dispatch_cloud(false, |_, _| panic!("cache hit"));
        assert_eq!(a.source(), EngineSource::Cloud);
        assert_eq!(a.engine().depth(), Some(20));
        assert_eq!(a.sync_local(), LocalSync::Inactive);
    }

    #[test]
    fn gauge_wait_survives_unrelated_wakes_and_stops_when_hidden_or_settled() {
        use lichess_ink::{
            Analysis,
            cloud::{CloudEval, CloudResult},
        };
        let mut a = Analysis::default();
        let fen = a.sync_cloud().unwrap();
        let eval = CloudEval::from_parts(&fen, 20, 100, Some(300), None, "e2e4").unwrap();
        a.receive_cloud(true, fen, 1, CloudResult::Found(eval.into()));
        let mut timer = GaugeTimer::default();
        let start = Instant::now();
        let original = a.engine().bar;
        for ms in [0, 20, 40, 60, 79] {
            let now = start + Duration::from_millis(ms);
            assert_eq!(
                timer.wait(&mut a, true, now),
                Some(Duration::from_millis(80 - ms))
            );
            assert!(!timer.advance(&mut a, true, now));
            assert_eq!(a.engine().bar, original);
        }
        let due = start + Duration::from_millis(80);
        assert!(timer.advance(&mut a, true, due));
        assert_ne!(a.engine().bar, original);
        assert!(timer.wait(&mut a, true, due).is_some());
        assert_eq!(timer.wait(&mut a, false, due), None);
        assert!(!timer.advance(&mut a, false, due + Duration::from_secs(1)));
        assert_eq!(
            timer.wait(&mut a, true, due),
            Some(Duration::from_millis(80))
        );
        assert!(timer.advance(&mut a, true, due + Duration::from_secs(1)));
        assert_eq!(timer.wait(&mut a, true, due + Duration::from_secs(1)), None);
    }

    #[test]
    fn page_buttons_map_to_history_steps() {
        assert_eq!(page_button_step(193), Some(-1));
        assert_eq!(page_button_step(194), Some(1));
        assert_eq!(page_button_step(59), None);
        assert_eq!(page_button_step(35), None);
    }

    #[cfg(feature = "development")]
    #[test]
    fn analysis_menu_exits_to_tools_and_reopens_with_history_but_no_selection() {
        use lichess_ink::{Application, Gesture, NavigationAction, Page, Screen, navigation};
        use shakmaty::Square::{E2, E4, E5, E7};

        let screen = Screen::new(1264, 1680);
        let mut app = Application::default();
        let link = navigation::content_bounds(screen).center();
        for (point, page) in [((760, 1632), Page::Tools), (link, Page::Analysis)] {
            assert_eq!(
                app.navigation.gesture(&screen, Gesture::Tap(point)),
                Some(NavigationAction::PageChanged)
            );
            assert_eq!(app.navigation.page(), page);
        }
        let square = |sq| screen.for_analysis().square(sq).center();
        for point in [square(E2), square(E4), square(E7)] {
            app.gesture(&screen, Gesture::Tap(point));
        }
        assert_eq!(app.analysis.board().progress(), (1, 1));

        // Libra 2 footer menu and its Exit analysis row.
        for point in [(1160, 1640), (1068, 1554)] {
            assert!(app.navigation.analysis_input(screen, Gesture::Tap(point)));
            assert!(app.analysis.press(&screen, point));
            app.gesture(&screen, Gesture::Tap(point));
        }
        assert_eq!(app.navigation.page(), Page::Tools);
        assert_eq!(
            app.navigation.gesture(&screen, Gesture::Tap(link)),
            Some(NavigationAction::PageChanged)
        );
        assert_eq!(app.navigation.page(), Page::Analysis);
        app.gesture(&screen, Gesture::Tap(square(E5)));
        assert_eq!(app.analysis.board().progress(), (1, 1));
        for point in [square(E7), square(E5)] {
            app.gesture(&screen, Gesture::Tap(point));
        }
        assert_eq!(app.analysis.board().progress(), (2, 2));
    }

    #[test]
    fn dense_ui_exit_only_leaves_pairing() {
        use lichess_ink::{
            Gesture, Navigation, NavigationAction, Page, Screen, account, navigation,
        };
        let screen = Screen::new(1264, 1680);
        let home = Navigation::default();
        let play = Navigation::from(Page::Play);
        assert!(!dense_ui_exit(Some(home.ui_scene()), play.ui_scene()));
        assert!(!dense_ui_exit(Some(home.ui_scene()), home.ui_scene()));
        assert!(!dense_ui_exit(None, home.ui_scene()));
        let mut qr = Navigation::default();
        qr.pairing(account::PairingCard::new("K0B0123ABC").unwrap());
        assert!(dense_ui_exit(Some(qr.ui_scene()), home.ui_scene()));
        assert!(!dense_ui_exit(Some(home.ui_scene()), qr.ui_scene()));

        let mut nav = Navigation::default();
        let bar = navigation::bounds(screen);
        let sign_in = (screen.width - 324, bar.center().1);
        assert_eq!(
            nav.gesture(&screen, Gesture::Tap(sign_in)),
            Some(NavigationAction::SignIn)
        );
        assert!(!dense_ui_exit(Some(home.ui_scene()), nav.ui_scene()));
    }
}
