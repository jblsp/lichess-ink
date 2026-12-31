// Lichess lila pnpm-lock at 02340c5ae95efcff9e995025961ededce2858599
import { Chess, castlingSide } from "chessops/chess";
import { makeFen, parseFen } from "chessops/fen";
import { makeUci, kingCastlesTo, squareRank } from "chessops/util";
import { makeSan } from "chessops/san";

const positions = [
  "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
  "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2",
  "4r1k1/8/8/3pP3/8/8/8/4K3 w - d6 0 2",
  "1r5k/P7/8/8/8/8/8/K7 w - - 0 1",
  "7k/6Q1/5K2/8/8/8/8/8 b - - 0 1",
  "7k/5Q2/5K2/8/8/8/8/8 b - - 0 1",
  "7k/8/8/8/8/8/8/K7 w - - 0 1",
  "4kr2/8/8/8/8/8/8/R3K2R w KQ - 0 1",
];
function moves(pos) {
  const legal = new Map();
  for (const [from, dests] of pos.allDests()) {
    for (const to of dests) {
      const promote =
        pos.board.pawn.has(from) && [0, 7].includes(squareRank(to));
      for (const promotion of promote
        ? ["queen", "knight", "rook", "bishop"]
        : [undefined]) {
        const move = { from, to, promotion };
        const side = castlingSide(pos, move);
        const uci = makeUci(
          side ? { from, to: kingCastlesTo(pos.turn, side) } : move,
        );
        legal.set(uci, move);
      }
    }
  }
  return legal;
}
const long = process.argv.includes("--long");
for (let seed = 1; seed <= positions.length + (long ? 64 : 4); seed++) {
  const start = positions[seed - 1];
  const pos = start
    ? Chess.fromSetup(parseFen(start).unwrap()).unwrap()
    : Chess.default();
  let state = seed;
  for (let ply = 0; ply <= (long ? 160 : 32); ply++) {
    const legal = moves(pos);
    const keys = [...legal.keys()].sort();
    const san = keys.map((k) => k + "=" + makeSan(pos, legal.get(k))).join(",");
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    const next = pos.isEnd() ? "" : keys[state % keys.length];
    // toSetup omits en passant targets without a legal capture.
    console.log(
      [
        seed,
        makeFen(pos.toSetup()),
        pos.isCheck(),
        pos.isEnd(),
        san,
        next,
      ].join("\t"),
    );
    if (!next) break;
    pos.play(legal.get(next));
  }
}
