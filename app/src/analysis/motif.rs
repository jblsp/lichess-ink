//! Lichess analysis-board motifs: pinned, undefended, checkable and trapped
//! pieces. The detectors mirror lila's `motif/boardAnalysis.ts` so the board
//! badges agree with the web client.
use super::AnalysisSettings;
use crate::session::{BoardGlyph, Motif};
use shakmaty::{
    Board, CastlingMode, Chess, Color, File, FromSetup, Move, Piece, Position, Rank, Role, Setup,
    Square,
    attacks::{self, between, ray},
};
use std::collections::HashMap;

const MIN_MATERIAL_LOSS: i32 = 2;

fn value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight | Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 100,
    }
}

fn is_square_attacked(square: Square, by: Color, board: &Board) -> bool {
    let color = board.by_color(by);
    let occupied = board.occupied();
    (attacks::knight_attacks(square) & color & board.knights()).any()
        || (attacks::pawn_attacks(by.other(), square) & color & board.pawns()).any()
        || (attacks::king_attacks(square) & color & board.kings()).any()
        || (attacks::rook_attacks(square, occupied) & color & board.rooks_and_queens()).any()
        || (attacks::bishop_attacks(square, occupied) & color & board.bishops_and_queens()).any()
}

#[derive(Clone, Copy)]
struct Pin {
    pinned: Square,
    pinner: Square,
    target: Square,
}

fn detect_pins(board: &Board) -> Vec<Pin> {
    let mut pins = Vec::new();
    let occupied = board.occupied();
    for square in occupied {
        let Some(piece) = board.piece_at(square) else {
            continue;
        };
        if !matches!(piece.role, Role::Bishop | Role::Rook | Role::Queen) {
            continue;
        }
        let attack_set = attacks::attacks(square, piece, occupied);
        let pinned_candidates = attack_set & board.by_color(piece.color.other());
        for pinned in pinned_candidates {
            let ray_set = ray(square, pinned);
            let xray = attacks::attacks(square, piece, occupied.without(pinned)) & ray_set;
            let targets = (xray & occupied).without(pinned);
            for target in targets {
                if !between(square, target).contains(pinned) {
                    continue;
                }
                let Some(target_piece) = board.piece_at(target) else {
                    continue;
                };
                if target_piece.color == piece.color {
                    continue;
                }
                let Some(pinned_piece) = board.piece_at(pinned) else {
                    continue;
                };
                if target_piece.role == Role::King {
                    pins.push(Pin {
                        pinned,
                        pinner: square,
                        target,
                    });
                } else {
                    let value_target = value(target_piece.role);
                    let value_pinned = value(pinned_piece.role);
                    let value_attacker = value(piece.role);
                    if value_target > value_pinned
                        && (!is_square_attacked(target, target_piece.color, board)
                            || value_target > value_attacker)
                    {
                        pins.push(Pin {
                            pinned,
                            pinner: square,
                            target,
                        });
                    }
                }
                break;
            }
        }
    }
    let mut by_pinned: Vec<Pin> = Vec::new();
    for pin in pins {
        if let Some(existing) = by_pinned.iter_mut().find(|p| p.pinned == pin.pinned) {
            if board
                .piece_at(pin.target)
                .is_some_and(|p| p.role == Role::King)
            {
                *existing = pin;
            }
        } else {
            by_pinned.push(pin);
        }
    }
    by_pinned
}

fn get_attackers(
    square: Square,
    by: Color,
    board: &Board,
    by_role: Option<Role>,
) -> Vec<(Piece, Square)> {
    let mut attackers = Vec::new();
    let color = board.by_color(by);
    let mut add = |squares: shakmaty::Bitboard| {
        for sq in squares {
            let Some(piece) = board.piece_at(sq) else {
                continue;
            };
            if by_role.is_none_or(|role| piece.role == role) {
                attackers.push((piece, sq));
            }
        }
    };
    add(attacks::knight_attacks(square) & color & board.knights());
    add(attacks::pawn_attacks(by.other(), square) & color & board.pawns());
    add(attacks::king_attacks(square) & color & board.kings());
    add(attacks::rook_attacks(square, board.occupied()) & color & board.rooks_and_queens());
    add(attacks::bishop_attacks(square, board.occupied()) & color & board.bishops_and_queens());
    if attackers.is_empty() {
        return attackers;
    }
    let pins = detect_pins(board);
    attackers.retain(|(piece, sq)| {
        if piece.role == Role::King && is_square_attacked(square, by.other(), board) {
            return false;
        }
        if let Some(pin) = pins.iter().find(|pin| pin.pinned == *sq)
            && board
                .piece_at(pin.target)
                .is_some_and(|target| target.role == Role::King)
            && square != pin.pinner
            && !between(pin.pinner, pin.target).contains(square)
        {
            return false;
        }
        true
    });
    attackers
}

