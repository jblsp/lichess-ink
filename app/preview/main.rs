use lichess_ink::{Application, InputToken, Interaction, Outcome};
mod background;
use background::Background;
mod connection;
mod controls;

use egui::*;
#[cfg(unix)]
use lichess_ink::account_io;
use lichess_ink::cloud::{CloudResult, LocalSync};
#[cfg(unix)]
use lichess_ink::local::{EnginePaths, LocalWorker};
use lichess_ink::{Analysis, Board, Gesture, Navigation, NavigationAction, Point, Screen};
use lichess_ink::{BoardView, MoveEvent, Status};

use std::time::{Duration, Instant};
mod display;
#[cfg(test)]
use ink_protocol::DEVICES;
use ink_protocol::Device;
fn status(s: Status) -> &'static str {
    match s {
        Status::Free => "Free play",
        Status::Solving => "Solving",
        Status::Solved => "Solved",
        Status::Review => "Review",
        Status::GameOver => "Game over",
        Status::Retry => "Retry",
        Status::FinishedAfterFailure => "Finished after failure",
    }
}
fn describe(event: MoveEvent) -> String {
    let uci = |m: shakmaty::Move| m.to_uci(shakmaty::CastlingMode::Standard);
    match event {
        MoveEvent::Played(m, None) => uci(m).to_string(),
        MoveEvent::Played(m, Some(reply)) => format!("{}   reply {}", uci(m), uci(reply)),
        MoveEvent::Incorrect(m) => format!("{} incorrect, retry", uci(m)),
    }
}
mod cpu;
mod workers;

fn workspace_root() -> &'static std::path::Path {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("app is a workspace member")
}

enum AccountBackend {
    // Headless tests and the pre-start default keep deterministic fake flows.
    Mock,
    #[cfg(unix)]
    Live(account_io::Worker),
    Unavailable,
}

struct Lab {
    paused: Option<display::Paused>,
    background: Background,
    status_preview: controls::StatusPreview,
    readings: lichess_ink::StatusLine,
    clock_due: Instant,
    device: Device,
    custom_size: (usize, usize),
    chart: bool,
    quit: bool,
    app: Application,
    account: AccountBackend,
    #[cfg(unix)]
    local: Option<LocalWorker>,
    #[cfg(unix)]
    local_context: Option<Context>,
    #[cfg(test)]
    fixture: bool,
    #[cfg(test)]
    board: Board,
    log: std::collections::VecDeque<String>,
    started: Instant,
    offline: bool,
    display: display::Display,
    dirty: bool,
    tap: Option<(Instant, Duration)>,
}
impl Default for Lab {
    fn default() -> Self {
        let status_preview = controls::StatusPreview::default();
        Self {
            paused: None,
            background: Default::default(),
            readings: status_preview.initial_readings(),
            status_preview,
            clock_due: Instant::now(),
            device: Device::Custom,
            custom_size: (1264, 1680),
            chart: false,
            quit: false,
            app: Application::default(),
            account: AccountBackend::Mock,
            #[cfg(unix)]
            local: None,
            #[cfg(unix)]
            local_context: None,
            #[cfg(test)]
            fixture: false,
            #[cfg(test)]
            board: Board::default(),
            log: Default::default(),
            started: Instant::now(),
            offline: false,
            display: Default::default(),
            dirty: true,
            tap: None,
        }
    }
}
#[cfg(unix)]
fn account_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Library/Application Support/lichess-ink");
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(data).join("lichess-ink");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".local/share/lichess-ink");
        }
    }
    std::env::temp_dir().join("lichess-ink")
}
impl Lab {
    fn event(&mut self, msg: impl std::fmt::Display) {
        self.log.push_front(format!(
            "{:6.1}s   {msg}",
            self.started.elapsed().as_secs_f32()
        ));
        self.log.truncate(100);
    }
    fn set_readings(&mut self, next: lichess_ink::StatusLine) {
        if self.readings == next {
            return;
        }
        let previous = self.screen();
        self.readings = next;
        self.update_layout(previous);
    }
    fn update_layout(&mut self, previous: Screen) {
        let next = self.screen();
        if next == previous {
            return;
        }
        if next.content_bounds() != previous.content_bounds() {
            #[cfg(test)]
            self.board.cancel_drag();
            self.app.reset_input();
            self.pump_local();
            self.tap = None;
            self.display.clear();
        }
        self.dirty = true;
    }
    fn screen(&self) -> Screen {
        let (_, width, height) = self.device.spec(self.custom_size);
        let screen = Screen::new(width, height);
        if self.status_preview.enabled {
            screen.with_status(self.readings)
        } else {
            screen
        }
    }
    fn set_chart(&mut self, enabled: bool) {
        if self.chart == enabled {
            return;
        }
        self.chart = enabled;
        if self.app.navigation.shows_game() && self.paused.is_none() {
            self.app.game.suspend(enabled, Instant::now());
        }
        self.refresh_session();
        self.dirty = true;
    }
    fn fixture_active(&self) -> bool {
        #[cfg(test)]
        return self.fixture;
        #[cfg(not(test))]
        false
    }
    #[cfg(test)]
    fn puzzle_fixture(&mut self) {
        self.fixture = true;
        self.board = Board::puzzle(
            "q3k1nr/1pp1nQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 b k - 0 17",
            "e8d7 a2e6 d7d8 f7f8",
        )
        .unwrap();
        self.reset_analysis_page();
        self.dirty = true;
    }
    fn analysis_active(&self) -> bool {
        !self.chart
            && !self.fixture_active()
            && self.paused.is_none()
            && self.app.navigation.shows_analysis()
    }

