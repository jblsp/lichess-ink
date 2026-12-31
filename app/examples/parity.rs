use lichess_ink::{Board, Gesture, Screen};
use shakmaty::{CastlingMode, Position, san::SanPlus};
use std::process::Command;
fn main() {
    let out = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tools/parity/reference.mjs"
        ))
        .args(std::env::args().skip(1))
        .output()
        .expect("node via mise");
    assert!(
        out.status.success(),
        "Run mise run setup-parity first. {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data = String::from_utf8(out.stdout).unwrap();
    let mut current = "";
    let mut start = "";
    let mut prefix = Vec::new();
    let mut board = Board::default();
    let screen = Screen::new(800, 800);
    for line in data.lines() {
        let [seed, fen, check, end, san, next] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        if current != seed {
            current = seed;
            start = fen;
            prefix.clear();
            board = Board::from_fen(fen).unwrap();
        }
        let pos = board.position();
        let mut moves = pos
            .legal_moves()
            .iter()
            .map(|m| {
                format!(
                    "{}={}",
                    m.to_uci(CastlingMode::Standard),
                    SanPlus::from_move(pos.clone(), *m)
                )
            })
            .collect::<Vec<_>>();
        moves.sort();
        let actual = shakmaty::fen::Fen::from_position(pos, shakmaty::EnPassantMode::Legal);
        let result = format!(
            "{actual}\t{}\t{}\t{}",
            pos.is_check(),
            pos.is_game_over(),
            moves.join(",")
        );
        assert_eq!(
            result,
            format!("{fen}\t{check}\t{end}\t{san}"),
            "seed {seed}, start {start}, prefix {prefix:?}"
        );
        if !next.is_empty() {
            prefix.push(next);
            let uci = next.as_bytes();
            let point = |i: usize| {
                screen
                    .tile((uci[i] - b'a') as usize, (b'8' - uci[i + 1]) as usize)
                    .center()
            };
            let from = point(0);
            let at = point(2);
            let mut result = board.gesture(&screen, Gesture::Drop { from, at });
            if uci.len() == 5 {
                let index = b"qnrb".iter().position(|&role| role == uci[4]).unwrap();
                let row = if uci[3] == b'8' { index } else { 7 - index };
                let y = screen.tile(0, row).center().1;
                result = board.tap(&screen, at.0, y);
            }
            assert!(
                result.is_some(),
                "seed {seed}, start {start}, prefix {prefix:?}"
            );
        }
    }
    assert!(data.lines().count() > 100);
    println!("{} chessops positions matched", data.lines().count());
}