#[derive(Clone, Copy)]
struct SeeResult {
    balance: i32,
    first_attacker: Option<Square>,
}

fn ep_target_pawn_sq(ep_square: Square) -> Square {
    Square::from_coords(
        ep_square.file(),
        if ep_square.rank() == Rank::Third {
            Rank::Fourth
        } else {
            Rank::Fifth
        },
    )
}

fn get_see(
    square: Square,
    is_ep_square: bool,
    target: Piece,
    board: &Board,
    lookup: &mut HashMap<(u64, u8), SeeResult>,
    recursive: bool,
) -> SeeResult {
    let mut owned;
    let board = if recursive {
        board
    } else {
        owned = board.clone();
        owned.discard_piece_at(square);
        if is_ep_square {
            owned.discard_piece_at(ep_target_pawn_sq(square));
        }
        &owned
    };
    let key = (board.occupied().0, target.role as u8);
    if let Some(result) = lookup.get(&key) {
        return *result;
    }
    let mut attackers = get_attackers(
        square,
        target.color.other(),
        board,
        is_ep_square.then_some(Role::Pawn),
    );
    attackers.sort_by_key(|(piece, _)| value(piece.role));
    let mut best_choice_balance = 0;
    let mut first_attacker = None;
    for (attacker_piece, attacker_square) in attackers.into_iter().take(2) {
        let mut simulation = board.clone();
        simulation.discard_piece_at(attacker_square);
        let opponent_recapture_balance =
            get_see(square, false, attacker_piece, &simulation, lookup, true).balance;
        let current = value(target.role) - opponent_recapture_balance;
        if current > best_choice_balance {
            best_choice_balance = current;
            first_attacker = Some(attacker_square);
        }
    }
    let result = SeeResult {
        balance: best_choice_balance,
        first_attacker,
    };
    lookup.insert(key, result);
    result
}

fn detect_undefended(board: &Board, ep_square: Option<Square>) -> Vec<Square> {
    let mut undefended = Vec::new();
    for index in 0..64u32 {
        let square = Square::new(index);
        let target_square = if Some(square) == ep_square {
            ep_target_pawn_sq(square)
        } else {
            square
        };
        let Some(piece) = board.piece_at(target_square) else {
            continue;
        };
        if piece.role == Role::King || !is_square_attacked(square, piece.color.other(), board) {
            continue;
        }
        let mut lookup = HashMap::new();
        let result = get_see(
            square,
            Some(square) == ep_square,
            piece,
            board,
            &mut lookup,
            false,
        );
        if result.balance > 0 && result.first_attacker.is_some() {
            undefended.push(square);
        }
    }
    undefended
}

fn position_for(
    board: &Board,
    turn: Color,
    castling_rights: shakmaty::Bitboard,
    ep_square: Option<Square>,
) -> Option<Chess> {
    let setup = Setup {
        board: board.clone(),
        turn,
        castling_rights,
        ep_square,
        ..Setup::empty()
    };
    match Chess::from_setup(setup.clone(), CastlingMode::Standard) {
        Ok(position) => Some(position),
        Err(_) => {
            // Lichess passes the original en passant square even when the
            // hypothetical side to move cannot use it. Ignore it if the
            // strict validator rejects the mismatched rank.
            let setup = Setup {
                ep_square: None,
                ..setup
            };
            Chess::from_setup(setup, CastlingMode::Standard).ok()
        }
    }
}

fn detect_checkable(
    board: &Board,
    ep_square: Option<Square>,
    castling_rights: shakmaty::Bitboard,
) -> Vec<Square> {
    let mut checkable = Vec::new();
    for color in Color::ALL {
        let Some(king) = board.king_of(color) else {
            continue;
        };
        if is_square_attacked(king, color.other(), board) {
            continue;
        }
        let Some(position) = position_for(board, color.other(), castling_rights, ep_square) else {
            continue;
        };
        let found = position.legal_moves().into_iter().any(|m| {
            let mut next = position.clone();
            next.play_unchecked(m);
            next.is_check()
        });
        if found {
            checkable.push(king);
        }
    }
    checkable
}

fn move_destination(m: Move) -> Square {
    match m {
        Move::Castle { king, rook } => Square::from_coords(
            if rook.file() > king.file() {
                File::G
            } else {
                File::C
            },
            king.rank(),
        ),
        _ => m.to(),
    }
}

