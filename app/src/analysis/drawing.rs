//! Chessground right-button drawing with a latched touch control.
use super::*;
use crate::Point;
use shakmaty::Square;

#[derive(Clone, Default)]
pub(crate) struct Drawing {
    // Unique ordered endpoints bound the list to 64 × 64, including circles.
    pub marks: Option<Arc<Vec<BoardArrow>>>,
    pub preview: Option<BoardArrow>,
    unsnapped: bool,
}

impl Analysis {
    pub fn annotating(&self) -> bool {
        self.history.annotating
    }

    pub fn preview_annotation(&mut self, screen: &Screen, from: Point, at: Point) -> bool {
        if !self.annotating() || self.modal_open() {
            return false;
        }
        let old = self.drawing.preview;
        self.drawing.gesture(
            &self.board,
            &screen.for_analysis(),
            Gesture::Drag { from, at },
        );
        self.drawing.preview != old
    }
}

impl Drawing {
    pub fn cancel(&mut self) {
        self.preview = None;
        self.unsnapped = false;
    }

    pub fn gesture(&mut self, board: &Board, screen: &Screen, gesture: Gesture) {
        let (from, at) = match gesture {
            Gesture::Tap(p) => (p, p),
            Gesture::Drag { from, at } | Gesture::Drop { from, at } => (from, at),
            Gesture::Cancel => return self.cancel(),
        };
        let shape = board.locate(screen, from).and_then(|orig| {
            let mut dest = board.locate(screen, at)?;
            if !self.unsnapped && !matches!(gesture, Gesture::Tap(_)) {
                dest = snapped(screen, board.flipped, orig, at);
            }
            Some(BoardArrow::new(orig, dest, ArrowBrush::Green))
        });
        if matches!(gesture, Gesture::Drag { .. }) {
            self.preview = shape;
            // Leaving the board frees the rest of this stroke from snapping.
            self.unsnapped |= shape.is_none();
            return;
        }
        self.cancel();
        if let Some(shape) = shape {
            let marks = Arc::make_mut(self.marks.get_or_insert_with(Arc::default));
            if let Some(i) = marks.iter().position(|m| *m == shape) {
                marks.remove(i);
            } else {
                marks.push(shape);
            }
        }
    }
}

// Chessground snaps to the closest queen or knight target regardless of occupancy.
fn snapped(screen: &Screen, flipped: bool, orig: Square, at: Point) -> Square {
    Square::ALL
        .into_iter()
        // Chessground breaks ties in favor of the last square in file-major order.
        .rev()
        .map(Square::flip_diagonal)
        .filter(|sq| {
            let dx = sq.file().to_u32().abs_diff(orig.file().to_u32());
            let dy = sq.rank().to_u32().abs_diff(orig.rank().to_u32());
            dx == 0 || dy == 0 || dx == dy || dx * dy == 2
        })
        .min_by_key(|&sq| {
            let r = screen.square(if flipped { sq.rotate_180() } else { sq });
            let dx = (r.x + r.right).abs_diff(2 * at.0);
            let dy = (r.y + r.bottom).abs_diff(2 * at.1);
            dx * dx + dy * dy
        })
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "development")]
    use crate::{Navigation, Page, Surface};
    use Square::*;

    #[test]
    fn marks_toggle_snap_cancel_and_follow_the_position() {
        let s = Screen::new(1264, 1680);
        let b = s.for_analysis();
        let at = |sq| b.square(sq).center();
        let mut a = Analysis::default();
        let toggle = Gesture::Tap(Layout::new(s).button(1).center());
        a.gesture(
            &s,
            Gesture::Drop {
                from: at(E2),
                at: at(E4),
            },
        );
        let fen = a.board.fen();
        a.gesture(&s, toggle);
        let from = at(E7);
        let edge = (at(E5).0, b.square(E5).bottom);
        assert_eq!(snapped(&b, false, E7, edge), E5);
        assert_eq!(snapped(&b, true, D2, edge), D5);
        let draw = Gesture::Drop { from, at: at(E5) };
        assert!(a.preview_annotation(&s, from, at(E5)));
        assert!(!a.preview_annotation(&s, from, at(E5)));
        a.gesture(&s, Gesture::Cancel);
        assert!(a.drawing.preview.is_none() && a.drawing.marks.is_none());
        a.gesture(&s, draw);
        let saved = a.view();
        a.gesture(&s, draw);
        assert!(a.drawing.marks.as_ref().unwrap().is_empty());
        assert_eq!(
            saved.drawing.marks.unwrap().as_slice(),
            [BoardArrow::new(E7, E5, ArrowBrush::Green)]
        );
        a.gesture(&s, Gesture::Drop { from, at: (0, 0) });
        assert!(a.drawing.marks.as_ref().unwrap().is_empty());
        let off_axis = at(F3);
        a.preview_annotation(&s, from, off_axis);
        assert_eq!(a.drawing.preview.unwrap().to, E3);
        a.preview_annotation(&s, from, (0, 0));
        a.gesture(&s, Gesture::Drop { from, at: off_axis });
        assert_eq!(a.drawing.marks.as_ref().unwrap()[0].to, F3);
        a.gesture(&s, Gesture::Tap(Layout::new(s).button(0).center()));
        a.gesture(&s, Gesture::Tap(at(A1)));
        assert_eq!(
            a.drawing.marks.as_ref().unwrap()[1],
            BoardArrow::new(H8, H8, ArrowBrush::Green)
        );
        assert_eq!(a.board.fen(), fen);
        assert!(a.step(-1));
        assert!(a.drawing.marks.is_none() && a.annotating());
        a.gesture(&s, Gesture::Tap(at(A1)));
        a.gesture(&s, toggle);
        assert!(a.drawing.marks.is_some());
        a.gesture(&s, Gesture::Tap(at(E2.rotate_180())));
        assert!(a.drawing.marks.is_none());
        assert_eq!(a.board.view().selected(), Some(E2));
    }

    #[cfg(feature = "development")]
    #[test]
    fn circles_have_local_damage_and_coexist_with_engine_arrows() {
        let s = Screen::new(758, 1024);
        let b = s.for_analysis();
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let mut surface = Surface::default();
        a.gesture(&s, Gesture::Tap(Layout::new(s).button(1).center()));
        surface.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let corner = b.square(A8);
        let tap = Gesture::Tap((corner.x, corner.y));
        let original = surface.pixels().to_vec();
        for visible in [true, false] {
            a.gesture(&s, tap);
            let mut damage = Vec::new();
            surface.analysis(nav.clone(), &a.view(), s, true, |r| damage.push(r));
            assert_eq!(damage, [corner]);
            assert_eq!(surface.pixels() != original, visible);
            #[cfg(feature = "color")]
            {
                let mut green = false;
                surface.arrow_color_pixels(corner, |_, _, rgb, _| green |= rgb == [21, 120, 27]);
                assert_eq!(green, visible);
            }
        }
        for sq in Square::ALL.into_iter().take(12) {
            a.gesture(&s, Gesture::Tap(b.square(sq).center()));
        }
        let mut view = a.view();
        view.board.arrows[0] = Some(BoardArrow::new(E7, E5, ArrowBrush::PaleBlue));
        surface.analysis(nav.clone(), &view, s, true, |_| {});
        let mut fresh = Surface::default();
        fresh.analysis(nav.clone(), &view, s, false, |_| {});
        assert!(fresh.pixels() == surface.pixels());
        surface.analysis(nav, &view, s, true, |_| panic!("unchanged marks repainted"));
        assert_eq!(view.drawing.marks.unwrap().len(), 12);
    }
}
