use super::*;

pub type Point = (usize, usize);
#[derive(Clone, Copy, Debug)]
pub enum Gesture {
    Tap(Point),
    Drag { from: Point, at: Point },
    Drop { from: Point, at: Point },
    Cancel,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Interaction {
    #[default]
    Idle,
    Selected {
        from: Square,
        dests: Bitboard,
    },
    Dragging {
        from: Square,
        dests: Bitboard,
        at: Point,
    },
    Promoting {
        from: Square,
        to: Square,
    },
}
impl Interaction {
    pub(super) fn sprite(self, pos: &Chess) -> Option<(shakmaty::Piece, Point)> {
        let Self::Dragging { from, at, .. } = self else {
            return None;
        };
        Some((pos.board().piece_at(from)?, at))
    }
    pub fn origin(self) -> Option<Square> {
        match self {
            Self::Selected { from, .. } | Self::Dragging { from, .. } => Some(from),
            _ => None,
        }
    }
    pub fn destinations(self) -> Bitboard {
        match self {
            Self::Selected { dests, .. } | Self::Dragging { dests, .. } => dests,
            _ => Bitboard::EMPTY,
        }
    }
    pub fn promotion_at(self, square: Square) -> Option<Role> {
        let Self::Promoting { to, .. } = self else {
            return None;
        };
        if square.file() != to.file() {
            return None;
        }
        let offset = usize::from(square.rank()).abs_diff(usize::from(to.rank()));
        [Role::Queen, Role::Knight, Role::Rook, Role::Bishop]
            .get(offset)
            .copied()
    }
}

impl Board {
    pub(crate) fn locate(&self, s: &Screen, (x, y): Point) -> Option<Square> {
        s.locate(x, y).map(|sq| orient(sq, self.flipped))
    }
    fn destinations(&self, from: Square) -> Bitboard {
        let mut dests = Bitboard::EMPTY;
        for m in self.position().legal_moves() {
            if m.from() == Some(from)
                && let UciMove::Normal { to, .. } = m.to_uci(CastlingMode::Standard)
            {
                dests.add(to)
            }
        }
        dests
    }
    pub fn cancel_drag(&mut self) {
        if matches!(self.input, Interaction::Dragging { .. }) {
            self.input = Interaction::Idle
        }
    }
    pub fn gesture(&mut self, s: &Screen, g: Gesture) -> Option<MoveEvent> {
        let (origin, at) = match g {
            Gesture::Tap((x, y)) => return self.tap(s, x, y),
            Gesture::Cancel => {
                self.cancel_drag();
                return None;
            }
            Gesture::Drag { from, at } | Gesture::Drop { from, at } => (from, at),
        };
        if matches!(self.input, Interaction::Promoting { .. }) {
            return None;
        }
        let Some(from) = self.locate(s, origin) else {
            self.cancel_drag();
            return None;
        };
        // A position change always clears input. Pointer motion only moves the sprite.
        if matches!(g, Gesture::Drag { .. }) && self.input.origin() == Some(from) {
            self.input = Interaction::Dragging {
                from,
                at,
                dests: self.input.destinations(),
            };
            return None;
        }
        self.cancel_drag();
        if !self.playable()
            || self.position().board().color_at(from) != Some(self.position().turn())
        {
            return None;
        }
        self.hint_square = None;
        if matches!(g, Gesture::Drag { .. }) {
            self.input = Interaction::Dragging {
                from,
                at,
                dests: self.destinations(from),
            };
            return None;
        }
        self.input = Interaction::Idle;
        self.try_move(from, self.locate(s, at)?)
    }
    fn try_move(&mut self, from: Square, to: Square) -> Option<MoveEvent> {
        let uci = UciMove::Normal {
            from,
            to,
            promotion: None,
        };
        if let Ok(m) = uci.to_move(self.position()) {
            return Some(self.play(m));
        }
        if self
            .position()
            .legal_moves()
            .iter()
            .any(|m| m.from() == Some(from) && m.to() == to && m.promotion().is_some())
        {
            self.input = Interaction::Promoting { from, to };
        }
        None
    }
    pub fn tap(&mut self, s: &Screen, x: usize, y: usize) -> Option<MoveEvent> {
        if y < s.content_bounds().y || !self.playable() {
            return None;
        }
        let target = self.locate(s, (x, y));
        self.cancel_drag();
        if let Interaction::Promoting { from, to } = self.input {
            let role = target.and_then(|sq| self.input.promotion_at(sq));
            self.input = Interaction::Idle;
            let m = UciMove::Normal {
                from,
                to,
                promotion: Some(role?),
            }
            .to_move(self.position())
            .ok()?;
            return Some(self.play(m));
        }
        let to = target?;
        self.hint_square = None;
        if let Some(from) = std::mem::take(&mut self.input).origin() {
            if from == to {
                return None;
            }
            let result = self.try_move(from, to);
            if result.is_some() || matches!(self.input, Interaction::Promoting { .. }) {
                return result;
            }
        }
        if self.position().board().color_at(to) == Some(self.position().turn()) {
            self.input = Interaction::Selected {
                from: to,
                dests: self.destinations(to),
            }
        }
        None
    }
}