/// Legal moves reduced to destination squares, matching chessops' `dests`:
/// castling uses the king's destination and promotions are queen promotions.
fn destinations(pos: &Chess, only_from: Option<Square>) -> Vec<(Square, Square, Move)> {
    let mut out = Vec::new();
    for m in pos.legal_moves() {
        let Some(from) = m.from() else {
            continue;
        };
        if only_from.is_some_and(|only| only != from) {
            continue;
        }
        if let Move::Normal {
            promotion: Some(role),
            ..
        } = m
            && role != Role::Queen
        {
            continue;
        }
        let to = move_destination(m);
        if out
            .iter()
            .any(|(candidate_from, candidate_to, _)| *candidate_from == from && *candidate_to == to)
        {
            continue;
        }
        out.push((from, to, m));
    }
    out
}

fn may_give_check(board: &Board, from: Square, to: Square, ep_square: Option<Square>) -> bool {
    let Some(piece) = board.piece_at(from) else {
        return false;
    };
    let is_ep = piece.role == Role::Pawn && Some(to) == ep_square;
    let is_promotion = piece.role == Role::Pawn && matches!(to.rank(), Rank::First | Rank::Eighth);
    if piece.role == Role::King || is_ep || is_promotion {
        return true;
    }
    let Some(defender_king) = board.king_of(piece.color.other()) else {
        return true;
    };
    let occupied = board.occupied().without(from).with(to);
    let enemies = board.by_color(piece.color);
    (attacks::attacks(to, piece, occupied) & shakmaty::Bitboard::from_square(defender_king)).any()
        || (attacks::rook_attacks(defender_king, occupied)
            & enemies
            & board.rooks_and_queens().without(from))
        .any()
        || (attacks::bishop_attacks(defender_king, occupied)
            & enemies
            & board.bishops_and_queens().without(from))
        .any()
}

fn has_mate_in_one(pos: &Chess) -> bool {
    for (from, to, m) in destinations(pos, None) {
        if !may_give_check(pos.board(), from, to, pos.maybe_ep_square()) {
            continue;
        }
        let mut next = pos.clone();
        next.play_unchecked(m);
        if next.is_checkmate() {
            return true;
        }
    }
    false
}

fn is_lost_on(board: &Board, piece: Piece, square: Square) -> bool {
    get_see(square, false, piece, board, &mut HashMap::new(), false).balance >= MIN_MATERIAL_LOSS
}

fn loses_material(board: &Board, piece: Piece, from: Square, to: Square) -> bool {
    let mut after = board.clone();
    after.discard_piece_at(from);
    let captured = after.piece_at(to).map(|p| value(p.role)).unwrap_or(0);
    after.set_piece_at(to, piece);
    let balance = get_see(to, false, piece, &after, &mut HashMap::new(), false).balance;
    balance - captured >= MIN_MATERIAL_LOSS
}

fn has_no_safe_move(pos: &Chess, from: Square, mate_threatened: &mut impl FnMut() -> bool) -> bool {
    let Some(piece) = pos.board().piece_at(from) else {
        return false;
    };
    for (move_from, to, m) in destinations(pos, Some(from)) {
        if loses_material(pos.board(), piece, move_from, to) {
            continue;
        }
        if mate_threatened() {
            return false;
        }
        let mut escape = pos.clone();
        escape.play_unchecked(m);
        if !has_mate_in_one(&escape) {
            return false;
        }
    }
    true
}

fn can_be_won(
    board: &Board,
    color: Color,
    castling_rights: shakmaty::Bitboard,
    square: Square,
) -> bool {
    let Some(piece) = board.piece_at(square) else {
        return false;
    };
    if is_lost_on(board, piece, square) {
        return true;
    }
    let Some(opponent) = position_for(board, color.other(), castling_rights, None) else {
        return false;
    };
    for (from, to, m) in destinations(&opponent, None) {
        let Some(attacker) = board.piece_at(from) else {
            continue;
        };
        if to == square || loses_material(board, attacker, from, to) {
            continue;
        }
        let mut next = opponent.clone();
        next.play_unchecked(m);
        if !is_lost_on(next.board(), piece, square) {
            continue;
        }
        if next.checkers().any() {
            return true;
        }
        let mate_board = next.board().clone();
        let mate_castling = next.castles().castling_rights();
        let mut mate_cache = None;
        let mut mate_threatened = || {
            *mate_cache.get_or_insert_with(|| {
                position_for(&mate_board, color.other(), mate_castling, None)
                    .is_some_and(|pos| has_mate_in_one(&pos))
            })
        };
        if has_no_safe_move(&next, square, &mut mate_threatened) {
            return true;
        }
    }
    false
}

