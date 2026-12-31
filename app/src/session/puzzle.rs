use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Win,
    Loss,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score {
    pub result: ResultKind,
    pub eligible_for_rating: bool,
}

pub(super) struct Puzzle {
    pub line: Vec<Move>,
    pub score: Option<Score>,
    pub assisted: bool,
    pub finished: bool,
}
fn parse(pos: &Chess, s: &str) -> Result<Move, String> {
    s.parse::<UciMove>()
        .map_err(|e| e.to_string())?
        .to_move(pos)
        .map_err(|e| e.to_string())
}
impl Puzzle {
    // The first move in a Lichess database row sets up the puzzle.
    pub fn load(mut pos: Chess, line: &str) -> Result<(Chess, Move, Self), String> {
        let mut moves = line.split_whitespace();
        let setup = parse(&pos, moves.next().ok_or("Missing setup")?)?;
        pos.play_unchecked(setup);
        let mut check = pos.clone();
        let mut line = vec![];
        for s in moves {
            let m = parse(&check, s)?;
            check.play_unchecked(m);
            line.push(m);
        }
        if line.len() % 2 == 0 {
            return Err("Expected a final player move".into());
        }
        Ok((
            pos,
            setup,
            Self {
                line,
                score: None,
                assisted: false,
                finished: false,
            },
        ))
    }
    fn record(&mut self, result: ResultKind) {
        self.score.get_or_insert(Score {
            result,
            eligible_for_rating: !self.assisted,
        });
    }
    pub fn reveal(&mut self, game: &mut Game) {
        self.record(ResultKind::Loss);
        for &m in &self.line[game.cursor()..] {
            game.push(m)
        }
        self.finished = true;
    }
    pub fn play(&mut self, game: &mut Game, m: Move) -> MoveEvent {
        if self.line.get(game.cursor()) != Some(&m) {
            let mut alternate = game.position().clone();
            alternate.play_unchecked(m);
            if !alternate.is_checkmate() {
                self.record(ResultKind::Loss);
                return MoveEvent::Incorrect(m);
            }
        }
        game.push(m);
        if !game.position().is_checkmate()
            && let Some(&reply) = self.line.get(game.cursor())
        {
            game.push(reply);
            MoveEvent::Played(m, Some(reply))
        } else {
            self.finished = true;
            self.record(ResultKind::Win);
            MoveEvent::Played(m, None)
        }
    }
}
