//! Standalone analysis. The board owns the line; only the visible page of SAN
//! travels with render jobs, shared unchanged through selection and dragging.
use crate::{
    Board, BoardView, Gesture, MoveEvent, Region, Screen,
    application::BoardAction,
    cloud::{
        BarView, Cloud, CloudEval, CloudResult, DeeperAction, EngineSettings, EngineSource,
        EngineState, EngineView, LocalRequest, LocalSync, LocalUpdate, MoveNumber, Score,
        SettingsHit,
    },
    session::{ARROW_SLOTS, ArrowBrush, BoardArrow, BoardGlyph},
    ui::unit,
};
use shakmaty::{Position, san::SanPlus};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

mod drawing;
mod engine;
mod input;
pub(crate) use drawing::Drawing;
use engine::Engine;
pub(crate) use input::Target;
mod motif;
mod options;
mod render;
mod settings;
pub(crate) use options::{
    ChromeView, MenuHit, OptionsHit, OptionsLayout, menu_layout, paint_menu, paint_options_dialog,
};
#[cfg(feature = "color")]
pub(crate) use render::engine_accent_regions;
pub(crate) use render::{footer_button, paint_static};
pub(crate) use settings::{SettingsLayout, paint_settings_dialog};

/// Lichess analysis-board options. Board motif overlays are off by default;
/// best-move arrows, mainline annotations and the gauge are on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnalysisSettings {
    pub show_best_move_arrows: bool,
    pub show_checkable_king: bool,
    pub show_trapped_pieces: bool,
    pub show_pinned_pieces: bool,
    pub show_undefended_pieces: bool,
    pub show_mainline_analysis: bool,
    pub show_gauge: bool,
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            show_best_move_arrows: true,
            show_checkable_king: false,
            show_trapped_pieces: false,
            show_pinned_pieces: false,
            show_undefended_pieces: false,
            show_mainline_analysis: true,
            show_gauge: true,
        }
    }
}

impl AnalysisSettings {
    fn motif_flags(self) -> u8 {
        u8::from(self.show_pinned_pieces)
            | (u8::from(self.show_undefended_pieces) << 1)
            | (u8::from(self.show_checkable_king) << 2)
            | (u8::from(self.show_trapped_pieces) << 3)
    }
}

const PLIES: usize = 30;
const ENGINE_OFF_LABEL: &str = "Engine off";

const BAR_MOVE: Duration = Duration::from_millis(1000);
const BAR_FADE: Duration = Duration::from_millis(140);
const BAR_FRAME: Duration = Duration::from_millis(16);

pub struct Analysis {
    board: Board,
    drawing: Drawing,
    history: History,
    engine: Engine,
    pub(crate) input_revision: u64,
    bar: BarView,
    bar_from: BarView,
    bar_to: BarView,
    bar_started: Option<Instant>,
    bar_duration: Duration,
    settings_open: bool,
    settings_dropdown_open: bool,
    pressed: Option<Pressed>,
    options: AnalysisSettings,
    menu_open: bool,
    menu_request: Option<BoardAction>,
    options_open: bool,
    // All render workers must see the same background, even when they skip
    // the opening frame. Retain descriptors and shared data, never panel pixels.
    dialog_background: Option<Box<AnalysisView>>,
    motifs: Arc<Vec<BoardGlyph>>,
    motif_key: Option<(String, u8)>,
}

impl Default for Analysis {
    fn default() -> Self {
        let neutral = BarView {
            share: 0.5,
            gray: 0.0,
        };
        let board = Board::default();
        let mut analysis = Self {
            engine: Engine::new(board.fen()),
            input_revision: 0,
            board,
            drawing: Default::default(),
            history: History::default(),
            bar: neutral,
            bar_from: neutral,
            bar_to: neutral,
            bar_started: None,
            bar_duration: Duration::ZERO,
            settings_open: false,
            settings_dropdown_open: false,
            pressed: None,
            options: AnalysisSettings::default(),
            menu_open: false,
            menu_request: None,
            options_open: false,
            dialog_background: None,
            motifs: Arc::new(Vec::new()),
            motif_key: None,
        };
        analysis.refresh_annotations();
        analysis.refresh_motifs();
        analysis
    }
}