fn detect_trapped(
    board: &Board,
    castling_rights: shakmaty::Bitboard,
    ep_square: Option<Square>,
) -> Vec<Square> {
    let mut trapped = Vec::new();
    for color in Color::ALL {
        let Some(position) = position_for(board, color, castling_rights, ep_square) else {
            continue;
        };
        if position.checkers().any() {
            continue;
        }
        let mut mate_cache = None;
        let mut mate_threatened = || {
            *mate_cache.get_or_insert_with(|| {
                position_for(board, color.other(), castling_rights, None)
                    .is_some_and(|pos| has_mate_in_one(&pos))
            })
        };
        let pieces = board
            .by_color(color)
            .without(board.pawns())
            .without(board.kings());
        for square in pieces {
            if !position
                .legal_moves()
                .into_iter()
                .any(|m| m.from() == Some(square))
            {
                continue;
            }
            if has_no_safe_move(&position, square, &mut mate_threatened)
                && can_be_won(board, color, castling_rights, square)
            {
                trapped.push(square);
            }
        }
    }
    trapped
}

pub(crate) fn board_glyphs(position: &Chess, settings: &AnalysisSettings) -> Vec<BoardGlyph> {
    if !settings.show_pinned_pieces
        && !settings.show_undefended_pieces
        && !settings.show_checkable_king
        && !settings.show_trapped_pieces
    {
        return Vec::new();
    }
    let board = position.board();
    let castling_rights = position.castles().castling_rights();
    let ep_square = position.ep_square(shakmaty::EnPassantMode::Legal);
    let mut glyphs = Vec::new();
    if settings.show_pinned_pieces {
        for pin in detect_pins(board) {
            glyphs.push(BoardGlyph {
                square: pin.pinned,
                motif: Motif::Pin,
            });
        }
    }
    if settings.show_undefended_pieces {
        for square in detect_undefended(board, ep_square) {
            glyphs.push(BoardGlyph {
                square,
                motif: Motif::Undefended,
            });
        }
    }
    if settings.show_checkable_king {
        for square in detect_checkable(board, ep_square, castling_rights) {
            glyphs.push(BoardGlyph {
                square,
                motif: Motif::Checkable,
            });
        }
    }
    if settings.show_trapped_pieces {
        for square in detect_trapped(board, castling_rights, ep_square) {
            glyphs.push(BoardGlyph {
                square,
                motif: Motif::Trapped,
            });
        }
    }
    glyphs
}

#[cfg(test)]
mod tests {
    use super::*;
    use shakmaty::fen::Fen;

    fn position(fen: &str) -> Chess {
        fen.parse::<Fen>()
            .unwrap()
            .into_position(CastlingMode::Standard)
            .unwrap()
    }

    fn analyze(fen: &str) -> Vec<String> {
        let position = position(fen);
        let settings = AnalysisSettings {
            show_pinned_pieces: true,
            show_undefended_pieces: true,
            show_checkable_king: true,
            show_trapped_pieces: true,
            ..AnalysisSettings::default()
        };
        let mut out: Vec<String> = board_glyphs(&position, &settings)
            .into_iter()
            .map(|glyph| {
                let kind = match glyph.motif {
                    Motif::Pin => "pin",
                    Motif::Undefended => "undefended",
                    Motif::Checkable => "checkable",
                    Motif::Trapped => "trapped",
                };
                format!("{}:{kind}", glyph.square)
            })
            .collect();
        out.sort();
        out
    }

    fn check(fen: &str, expected: &[&str]) {
        let mut expected = expected
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(analyze(fen), expected, "{fen}");
    }

    #[test]
    fn lichess_pin_vectors() {
        check(
            "4k3/4n3/8/8/8/4R3/8/K7 w - - 0 1",
            &["e8:checkable", "e7:pin"],
        );
        check("4q2k/4n2p/8/8/8/4R3/P7/K7 w - - 0 1", &["e7:pin"]);
        check("k2q1b2/8/3n4/8/1B6/8/7P/7K w - - 0 1", &[]);
    }

    #[test]
    fn lichess_checkable_vectors() {
        check("8/8/8/8/8/8/3PPP2/k3K2R w K - 0 1", &["a1:checkable"]);
        check("7k/8/8/8/4Pp2/8/3K4/8 b - e3 0 1", &["d2:checkable"]);
        check("4k3/2P5/8/8/8/8/8/2K5 w - - 0 1", &["e8:checkable"]);
        check("8/2P1k3/8/8/8/8/8/2K5 w - - 0 1", &["e7:checkable"]);
    }

