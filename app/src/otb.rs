//! Local play. Review moves the cursor without changing the live turn.
use crate::application::BoardAction;
use crate::{
    Board, BoardView, Gesture, MoveEvent, Point, Region, Screen, analysis, dialog, keyboard,
};
use shakmaty::{Color, Position};
use std::time::{Duration, Instant};
mod render;
mod setup;
use setup::{Draft, SetupHit, TimeControl};
#[cfg(any(feature = "preview", feature = "kobo"))]
pub(crate) mod store;
#[cfg(test)]
mod tests;

#[cfg(test)]
const START: Duration = Duration::from_secs(600);
type Times = [Duration; 2];

impl crate::Application {
    pub fn tick_game(&mut self, now: Instant) -> bool {
        let changed = self.game.tick(now);
        // A flag fall takes precedence over a global dialog, even on resume.
        if self.game.show_result
            && self.navigation.shows_game()
            && self.navigation.preferences_open()
        {
            self.navigation.clear_overlay();
            return true;
        }
        changed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    Board,
    Button(usize),
    NewGame,
    Preferences,
    GlobalPreferences,
    Preference(usize),
    ClosePreferences,
    Setup(SetupHit),
    Key(keyboard::Key),
    CallDraw,
    Exit,
    Reopen,
    Dialog(dialog::Hit),
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finish {
    Win(Color),
    Timeout(Color),
    Stalemate,
    Draw,
    CalledDraw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overlay {
    Menu { can_draw: bool },
    Preferences(OtbPreferences),
    Result(Finish),
    Setup(Draft),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OtbPreferences {
    pub flip_pieces_after_move: bool,
    pub blindfold: bool,
}

pub struct OverTheBoard {
    pub(crate) board: Board,
    pub preferences: OtbPreferences,
    preferences_open: bool,
    control: TimeControl,
    started: bool,
    setup: Option<Draft>,
    times: Times,
    // Both clocks at each completed ply, including the initial position.
    history: Vec<Times>,
    running: Option<Instant>,
    result: Option<Finish>,
    show_result: bool,
    menu: bool,
    pressed: Option<Hit>,
    pub(crate) revision: u64,
    save_revision: u64,
}

impl Default for OverTheBoard {
    fn default() -> Self {
        let control = TimeControl::default();
        Self {
            started: false,
            setup: Some(Draft::new(control, false)),
            ..Self::configured(control)
        }
    }
}

impl OverTheBoard {
    fn configured(control: TimeControl) -> Self {
        let times = [control.initial(); 2];
        Self {
            board: Board::default(),
            preferences: OtbPreferences::default(),
            preferences_open: false,
            control,
            started: true,
            setup: None,
            times,
            history: vec![times],
            running: None,
            result: None,
            show_result: false,
            menu: false,
            pressed: None,
            revision: 0,
            save_revision: 0,
        }
    }
}

#[derive(Clone)]
pub struct GameView {
    pub(crate) board: BoardView,
    pub(crate) info: Info,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Info {
    progress: (usize, usize),
    flipped: bool,
    seconds: [u64; 2],
    timed: bool,
    material: [i8; 5],
    finished: bool,
    pub(crate) overlay: Option<Overlay>,
    pressed: Option<Hit>,
}

fn seconds(time: Duration) -> u64 {
    time.as_nanos().div_ceil(1_000_000_000) as u64
}

impl OverTheBoard {
    pub fn board(&self) -> &Board {
        &self.board
    }
    pub fn finished(&self) -> bool {
        self.result.is_some()
    }
    pub fn timed(&self) -> bool {
        self.started && self.control.enabled
    }
    fn side(&self) -> usize {
        self.board.progress().1 % 2
    }
    fn start(&mut self, now: Instant) {
        // As in scalachess Game.applyClock, both opening moves are untimed.
        self.running = (self.control.enabled
            && self.setup.is_none()
            && self.board.progress().1 >= 2
            && !self.finished())
        .then_some(now);
    }
    pub(crate) fn open(&mut self, now: Instant) {
        if self.finished() {
            self.take_game();
        } else if self.needs_setup() {
            self.setup = Some(Draft::new(self.control, self.board.flipped));
        }
        self.start(now);
    }
    pub(crate) fn take_game(&mut self) -> Board {
        self.replace(Self::default())
    }
    fn replace(&mut self, mut fresh: Self) -> Board {
        fresh.preferences = self.preferences;
        fresh.revision = self.revision + 1;
        fresh.save_revision = self.save_revision + 1;
        std::mem::replace(self, fresh).board
    }
    pub(crate) fn needs_setup(&self) -> bool {
        !self.started
    }
    fn exit(&mut self) {
        self.running = None;
        self.board.step(isize::MAX);
        self.reset_input();
        if self.started {
            self.save_revision += 1;
        }
    }
    #[cfg(feature = "preview")]
    pub fn suspend(&mut self, paused: bool, now: Instant) {
        if paused {
            self.tick(now);
            self.running = None;
            self.save_revision += 1;
        } else {
            self.start(now)
        }
    }
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let since = self.running?;
        let left = self.times[self.side()];
        Some(
            (left - Duration::from_secs(seconds(left).saturating_sub(1)))
                .saturating_sub(now.saturating_duration_since(since)),
        )
    }
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(since) = self.running else {
            return false;
        };
        let side = self.side();
        let before = seconds(self.times[side]);
        self.times[side] = self.times[side].saturating_sub(now.saturating_duration_since(since));
        self.running = Some(now.max(since));
        let after = seconds(self.times[side]);
        if after == 0 {
            let pos = self.board.latest_position();
            self.finish(if pos.has_insufficient_material(!pos.turn()) {
                Finish::Draw
            } else {
                Finish::Timeout(!pos.turn())
            });
        } else if before.div_ceil(10) != after.div_ceil(10) {
            // Bound clock rollback on abrupt power loss without writing every tick.
            self.save_revision += 1;
        }
        before != after
    }
    fn finish(&mut self, result: Finish) {
        self.running = None;
        self.preferences_open = false;
        self.board.step(isize::MAX);
        self.reset_input();
        self.result = Some(result);
        self.show_result = true;
        self.save_revision += 1;
    }
    pub(crate) fn history_enabled(&self) -> bool {
        self.started && self.setup.is_none() && !self.preferences_open && !self.show_result
    }
    pub(crate) fn step_history(&mut self, delta: isize) -> bool {
        if !self.board.step_history(delta) {
            return false;
        }
        self.cancel_press();
        true
    }
    fn overlay(&self) -> Option<Overlay> {
        if let Some(control) = self.setup {
            Some(Overlay::Setup(control))
        } else if self.preferences_open {
            Some(Overlay::Preferences(self.preferences))
        } else if self.show_result {
            self.result.map(Overlay::Result)
        } else if self.menu {
            Some(Overlay::Menu {
                can_draw: self.started && !self.finished(),
            })
        } else {
            None
        }
    }
    pub(crate) fn dismiss_overlay(&mut self) -> bool {
        if self.setup.as_mut().is_some_and(Draft::cancel_edit) {
            self.reset_input();
            return true;
        }
        self.dismiss_at(Instant::now())
    }
    fn dismiss_at(&mut self, now: Instant) -> bool {
        if self.overlay().is_none() {
            return false;
        }
        self.reset_input();
        self.preferences_open = false;
        if self.setup.take().is_some() {
            self.start(now);
        } else {
            self.show_result = false;
        }
        true
    }
    pub(crate) fn reset_input(&mut self) {
        self.board.reset_input();
        self.cancel_press();
    }
    fn cancel_press(&mut self) {
        self.revision += 1;
        self.menu = false;
        self.release();
    }
    pub(crate) fn release(&mut self) -> bool {
        self.pressed.take().is_some()
    }
    pub(crate) fn capture(&mut self, s: Screen, point: Point) -> (Hit, Option<Region>) {
        let (hit, target) = self.hit(s, point);
        self.pressed = target.map(|_| hit);
        (hit, target)
    }
    pub(crate) fn hit(&self, s: Screen, (x, y): Point) -> (Hit, Option<Region>) {
        if let Some(overlay) = self.overlay() {
            return overlay.hit(s, x, y);
        }
        let layout = analysis::Layout::new(s);
        let progress = self.board.progress();
        if layout.footer.contains(x, y) {
            for i in 0..7 {
                let r = layout.button(i);
                if r.contains(x, y) && enabled(progress, self.finished(), i) {
                    return (Hit::Button(i), Some(r));
                }
            }
        } else if s.for_game().board_bounds().contains(x, y) {
            if self.needs_setup() {
                return (Hit::NewGame, None);
            }
            if self.finished() {
                return (Hit::Reopen, None);
            }
            if progress.0 == progress.1 {
                return (Hit::Board, None);
            }
        }
        (Hit::Outside, None)
    }
    fn increment(&self) -> Duration {
        if self.control.enabled && self.history.len() > 2 {
            Duration::from_secs(self.control.increment.into())
        } else {
            Duration::ZERO
        }
    }
    fn played(&mut self, now: Instant) {
        let pos = self.board.position();
        let result = if pos.is_checkmate() {
            Some(Finish::Win(!pos.turn()))
        } else if pos.is_stalemate() {
            Some(Finish::Stalemate)
        } else if pos.is_insufficient_material() || pos.halfmoves() >= 100 || self.board.repeated(5)
        {
            Some(Finish::Draw)
        } else {
            None
        };
        if result.is_none() {
            self.times[1 - self.side()] += self.increment();
        }
        self.history.push(self.times);
        if let Some(result) = result {
            self.finish(result);
        } else {
            self.start(now);
            self.save_revision += 1;
        }
    }
    pub(crate) fn gesture(
        &mut self,
        s: Screen,
        g: Gesture,
        now: Instant,
    ) -> (Option<MoveEvent>, Option<BoardAction>) {
        self.release();
        if self.tick(now) && self.finished() {
            // A release aimed at the live board must never activate a new dialog action.
            return (None, None);
        }
        let origin = match g {
            Gesture::Tap(p) => p,
            Gesture::Drag { from, .. } | Gesture::Drop { from, .. } => from,
            Gesture::Cancel => return (None, None),
        };
        let hit = self.hit(s, origin).0;
        if hit == Hit::Board {
            let event = self.board.gesture(&s.for_game(), g);
            if event.is_some() {
                self.played(now);
            }
            return (event, None);
        }
        if !matches!(g, Gesture::Tap(_)) {
            return (None, None);
        }
        if self.preferences_open {
            match hit {
                Hit::ClosePreferences => {
                    self.dismiss_at(now);
                }
                Hit::Preference(0) => {
                    self.preferences.flip_pieces_after_move =
                        !self.preferences.flip_pieces_after_move
                }
                Hit::Preference(1) => self.preferences.blindfold = !self.preferences.blindfold,
                _ => {}
            }
            return (None, None);
        }
        if let Some(draft) = self.setup.as_mut() {
            let before = *draft;
            match hit {
                Hit::Setup(SetupHit::Close) => {
                    self.dismiss_at(now);
                }
                Hit::Setup(SetupHit::Start) => {
                    if let Some(control) = draft.value() {
                        let mut fresh = Self::configured(control);
                        fresh.board.flipped = draft.side.flipped(now);
                        self.replace(fresh);
                        return (None, Some(BoardAction::GameStarted));
                    }
                }
                Hit::Setup(action) => draft.adjust(action),
                Hit::Key(key) => draft.input(keyboard::Keyboard::number_pad().press(key)),
                _ => {}
            }
            if self.setup.is_some_and(|after| {
                before.control.enabled != after.control.enabled || before.focus() != after.focus()
            }) {
                self.revision += 1;
            }
            return (None, None);
        }
        let (cursor, total) = self.board.progress();
        if matches!(hit, Hit::Exit | Hit::Dialog(dialog::Hit::Action(3))) {
            self.exit();
            return (None, Some(BoardAction::Exit));
        }
        if self.menu
            || matches!(
                hit,
                Hit::Button(_) | Hit::Dialog(_) | Hit::Reopen | Hit::NewGame
            )
        {
            self.reset_input();
        }
        match hit {
            Hit::Preferences => self.preferences_open = true,
            Hit::GlobalPreferences => return (None, Some(BoardAction::Preferences)),
            Hit::CallDraw => self.finish(Finish::CalledDraw),
            Hit::Reopen => self.show_result = true,
            Hit::Dialog(dialog::Hit::Close) => self.show_result = false,
            Hit::NewGame | Hit::Dialog(dialog::Hit::Action(0)) => {
                self.setup = Some(Draft::new(self.control, self.board.flipped));
                if self.running.take().is_some() {
                    self.save_revision += 1;
                }
            }
            Hit::Dialog(dialog::Hit::Action(1)) => {
                self.exit();
                return (None, Some(BoardAction::Analysis));
            }
            Hit::Dialog(dialog::Hit::Action(2)) | Hit::Button(1) => {
                self.board.step(isize::MAX);
                if self.result != Some(Finish::CalledDraw) {
                    self.board.take_back();
                    self.history.pop();
                    self.times = *self.history.last().unwrap();
                }
                self.show_result = false;
                self.result = None;
                self.start(now);
                self.save_revision += 1;
            }
            Hit::Button(0) => {
                self.board.flipped = !self.board.flipped;
                if self.started {
                    self.save_revision += 1;
                }
            }
            Hit::Button(6) => self.menu = true,
            Hit::Button(i) => {
                if let Some(target) = analysis::history_target(cursor, total, i) {
                    self.board.step(target as isize - cursor as isize);
                }
            }
            _ => {}
        }
        (None, None)
    }
    pub fn view(&self) -> GameView {
        let board = self.board.position().board();
        use shakmaty::Role::*;
        let material = [Queen, Rook, Bishop, Knight, Pawn].map(|role| {
            let pieces = board.by_role(role);
            (pieces & board.white()).count() as i8 - (pieces & board.black()).count() as i8
        });
        let mut board = self.board.view();
        board.blindfold = self.preferences.blindfold;
        use crate::pieces::Orientation;
        let top = if self.board.flipped {
            Color::White
        } else {
            Color::Black
        };
        board.orientation = if !self.preferences.flip_pieces_after_move {
            Orientation::FacePlayers(top)
        } else if self.board.position().turn() == top {
            Orientation::UpsideDown
        } else {
            Orientation::Upright
        };
        GameView {
            board,
            info: Info {
                progress: self.board.progress(),
                flipped: self.board.flipped,
                seconds: self.times.map(seconds),
                timed: self.timed(),
                material,
                finished: self.finished(),
                overlay: self.overlay(),
                pressed: self.pressed,
            },
        }
    }
}

fn enabled((cursor, total): (usize, usize), finished: bool, i: usize) -> bool {
    match i {
        0 | 6 => true,
        1 => !finished && cursor == total && total > 0,
        _ => analysis::history_target(cursor, total, i).is_some(),
    }
}