    #[cfg(test)]
    fn reset_analysis_page(&mut self) {
        self.app.reset_input();
        self.refresh_session();
    }
    fn refresh_session(&mut self) {
        self.app.cancel_contact();
        self.tap = None;
        self.display.session_boundary();
        if self.analysis_active() {
            self.pump_analysis();
        } else {
            self.release_local();
        }
    }

    fn invalidate_pending(&mut self) {
        self.tap = None;
        self.display.invalidate_pending();
    }
}
impl Lab {
    fn update(&mut self, ctx: &Context) {
        if self.paused.is_none() {
            self.display.begin_frame(ctx);
        }
        // Even while paused, consume replies so the single cloud slot can clear.
        self.poll_account();
        #[cfg(unix)]
        self.poll_local();
        let now = Instant::now();
        let clock_enabled = self.status_preview.enabled && self.status_preview.time;
        if self.paused.is_none() && clock_enabled && now >= self.clock_due {
            let clock = lichess_ink::device_status::clock();
            self.clock_due =
                now + Duration::from_secs(clock.map_or(60, |(_, _, s)| 60 - u64::from(s.min(59))));
            let time = clock.map(|(h, m, _)| (h, m));
            self.set_readings(lichess_ink::StatusLine {
                time,
                ..self.readings
            });
        }
        if self.paused.is_none() && clock_enabled {
            ctx.request_repaint_after(self.clock_due.saturating_duration_since(now));
        }
        if self.paused.is_none() && self.app.tick_game(now) && !self.chart {
            self.dirty = true;
        }
        self.handle_arrow_keys(ctx);
        self.tick_bar(ctx);
        self.draw(ctx);
        if self.paused.is_none()
            && let Some(wait) = self.app.game.wait(Instant::now())
        {
            ctx.request_repaint_after(wait);
        }
        self.tick_bar(ctx);
    }
}
impl Lab {
    fn toggle_playback(&mut self) {
        if self.app.navigation.shows_game() && !self.chart {
            self.app.game.suspend(self.paused.is_none(), Instant::now());
        }
        if self.paused.take().is_some() {
            self.display.resume();
            self.clock_due = Instant::now();
            self.pump_analysis();
            self.dirty = true;
            self.event("Resumed");
        } else {
            #[cfg(test)]
            self.board.cancel_drag();
            self.app.cancel_contact();
            self.release_local();
            self.tap = None;
            self.paused = Some(self.display.pause());
            self.event("Paused");
        }
    }

    fn set_offline(&mut self, offline: bool) {
        if self.offline == offline {
            return;
        }
        self.offline = offline;
        match &mut self.account {
            AccountBackend::Mock => self.app.navigation.set_online(!offline),
            #[cfg(unix)]
            AccountBackend::Live(account) => account.set_routed(!offline, &mut self.app.navigation),
            AccountBackend::Unavailable => self.app.navigation.set_online(false),
        }
        if offline {
            self.app.analysis.cancel_cloud();
        } else {
            self.app.analysis.retry_cloud();
        }
        self.pump_analysis();
        self.dirty |= !self.chart && !self.fixture_active() && self.paused.is_none();
    }

    fn history_enabled(&self) -> bool {
        !self.chart
            && self.paused.is_none()
            && (self.fixture_active() || self.app.history_enabled())
    }

    fn step_history(&mut self, delta: isize) -> bool {
        if !self.history_enabled() {
            return false;
        }
        if self.fixture_active() {
            #[cfg(test)]
            if !self.board.step_history(delta) {
                return false;
            }
        } else if !self.app.step_history(delta) {
            return false;
        }
        self.invalidate_pending();
        self.pump_analysis();
        self.dirty = true;
        true
    }

    fn handle_arrow_keys(&mut self, ctx: &Context) {
        if !self.history_enabled() || ctx.wants_keyboard_input() {
            return;
        }
        let delta = ctx.input_mut(|input| {
            if !input.focused || input.modifiers != Modifiers::NONE {
                return None;
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                Some(-1)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                Some(1)
            } else {
                None
            }
        });
        if let Some(delta) = delta
            && self.step_history(delta)
        {
            self.display.suppress_history_contact(ctx);
        }
    }

