//! Live application state. Adapters collect contacts and execute external actions.
use crate::{
    Analysis, ButtonPress, Gesture, MoveEvent, Navigation, NavigationAction, OverTheBoard, Page,
    Point, Region, Screen, analysis, otb::Hit,
};

#[derive(Default)]
pub struct Application {
    pub navigation: Navigation,
    pub analysis: Analysis,
    pub game: OverTheBoard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoardAction {
    GameStarted,
    Exit,
    Analysis,
    Preferences,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Interaction {
    Ignored,
    Navigation(NavigationAction),
    Analysis(Option<MoveEvent>),
    Game(Option<MoveEvent>),
    GameStarted,
}

/// Keep the button in the physical contact tracker and the token with queued input.
/// An interrupted contact must discard its token, including after re-entry.
pub struct Press {
    pub button: Option<ButtonPress>,
    pub token: InputToken,
}

/// Captured at contact time. Drag samples can share the same origin.
#[derive(Clone)]
pub struct InputToken {
    screen: Screen,
    origin: Point,
    target: Option<Region>,
    navigation_revision: u64,
    analysis_revision: u64,
    analysis: Option<analysis::Target>,
    game: Option<Hit>,
    game_revision: u64,
    cancelled: bool,
}

impl InputToken {
    pub fn is_board(&self) -> bool {
        self.game == Some(Hit::Board)
            || self
                .analysis
                .as_ref()
                .is_some_and(analysis::Target::is_board)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub interaction: Interaction,
    /// Includes a PV or history jump, which may not emit a MoveEvent.
    pub position_changed: bool,
    /// The board flipped. Discard events mapped against the old orientation.
    pub mapping_changed: bool,
    /// Entering or leaving a board requires a new presentation session.
    pub session_changed: bool,
}

impl Outcome {
    /// A history or variation jump abandons the prior position. Ordinary
    /// moves preserve rapid responses queued against the same board.
    pub fn invalidates_input(&self) -> bool {
        self.session_changed
            || self.mapping_changed
            || (self.position_changed
                && matches!(
                    self.interaction,
                    Interaction::Analysis(None) | Interaction::Game(None)
                ))
    }
}

impl Application {
    pub fn active_board(&self) -> &crate::Board {
        if self.navigation.shows_game() {
            self.game.board()
        } else {
            self.analysis.board()
        }
    }
    pub fn begin_press(&mut self, screen: Screen, point: Point) -> Press {
        let (analysis, game, target) = if self.navigation.game_visible() {
            let (hit, target) = self.game.capture(screen, point);
            (None, Some(hit), target)
        } else if self.navigation.analysis_visible() {
            self.navigation.release_pressed();
            let (action, target) = self.analysis.capture(screen, point);
            (Some(action), None, target)
        } else {
            self.analysis.release();
            (None, None, self.navigation.capture(screen, point))
        };
        Press {
            button: target.map(ButtonPress::new),
            token: InputToken {
                screen,
                origin: point,
                target,
                navigation_revision: self.navigation.input_revision,
                analysis_revision: self.analysis.input_revision,
                analysis,
                game,
                game_revision: self.game.revision,
                cancelled: false,
            },
        }
    }

    /// Recheck identity when asynchronous work changes the screen. Status
    /// readings alone leave the mapping and the contact intact.
    pub fn press_valid(&self, screen: Screen, token: &InputToken) -> bool {
        !token.cancelled
            && token.screen.same_layout(screen)
            && token.analysis.is_some() == self.navigation.analysis_visible()
            && token.game.is_some() == self.navigation.game_visible()
            && token.game_revision == self.game.revision
            && token.navigation_revision == self.navigation.input_revision
            && token.analysis_revision == self.analysis.input_revision
            && token
                .analysis
                .as_ref()
                .is_none_or(|target| target.valid(&self.analysis))
    }

    /// Invalidate the whole contact on departure, even if it later re-enters.
    pub fn update_press(
        &mut self,
        screen: Screen,
        press: &mut Press,
        point: Option<Point>,
    ) -> bool {
        let active = point.is_some()
            && press
                .button
                .as_mut()
                .is_none_or(|button| button.update(point))
            && self.press_valid(screen, &press.token);
        if !active && !press.token.cancelled {
            press.token.cancelled = true;
            self.cancel_contact();
        }
        active
    }

    /// Remove physical feedback without invalidating a queued release.
    pub fn release_pressed(&mut self) -> bool {
        self.navigation.release_pressed() | self.analysis.release() | self.game.release()
    }

    pub fn cancel_contact(&mut self) {
        self.release_pressed();
        self.analysis.cancel_drag();
        self.game.board.cancel_drag();
    }

    /// Invalidate pending gestures on a session or coordinate mapping change.
    pub fn reset_input(&mut self) {
        self.navigation.release_pressed();
        self.analysis.reset_input();
        if self.navigation.shows_analysis() && self.navigation.preferences_open() {
            self.analysis.freeze_background(true);
        }
        self.game.reset_input();
    }

    /// Dismiss just the top layer, forwarding any required account cancellation.
    pub fn dismiss_overlay(&mut self) -> Option<NavigationAction> {
        if self.navigation.preferences_open() {
            let action = self.navigation.dismiss_overlay();
            if self.navigation.shows_analysis() && !self.navigation.preferences_open() {
                self.analysis.freeze_background(false);
            }
            return action;
        }
        let dismissed = if self.navigation.analysis_visible() {
            self.analysis.dismiss_overlay()
        } else if self.navigation.shows_game() {
            self.game.dismiss_overlay()
        } else {
            return self.navigation.dismiss_overlay();
        };
        dismissed.then_some(NavigationAction::OverlayChanged)
    }

    pub fn history_enabled(&self) -> bool {
        (self.navigation.analysis_visible() && !self.analysis.modal_open())
            || (self.navigation.game_visible() && self.game.history_enabled())
    }

    /// A page key at a history boundary must leave a live contact intact.
    pub fn step_history(&mut self, delta: isize) -> bool {
        if !self.history_enabled() {
            return false;
        }
        let changed = if self.navigation.shows_game() {
            self.game.step_history(delta)
        } else {
            self.analysis.step(delta)
        };
        if changed {
            self.navigation.release_pressed();
        }
        changed
    }

    /// Validate against the original press again at delivery, after any queue delay.
    pub fn deliver(&mut self, screen: &Screen, token: InputToken, gesture: Gesture) -> Outcome {
        let position = self.active_board().progress();
        let flipped = self.active_board().flipped;
        let board_page = self.navigation.board_page();
        let valid = self.press_valid(*screen, &token)
            && match gesture {
                Gesture::Tap(at) => {
                    token.target.is_none_or(|r| r.contains(at.0, at.1))
                        && match &token.analysis {
                            Some(target) => {
                                target.accepts_tap(&self.analysis, *screen, token.origin, at)
                            }
                            None if let Some(hit) = token.game => {
                                let board = screen.for_game();
                                self.game.hit(*screen, at).0 == hit
                                    && (hit != Hit::Board
                                        || board.locate(token.origin.0, token.origin.1)
                                            == board.locate(at.0, at.1))
                            }
                            None => self.navigation.target_at(*screen, at) == token.target,
                        }
                }
                Gesture::Drag { from, .. } | Gesture::Drop { from, .. } => {
                    token.is_board() && from == token.origin
                }
                Gesture::Cancel => false,
            };
        let interaction = if valid {
            self.gesture(screen, gesture)
        } else {
            self.cancel_contact();
            Interaction::Ignored
        };
        Outcome {
            interaction,
            position_changed: self.active_board().progress() != position,
            mapping_changed: self.active_board().flipped != flipped,
            session_changed: self.navigation.board_page() != board_page,
        }
    }

    /// Immediate gestures from a synchronous source without a pending press.
    pub fn gesture(&mut self, screen: &Screen, gesture: Gesture) -> Interaction {
        if matches!(gesture, Gesture::Cancel) {
            self.cancel_contact();
            return Interaction::Ignored;
        }
        let analysis = &mut self.analysis;
        let nav = &mut self.navigation;
        if nav.preferences_open() {
            let action = nav.gesture(screen, gesture);
            if nav.shows_analysis() && !nav.preferences_open() {
                analysis.freeze_background(false);
            }
            return action.map_or(Interaction::Ignored, Interaction::Navigation);
        }
        if nav.shows_game() {
            let (event, destination) =
                self.game
                    .gesture(*screen, gesture, std::time::Instant::now());
            if let Some(action) = destination {
                match action {
                    BoardAction::Preferences => {
                        return Interaction::Navigation(nav.open_preferences());
                    }
                    BoardAction::GameStarted => return Interaction::GameStarted,
                    BoardAction::Analysis => {
                        analysis.load_game(self.game.take_game());
                        nav.change_page(Page::Analysis);
                    }
                    BoardAction::Exit => nav.change_page(Page::Play),
                }
                return Interaction::Navigation(NavigationAction::PageChanged);
            }
            return Interaction::Game(event);
        }
        let was_analysis = nav.shows_analysis();
        let action = if nav.analysis_input(*screen, gesture) {
            if analysis.annotating()
                && let Gesture::Drag { from, at } = gesture
            {
                return if analysis.preview_annotation(screen, from, at) {
                    Interaction::Analysis(None)
                } else {
                    Interaction::Ignored
                };
            }
            let event = analysis.gesture(screen, gesture);
            match analysis.take_menu_request() {
                Some(BoardAction::Preferences) => {
                    analysis.freeze_background(true);
                    return Interaction::Navigation(nav.open_preferences());
                }
                Some(BoardAction::Exit) => nav.exit_analysis(),
                _ => return Interaction::Analysis(event),
            }
        } else {
            analysis.release();
            nav.gesture(screen, gesture)
        };
        if let Some(action) = action {
            if nav.shows_game() {
                self.game.open(std::time::Instant::now());
            }
            if was_analysis || nav.shows_analysis() {
                analysis.reset_input();
            }
            Interaction::Navigation(action)
        } else {
            Interaction::Ignored
        }
    }
}
