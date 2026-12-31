use super::Screen;
use shakmaty::{
    Bitboard, CastlingMode, Chess, Move, Position, Role, Square, fen::Fen, uci::UciMove,
};
mod game;
mod interaction;
mod puzzle;
use game::Game;
use interaction::Interaction;
pub use interaction::{Gesture, Point};
use puzzle::Puzzle;
pub use puzzle::{ResultKind, Score};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Speed {
    UltraBullet,
    Bullet,
    Blitz,
    Rapid,
    Classical,
}

impl Speed {
    // Lichess web clockToSpeed estimates 40 increments per player.
    pub(crate) fn from_clock(initial_seconds: u32, increment_seconds: u32) -> Self {
        match u64::from(initial_seconds) + 40 * u64::from(increment_seconds) {
            0..30 => Self::UltraBullet,
            30..180 => Self::Bullet,
            180..480 => Self::Blitz,
            480..1500 => Self::Rapid,
            _ => Self::Classical,
        }
    }
}

#[test]
fn lichess_clock_speed_boundaries() {
    use Speed::*;
    for (threshold, below, at) in [
        (30, UltraBullet, Bullet),
        (180, Bullet, Blitz),
        (480, Blitz, Rapid),
        (1500, Rapid, Classical),
    ] {
        assert_eq!(Speed::from_clock(threshold - 1, 0), below);
        assert_eq!(Speed::from_clock(threshold, 0), at);
    }
    assert_eq!(Speed::from_clock(60, 3), Blitz);
    assert_eq!(Speed::from_clock(360, 3), Rapid);
    assert_eq!(Speed::from_clock(900, 15), Classical);
}

fn orient(sq: Square, flipped: bool) -> Square {
    if flipped { sq.rotate_180() } else { sq }
}

/// Lichess arrow brushes mapped to the grayscale panel. Opacity and line
/// width follow the web client's chessground brush table; the whole shapes
/// layer is drawn at 60% opacity on Lichess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrowBrush {
    Green,
    Red,
    PaleRed,
    PaleBlue,
    PaleGrey,
}

impl ArrowBrush {
    pub(crate) fn gray(self) -> u8 {
        let [red, green, blue] = self.rgb();
        ((54 * u32::from(red) + 183 * u32::from(green) + 19 * u32::from(blue) + 128) / 256) as u8
    }

    /// Lichess/chessground brush color (`#882020`, `#003088`, `#4a4a4a`).
    pub(crate) fn rgb(self) -> [u8; 3] {
        match self {
            Self::Green => [21, 120, 27],
            Self::Red | Self::PaleRed => [136, 32, 32],
            Self::PaleBlue => [0, 48, 136],
            Self::PaleGrey => [74, 74, 74],
        }
    }

    pub(crate) fn opacity(self) -> f32 {
        match self {
            Self::Green | Self::Red => 1.0,
            Self::PaleRed | Self::PaleBlue => 0.4,
            Self::PaleGrey => 0.35,
        }
    }

    pub(crate) fn line_width(self) -> u8 {
        match self {
            Self::Green | Self::Red => 10,
            Self::PaleRed | Self::PaleBlue | Self::PaleGrey => 15,
        }
    }
}

/// A Lichess-style arrow drawn over the board from one square to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoardArrow {
    pub from: Square,
    pub to: Square,
    pub brush: ArrowBrush,
    /// Chessground line width in board units (64 units per square).
    pub line_width: u8,
}

impl BoardArrow {
    pub(crate) fn new(from: Square, to: Square, brush: ArrowBrush) -> Self {
        Self {
            from,
            to,
            brush,
            line_width: brush.line_width(),
        }
    }

    pub(crate) fn with_line_width(mut self, line_width: i32) -> Self {
        self.line_width = line_width.clamp(1, 64) as u8;
        self
    }
}

/// Analysis motif badges from Lichess's board analysis, in the order the web
/// client stacks them from the top-right corner of a square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Motif {
    Pin,
    Undefended,
    Checkable,
    Trapped,
}

