use super::*;

impl Board {
    pub(crate) fn take_back(&mut self) {
        self.step(-1);
        self.game.history.truncate(self.game.cursor + 1);
    }
    pub(crate) fn repeated(&self, count: usize) -> bool {
        self.game
            .history
            .iter()
            .rev()
            .take(self.position().halfmoves() as usize + 1)
            .step_by(2)
            .filter(|(pos, _)| pos == self.position())
            .nth(count - 1)
            .is_some()
    }
    pub(crate) fn latest_position(&self) -> &Chess {
        &self.game.history.last().unwrap().0
    }
    #[cfg(any(feature = "preview", feature = "kobo"))]
    pub(crate) fn moves(&self) -> impl Iterator<Item = Move> + '_ {
        self.game
            .history
            .iter()
            .skip(1)
            .map(|entry| entry.1.unwrap())
    }
    pub(crate) fn san(&self, ply: usize) -> shakmaty::san::SanPlus {
        let line = &self.game.history;
        shakmaty::san::SanPlus::from_move(
            line[ply - 1].0.clone(),
            line[ply].1.expect("played move"),
        )
    }
}

pub(super) struct Game {
    history: Vec<(Chess, Option<Move>)>,
    cursor: usize,
}
impl Game {
    pub fn new(pos: Chess) -> Self {
        Self {
            history: vec![(pos, None)],
            cursor: 0,
        }
    }
    pub fn position(&self) -> &Chess {
        &self.history[self.cursor].0
    }
    pub fn position_at(&self, ply: usize) -> Option<&Chess> {
        self.history.get(ply).map(|(position, _)| position)
    }
    pub fn last_move(&self) -> Option<Move> {
        self.history[self.cursor].1
    }
    pub fn set_setup_move(&mut self, m: Move) {
        self.history[0].1 = Some(m);
    }
    pub fn cursor(&self) -> usize {
        self.cursor
    }
    pub fn latest(&self) -> usize {
        self.history.len() - 1
    }
    pub fn step(&mut self, d: isize) {
        self.cursor = self.cursor.saturating_add_signed(d).min(self.latest())
    }
    // Only reached after legality and, when applicable, puzzle validation.
    pub fn push(&mut self, m: Move) {
        let mut next = self.position().clone();
        next.play_unchecked(m);
        self.history.truncate(self.cursor + 1);
        self.history.push((next, Some(m)));
        self.cursor += 1;
    }
}