    fn tick_bar(&mut self, ctx: &Context) {
        if !self.analysis_active() {
            return;
        }
        let now = Instant::now();
        if self.app.analysis.modal_open() {
            self.app.analysis.advance_bar(now + Duration::from_secs(1));
            return;
        }
        if self.app.analysis.advance_bar(now) {
            self.dirty = true;
        }
        if let Some(wait) = self.app.analysis.bar_frame_wait(now) {
            ctx.request_repaint_after(wait);
        }
    }

    #[cfg(unix)]
    fn start_account(&mut self, ctx: &Context) {
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        match account_io::Worker::start(account_dir(), !self.offline, wake) {
            Ok(worker) => {
                self.account = AccountBackend::Live(worker);
            }
            Err(err) => {
                self.account = AccountBackend::Unavailable;
                self.event(format!("Account unavailable: {err}"));
            }
        }
    }

    #[cfg(unix)]
    fn poll_local(&mut self) {
        let active = self.analysis_active();
        let screen = self.screen();
        while let Some(worker) = &mut self.local {
            match worker.try_take() {
                Ok(Some(update)) => {
                    if self.app.analysis.apply_local(update) {
                        // More than one suggestion can arrive before the next draw.
                        self.display.revalidate_input(&mut self.app, screen);
                        self.dirty |= active;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    self.local = None;
                    self.app.analysis.release_local();
                    if active {
                        self.app.analysis.dispatch_local(|_| false);
                    }
                    self.event(format!("Engine worker stopped: {err}"));
                    self.dirty |= active;
                    break;
                }
            }
        }
        if active {
            self.dirty |= self.pump_local();
        } else {
            self.release_local();
        }
    }

    #[cfg(unix)]
    fn receive_cloud(&mut self, fen: String, multi_pv: u8, result: CloudResult) {
        self.app
            .analysis
            .receive_cloud(!self.offline, fen, multi_pv, result);
        let screen = self.screen();
        self.display.revalidate_input(&mut self.app, screen);
        if self.analysis_active() {
            // Even a stale reply can unblock a newer position or MultiPV setting.
            self.pump_analysis();
            self.dirty = true;
        }
    }

    #[cfg(unix)]
    fn poll_account(&mut self) {
        loop {
            let next = match &mut self.account {
                AccountBackend::Live(account) => account.try_take(),
                _ => return,
            };
            let update = match next {
                Ok(Some(update)) => update,
                Ok(None) => return,
                Err(err) => {
                    if let AccountBackend::Live(account) = &mut self.account {
                        account.disconnected(&mut self.app.navigation);
                    }
                    self.account = AccountBackend::Unavailable;
                    self.app.analysis.cancel_cloud();
                    self.pump_analysis();
                    self.event(format!("Account worker stopped: {err}"));
                    self.dirty = true;
                    return;
                }
            };
            let update = match update {
                account_io::Update::CloudEval {
                    fen,
                    multi_pv,
                    result,
                } => {
                    self.receive_cloud(fen, multi_pv, result);
                    continue;
                }
                other => other,
            };
            let was_signed_in = self.app.navigation.username().is_some();
            let event = match &mut self.account {
                AccountBackend::Live(account) => account.apply(&mut self.app, update),
                _ => return,
            };
            if was_signed_in != self.app.navigation.username().is_some() {
                self.refresh_session();
            }
            if let Some(event) = event {
                match event {
                    account_io::AccountEvent::SignedIn => self.event("Sign-in completed"),
                    account_io::AccountEvent::SignedOut => self.event("Sign-out completed"),
                    account_io::AccountEvent::Failed(notice) => {
                        self.event(format!("Account request failed: {notice:?}"))
                    }
                    account_io::AccountEvent::Storage => {
                        self.event("Account storage update failed")
                    }
                }
            }
            self.dirty = true;
        }
    }

    #[cfg(not(unix))]
    fn start_account(&mut self, _: &Context) {
        self.account = AccountBackend::Unavailable;
        self.event("Account unavailable: live account I/O requires Unix");
    }

    #[cfg(not(unix))]
    fn poll_account(&mut self) {}

    fn enter_mock_account(&mut self) {
        self.account = AccountBackend::Mock;
        self.app.analysis.cancel_cloud();
        self.release_local();
    }

    fn mock_sign_in(&mut self) {
        if self.fixture_active() {
            return;
        }
        self.enter_mock_account();
        self.app.navigation.signed_in("LichessInkTester".into());
        self.app.navigation.set_online(!self.offline);
        self.refresh_session();
        self.dirty = true;
        self.event("Mock sign in");
    }

    fn mock_sign_out(&mut self) {
        if self.fixture_active() {
            return;
        }
        self.enter_mock_account();
        self.app.navigation.signed_out();
        self.refresh_session();
        self.dirty = true;
        self.event("Mock sign out");
    }

    fn apply_menu_action(&mut self, action: NavigationAction) {
        use lichess_ink::account::{AccountNotice, PairingCard};
        #[cfg(unix)]
        if let AccountBackend::Live(account) = &mut self.account {
            account.handle_action(&mut self.app.navigation, action);
            return;
        }
        let mock = matches!(self.account, AccountBackend::Mock);
        match action {
            NavigationAction::SignIn if mock && !self.offline => self
                .app
                .navigation
                .pairing(PairingCard::new("K0B0123ABC").unwrap()),
            NavigationAction::SignIn => self.app.navigation.notice(AccountNotice::Unavailable),
            NavigationAction::SignOut if mock => self.app.navigation.signed_out(),
            NavigationAction::SignOut => self.app.navigation.notice(AccountNotice::SignOutStorage),
            _ => {}
        }
    }
    fn active_board(&self) -> &Board {
        #[cfg(test)]
        if self.fixture {
            return &self.board;
        }
        self.app.active_board()
    }
    fn pump_analysis(&mut self) {
        self.pump_cloud();
        self.pump_local();
    }

    /// Start the next cloud request when the engine is on and the position is
    /// not cached, or fail immediately while offline/mock. Returns whether the
    /// visible engine state changed.
    fn pump_cloud(&mut self) -> bool {
        if !self.analysis_active() {
            return false;
        }
        let before = self.app.analysis.engine();
        self.app
            .analysis
            .dispatch_cloud(!self.offline, |fen, multi_pv| match &self.account {
                #[cfg(unix)]
                AccountBackend::Live(account) => account.cloud_eval(fen, multi_pv),
                _ => false,
            });
        self.app.analysis.engine() != before
    }

    fn release_local(&mut self) {
        self.app.analysis.release_local();
        #[cfg(unix)]
        LocalWorker::sync_existing(&mut self.local, &LocalSync::Inactive);
    }

    fn pump_local(&mut self) -> bool {
        if !self.analysis_active() {
            return false;
        }
        #[cfg(unix)]
        {
            let mut error = None;
            let changed = self.app.analysis.dispatch_local(|target| {
                LocalWorker::sync_or_start(&mut self.local, target, || {
                    let ctx = self
                        .local_context
                        .clone()
                        .ok_or_else(|| std::io::Error::other("No engine backend"))?;
                    let dir = std::env::var_os("LICHESS_INK_ENGINE_DIR")
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| workspace_root().join("target/engines/host"));
                    LocalWorker::start(EnginePaths::in_dir(dir), move || ctx.request_repaint())
                })
                .unwrap_or_else(|err| {
                    error = Some(err);
                    false
                })
            });
            if let Some(err) = error
                && self.local_context.is_some()
            {
                self.event(format!("Engine unavailable: {err}"));
            }
            changed
        }
        #[cfg(not(unix))]
        self.app.analysis.dispatch_local(|_| false)
    }