#[derive(Clone)]
pub struct AnalysisView {
    pub(crate) drawing: Drawing,
    pub(crate) board: BoardView,
    pub(crate) history: History,
    pub(crate) engine: EngineView,
    pub(crate) chrome: ChromeView,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pressed {
    Settings(SettingsHit),
    Options(OptionsHit),
    Menu(MenuHit),
    SettingsButton,
    Threat,
    Evaluation,
    Deeper,
    Pv((usize, usize)),
    History(Control),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Button(usize),
    Move(usize),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct History {
    start: usize,
    cursor: usize,
    total: usize,
    moves: Arc<Vec<SanPlus>>,
    /// FEN after each visible move, parallel to `moves`.
    fens: Arc<Vec<String>>,
    pressed: Option<Control>,
    annotating: bool,
    /// Empty when disabled with no cached scores. Otherwise reserve a score
    /// line under every move so notation stays aligned while results arrive.
    evals: Arc<[Option<Score>]>,
}

impl Analysis {
    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn view(&self) -> AnalysisView {
        if let Some(background) = self.dialog_background.as_deref() {
            let mut view = background.clone();
            view.chrome = self.chrome();
            view.engine.settings = self.engine.settings;
            view.engine.settings_dropdown_open = self.settings_dropdown_open;
            view.engine.settings_pressed = self.settings_pressed();
            return view;
        }
        let mut board = self.board.view();
        let engine = self.engine();
        board.arrows = self.board_arrows(&engine.threat);
        if !self.motifs.is_empty() {
            for glyph in self.motifs.iter() {
                board.glyph_masks[glyph.square.to_usize()] |= glyph.motif.bit();
            }
        }
        let mut history = self.history.clone();
        history.pressed = match self.pressed {
            Some(Pressed::History(control)) => Some(control),
            _ => None,
        };
        AnalysisView {
            drawing: self.drawing.clone(),
            board,
            history,
            engine,
            chrome: self.chrome(),
        }
    }

    pub(crate) fn chrome(&self) -> ChromeView {
        ChromeView {
            settings: self.options,
            menu_open: self.menu_open,
            menu_pressed: match self.pressed {
                Some(Pressed::Menu(hit)) => Some(hit),
                _ => None,
            },
            options_open: self.options_open,
            options_pressed: match self.pressed {
                Some(Pressed::Options(hit)) => Some(hit),
                _ => None,
            },
        }
    }

    pub fn options(&self) -> AnalysisSettings {
        self.options
    }

    pub fn set_options(&mut self, options: AnalysisSettings) -> bool {
        self.apply_options(options)
    }

    fn apply_options(&mut self, options: AnalysisSettings) -> bool {
        if self.options == options {
            return false;
        }
        self.invalidate_contacts();
        self.options = options;
        self.refresh_annotations();
        self.update_bar_target(Instant::now());
        self.refresh_motifs();
        true
    }

    pub(crate) fn dismiss_overlay(&mut self) -> bool {
        if self.settings_dropdown_open {
            self.settings_dropdown_open = false;
        } else if self.modal_open() || self.menu_open {
            self.settings_open = false;
            self.options_open = false;
            self.menu_open = false;
            self.dialog_background = None;
        } else {
            return false;
        }
        self.invalidate_contacts();
        true
    }

    pub fn modal_open(&self) -> bool {
        self.settings_open || self.options_open || self.dialog_background.is_some()
    }

    pub(crate) fn take_menu_request(&mut self) -> Option<BoardAction> {
        self.menu_request.take()
    }

    pub(crate) fn freeze_background(&mut self, freeze: bool) {
        if freeze != self.dialog_background.is_some() {
            self.dialog_background = freeze.then(|| Box::new(self.view()));
        }
    }

    fn refresh_motifs(&mut self) {
        let flags = self.options.motif_flags();
        let fen = &self.engine.fen;
        if self
            .motif_key
            .as_ref()
            .is_some_and(|(cached_fen, cached_flags)| *cached_flags == flags && cached_fen == fen)
        {
            return;
        }
        self.motif_key = Some((fen.clone(), flags));
        self.motifs = Arc::new(if flags == 0 {
            Vec::new()
        } else {
            motif::board_glyphs(self.board.position(), &self.options)
        });
    }

    pub fn engine_enabled(&self) -> bool {
        self.engine.enabled
    }

    pub fn settings(&self) -> EngineSettings {
        self.engine.settings
    }

    pub fn source(&self) -> EngineSource {
        self.engine.source
    }

    fn settings_pressed(&self) -> Option<SettingsHit> {
        match self.pressed {
            Some(Pressed::Settings(hit)) => Some(hit),
            _ => None,
        }
    }

    pub fn engine(&self) -> EngineView {
        let position = self.board.position();
        let deeper_active = self.engine.deeper;
        EngineView {
            enabled: self.engine.enabled,
            source: self.engine.source,
            state: self.engine.state.clone(),
            bar: self.bar,
            flipped: self.board.flipped,
            settings: self.engine.settings,
            move_number: MoveNumber {
                fullmove: position.fullmoves().get(),
                black_to_move: position.turn().is_black(),
            },
            settings_open: self.settings_open,
            settings_dropdown_open: self.settings_dropdown_open,
            settings_pressed: self.settings_pressed(),
            settings_button_pressed: self.pressed == Some(Pressed::SettingsButton),
            threat_available: self.threat_available(),
            threat_active: self.engine.threat_active(),
            threat: self.engine.threat_state(),
            threat_button_pressed: self.pressed == Some(Pressed::Threat),
            pv_pressed: match self.pressed {
                Some(Pressed::Pv(hit)) => Some(hit),
                _ => None,
            },
            deeper_available: !self.engine.threat_active()
                && !deeper_active
                && self.engine.local_eval_complete(),
            deeper_active,
            deeper_button_pressed: self.pressed == Some(Pressed::Deeper),
        }
    }

    fn can_show_threat(&self) -> bool {
        let position = self.board.position();
        !position.is_check() && !position.is_game_over()
    }

    fn threat_available(&self) -> bool {
        self.engine.enabled && self.can_show_threat()
    }

    fn board_arrows(&self, threat: &EngineState) -> [Option<BoardArrow>; ARROW_SLOTS] {
        let mut arrows = [None; ARROW_SLOTS];
        let mut slot = 0;
        self.best_move_arrows(&mut arrows, &mut slot, threat);
        if let EngineState::Ready(eval) = threat {
            self.threat_arrows(&mut arrows, &mut slot, eval);
        }
        arrows
    }

    fn push_arrow(
        arrows: &mut [Option<BoardArrow>; ARROW_SLOTS],
        slot: &mut usize,
        arrow: BoardArrow,
    ) {
        if arrow.from == arrow.to || *slot >= arrows.len() {
            return;
        }
        arrows[*slot] = Some(arrow);
        *slot += 1;
    }

    fn best_move_arrows(
        &self,
        arrows: &mut [Option<BoardArrow>; ARROW_SLOTS],
        slot: &mut usize,
        threat: &EngineState,
    ) {
        if !self.engine.enabled || !self.options.show_best_move_arrows {
            return;
        }
        let EngineState::Ready(eval) = &self.engine.state else {
            return;
        };
        let Some(first) = eval.lines.first() else {
            return;
        };
        if let Some((from, to)) = first.first {
            Self::push_arrow(
                arrows,
                slot,
                BoardArrow::new(from, to, ArrowBrush::PaleBlue),
            );
        }
        if matches!(threat, EngineState::Ready(eval) if eval.lines.len() > 2) {
            return;
        }
        let color = self.board.position().turn();
        for line in eval.lines.iter().skip(1) {
            let Some((from, to)) = line.first else {
                continue;
            };
            if Some((from, to)) == first.first {
                continue;
            }
            let shift = pov_diff(color, first.score, line.score);
            if (0.0..0.2).contains(&shift) {
                let width = (12.0 - shift * 50.0).round() as i32;
                Self::push_arrow(
                    arrows,
                    slot,
                    BoardArrow::new(from, to, ArrowBrush::PaleGrey).with_line_width(width),
                );
            }
        }
    }

    fn threat_arrows(
        &self,
        arrows: &mut [Option<BoardArrow>; ARROW_SLOTS],
        slot: &mut usize,
        eval: &CloudEval,
    ) {
        let Some(first) = eval.lines.first() else {
            return;
        };
        let color = self.board.position().turn().other();
        let brush = if eval.lines.len() > 1 {
            ArrowBrush::PaleRed
        } else {
            ArrowBrush::Red
        };
        if let Some((from, to)) = first.first {
            Self::push_arrow(arrows, slot, BoardArrow::new(from, to, brush));
        }
        for line in eval.lines.iter().skip(1) {
            let Some((from, to)) = line.first else {
                continue;
            };
            let shift = pov_diff(color, first.score, line.score);
            if (0.0..0.2).contains(&shift) {
                let width = (11.0 - shift * 45.0).round() as i32;
                Self::push_arrow(
                    arrows,
                    slot,
                    BoardArrow::new(from, to, ArrowBrush::PaleRed).with_line_width(width),
                );
            }
        }
    }

    fn toggle_threat(&mut self) {
        if self.engine.threat_active() || self.threat_available() {
            self.invalidate_contacts();
            self.engine.toggle_threat();
            self.release_engine_press();
        }
    }

    fn release_engine_press(&mut self) {
        if matches!(self.pressed, Some(Pressed::Threat | Pressed::Deeper)) {
            self.release();
        }
    }

    pub fn set_settings(&mut self, settings: EngineSettings) -> bool {
        self.apply_settings(settings, Instant::now())
    }

    fn apply_settings(&mut self, settings: EngineSettings, now: Instant) -> bool {
        if !self.engine.set_settings(settings) {
            return false;
        }
        self.invalidate_contacts();
        self.refresh_evaluation(now);
        true
    }

    pub fn toggle_engine(&mut self) {
        self.engine.toggle();
        self.invalidate_contacts();
        self.refresh_evaluation(Instant::now());
    }

    fn refresh_evaluation(&mut self, now: Instant) {
        self.update_bar_target(now);
        self.refresh_annotations();
    }

    fn update_bar_target(&mut self, now: Instant) {
        let target = if !self.options.show_gauge {
            Some(BarView {
                share: self.bar.share,
                gray: 1.0,
            })
        } else {
            match &self.engine.state {
                EngineState::Ready(eval) => Some(BarView {
                    share: eval.score.white_share(),
                    gray: 0.0,
                }),
                EngineState::Loading => {
                    if self.bar_to.gray > 0.5 || self.bar.gray > 0.5 {
                        Some(BarView {
                            share: 0.5,
                            gray: 0.0,
                        })
                    } else {
                        None
                    }
                }
                EngineState::Off | EngineState::Missing | EngineState::Failed => Some(BarView {
                    share: self.bar.share,
                    gray: 1.0,
                }),
            }
        };
        let Some(target) = target else {
            return;
        };
        if (target.share - self.bar_to.share).abs() < f32::EPSILON
            && (target.gray - self.bar_to.gray).abs() < f32::EPSILON
        {
            return;
        }
        let from = self.bar;
        self.bar_from = from;
        self.bar_to = target;
        self.bar_duration = if (target.share - from.share).abs() < f32::EPSILON {
            BAR_FADE
        } else {
            BAR_MOVE
        };
        self.bar_started = Some(now);
    }

    /// Advance the eval-gauge transition. Call from the event loop timer.
    pub fn advance_bar(&mut self, now: Instant) -> bool {
        let Some(started) = self.bar_started else {
            return false;
        };
        let elapsed = now.saturating_duration_since(started);
        let t =
            (elapsed.as_secs_f32() / self.bar_duration.as_secs_f32().max(0.001)).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let next = if t >= 1.0 {
            self.bar_to
        } else {
            BarView {
                share: self.bar_from.share + (self.bar_to.share - self.bar_from.share) * eased,
                gray: self.bar_from.gray + (self.bar_to.gray - self.bar_from.gray) * eased,
            }
        };
        let changed = next != self.bar || t >= 1.0;
        self.bar = next;
        if t >= 1.0 {
            self.bar_started = None;
        }
        changed
    }

    /// Time until the next animation frame, if the gauge is transitioning.
    pub fn bar_frame_wait(&self, now: Instant) -> Option<Duration> {
        let started = self.bar_started?;
        let end = started + self.bar_duration;
        Some(if now >= end {
            Duration::from_millis(1)
        } else {
            (end.saturating_duration_since(now))
                .min(BAR_FRAME)
                .max(Duration::from_millis(1))
        })
    }

    /// Return the next position to fetch from Lichess, if any.
    pub fn sync_cloud(&mut self) -> Option<String> {
        self.engine.sync_cloud()
    }

    /// Resolve rejected requests immediately so local analysis can start this frame.
    pub fn dispatch_cloud(&mut self, routed: bool, send: impl FnOnce(String, u8) -> bool) {
        if let Some(fen) = self.sync_cloud() {
            let multi_pv = self.engine.settings.multipv;
            if !routed || !send(fen.clone(), multi_pv) {
                self.apply_cloud(fen, multi_pv, CloudResult::Failed);
            }
        }
    }

    pub fn receive_cloud(&mut self, routed: bool, fen: String, multi_pv: u8, result: CloudResult) {
        self.apply_cloud(
            fen,
            multi_pv,
            if routed { result } else { CloudResult::Failed },
        );
    }

    /// Only a reply to the outstanding request may change the evaluation.
    pub fn apply_cloud(&mut self, fen: String, multi_pv: u8, result: CloudResult) -> bool {
        if !self.engine.apply_cloud(fen, multi_pv, result) {
            return false;
        }
        self.refresh_evaluation(Instant::now());
        true
    }

    /// The backend was lost and can no longer answer its outstanding request.
    pub fn cancel_cloud(&mut self) {
        self.engine.cancel_cloud();
        self.update_bar_target(Instant::now());
    }

    /// A recovered backend can retry a previously failed cloud lookup.
    pub fn retry_cloud(&mut self) {
        self.engine.retry_cloud();
        self.update_bar_target(Instant::now());
    }

    /// Invalidate the last accepted target when an adapter releases its worker.
    pub fn release_local(&mut self) {
        self.engine.release_local();
        self.release_engine_press();
    }

    /// Returns whether rejecting a search changed the visible evaluation.
    pub fn dispatch_local(&mut self, send: impl FnOnce(&LocalSync) -> bool) -> bool {
        self.engine
            .dispatch_local(send)
            .is_some_and(|failure| self.apply_local(failure))
    }

    pub fn sync_local(&self) -> LocalSync {
        self.engine.local().clone()
    }

    pub fn apply_local(&mut self, update: LocalUpdate) -> bool {
        if !self.engine.apply_local(update) {
            return false;
        }
        self.refresh_evaluation(Instant::now());
        true
    }

    /// Step the board history by plies (negative is backwards).
    pub fn step(&mut self, delta: isize) -> bool {
        if self.modal_open() || !self.board.step_history(delta) {
            return false;
        }
        self.release();
        self.menu_open = false;
        self.sync_history(false);
        true
    }

    pub fn reset_input(&mut self) {
        self.drawing.cancel();
        self.invalidate_contacts();
        self.settings_open = false;
        self.settings_dropdown_open = false;
        self.options_open = false;
        self.dialog_background = None;
        self.menu_open = false;
        self.menu_request = None;
        self.engine.reset_session();
        self.board.reset_input();
    }

    pub fn cancel_drag(&mut self) {
        self.drawing.cancel();
        self.board.cancel_drag();
    }

    pub fn gesture(&mut self, screen: &Screen, gesture: Gesture) -> Option<MoveEvent> {
        let layer = self.input_layer();
        let event = self.handle_gesture(screen, gesture);
        if self.input_layer() != layer {
            self.invalidate_contacts();
            self.freeze_background(self.settings_open || self.options_open);
        }
        event
    }

    fn handle_gesture(&mut self, screen: &Screen, gesture: Gesture) -> Option<MoveEvent> {
        self.release();
        if self.options_open {
            if let Gesture::Tap(point) = gesture {
                let layout = OptionsLayout::new(*screen);
                match layout.hit(point.0, point.1).map(|(hit, _)| hit) {
                    Some(OptionsHit::Close) => {
                        self.options_open = false;
                    }
                    Some(OptionsHit::Toggle(option)) => {
                        let mut settings = self.options;
                        let value = !option.get(&settings);
                        option.set(&mut settings, value);
                        self.apply_options(settings);
                    }
                    None if !layout.frame.bounds.contains(point.0, point.1) => {
                        self.options_open = false;
                    }
                    None => {}
                }
            }
            return None;
        }
        if self.settings_open {
            if let Gesture::Tap(point) = gesture {
                let layout = SettingsLayout::new(*screen);
                if let Some((hit, _)) = layout.hit(point.0, point.1, self.settings_dropdown_open) {
                    match hit {
                        SettingsHit::Close => {
                            self.settings_open = false;
                            self.settings_dropdown_open = false;
                        }
                        SettingsHit::EngineDropdown => {
                            self.settings_dropdown_open = !self.settings_dropdown_open;
                        }
                        SettingsHit::Engine(source) => {
                            self.settings_dropdown_open = false;
                            if source.is_local() {
                                let mut settings = self.engine.settings;
                                settings.local_engine = source;
                                self.apply_settings(settings, Instant::now());
                            }
                        }
                        SettingsHit::Slider(kind) => {
                            self.settings_dropdown_open = false;
                            let index = layout.slider(kind).index(point.0);
                            let settings = self.engine.settings.with_slider_index(kind, index);
                            self.apply_settings(settings, Instant::now());
                        }
                    }
                } else if self.settings_dropdown_open {
                    self.settings_dropdown_open = false;
                } else if !layout.frame.bounds.contains(point.0, point.1) {
                    self.settings_open = false;
                    self.settings_dropdown_open = false;
                }
            }
            return None;
        }
        if self.menu_open {
            if let Gesture::Tap(point) = gesture {
                let hit = options::menu_hit(*screen, point).map(|(hit, _)| hit);
                self.menu_open = false;
                match hit {
                    Some(MenuHit::Settings) => {
                        self.options_open = true;
                    }
                    Some(MenuHit::Preferences) => {
                        self.menu_request = Some(BoardAction::Preferences)
                    }
                    Some(MenuHit::ExitAnalysis) => self.menu_request = Some(BoardAction::Exit),
                    None => {}
                }
            } else {
                self.menu_open = false;
            }
            return None;
        }
        let prepared = *screen;
        let layout = Layout::new(prepared);
        if let Gesture::Tap(point) = gesture {
            if !layout.controls_contain(point.0, point.1)
                && !layout.board.contains(point.0, point.1)
            {
                return None;
            }
            match self
                .page_control(prepared, &layout, point)
                .map(|(control, _)| control)
            {
                Some(Pressed::History(Control::Button(6))) => {
                    self.menu_open = true;
                    return None;
                }
                Some(Pressed::Evaluation) => {
                    self.toggle_engine();
                    return None;
                }
                Some(Pressed::Threat) => {
                    self.toggle_threat();
                    return None;
                }
                Some(Pressed::Deeper) => {
                    match self.engine().deeper_action() {
                        Some(DeeperAction::Go) => self.engine.start_deeper(),
                        Some(DeeperAction::Stop) => self.engine.stop_deeper(),
                        None => {}
                    }
                    return None;
                }
                Some(Pressed::SettingsButton) => {
                    self.settings_open = true;
                    self.settings_dropdown_open = false;
                    return None;
                }
                Some(Pressed::Pv((row, index))) => {
                    self.play_pv(row, index);
                    return None;
                }
                Some(Pressed::History(Control::Move(index))) => {
                    let target = self.history.start + index + 1;
                    let delta = target as isize - self.history.cursor as isize;
                    self.board.step(delta);
                    self.sync_history(false);
                    return None;
                }
                Some(Pressed::History(Control::Button(0))) => {
                    self.board.reset_input();
                    self.drawing.cancel();
                    self.board.flipped = !self.board.flipped;
                    return None;
                }
                Some(Pressed::History(Control::Button(1))) => {
                    self.history.annotating = !self.history.annotating;
                    self.board.reset_input();
                    self.drawing.cancel();
                    return None;
                }
                Some(Pressed::History(Control::Button(button))) => {
                    let target = self.history.button_target(button)?;
                    let delta = target as isize - self.history.cursor as isize;
                    self.board.step(delta);
                    self.sync_history(false);
                    return None;
                }
                _ => {}
            }
        }
        let board_screen = prepared.for_analysis();
        if self.history.annotating {
            self.drawing.gesture(&self.board, &board_screen, gesture);
            return None;
        }
        if !matches!(gesture, Gesture::Cancel) {
            self.drawing.marks = None;
        }
        let event = self.board.gesture(&board_screen, gesture)?;
        if matches!(event, MoveEvent::Played(..)) {
            self.sync_history(true);
        }
        Some(event)
    }

    pub(crate) fn load_game(&mut self, board: Board) {
        self.reset_input();
        self.board = board;
        self.history = History::default();
        self.sync_history(true);
    }

    fn sync_history(&mut self, played: bool) {
        let (cursor, total) = self.board.progress();
        let start = (cursor.saturating_sub(1) / PLIES) * PLIES;
        let moved = cursor != self.history.cursor;
        if moved || played {
            self.drawing = Default::default();
        }
        let rebuilt = start != self.history.start || played;
        {
            let h = &mut self.history;
            if rebuilt {
                let moves = Arc::make_mut(&mut h.moves);
                let fens = Arc::make_mut(&mut h.fens);
                // Playing from review replaces the continuation, even at equal length.
                // Keep only moves before the branch point, not every ply before the new cursor.
                let keep = if start == h.start {
                    h.cursor.saturating_sub(start)
                } else {
                    0
                };
                moves.truncate(keep);
                fens.truncate(keep);
                for ply in start + moves.len() + 1..=total.min(start + PLIES) {
                    moves.push(self.board.san(ply));
                    fens.push(self.board.fen_at(ply).unwrap_or_default());
                }
            }
            h.start = start;
            h.cursor = cursor;
            h.total = total;
        }
        if rebuilt {
            self.refresh_annotations();
        }
        if moved || rebuilt {
            // Free play may already have more board taps in the input queue.
            // History jumps also invalidate gestures aimed at the old board.
            if !played {
                self.invalidate_contacts();
            }
            let fen = cursor
                .checked_sub(start + 1)
                .and_then(|i| self.history.fens.get(i))
                .cloned()
                .unwrap_or_else(|| self.board.fen());
            self.engine.set_position(fen);
            self.update_bar_target(Instant::now());
            self.refresh_motifs();
        }
    }

    fn refresh_annotations(&mut self) {
        // One fixed page of notation. Publish a new snapshot only for a
        // visible change, even when a search streams many identical scores.
        let mut scores = [None; PLIES];
        let mut next = &[][..];
        if self.options.show_mainline_analysis {
            for (score, fen) in scores.iter_mut().zip(self.history.fens.iter()) {
                *score = self.engine.cached_score(fen);
            }
            let visible = &scores[..self.history.moves.len()];
            if self.engine.enabled || visible.iter().any(Option::is_some) {
                next = visible;
            }
        }
        if next != self.history.evals.as_ref() {
            self.history.evals = Arc::from(next);
        }
    }
}

fn raw_winning_chances(cp: f32) -> f32 {
    2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0
}

fn winning_chances(score: Score) -> f32 {
    match score {
        Score::Cp(cp) => raw_winning_chances(cp.clamp(-1000, 1000) as f32),
        Score::Mate(moves) => {
            let cp = (21 - moves.abs().min(10)) * 100;
            raw_winning_chances(if moves > 0 { cp as f32 } else { -cp as f32 })
        }
    }
}

fn pov_diff(color: shakmaty::Color, first: Score, other: Score) -> f32 {
    let pov = |score| {
        if color == shakmaty::Color::White {
            winning_chances(score)
        } else {
            -winning_chances(score)
        }
    };
    (pov(first) - pov(other)) / 2.0
}

pub(super) fn engine_name_label(view: &EngineView) -> String {
    if view.threat_active {
        return match &view.threat {
            EngineState::Ready(eval) => format!("Show threat / Depth {}", eval.depth),
            EngineState::Failed => "Show threat / Engine failed".to_owned(),
            _ => "Show threat / Depth …".to_owned(),
        };
    }
    let name = view.source.short_label();
    match &view.state {
        EngineState::Off => ENGINE_OFF_LABEL.to_owned(),
        EngineState::Ready(eval) => format!("{name} / Depth {}", eval.depth),
        EngineState::Loading => format!("{name} / Depth …"),
        _ => name.to_owned(),
    }
}

pub(crate) struct DeeperLabel {
    pub button: Region,
    pub prefix: Region,
    pub suffix: Region,
}

pub(crate) struct EngineStrip {
    pub name: Region,
    pub score: Region,
    pub pv: Region,
    pub deeper: Option<DeeperLabel>,
}

pub(crate) struct Layout {
    pub board: Region,
    eval: Region,
    engine: Region,
    engine_base: Region,
    board_rule: Region,
    list: Region,
    pub(crate) footer: Region,
}

impl Layout {
    pub fn new(s: Screen) -> Self {
        let area = s.content_bounds();
        let engine_height = unit(s, 58);
        let list_min = unit(s, 228);
        let engine = Region {
            bottom: (area.y + engine_height).min(area.bottom),
            ..area
        };
        let footer = Region {
            y: area.bottom.saturating_sub(unit(s, 78)).max(engine.bottom),
            ..area
        };
        let eval_width = unit(s, 80);
        let available = (footer.y - engine.bottom).saturating_sub(list_min);
        let width = (s.width.saturating_sub(eval_width)).min(available) / 8 * 8;
        let total = eval_width + width;
        let left = s.width.saturating_sub(total) / 2;
        let board = Region {
            x: left,
            y: engine.bottom,
            right: left + width,
            bottom: engine.bottom + width,
        };
        let eval = Region {
            x: left + width,
            y: engine.bottom,
            right: left + width + eval_width,
            bottom: engine.bottom + width,
        };
        let separator = unit(s, 2).max(1);
        let engine_base = Region {
            bottom: engine.bottom.saturating_sub(separator).max(engine.y),
            ..engine
        };
        let board_rule_top = board.bottom.min(footer.y);
        let board_rule = Region {
            y: board_rule_top,
            bottom: (board_rule_top + separator).min(footer.y),
            ..area
        };
        let list = Region {
            y: board_rule.bottom,
            bottom: footer.y,
            ..area
        };
        Self {
            board,
            eval,
            engine,
            engine_base,
            board_rule,
            list,
            footer,
        }
    }

    fn engine_pv_line(&self, s: Screen, view: &EngineView, _row: usize) -> (Region, usize) {
        (self.engine_strip(s, view).pv, 36)
    }

    pub(crate) fn engine_deeper(&self, s: Screen, view: &EngineView) -> Option<Region> {
        self.engine_strip(s, view)
            .deeper
            .map(|deeper| deeper.button)
    }

    pub(crate) fn eval_bar(&self) -> Region {
        self.eval
    }

    fn engine_margin(&self, s: Screen) -> usize {
        s.status_margin()
    }

    fn engine_gap(&self, s: Screen) -> usize {
        unit(s, 8)
    }

    fn engine_icon_width(&self, s: Screen) -> usize {
        unit(s, 52)
    }

    /// Artwork inset on each side of a single-cell 64-unit icon.
    fn engine_icon_inset(&self, s: Screen) -> usize {
        self.engine_icon_width(s) * 5 / 32
    }

    /// The engine switch is the first, left-anchored element on the strip.
    /// Its double-width artwork carries 3/8 of an icon cell on each side,
    /// so offset the cell to line the drawn switch up with the status margin.
    pub(crate) fn engine_toggle(&self, s: Screen) -> Region {
        let icon = self.engine_icon_width(s);
        let left = self
            .engine
            .x
            .saturating_add(self.engine_margin(s).saturating_sub(icon * 3 / 8));
        Region {
            x: left,
            right: (left + icon * 2).min(self.engine.right),
            ..self.engine_base
        }
    }

    pub(crate) fn settings_toggle(&self, s: Screen) -> Region {
        let icon = self.engine_icon_width(s);
        let right = self
            .engine
            .right
            .saturating_sub(
                self.engine_margin(s)
                    .saturating_sub(self.engine_icon_inset(s)),
            )
            .max(self.engine.x + icon);
        Region {
            x: right.saturating_sub(icon),
            right,
            ..self.engine_base
        }
    }

    pub(crate) fn engine_threat(&self, s: Screen, available: bool) -> Option<Region> {
        available.then(|| {
            let icon = self.engine_icon_width(s);
            let right = self.settings_toggle(s).x.saturating_sub(self.engine_gap(s));
            Region {
                x: right.saturating_sub(icon).max(self.engine.x),
                right,
                ..self.engine_base
            }
        })
    }

    pub(crate) fn engine_info(&self, s: Screen, show_threat: bool) -> Region {
        // The switch artwork is inset inside its double-width cell, so start
        // the info column at the drawn edge plus the normal gap.
        let artwork_right = self
            .engine_toggle(s)
            .right
            .saturating_sub(self.engine_icon_width(s) * 3 / 8);
        let left = artwork_right.saturating_add(self.engine_gap(s));
        let right = match self.engine_threat(s, show_threat) {
            Some(threat) => threat.x.saturating_sub(self.engine_gap(s)),
            None => self.settings_toggle(s).x.saturating_sub(self.engine_gap(s)),
        }
        .max(left);
        Region {
            x: left,
            right,
            ..self.engine_base
        }
    }

    pub(crate) fn engine_strip(&self, s: Screen, view: &EngineView) -> EngineStrip {
        let info = self.engine_info(s, view.threat_available);
        let gap = self.engine_gap(s);
        let info_width = info.width();
        // Keep a stable column for single-digit scores, including sign flips.
        // Wider values claim only the extra width they need.
        let base_score = crate::ui::measure_numeric_bold(s, "+9.9", 44, info_width);
        let score_width = match view.strip_state() {
            EngineState::Ready(eval) => base_score.max(crate::ui::measure_numeric_bold(
                s,
                &eval.score.to_string(),
                44,
                info_width,
            )),
            _ => base_score,
        };
        let tail_gap = unit(s, 12);
        let score = Region {
            x: info.x,
            right: info.x.saturating_add(score_width).min(info.right),
            ..info
        };
        let name_left = score.right.saturating_add(gap).min(info.right);
        let max_name = info
            .right
            .saturating_sub(name_left)
            .saturating_sub(tail_gap);
        let action = view.deeper_action();
        let (name_width, deeper) = if action.is_some() {
            let prefix = format!("{} /", view.source.short_label());
            let suffix = match &view.state {
                EngineState::Ready(eval) => format!("Depth {}", eval.depth),
                _ => String::new(),
            };
            let gap = unit(s, 4);
            let prefix_width = crate::ui::measure(s, &prefix, 34, max_name.max(1)).min(max_name);
            let prefix = Region {
                x: name_left,
                right: name_left.saturating_add(prefix_width).min(info.right),
                ..info
            };
            let button_left = prefix.right.saturating_add(gap).min(info.right);
            let button = Region {
                x: button_left,
                right: button_left.saturating_add(unit(s, 44)).min(info.right),
                ..info
            };
            let suffix_left = button.right.saturating_add(gap).min(info.right);
            let suffix_region = Region {
                x: suffix_left,
                ..info
            };
            let suffix_width =
                crate::ui::measure(s, &suffix, 34, info.right.saturating_sub(suffix_left));
            let total = suffix_left
                .saturating_add(suffix_width)
                .saturating_sub(name_left)
                .min(max_name);
            (
                total,
                Some(DeeperLabel {
                    button,
                    prefix,
                    suffix: suffix_region,
                }),
            )
        } else {
            let label = engine_name_label(view);
            let width = crate::ui::measure(s, &label, 34, max_name.max(1)).min(max_name);
            (width, None)
        };
        let name = Region {
            x: name_left,
            right: name_left.saturating_add(name_width).min(info.right),
            ..info
        };
        let pv_left = name.right.saturating_add(tail_gap).min(info.right);
        let pv = Region { x: pv_left, ..info };
        EngineStrip {
            name,
            score,
            pv,
            deeper,
        }
    }

    pub(crate) fn engine_bottom_rule(&self, s: Screen) -> Region {
        let separator = unit(s, 2).max(1);
        Region {
            x: self.engine.x,
            y: self.engine.bottom.saturating_sub(separator),
            right: self.engine.right,
            bottom: self.engine.bottom,
        }
    }

    pub(crate) fn board_bottom_rule(&self) -> Region {
        self.board_rule
    }

    pub(crate) fn controls_contain(&self, x: usize, y: usize) -> bool {
        self.list.contains(x, y) || self.footer.contains(x, y) || self.engine.contains(x, y)
    }

    pub(crate) fn button(&self, index: usize) -> Region {
        // Flip and annotation split the first of six equal footer slots.
        let edge = |i: usize| match i {
            0 => 0,
            1 => self.footer.width() / 12,
            _ => self.footer.width() * (i - 1) / 6,
        };
        Region {
            x: edge(index),
            right: edge(index + 1),
            ..self.footer
        }
    }
}

impl Screen {
    pub fn for_analysis(mut self) -> Self {
        self.board_area = Some(Layout::new(self).board);
        self
    }
}

impl History {
    fn button_enabled(&self, button: usize) -> bool {
        matches!(button, 0 | 1 | 6) || self.button_target(button).is_some()
    }

    fn button_target(&self, button: usize) -> Option<usize> {
        history_target(self.cursor, self.total, button)
    }
}
pub(crate) fn history_target(cursor: usize, total: usize, button: usize) -> Option<usize> {
    match button {
        2 if cursor > 0 => Some(0),
        3 if cursor > 0 => Some(cursor - 1),
        4 if cursor < total => Some(cursor + 1),
        5 if cursor < total => Some(total),
        _ => None,
    }
}

impl History {
    fn control_at(
        &self,
        screen: Screen,
        layout: &Layout,
        point: crate::Point,
    ) -> Option<(Control, Region)> {
        if layout.footer.contains(point.0, point.1) {
            return (0..=6)
                .find(|&i| layout.button(i).contains(point.0, point.1) && self.button_enabled(i))
                .map(|i| (Control::Button(i), layout.button(i)));
        }
        if layout.list.contains(point.0, point.1) {
            let (index, region) = render::notation_locate(screen, layout, self, point)?;
            if self.start + index + 1 != self.cursor {
                return Some((Control::Move(index), region));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