    #[test]
    fn lichess_trapped_vectors() {
        check(
            "7k/8/8/8/8/PPN5/1qPP4/R2QK3 b - - 0 1",
            &["b2:trapped", "h8:checkable"],
        );
        check(
            "7k/2p3pp/8/4n3/5P2/2Q5/1B6/7K b - - 0 1",
            &["c7:undefended", "e5:trapped", "e5:undefended"],
        );
        check(
            "7k/8/8/8/1B6/b7/8/RQ5K b - - 0 1",
            &["a3:undefended", "h8:checkable"],
        );
        check(
            "7k/8/8/8/1Q6/b7/8/RR5K b - - 0 1",
            &["a3:undefended", "b4:undefended", "h8:checkable"],
        );
        check("7k/6pp/8/8/8/8/8/R1K4n b - - 0 1", &["h8:checkable"]);
        check("7k/7p/8/r7/8/8/1B6/6K1 b - - 0 1", &[]);
        check(
            "4k3/8/2N1q3/8/3P4/R3RP2/8/2b4K b - - 0 1",
            &[
                "a3:undefended",
                "e3:undefended",
                "e6:pin",
                "e6:undefended",
                "e8:checkable",
            ],
        );
        check(
            "r1bq1rk1/ppp1npbp/3p1np1/3Pp3/2P1P3/2N2N2/PP2BPPP/R1BQ1RK1 w - - 1 9",
            &[],
        );
        check(
            "k6r/3P4/8/8/8/8/8/K7 w - - 0 1",
            &["a1:checkable", "a8:checkable"],
        );
        check("k7/8/8/4p3/4p3/8/3P4/K7 w - - 0 1", &[]);
    }

    #[test]
    fn lichess_undefended_vectors() {
        check(
            "8/5k2/2p1n3/3P4/8/8/8/2K5 w - - 0 1",
            &[
                "c6:undefended",
                "d5:undefended",
                "e6:undefended",
                "f7:checkable",
            ],
        );
        check(
            "6k1/8/8/r7/1b6/P7/1B5P/7K w - - 0 1",
            &["a3:undefended", "b4:undefended"],
        );
        check(
            "7k/6p1/5p2/r7/1b6/P7/1Q5P/2B4K w - - 0 1",
            &["a3:undefended", "b4:undefended"],
        );
        check(
            "6rk/6pp/5p2/r7/1b6/P3Q3/1B5P/7K w - - 0 1",
            &["b4:undefended"],
        );
        check(
            "3k4/3b4/8/1B6/1b6/2N5/1P6/4K3 w - - 0 1",
            &["b5:undefended", "c3:pin", "e1:checkable"],
        );
        check(
            "7k/8/8/3pPp2/8/8/6B1/6K1 w - d6 0 1",
            &["d5:undefended", "d6:undefended"],
        );
        check(
            "5b1k/8/8/3pPp2/8/8/6B1/6K1 w - d6 0 1",
            &["d5:undefended", "g1:checkable"],
        );
        check("6bk/8/8/3pPp2/8/8/6B1/6K1 w - d6 0 1", &["d6:undefended"]);
        check(
            "5b1k/8/8/3pPp2/8/8/8/3R2K1 w - d6 0 1",
            &["d5:undefended", "d6:undefended", "g1:checkable"],
        );
        check(
            "6k1/8/8/8/1q6/2B5/1P6/4K3 b - - 0 1",
            &["b4:undefended", "c3:pin", "e1:checkable"],
        );
        check(
            "6k1/8/8/8/2r1BK2/8/1qP5/8 b - - 0 1",
            &["c2:undefended", "e4:pin", "f4:checkable"],
        );
        check(
            "6k1/B7/1B3B2/2BrBNK1/3N2P1/2b5/1b1r1b2/b5q1 w - - 0 1",
            &["d4:undefended", "g4:pin", "g5:checkable", "g8:checkable"],
        );
        check(
            "6k1/b7/1b6/2b2n2/3B2n1/4n3/4R3/2B1R1K1 w - - 0 1",
            &["d4:undefended", "e1:trapped", "e3:undefended"],
        );
        check(
            "6k1/b7/2n2B2/1n1rBNK1/3B4/1N6/2Nr1q2/B7 w - - 0 1",
            &[
                "c2:undefended",
                "d2:undefended",
                "f2:undefended",
                "g5:checkable",
                "g8:checkable",
            ],
        );
    }
}