impl Motif {
    pub const ALL: [Self; 4] = [Self::Pin, Self::Undefended, Self::Checkable, Self::Trapped];

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn bit(self) -> u8 {
        1 << self.index()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoardGlyph {
    pub square: Square,
    pub motif: Motif,
}

pub(super) const ARROW_SLOTS: usize = 10;
/// Live game and input state, owned by the application event loop.
/// Give background work a snapshot via [`Board::view`].
pub struct Board {
    game: Game,
    mode: Mode,
    input: Interaction,
    hint_square: Option<Square>,
    pub flipped: bool,
    pub show_moves: bool,
}
enum Mode {
    Free,
    Puzzle(Puzzle),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Free,
    GameOver,
    Review,
    Solving,
    Retry,
    Solved,
    FinishedAfterFailure,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveEvent {
    Played(Move, Option<Move>),
    Incorrect(Move),
}

impl Default for Board {
    fn default() -> Self {
        Self::new(Chess::default(), Mode::Free)
    }
}
fn position(fen: &str) -> Result<Chess, String> {
    fen.trim()
        .parse::<Fen>()
        .map_err(|e| e.to_string())?
        .into_position(CastlingMode::Standard)
        .map_err(|e| e.to_string())
}
impl Board {
    fn new(pos: Chess, mode: Mode) -> Self {
        let flipped = matches!(mode, Mode::Puzzle(_)) && pos.turn().is_black();
        Self {
            game: Game::new(pos),
            mode,
            input: Interaction::Idle,
            hint_square: None,
            flipped,
            show_moves: true,
        }
    }
    pub fn from_fen(fen: &str) -> Result<Self, String> {
        Ok(Self::new(position(fen)?, Mode::Free))
    }
    pub fn puzzle(fen: &str, line: &str) -> Result<Self, String> {
        let (pos, setup, puzzle) = Puzzle::load(position(fen)?, line)?;
        let mut board = Self::new(pos, Mode::Puzzle(puzzle));
        board.game.set_setup_move(setup);
        Ok(board)
    }
    pub fn position(&self) -> &Chess {
        self.game.position()
    }
    pub fn fen(&self) -> String {
        Fen::from_position(self.position(), shakmaty::EnPassantMode::Legal).to_string()
    }
    pub(crate) fn fen_at(&self, ply: usize) -> Option<String> {
        self.game.position_at(ply).map(|position| {
            Fen::from_position(position, shakmaty::EnPassantMode::Legal).to_string()
        })
    }
    pub fn progress(&self) -> (usize, usize) {
        (
            self.game.cursor(),
            match &self.mode {
                Mode::Free => self.game.latest(),
                Mode::Puzzle(p) => p.line.len(),
            },
        )
    }
    fn reviewing(&self) -> bool {
        self.game.cursor() != self.game.latest()
    }
    pub fn status(&self) -> Status {
        if self.reviewing() {
            return Status::Review;
        }
        match &self.mode {
            Mode::Free if self.position().is_game_over() => Status::GameOver,
            Mode::Free => Status::Free,
            Mode::Puzzle(p) if p.finished => {
                if p.score.is_some_and(|s| s.result == ResultKind::Win) {
                    Status::Solved
                } else {
                    Status::FinishedAfterFailure
                }
            }
            Mode::Puzzle(p) if p.score.is_some() => Status::Retry,
            Mode::Puzzle(_) => Status::Solving,
        }
    }
    fn playable(&self) -> bool {
        match &self.mode {
            Mode::Free => !self.position().is_game_over(),
            Mode::Puzzle(p) => !self.reviewing() && !p.finished,
        }
    }
    pub fn score(&self) -> Option<Score> {
        match &self.mode {
            Mode::Free => None,
            Mode::Puzzle(p) => p.score,
        }
    }
    pub fn assisted(&self) -> bool {
        matches!(&self.mode,Mode::Puzzle(p) if p.assisted)
    }
    pub fn solution(&self) -> &[Move] {
        match &self.mode {
            Mode::Free => &[],
            Mode::Puzzle(p) => &p.line,
        }
    }
    pub fn hint(&mut self) -> bool {
        if self.reviewing() {
            return false;
        }
        let Mode::Puzzle(p) = &mut self.mode else {
            return false;
        };
        if p.finished {
            return false;
        }
        let Some(square) = p.line.get(self.game.cursor()).and_then(|m| m.from()) else {
            return false;
        };
        p.assisted = true;
        self.input = Interaction::Idle;
        self.hint_square = Some(square);
        true
    }
    pub fn reveal(&mut self) -> bool {
        if self.reviewing() {
            return false;
        }
        let Mode::Puzzle(p) = &mut self.mode else {
            return false;
        };
        if p.finished {
            return false;
        }
        p.reveal(&mut self.game);
        self.reset_input();
        true
    }
    /// Navigate played moves only, preserving an active contact at either limit.
    pub fn step_history(&mut self, delta: isize) -> bool {
        let before = self.game.cursor();
        self.game.step(delta);
        if self.game.cursor() == before {
            return false;
        }
        self.reset_input();
        true
    }
    pub fn step(&mut self, d: isize) {
        self.reset_input();
        self.game.step(d)
    }
    /// Play a reviewed line from the current cursor, replacing any continuation.
    pub(crate) fn play_variation(&mut self, moves: &[Move]) {
        self.reset_input();
        for m in moves.iter().copied() {
            self.game.push(m);
        }
    }
    pub fn reset_input(&mut self) {
        self.input = Interaction::Idle;
        self.hint_square = None
    }
    fn play(&mut self, m: Move) -> MoveEvent {
        match &mut self.mode {
            Mode::Free => {
                self.game.push(m);
                MoveEvent::Played(m, None)
            }
            Mode::Puzzle(p) => p.play(&mut self.game, m),
        }
    }
    pub fn drag_sprite(&self) -> Option<(shakmaty::Piece, Point)> {
        self.input.sprite(self.position())
    }
    pub fn view(&self) -> BoardView {
        BoardView {
            pos: self.position().clone(),
            last_move: self.game.last_move().map_or(Bitboard::EMPTY, |m| {
                // Standard Chessground highlights the king's landing square,
                // not the rook-origin encoding used by shakmaty for castling.
                let to = match m {
                    Move::Castle { king, rook } => Square::from_coords(
                        if rook.file() > king.file() {
                            shakmaty::File::G
                        } else {
                            shakmaty::File::C
                        },
                        king.rank(),
                    ),
                    _ => m.to(),
                };
                Bitboard::from_square(m.from().unwrap()) | Bitboard::from_square(to)
            }),
            input: self.input,
            hint_square: self.hint_square,
            arrows: [None; ARROW_SLOTS],
            glyph_masks: [0; 64],
            flipped: self.flipped,
            orientation: crate::pieces::Orientation::Upright,
            blindfold: false,
            show_moves: self.show_moves,
        }
    }
}

/// Owned snapshot without history or a reference back to the mutable session.
#[derive(Clone)]
pub struct BoardView {
    pos: Chess,
    pub(crate) orientation: crate::pieces::Orientation,
    pub(crate) blindfold: bool,
    pub(super) last_move: Bitboard,
    input: Interaction,
    pub(super) hint_square: Option<Square>,
    pub(super) arrows: [Option<BoardArrow>; ARROW_SLOTS],
    pub(super) glyph_masks: [u8; 64],
    flipped: bool,
    show_moves: bool,
}
impl BoardView {
    pub(super) fn orient(&self, sq: Square) -> Square {
        orient(sq, self.flipped)
    }
    pub(super) fn position(&self) -> &Chess {
        &self.pos
    }
    pub(super) fn selected(&self) -> Option<Square> {
        self.input.origin()
    }
    pub(super) fn destinations(&self) -> Bitboard {
        if self.show_moves {
            self.input.destinations()
        } else {
            Bitboard::EMPTY
        }
    }
    pub(super) fn promoting(&self) -> bool {
        matches!(self.input, Interaction::Promoting { .. })
    }
    pub(super) fn dragging(&self) -> Option<(shakmaty::Piece, Point)> {
        if self.blindfold {
            None
        } else {
            self.input.sprite(&self.pos)
        }
    }
    pub(super) fn promotion_at(&self, sq: Square) -> Option<Role> {
        self.input.promotion_at(sq)
    }
}