    fn patch_preview(&mut self, ctx: &Context, screen: Screen, from_input: bool) {
        if self.fixture_active() {
            #[cfg(test)]
            self.display
                .patch_board(ctx, &self.board, &screen, from_input);
        } else if self.app.navigation.shows_game() {
            self.display.patch_game(ctx, &self.app, screen, from_input);
        } else if self.app.navigation.shows_analysis() {
            self.display.patch_analysis(
                ctx,
                &self.app.analysis,
                self.app.navigation.clone(),
                screen,
                from_input,
            );
        } else {
            self.display
                .patch_menu(ctx, self.app.navigation.clone(), &screen, from_input);
        }
    }

    fn deliver(
        &mut self,
        screen: &Screen,
        token: Option<InputToken>,
        gesture: Gesture,
    ) -> Option<Outcome> {
        #[cfg(test)]
        if self.fixture {
            return Some(Outcome {
                interaction: Interaction::Analysis(self.board.gesture(screen, gesture)),
                position_changed: false,
                mapping_changed: false,
                session_changed: false,
            });
        }
        let Some(token) = token else {
            self.app.cancel_contact();
            return None;
        };
        Some(self.app.deliver(screen, token, gesture))
    }

    fn draw(&mut self, ctx: &Context) {
        self.display.calibration.poll();
        // Exports can complete while paused.
        match self.background.poll() {
            Some(Err(message)) => self.event(message),
            Some(Ok(path)) => self.event(path.display()),
            None => {}
        }
        CentralPanel::default().show(ctx, |ui| {
            if let Some(paused) = &self.paused {
                paused.show(ui);
                return;
            }
            self.handle_escape(ctx);
            if self.resize_preview(ui) {
                return;
            }
            let screen = self.screen();
            let chart = self.chart;
            let fast = !chart && self.display.fast_path();
            let analysis = self.analysis_active();
            let game = !chart && !self.fixture_active() && self.app.navigation.shows_game();

            if !chart {
                let fixture = self.fixture_active();
                self.dirty |= self
                    .display
                    .collect_input(ui, screen, &mut self.app, fixture);
            }
            if fast && self.dirty {
                self.patch_preview(ctx, screen, false);
                self.dirty = false;
            }
            if self.display.animation(ctx, chart) || self.dirty {
                self.dirty = false;
                self.display.queue(
                    ctx,
                    workers::Request {
                        dragging: (analysis || game || self.fixture_active())
                            && self.active_board().drag_sprite().is_some(),
                        content: if game {
                            workers::Content::Game(
                                self.app.game.view(),
                                self.app.navigation.clone(),
                            )
                        } else if analysis {
                            workers::Content::Analysis(
                                self.app.analysis.view(),
                                self.app.navigation.clone(),
                            )
                        } else if !self.chart && !self.fixture_active() {
                            workers::Content::Menu(self.app.navigation.clone())
                        } else if chart {
                            workers::Content::Chart
                        } else {
                            workers::Content::Board(self.active_board().view())
                        },
                        screen: self.screen(),
                        phase: 0,
                        tap: self.tap.take(),
                    },
                );
            }
            let mut native_input = None;
            if let Some((tapped, gesture, token)) = self.display.show(ui)
                && !chart
            {
                let start = Instant::now();
                let moving = matches!(gesture, Gesture::Drag { .. })
                    && self.active_board().drag_sprite().is_some();
                // A queued drop can be cancelled after its drag was displayed.
                if matches!(gesture, Gesture::Cancel) {
                    self.dirty = true;
                    ctx.request_repaint();
                }
                let Some(outcome) = self.deliver(&screen, token, gesture) else {
                    return;
                };
                let invalidate = outcome.invalidates_input();
                let event = match outcome.interaction {
                    Interaction::Ignored => return,
                    Interaction::GameStarted => None,
                    Interaction::Analysis(event) | Interaction::Game(event) => event,
                    Interaction::Navigation(NavigationAction::Quit) => {
                        self.event("App closed");
                        self.quit = true;
                        self.display.invalidate_pending();
                        return;
                    }
                    Interaction::Navigation(action) => {
                        let signed_in = self.app.navigation.username().is_some();
                        self.apply_menu_action(action);
                        if outcome.session_changed {
                            self.refresh_session();
                            if !fast
                                && self.app.navigation.shows_game()
                                && self.app.game.board().progress().1 < 2
                            {
                                self.display.resume();
                            }
                        } else if signed_in != self.app.navigation.username().is_some() {
                            self.display.session_boundary();
                        }
                        self.display.record_input(start.elapsed());
                        if fast {
                            self.patch_preview(ctx, screen, true);
                            self.display.preview_ready(tapped);
                        } else {
                            self.tap = Some((tapped, start.elapsed()));
                            self.dirty = true;
                        }
                        ctx.request_repaint();
                        return;
                    }
                };
                if invalidate {
                    self.app.cancel_contact();
                    self.invalidate_pending();
                }
                if !fast && matches!(outcome.interaction, Interaction::GameStarted) {
                    self.display.game_started();
                }
                if analysis && !matches!(gesture, Gesture::Drag { .. }) {
                    self.pump_analysis();
                }
                let board = self.active_board();
                let message = event.map(|msg| (msg, board.status()));
                let patch = !moving || board.drag_sprite().is_none();
                if fast {
                    native_input = Some(tapped);
                    self.display.record_input(start.elapsed());
                    if patch {
                        self.patch_preview(ctx, screen, true);
                        ctx.request_repaint();
                    }
                } else {
                    self.tap = Some((tapped, start.elapsed()));
                    self.dirty = true;
                    ctx.request_repaint();
                }
                if let Some((msg, state)) = message {
                    self.event(format!("{}   {}", describe(msg), status(state)));
                    if (!game || !self.app.game.timed() || self.app.game.finished())
                        && matches!(msg, MoveEvent::Played(..))
                    {
                        self.display.untimed_boundary();
                    }
                }
            }
            if fast && (self.fixture_active() || analysis || game) {
                #[cfg(test)]
                if self.fixture {
                    self.display.paint_drag(ui, &self.board);
                } else {
                    self.display.paint_drag(ui, self.app.active_board());
                }
                #[cfg(not(test))]
                self.display.paint_drag(ui, self.app.active_board());
                if let Some(at) = native_input {
                    self.display.preview_ready(at);
                }
            }
        });
    }
}
fn main() -> std::io::Result<()> {
    connection::run()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_last_only_for_the_preview_session() {
        let mut lab = Lab::default();
        let defaults = (lab.app.analysis.settings(), lab.app.analysis.options());
        let (mut engine, mut options) = defaults;
        engine.multipv = if engine.multipv == 1 { 2 } else { 1 };
        options.show_gauge = !options.show_gauge;
        lab.app.analysis.set_settings(engine);
        lab.app.analysis.set_options(options);

        lab.toggle_playback();
        lab.toggle_playback();
        lab.set_chart(true);
        lab.set_chart(false);
        assert_eq!(lab.app.analysis.settings(), engine);
        assert_eq!(lab.app.analysis.options(), options);

        let fresh = Lab::default();
        assert_eq!(
            (fresh.app.analysis.settings(), fresh.app.analysis.options()),
            defaults
        );
    }

    #[cfg(feature = "development")]
    #[test]
    fn cloud_requests_wait_for_the_engine_and_fall_back_without_looping() {
        use lichess_ink::cloud::{EngineSource, EngineState};
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(lichess_ink::Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            lab.app.analysis.settings().local_engine,
            EngineSource::Stockfish19Small
        );
        assert!(lab.app.analysis.engine_enabled());
        lab.offline = true;
        assert!(lab.pump_cloud());
        assert_eq!(lab.app.analysis.source(), EngineSource::Stockfish19Small);
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        assert!(
            !lab.pump_cloud(),
            "failed cloud position is not retried in a loop"
        );
        assert!(lab.pump_local());
        assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
        assert!(!lab.pump_local());
        lab.app.analysis.retry_cloud();
        assert!(lab.pump_cloud());
        assert_eq!(lab.app.analysis.source(), EngineSource::Stockfish19Small);
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        assert!(lab.pump_local());
        assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
    }

    #[cfg(feature = "development")]
    #[test]
    fn local_engine_requests_fail_without_a_worker_and_do_not_loop() {
        use lichess_ink::cloud::{EngineSource, EngineState};
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(lichess_ink::Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        lab.offline = true;
        assert!(lab.pump_cloud());
        assert_eq!(lab.app.analysis.source(), EngineSource::Stockfish19Small);
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        assert!(lab.pump_local());
        assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
        assert!(!lab.pump_local());
    }

    #[cfg(feature = "development")]
    #[test]
    fn replacing_the_account_backend_releases_the_pending_cloud_slot() {
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(lichess_ink::Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        let fen = lab.app.analysis.sync_cloud().unwrap();
        lab.enter_mock_account();
        assert!(lab.app.analysis.source().is_local());
        assert!(
            !lab.app
                .analysis
                .apply_cloud(fen.clone(), 1, CloudResult::NotFound)
        );
        lab.app.analysis.retry_cloud();
        assert_eq!(lab.app.analysis.sync_cloud(), Some(fen));
    }

    #[cfg(all(unix, feature = "development"))]
    #[test]
    fn offline_reply_and_reconnect_wait_for_both_pause_and_chart_to_end() {
        use lichess_ink::cloud::{EngineSource, EngineState};
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(lichess_ink::Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        let fen = lab.app.analysis.sync_cloud().unwrap();
        lab.toggle_playback();
        lab.dirty = false;
        lab.set_offline(true);
        lab.receive_cloud(
            fen,
            lab.app.analysis.settings().multipv,
            CloudResult::NotFound,
        );
        assert!(lab.app.analysis.source().is_local());
        assert!(!lab.pump_local());
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        lab.set_offline(false);
        assert_eq!(lab.app.analysis.source(), EngineSource::Cloud);
        assert!(!lab.pump_cloud());
        assert!(!lab.dirty);

        lab.set_chart(true);
        lab.toggle_playback();
        assert_eq!(lab.app.analysis.source(), EngineSource::Cloud);
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        lab.set_chart(false);
        assert!(lab.app.analysis.source().is_local());
        assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
    }

    #[cfg(all(unix, feature = "development"))]
    #[test]
    fn hidden_cloud_reply_caches_history_and_unblocks_the_new_position_on_return() {
        use lichess_ink::cloud::{CloudEval, EngineSource, EngineState};
        use lichess_ink::{Page, navigation};
        use shakmaty::Square::{E2, E4};
        for exit_to_tools in [false, true] {
            let mut lab = Lab {
                app: Application {
                    navigation: Navigation::from(Page::Analysis),
                    ..Default::default()
                },
                ..Default::default()
            };
            let screen = lab.screen();
            let fen = lab.app.analysis.sync_cloud().unwrap();
            let eval = std::sync::Arc::new(
                CloudEval::from_parts(&fen, 16, 200, Some(40), None, "e2e4").unwrap(),
            );
            let board = screen.for_analysis();
            let drop = Gesture::Drop {
                from: board.square(E2).center(),
                at: board.square(E4).center(),
            };
            assert!(lab.app.analysis.gesture(&screen, drop).is_some());
            lab.pump_analysis();
            assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);

            if exit_to_tools {
                lab.app.navigation.exit_analysis().unwrap();
                lab.reset_analysis_page();
            } else {
                lab.set_chart(true);
            }
            lab.dirty = false;
            lab.receive_cloud(
                fen,
                lab.app.analysis.settings().multipv,
                CloudResult::Found(eval.clone()),
            );
            lab.pump_analysis();
            lab.tick_bar(&Context::default());
            assert!(!lab.dirty);
            assert_eq!(lab.app.analysis.source(), EngineSource::Cloud);
            assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);

            if exit_to_tools {
                let link = navigation::content_bounds(screen).center();
                assert_eq!(
                    lab.app.navigation.gesture(&screen, Gesture::Tap(link)),
                    Some(NavigationAction::PageChanged)
                );
                lab.reset_analysis_page();
            } else {
                lab.set_chart(false);
            }
            assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
            assert!(lab.step_history(-1));
            assert_eq!(lab.app.analysis.engine().state, EngineState::Ready(eval));
        }
    }

    #[cfg(all(unix, feature = "development"))]
    #[test]
    fn local_search_restarts_once_on_return_and_ignores_superseded_failures() {
        use lichess_ink::cloud::{EngineState, LocalUpdate};
        use shakmaty::Square::{E2, E4};
        // An impossible engine directory makes each submitted search produce
        // one failure. Use the worker's wake signal, not timing, to count them.
        let dir = std::env::current_exe().unwrap().join("engines");
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = LocalWorker::start(EnginePaths::in_dir(dir), move || {
            let _ = tx.send(());
        })
        .unwrap();
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(lichess_ink::Page::Analysis),
                ..Default::default()
            },
            offline: true,
            local: Some(worker),
            ..Default::default()
        };
        lab.pump_analysis();

        lab.pump_analysis();
        lab.set_chart(true);
        lab.set_chart(false);
        lab.pump_analysis();

        // A different FEN fences the two expected submissions of the first.
        let screen = lab.screen();
        let board = screen.for_analysis();
        let drop = Gesture::Drop {
            from: board.square(E2).center(),
            at: board.square(E4).center(),
        };
        assert!(lab.app.analysis.gesture(&screen, drop).is_some());
        lab.pump_analysis();
        let next = lab.app.analysis.board().fen();
        for _ in 0..3 {
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        let update = lab.local.as_mut().unwrap().try_take().unwrap();
        assert!(matches!(update, Some(LocalUpdate::Failed { fen, .. }) if fen == next));
        assert!(lab.local.as_mut().unwrap().try_take().unwrap().is_none());

        assert!(lab.step_history(-1));
        lab.toggle_playback();
        lab.dirty = false;
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        lab.poll_local();
        assert_eq!(lab.app.analysis.engine().state, EngineState::Loading);
        assert!(!lab.dirty);
        lab.toggle_playback();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        lab.poll_local();
        assert_eq!(lab.app.analysis.engine().state, EngineState::Failed);
    }

    #[cfg(feature = "development")]
    #[test]
    fn arrow_history_navigation_covers_analysis() {
        use lichess_ink::Page;
        use shakmaty::Square::{E2, E4, E5, E7};
        let mut lab = Lab {
            app: Application {
                navigation: Navigation::from(Page::Analysis),
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = lab.screen();
        let layout_screen = screen.for_analysis();
        for (from, to) in [(E2, E4), (E7, E5)] {
            let drop = Gesture::Drop {
                from: layout_screen.square(from).center(),
                at: layout_screen.square(to).center(),
            };
            assert!(lab.app.analysis.gesture(&screen, drop).is_some());
        }
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
        let ctx = Context::default();
        let key = |key| RawInput {
            focused: true,
            events: vec![Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(key(Key::ArrowLeft), |ctx| lab.handle_arrow_keys(ctx));
        assert_eq!(lab.app.analysis.board().progress(), (1, 2));
        let _ = ctx.run(key(Key::ArrowRight), |ctx| lab.handle_arrow_keys(ctx));
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
        let _ = ctx.run(key(Key::ArrowRight), |ctx| lab.handle_arrow_keys(ctx));
        assert_eq!(lab.app.analysis.board().progress(), (2, 2));
    }
    #[test]
    fn pause_retains_preview_until_play() {
        let ctx = Context::default();
        let mut lab = Lab::default();
        let render = |lab: &mut Lab| ctx.run(Default::default(), |ctx| lab.draw(ctx));
        render(&mut lab);
        assert!(lab.display.ready());
        lab.toggle_playback();
        let previous = lab.screen();
        lab.device = Device::Sage;
        lab.update_layout(previous);
        lab.dirty = true;
        for _ in 0..3 {
            let out = render(&mut lab);
            assert!(
                out.textures_delta
                    .set
                    .iter()
                    .all(|(id, _)| *id == TextureId::default())
            );
            assert!(lab.dirty);
        }
        lab.toggle_playback();
        render(&mut lab);
        assert!(!lab.dirty && lab.display.ready());
    }
    #[test]
    fn diagnostics_settle_without_a_repaint_loop() {
        let ctx = Context::default();
        let mut lab = Lab::default();
        let mut idle = false;
        for i in 0..12 {
            let out = ctx.run(
                RawInput {
                    time: Some(i as f64 / 60.),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 800.))),
                    ..Default::default()
                },
                |ctx| lab.draw(ctx),
            );
            idle = out.viewport_output[&ViewportId::ROOT].repaint_delay == Duration::MAX;
        }
        assert!(idle);
    }
    #[test]
    fn board_input_and_export() {
        let mut lab = Lab {
            fixture: true,
            readings: lichess_ink::StatusLine {
                time: Some((9, 15)),
                battery: Some(87),
                ..Default::default()
            },
            ..Default::default()
        };
        let ctx = Context::default();
        let frame = |lab: &mut Lab, events| {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 800.))),
                    events,
                    ..Default::default()
                },
                |ctx| lab.draw(ctx),
            );
            assert!(!output.shapes.is_empty());
            output.textures_delta.set
        };
        let wait_for_display = |lab: &mut Lab| {
            let start = Instant::now();
            loop {
                frame(lab, vec![]);
                if lab.display.ready() {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for_display(&mut lab);
        let rect = lab.display.preview_rect();
        let screen = lab.screen();
        let pawn_position = |row| {
            let (x, y) = screen.tile(4, row).center();
            rect.min
                + rect.size()
                    * vec2(
                        x as f32 / screen.width as f32,
                        y as f32 / screen.height as f32,
                    )
        };
        for row in [6, 4] {
            let pos = pawn_position(row);
            for pressed in [true, false] {
                frame(
                    &mut lab,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::default(),
                        },
                    ],
                );
            }
        }
        assert_eq!(lab.board.progress(), (1, 1));
        // Drag the black pawn e7-e5 after the white tap move.
        let from = pawn_position(1);
        let at = pawn_position(3);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::default(),
        };
        frame(
            &mut lab,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        let start_drag = frame(
            &mut lab,
            vec![Event::PointerMoved(pos2(from.x, from.y + 20.))],
        );
        assert!(lab.board.drag_sprite().is_some());
        assert!(start_drag.iter().any(|(_, delta)| delta.pos.is_some()));
        let start = Instant::now();
        for i in 1..=60 {
            let pos = pos2(at.x, from.y + 20. + (at.y - from.y - 20.) * i as f32 / 60.);
            let previous = lab.board.drag_sprite().unwrap().1;
            let uploads = frame(&mut lab, vec![Event::PointerMoved(pos)]);
            assert_ne!(previous, lab.board.drag_sprite().unwrap().1);
            assert_eq!(lab.display.board_uploads(), (0, 0));
            assert!(uploads.is_empty(), "moving a sprite must reuse the texture");
        }
        eprintln!("Headless Native drag, 60 updates: {:?}", start.elapsed());
        assert_eq!(lab.board.progress(), (1, 1));
        let drop_uploads = frame(&mut lab, vec![button(at, false)]);
        assert!(!drop_uploads.is_empty());
        assert!(
            drop_uploads
                .iter()
                .all(|(_, d)| d.pos.is_some() && d.image.size() == [158, 158])
        );
        assert!(lab.board.drag_sprite().is_none());
        assert_eq!(lab.board.progress(), (2, 2));
        lab.puzzle_fixture();
        wait_for_display(&mut lab);
        let expected = lab.board.render(&lab.screen());
        let timer = Instant::now();
        lab.display.export(&mut lab.background, &ctx).unwrap();
        eprintln!("PNG snapshot and dispatch: {:?}", timer.elapsed());
        lab.display.clear();
        let path = loop {
            if let Some(result) = lab.background.poll() {
                break result.unwrap();
            }
            assert!(timer.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        };
        let mut png =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
                .read_info()
                .unwrap();
        assert_eq!(png.info().size(), (1264, 1680));
        let mut decoded = vec![0; expected.len()];
        png.next_frame(&mut decoded).unwrap();
        assert!(
            decoded == expected,
            "export must preserve the submitted snapshot"
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn previews() {
        let mut lab = Lab::default();
        for device in DEVICES {
            lab.device = device;
            let s = lab.screen();
            assert!(s.width < s.height);
            let frame = lab.board.render(&s);
            assert_eq!(frame.len(), s.width * s.height);
            let r = s.tile(0, 7);
            lab.board.tap(&s, r.x, r.bottom - 1);
            lab.board.tap(&s, r.x, r.bottom - 1);
            assert_eq!(lab.board.progress(), (0, 0));
        }
    }
}
