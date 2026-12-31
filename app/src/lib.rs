pub mod account;
mod analysis;
mod application;
mod artwork;
mod otb;
mod preferences;
pub use application::{Application, InputToken, Interaction, Outcome, Press};
#[cfg(any(feature = "preview", feature = "kobo"))]
pub use otb::store::GameStore;
pub use otb::{GameView, OtbPreferences, OverTheBoard};
pub use preferences::Theme;
pub mod cloud;
pub use analysis::{Analysis, AnalysisSettings, AnalysisView};
#[cfg(all(feature = "network", unix))]
pub mod account_io;
#[cfg(any(feature = "preview", feature = "kobo"))]
pub mod device_status;
pub mod dialog;
pub mod keyboard;
#[cfg(all(unix, feature = "local-engine"))]
pub mod local;
mod output;
mod ui;
#[cfg(feature = "color")]
pub use output::ColorOutput;
pub use output::Panel;
pub use ui::button::ButtonPress;
mod status_line;
pub use status_line::StatusLine;
mod pieces;
mod surface;
pub use surface::{Region, Surface, merge};
pub mod navigation;
pub use navigation::{Navigation, NavigationAction, Page, UiScene};
mod refresh;
pub use refresh::{RefreshDamage, RefreshPolicy};
mod session;
use session::{ArrowBrush, BoardArrow, Motif};
pub use session::{Board, BoardView, Gesture, MoveEvent, Point, ResultKind, Score, Status};
#[cfg(test)]
use shakmaty::{Chess, Role};
use shakmaty::{Position, Square};
// Strong contrast even when the panel only has two levels.
pub const MARKER_GRAY: u8 = 51;

// Chessground uses 22% and 80% of the center-to-corner distance.
// Work in doubled pixel centers so odd and even tiles are symmetric.
fn marker_runs(
    side: usize,
    y: usize,
    capture: bool,
    mut paint: impl FnMut(std::ops::Range<usize>),
) {
    let percent = if capture { 80u64 } else { 22 };
    let radius2 = 2 * (side as u64).pow(2) * percent.pow(2) / 10000;
    let dy = (2 * y + 1).abs_diff(side) as u64;
    let dx = radius2.saturating_sub(dy * dy).isqrt() as usize;
    if dx >= side - 1 {
        if !capture {
            paint(0..side)
        }
        return;
    }
    let edge = (side - dx) / 2;
    if capture {
        paint(0..edge);
        paint(side - edge..side);
    } else if dy * dy <= radius2 {
        paint(edge..side - edge);
    }
}
pub const SELECTED_GRAY: u8 = 102;

fn square_gray(sq: Square) -> u8 {
    if sq.is_dark() { 170 } else { 255 }
}

// Chessground draws arrows in 64-units-per-square coordinates. The line has
// round caps and a triangular marker whose size scales with the stroke width.
const ARROW_LAYER_OPACITY: f32 = 0.6;
const ARROW_UNITS: f32 = 64.0;

/// Arrow geometry in board pixels, matching chessground's line plus marker.
#[derive(Clone, Copy, PartialEq)]
struct ArrowGeometry {
    from: (f32, f32),
    ring_radius: f32,
    line_end: (f32, f32),
    head: [(f32, f32); 3],
    width: f32,
    brush: ArrowBrush,
    opacity: f32,
}

impl ArrowGeometry {
    fn new(
        from: Region,
        to: Region,
        side: usize,
        arrow: &BoardArrow,
        shorten: bool,
        preview: bool,
    ) -> Self {
        let side = side as f32;
        let from = (from.x as f32 + side * 0.5, from.y as f32 + side * 0.5);
        let to = (to.x as f32 + side * 0.5, to.y as f32 + side * 0.5);
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let len = dx.hypot(dy);
        let opacity = arrow.brush.opacity() * if preview { 0.9 } else { 1.0 };
        if arrow.from == arrow.to {
            return Self {
                from,
                ring_radius: side * 30. / ARROW_UNITS,
                line_end: from,
                head: [from; 3],
                width: side * if preview { 3. } else { 4. } / ARROW_UNITS,
                brush: arrow.brush,
                opacity,
            };
        }
        let dir = (dx / len, dy / len);
        let normal = (-dir.1, dir.0);
        let width =
            f32::from(arrow.line_width) / ARROW_UNITS * side * if preview { 0.85 } else { 1. };
        let margin = if shorten { 20.0 } else { 10.0 } / ARROW_UNITS * side;
        let line_end = (to.0 - dir.0 * margin, to.1 - dir.1 * margin);
        let base_center = (
            line_end.0 - dir.0 * (2.05 * width),
            line_end.1 - dir.1 * (2.05 * width),
        );
        let tip = (
            line_end.0 + dir.0 * (0.95 * width),
            line_end.1 + dir.1 * (0.95 * width),
        );
        let half = 2.0 * width;
        Self {
            ring_radius: 0.,
            from,
            line_end,
            head: [
                (
                    base_center.0 + normal.0 * half,
                    base_center.1 + normal.1 * half,
                ),
                (
                    base_center.0 - normal.0 * half,
                    base_center.1 - normal.1 * half,
                ),
                tip,
            ],
            width,
            brush: arrow.brush,
            opacity,
        }
    }

    fn covers_region(&self, region: Region) -> bool {
        if self.ring_radius > 0. {
            return region.contains(self.from.0 as usize, self.from.1 as usize);
        }
        let pad = 1.5;
        let rect = (
            region.x as f32 - pad,
            region.y as f32 - pad,
            region.right as f32 + pad,
            region.bottom as f32 + pad,
        );
        if segment_hits_rect(self.from, self.line_end, self.width * 0.5, rect) {
            return true;
        }
        triangle_hits_rect(self.head, rect)
    }

    /// Alpha coverage of the round-capped line and marker at one pixel center.
    fn coverage(&self, x: f32, y: f32) -> f32 {
        if self.ring_radius > 0. {
            let dx = x - self.from.0;
            let dy = y - self.from.1;
            let distance = ((dx * dx + dy * dy).sqrt() - self.ring_radius).abs() - self.width * 0.5;
            return (0.5 - distance).clamp(0., 1.) * self.opacity * ARROW_LAYER_OPACITY;
        }
        let line = segment_distance(self.from, self.line_end, x, y) - self.width * 0.5;
        let triangle = signed_triangle_distance((x, y), self.head[0], self.head[1], self.head[2]);
        let distance = line.min(triangle);
        (0.5 - distance).clamp(0.0, 1.0) * self.opacity * ARROW_LAYER_OPACITY
    }
}

fn segment_distance(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let px = x - (a.0 + dx * t);
    let py = y - (a.1 + dy * t);
    (px * px + py * py).sqrt()
}

fn signed_triangle_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let sub = |u: (f32, f32), v: (f32, f32)| (u.0 - v.0, u.1 - v.1);
    let dot = |u: (f32, f32), v: (f32, f32)| u.0 * v.0 + u.1 * v.1;
    let e0 = sub(b, a);
    let e1 = sub(c, b);
    let e2 = sub(a, c);
    let v0 = sub(p, a);
    let v1 = sub(p, b);
    let v2 = sub(p, c);
    let project = |v: (f32, f32), edge: (f32, f32)| {
        let len2 = dot(edge, edge);
        let t = if len2 <= f32::EPSILON {
            0.0
        } else {
            (dot(v, edge) / len2).clamp(0.0, 1.0)
        };
        sub(v, (edge.0 * t, edge.1 * t))
    };
    let pq0 = project(v0, e0);
    let pq1 = project(v1, e1);
    let pq2 = project(v2, e2);
    let sign = (e0.0 * e2.1 - e0.1 * e2.0).signum();
    let d0 = (dot(pq0, pq0), sign * (v0.0 * e0.1 - v0.1 * e0.0));
    let d1 = (dot(pq1, pq1), sign * (v1.0 * e1.1 - v1.1 * e1.0));
    let d2 = (dot(pq2, pq2), sign * (v2.0 * e2.1 - v2.1 * e2.0));
    // IQ's vec2 min is component-wise: combining the minimum squared
    // distance with the minimum signed edge term. A lexicographic tuple
    // comparison flips the sign near the base corners and casts a wedge
    // below the arrowhead.
    let squared = d0.0.min(d1.0).min(d2.0);
    let signed = d0.1.min(d1.1).min(d2.1);
    -squared.sqrt() * signed.signum()
}

fn arrow_slot(arrow: &BoardArrow) -> usize {
    let dx = arrow.to.file().to_u32() as f32 - arrow.from.file().to_u32() as f32;
    let dy = arrow.to.rank().to_u32() as f32 - arrow.from.rank().to_u32() as f32;
    let slot = (dy.atan2(dx) * 8.0 / std::f32::consts::PI).round() as i32;
    slot.rem_euclid(16) as usize
}

/// Chessground shortens all arrows to a square when two incoming arrows meet
/// within 90 degrees, so their arrowheads do not cover each other.
fn arrow_is_shortened(slots: u16) -> bool {
    slots & (slots.rotate_left(1) | slots.rotate_left(2) | slots.rotate_left(3)) != 0
}

fn paint_arrow_line(
    geometry: &ArrowGeometry,
    left: usize,
    top: usize,
    row: usize,
    line: &mut [u8],
) {
    let y = top as f32 + row as f32 + 0.5;
    for (x, pixel) in line.iter_mut().enumerate() {
        let alpha = geometry.coverage(left as f32 + x as f32 + 0.5, y);
        if alpha <= 0.0 {
            continue;
        }
        let base = f32::from(*pixel);
        let shaded = base + (f32::from(geometry.brush.gray()) - base) * alpha;
        *pixel = shaded.round().clamp(0.0, 255.0) as u8;
    }
}

struct MotifSheet {
    diameter: usize,
    pixels: Vec<(u8, u8)>,
}

thread_local! {
    static MOTIF_SHEET: std::cell::RefCell<MotifSheet> = const {
        std::cell::RefCell::new(MotifSheet { diameter: 0, pixels: Vec::new() })
    };
}

fn motif_metrics(side: usize) -> (usize, usize, usize) {
    let diameter = ((side as f32 * 0.4).round() as usize).max(1);
    let step = ((side as f32 * 0.24).round() as usize).max(1);
    let inset = (side / 64).max(1);
    (diameter, step, inset)
}

/// True when a tile-local pixel falls inside one of the stacked motif badges,
/// which are painted above arrows and must stay intact during color overlay.
#[cfg(feature = "color")]
pub(crate) fn motif_covers_pixel(side: usize, mask: u8, x: usize, y: usize) -> bool {
    if mask == 0 {
        return false;
    }
    let (diameter, step, inset) = motif_metrics(side);
    if y < inset || y >= inset + diameter {
        return false;
    }
    let right_center = side.saturating_sub(inset + diameter / 2);
    let mut stack = 0usize;
    for motif in Motif::ALL {
        if mask & motif.bit() == 0 {
            continue;
        }
        let center = right_center.saturating_sub(stack * step);
        let left = center as isize - (diameter / 2) as isize;
        if (x as isize) >= left && (x as isize) < left + diameter as isize {
            return true;
        }
        stack += 1;
    }
    false
}

fn paint_motifs_row(side: usize, mask: u8, y: usize, line: &mut [u8]) {
    if mask == 0 {
        return;
    }
    let (diameter, step, inset) = motif_metrics(side);
    if y < inset || y >= inset + diameter {
        return;
    }
    MOTIF_SHEET.with_borrow_mut(|sheet| {
        if sheet.diameter != diameter {
            let scale = diameter as f32 / 100.;
            let image = artwork::MOTIFS.raster(
                diameter * Motif::ALL.len(),
                diameter,
                tiny_skia::Transform::from_scale(scale, scale),
            );
            sheet.diameter = diameter;
            let stride = diameter * Motif::ALL.len();
            let map = |p: &tiny_skia::PremultipliedColorU8| {
                let gray = (u32::from(p.red()) * 54
                    + u32::from(p.green()) * 183
                    + u32::from(p.blue()) * 19
                    + 128)
                    / 256;
                (gray as u8, 255 - p.alpha())
            };
            let source = image.pixels();
            let mut cells = vec![(0u8, 255u8); diameter * diameter * Motif::ALL.len()];
            for motif in 0..Motif::ALL.len() {
                for y in 0..diameter {
                    for x in 0..diameter {
                        cells[motif * diameter * diameter + y * diameter + x] =
                            map(&source[y * stride + motif * diameter + x]);
                    }
                }
            }
            sheet.pixels = cells;
        }
        let right_center = side.saturating_sub(inset + diameter / 2);
        let gy = y - inset;
        let mut stack = 0usize;
        for motif in Motif::ALL {
            if mask & motif.bit() == 0 {
                continue;
            }
            let center = right_center.saturating_sub(stack * step);
            let left = center as isize - (diameter / 2) as isize;
            stack += 1;
            let cell = motif.index() * diameter * diameter;
            for gx in 0..diameter {
                let px = left + gx as isize;
                if px < 0 || px >= side as isize {
                    continue;
                }
                let (value, transparent) = sheet.pixels[cell + gy * diameter + gx];
                line[px as usize] = pieces::Pieces::blend(value, transparent, line[px as usize]);
            }
        }
    });
}

fn segment_hits_rect(
    a: (f32, f32),
    b: (f32, f32),
    radius: f32,
    rect: (f32, f32, f32, f32),
) -> bool {
    let (min_x, max_x) = (rect.0 - radius, rect.2 + radius);
    let (min_y, max_y) = (rect.1 - radius, rect.3 + radius);
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    for (a, b, min, max) in [(a.0, b.0, min_x, max_x), (a.1, b.1, min_y, max_y)] {
        let delta = b - a;
        if delta.abs() <= f32::EPSILON {
            if a < min || a > max {
                return false;
            }
        } else {
            let mut near = (min - a) / delta;
            let mut far = (max - a) / delta;
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }
            t0 = t0.max(near);
            t1 = t1.min(far);
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

fn triangle_hits_rect(t: [(f32, f32); 3], rect: (f32, f32, f32, f32)) -> bool {
    let corners = [
        (rect.0, rect.1),
        (rect.2, rect.1),
        (rect.2, rect.3),
        (rect.0, rect.3),
    ];
    let mut axes = [(1.0, 0.0), (0.0, 1.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
    for (index, &(x1, y1)) in t.iter().enumerate() {
        let (x2, y2) = t[(index + 1) % 3];
        axes[2 + index] = (-(y2 - y1), x2 - x1);
    }
    for (ax, ay) in axes {
        let project = |points: &[(f32, f32)]| {
            let mut min = f32::INFINITY;
            let mut max = f32::NEG_INFINITY;
            for &(x, y) in points {
                let value = x * ax + y * ay;
                min = min.min(value);
                max = max.max(value);
            }
            (min, max)
        };
        let (tmin, tmax) = project(&t);
        let (rmin, rmax) = project(&corners);
        if tmax < rmin || rmax < tmin {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Screen {
    pub width: usize,
    pub height: usize,
    status: StatusLine,
    board_area: Option<Region>,
}

impl Screen {
    // Map both pixels and input through the same centered 8x8 grid.
    fn locate(&self, x: usize, y: usize) -> Option<Square> {
        let s = self.side();
        let origin = self.tile(0, 0);
        let x = x.checked_sub(origin.x)?;
        let y = y.checked_sub(origin.y)?;
        if x >= 8 * s || y >= 8 * s {
            return None;
        }
        Some(Square::new(((7 - y / s) * 8 + x / s) as u32))
    }
}

impl Board {
    pub fn render(&self, s: &Screen) -> Vec<u8> {
        self.view().render(s)
    }
    pub fn update_layer(
        &self,
        s: &Screen,
        cache: &mut BoardLayer,
        pixels: &mut [u8],
        changed: impl FnMut(usize, usize, bool),
    ) {
        self.view().update_layer(s, cache, pixels, changed);
    }
}
impl BoardView {
    pub fn render(&self, screen: &Screen) -> Vec<u8> {
        let mut pixels = vec![255; screen.width * screen.height];
        self.update_layer(
            screen,
            &mut BoardLayer::default(),
            &mut pixels,
            |_, _, _| {},
        );
        let side = screen.side();
        if side > 0
            && let Some((piece, (cx, cy))) = self.dragging()
        {
            let clip = screen.board_bounds();
            pieces::Pieces::with_orientation(side, self.orientation, |set| {
                for y in 0..side {
                    let Some(py) = (cy + y)
                        .checked_sub(side / 2)
                        .filter(|&v| (clip.y..clip.bottom).contains(&v))
                    else {
                        continue;
                    };
                    for x in 0..side {
                        let Some(px) = (cx + x)
                            .checked_sub(side / 2)
                            .filter(|&v| (clip.x..clip.right).contains(&v))
                        else {
                            continue;
                        };
                        let pixel = &mut pixels[py * screen.width + px];
                        *pixel = set.pixel(piece, x, y, *pixel);
                    }
                }
            });
        }
        pixels
    }

    /// Patch a retained grayscale board without the moving sprite. The callback
    /// receives the top left and selection flag of each repainted square.
    pub fn update_layer(
        &self,
        screen: &Screen,
        cache: &mut BoardLayer,
        pixels: &mut [u8],
        changed: impl FnMut(usize, usize, bool),
    ) {
        self.update_with_drawing(
            screen,
            cache,
            pixels,
            &analysis::Drawing::default(),
            changed,
        );
    }

    fn update_with_drawing(
        &self,
        screen: &Screen,
        cache: &mut BoardLayer,
        pixels: &mut [u8],
        drawing: &analysis::Drawing,
        mut changed: impl FnMut(usize, usize, bool),
    ) {
        assert_eq!(pixels.len(), screen.width * screen.height);
        let previous = cache
            .screen
            .same_layout(*screen)
            .then_some(cache.screen.status);
        if previous.is_none() {
            cache.tiles.fill(None);
            pixels[screen.content_bounds().y * screen.width..].fill(255);
        }
        screen.paint_status(previous, pixels);
        cache.screen = *screen;
        cache.orientation = self.orientation;
        cache.blindfold = self.blindfold;
        let dests = self.destinations();
        let side = screen.side();
        if side == 0 {
            return;
        }
        let pos = self.position();
        let king = if pos.is_check() {
            pos.board().king_of(pos.turn())
        } else {
            None
        };
        #[cfg(feature = "color")]
        if king.is_none() {
            cache.check = None;
        }
        let border = (side / 24).max(1);
        let marks = drawing.marks.as_deref().map_or(&[][..], Vec::as_slice);
        let arrows = marks.iter().chain(self.arrows.iter().flatten());
        let mut incoming = [0u16; 64];
        for arrow in arrows.clone().chain(&drawing.preview) {
            if arrow.from != arrow.to {
                incoming[arrow.to.to_usize()] |= 1 << arrow_slot(arrow);
            }
        }
        cache.arrow_geoms.clear();
        let current = drawing.preview.filter(|p| !marks.contains(p));
        for (arrow, preview) in arrows
            .map(|a| (a, false))
            .chain(current.iter().map(|a| (a, true)))
        {
            let from = screen.square(self.orient(arrow.from));
            let to = screen.square(self.orient(arrow.to));
            let shorten = arrow_is_shortened(incoming[arrow.to.to_usize()]);
            let mut geometry = ArrowGeometry::new(from, to, side, arrow, shorten, preview);
            if !preview && Some(*arrow) == drawing.preview {
                geometry.opacity *= 0.6;
            }
            cache.arrow_geoms.push(geometry);
        }
        let motif_masks = self.glyph_masks;
        pieces::Pieces::with_orientation(side, self.orientation, |set| {
            for row in 0..8 {
                for col in 0..8 {
                    let area = screen.tile(col, row);
                    let Region {
                        x: left, y: top, ..
                    } = area;
                    let sq = self.orient(screen.locate(left, top).unwrap());
                    let choice = self.promotion_at(sq);
                    let selected = self.selected() == Some(sq);
                    let checked = king == Some(sq);
                    let last_move =
                        (!selected && self.last_move.contains(sq)).then_some(square_gray(sq));
                    let bg = if selected {
                        SELECTED_GRAY
                    } else if let Some(base) = last_move {
                        // A whole-square fill distinct from both board shades.
                        base - base / 5
                    } else {
                        square_gray(sq)
                    };
                    let piece = self
                        .position()
                        .board()
                        .piece_at(sq)
                        .filter(|_| !(self.blindfold || selected && self.dragging().is_some()));
                    let promotion = choice.map(|role| shakmaty::Piece {
                        role,
                        color: self.position().turn(),
                    });
                    let marked = self.hint_square == Some(sq);
                    let legal = dests.contains(sq);
                    let dimmed = self.promoting();
                    // Compare actual geometry, including flipped marks and shortened tips.
                    cache.scratch.clear();
                    cache.scratch.extend(
                        cache
                            .arrow_geoms
                            .iter()
                            .filter(|g| g.covers_region(area))
                            .copied(),
                    );
                    let motifs = motif_masks[sq.to_usize()];
                    let tile = Tile {
                        orientation: if piece.is_some() || promotion.is_some() {
                            self.orientation
                        } else {
                            pieces::Orientation::Upright
                        },
                        last_move,
                        checked,
                        piece,
                        bg,
                        marked,
                        legal,
                        dimmed,
                        promotion,
                        arrows: std::mem::take(&mut cache.scratch),
                        motifs,
                    };
                    let previous = &mut cache.tiles[row * 8 + col];
                    if previous.as_ref() == Some(&tile) {
                        cache.scratch = tile.arrows;
                        continue;
                    }
                    if let Some(old) = previous.replace(tile) {
                        cache.scratch = old.arrows;
                    }
                    let arrows = &previous.as_ref().unwrap().arrows;
                    #[cfg(feature = "color")]
                    if checked {
                        // Share the worker's existing alpha mask with the color presenter.
                        cache.check = Some(CheckLayer {
                            region: screen.tile(col, row),
                            sprite: piece.map(|p| set.shared_sprite(p)),
                            bg,
                            last_move,
                            dimmed,
                        });
                    }
                    let overlay = promotion.map(|p| set.promotion(p));
                    let sprite = piece.map(|p| set.sprite(p));
                    for y in 0..side {
                        let start = (top + y) * screen.width + left;
                        let line = &mut pixels[start..start + side];
                        if checked {
                            for (x, pixel) in line.iter_mut().enumerate() {
                                *pixel = check_gray(check_radius(side, x, y), bg);
                            }
                        } else {
                            line.fill(bg);
                        }
                        if legal {
                            marker_runs(side, y, piece.is_some(), |run| {
                                line[run].fill(MARKER_GRAY)
                            });
                        }
                        if let Some(sprite) = sprite {
                            let row = &sprite[y * side..(y + 1) * side];
                            for (p, &(gray, inverse)) in line.iter_mut().zip(row) {
                                *p = pieces::Pieces::blend(gray, inverse, *p);
                            }
                        }
                        if marked {
                            if y.min(side - 1 - y) < border {
                                line.fill(0)
                            } else {
                                line[..border].fill(0);
                                line[side - border..].fill(0);
                            }
                        }
                        if dimmed {
                            for p in line.iter_mut() {
                                *p /= 2;
                            }
                        }
                        if let Some(disc) = overlay {
                            for (p, &(gray, inverse)) in
                                line.iter_mut().zip(&disc[y * side..(y + 1) * side])
                            {
                                *p = pieces::Pieces::blend(gray, inverse, *p);
                            }
                        }
                        for geometry in arrows {
                            paint_arrow_line(geometry, left, top, y, line);
                        }
                        paint_motifs_row(side, motifs, y, line);
                    }
                    changed(left, top, selected);
                }
            }
        });
    }
}

// Chessground measures radial stops from the center to the farthest corner.
fn check_radius(side: usize, x: usize, y: usize) -> f32 {
    let dx = (2 * x + 1).abs_diff(side) as f32;
    let dy = (2 * y + 1).abs_diff(side) as f32;
    ((dx * dx + dy * dy) * 0.5).sqrt() / side as f32
}

// A hollow halo keeps a black king distinct even at two gray levels.
fn check_gray(radius: f32, bg: u8) -> u8 {
    let strength = (1. - (radius - 0.62).abs() / 0.23).max(0.);
    (bg as f32 - (bg - 34) as f32 * strength).round() as u8
}

#[derive(Clone, PartialEq)]
struct Tile {
    orientation: pieces::Orientation,
    last_move: Option<u8>,
    checked: bool,
    piece: Option<shakmaty::Piece>,
    bg: u8,
    marked: bool,
    legal: bool,
    dimmed: bool,
    promotion: Option<shakmaty::Piece>,
    arrows: Vec<ArrowGeometry>,
    motifs: u8,
}
#[cfg(feature = "color")]
struct CheckLayer {
    region: Region,
    sprite: Option<pieces::Raster>,
    bg: u8,
    last_move: Option<u8>,
    dimmed: bool,
}

pub struct BoardLayer {
    orientation: pieces::Orientation,
    blindfold: bool,
    #[cfg(feature = "color")]
    check: Option<CheckLayer>,
    arrow_geoms: Vec<ArrowGeometry>,
    scratch: Vec<ArrowGeometry>,
    screen: Screen,
    tiles: [Option<Tile>; 64],
}
impl Default for BoardLayer {
    fn default() -> Self {
        Self {
            orientation: pieces::Orientation::Upright,
            blindfold: false,
            screen: Screen::default(),
            tiles: [const { None }; 64],
            #[cfg(feature = "color")]
            check: None,
            arrow_geoms: Vec::new(),
            scratch: Vec::new(),
        }
    }
}

/// Premultiplied gray and alpha from the same raster used by the board.
pub fn sprite_pixels(piece: shakmaty::Piece, side: usize) -> Vec<(u8, u8)> {
    let mut output = Vec::with_capacity(side * side);
    if side > 0 {
        pieces::Pieces::with_size(side, |set| {
            output.extend(
                set.sprite(piece)
                    .iter()
                    .map(|&(gray, inverse)| (gray, 255 - inverse)),
            );
            // Native keeps one upright texture and rotates its UVs during drag.
            if set.upside_down(piece) {
                output.reverse();
            }
        });
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moves() {
        for (width, height) in [(1264, 1680), (600, 800), (1024, 758)] {
            let screen = Screen::new(width, height);
            let mut board = Board::default();
            let tap = |b: &mut Board, row| {
                let r = screen.tile(4, row);
                b.tap(&screen, r.x + r.width() / 2, r.y + r.height() / 2)
            };
            tap(&mut board, 6usize);
            tap(&mut board, 3);
            assert_eq!(board.position(), &Chess::default());
            tap(&mut board, 6);
            tap(&mut board, 4);
            assert_eq!(
                board.position().board().role_at(Square::E4),
                Some(Role::Pawn)
            );
            assert_eq!(board.render(&screen).len(), width * height);
        }
    }
}

#[test]
fn promotion_picker() {
    for black in [false, true] {
        for flipped in [false, true] {
            let screen = if flipped {
                Screen::new(400, 320)
            } else {
                Screen::new(320, 400)
            };
            let tap = |b: &mut Board, row: usize| {
                if flipped != black {
                    let r = screen.tile(7, 7 - row);
                    b.tap(&screen, r.right - 1, r.bottom - 1)
                } else {
                    let r = screen.tile(0, row);
                    b.tap(&screen, r.x, r.y)
                }
            };
            for (row, role) in [Role::Queen, Role::Knight, Role::Rook, Role::Bishop]
                .into_iter()
                .enumerate()
            {
                let mut b = Board::from_fen(if black {
                    "7k/8/8/8/8/8/7p/K7 b - - 0 1"
                } else {
                    "7k/P7/8/8/8/8/8/K7 w - - 0 1"
                })
                .unwrap();
                b.flipped = flipped;
                let before = b.render(&screen);
                tap(&mut b, 1);
                tap(&mut b, 0);
                assert_eq!(b.progress(), (0, 0));
                let picker = b.render(&screen);
                let file = if flipped != black { 7 } else { 0 };
                for i in 0..4 {
                    let r = screen.tile(file, if flipped != black { 7 - i } else { i });
                    let corner = r.y * screen.width + r.x;
                    assert_eq!(picker[corner], before[corner] / 2);
                    assert!(picker[corner + screen.width * 2 + r.width() / 2] > 160);
                }
                let middle = screen.tile(4, 4);
                let i = middle.y * screen.width + middle.x;
                assert_eq!(picker[i], before[i] / 2);
                b.tap(&screen, middle.x, middle.y);
                assert_eq!(b.render(&screen), before);
                tap(&mut b, 1);
                tap(&mut b, 0);
                tap(&mut b, row).unwrap();
                assert_eq!(
                    b.position()
                        .board()
                        .role_at(if black { Square::H1 } else { Square::A8 }),
                    Some(role)
                );
            }
        }
    }
}

#[test]
fn drag_and_selection() {
    let screen = Screen::new(320, 400);
    let mut b = Board::default();
    let y = screen.tile(0, 6).y;
    for x in [0, 40] {
        let before = b.render(&screen);
        b.tap(&screen, x, y);
        let selected = b.render(&screen);
        assert_eq!(selected[y * 320 + x], 102);
        assert_ne!(before[y * 320 + x], 102);
        assert_eq!(
            selected[(y + 20) * 320 + x + 20],
            before[(y + 20) * 320 + x + 20]
        );
        b.tap(&screen, x, y);
    }
    let start = b.render(&screen);
    let from = (0, y);
    b.gesture(
        &screen,
        Gesture::Drag {
            from,
            at: (319, 399),
        },
    );
    assert_ne!(b.render(&screen), start);
    b.gesture(
        &screen,
        Gesture::Drop {
            from,
            at: (319, 399),
        },
    );
    assert_eq!(b.render(&screen), start);
    b.gesture(
        &screen,
        Gesture::Drop {
            from,
            at: (0, screen.tile(0, 3).y),
        },
    );
    assert_eq!(b.render(&screen), start);
    b.gesture(
        &screen,
        Gesture::Drop {
            from,
            at: (0, screen.tile(0, 4).y),
        },
    )
    .unwrap();
    assert_eq!(b.position().board().role_at(Square::A4), Some(Role::Pawn));
    b.flipped = true;
    b.gesture(
        &screen,
        Gesture::Drop {
            from,
            at: (0, screen.tile(0, 4).y),
        },
    )
    .unwrap();
    assert_eq!(b.position().board().role_at(Square::H5), Some(Role::Pawn));
}

#[test]
fn threat_arrows_redraw_only_covered_tiles_and_match_full_render() {
    let screen = Screen::new(480, 320);
    let board = Board::default();
    let mut view = board.view();
    let mut pixels = vec![255; screen.width * screen.height];
    let mut layer = BoardLayer::default();
    let mut repaint =
        |view: &BoardView, pixels: &mut Vec<u8>, changed: &mut Vec<(usize, usize)>| {
            view.update_layer(&screen, &mut layer, pixels, |x, y, _| changed.push((x, y)));
        };
    let mut changed = Vec::new();
    repaint(&view, &mut pixels, &mut changed);
    assert_eq!(changed.len(), 64);
    assert_eq!(pixels, view.render(&screen));

    view.arrows[0] = Some(BoardArrow::new(Square::E2, Square::E4, ArrowBrush::Red));
    changed.clear();
    repaint(&view, &mut pixels, &mut changed);
    assert!(!changed.is_empty());
    assert!(changed.len() < 64);
    assert_eq!(pixels, view.render(&screen));

    changed.clear();
    repaint(&view, &mut pixels, &mut changed);
    assert!(
        changed.is_empty(),
        "unchanged arrows do not redraw the board"
    );

    view.arrows[0] = Some(BoardArrow::new(Square::A2, Square::H8, ArrowBrush::Red));
    changed.clear();
    repaint(&view, &mut pixels, &mut changed);
    assert!(!changed.is_empty() && changed.len() < 64);
    assert_eq!(pixels, view.render(&screen));

    view.arrows = [None; session::ARROW_SLOTS];
    changed.clear();
    repaint(&view, &mut pixels, &mut changed);
    assert!(!changed.is_empty() && changed.len() < 64);
    assert_eq!(pixels, board.render(&screen));

    let mut flipped = Board::default();
    flipped.flipped = true;
    let mut view = flipped.view();
    view.arrows[0] = Some(BoardArrow::new(Square::A2, Square::G8, ArrowBrush::Red));
    let mut retained = vec![255; screen.width * screen.height];
    let mut layer = BoardLayer::default();
    view.update_layer(&screen, &mut layer, &mut retained, |_, _, _| {});
    assert_eq!(retained, view.render(&screen));
}

#[test]
fn converging_arrows_damage_the_shortened_tip_on_both_orientations() {
    let s = Screen::new(1072, 1448);
    for flipped in [false, true] {
        let mut board = Board::default();
        board.flipped = flipped;
        let mut view = board.view();
        let tip = s.square(view.orient(Square::E7));
        view.arrows[0] = Some(BoardArrow::new(Square::D7, Square::E8, ArrowBrush::Red));
        let mut retained = Surface::default();
        let mut shown = Surface::default();
        for surface in [&mut retained, &mut shown] {
            surface.draw(&view, s, true, |_| {});
        }
        let second = BoardArrow::new(Square::A8, Square::E8, ArrowBrush::Red);
        for arrow in [Some(second), None] {
            view.arrows[1] = arrow;
            let mut damage = Vec::new();
            retained.draw(&view, s, true, |r| damage.push(r));
            assert!(damage.contains(&tip));
            assert!(damage.len() < 64);
            let mut fresh = Surface::default();
            fresh.draw(&view, s, true, |_| {});
            assert!(retained.pixels() == fresh.pixels());
            retained.damage_since(&shown, &mut damage);
            let mut patched = shown.pixels().to_vec();
            for r in damage {
                for row in r.rows(s.width) {
                    patched[row.clone()].copy_from_slice(&retained.pixels()[row]);
                }
            }
            assert!(patched == fresh.pixels());
            #[cfg(feature = "color")]
            {
                let colors = |surface: &Surface| {
                    let mut samples = Vec::new();
                    surface.arrow_color_pixels(tip, |x, y, rgb, alpha| {
                        samples.push((x, y, rgb, alpha))
                    });
                    samples
                };
                assert!(colors(&shown) != colors(&fresh));
                assert!(colors(&retained) == colors(&fresh));
            }
            shown = fresh;
            retained.draw(&view, s, true, |_| panic!("unchanged arrows repainted"));
        }
    }
}

#[test]
fn motif_glyphs_redraw_only_marked_tiles_and_match_full_render() {
    let screen = Screen::new(480, 320);
    let board = Board::default();
    let mut view = board.view();
    let mut pixels = vec![255; screen.width * screen.height];
    let mut layer = BoardLayer::default();
    let mut changed = Vec::new();
    let square = screen.square(Square::E2);
    for (mask, expected) in [
        (0, 64),
        (Motif::Pin.bit(), 1),
        (Motif::Pin.bit(), 0),
        (0, 1),
    ] {
        changed.clear();
        view.glyph_masks[Square::E2.to_usize()] = mask;
        view.update_layer(&screen, &mut layer, &mut pixels, |x, y, _| {
            changed.push((x, y))
        });
        assert_eq!(changed.len(), expected);
        if expected == 1 {
            assert_eq!(changed, [(square.x, square.y)]);
        }
        assert_eq!(pixels, view.render(&screen));
    }
    let mut flipped = Board::default();
    flipped.flipped = true;
    let mut view = flipped.view();
    view.glyph_masks[Square::E2.to_usize()] = Motif::Undefended.bit();
    let mut retained = vec![255; screen.width * screen.height];
    let mut layer = BoardLayer::default();
    view.update_layer(&screen, &mut layer, &mut retained, |_, _, _| {});
    assert_eq!(retained, view.render(&screen));
}

#[test]
fn retained_board_matches_full_render_after_drag() {
    let screen = Screen::new(480, 320);
    let mut pixels = vec![0; 480 * 320];
    let mut layer = BoardLayer::default();
    let mut verify = |board: &Board| {
        let mut changed = 0;
        board.update_layer(&screen, &mut layer, &mut pixels, |_, _, _| changed += 1);
        if board.drag_sprite().is_none() {
            assert_eq!(pixels, board.render(&screen))
        }
        changed
    };
    let mut board = Board::default();
    assert_eq!(verify(&board), 64);
    let point = |col, row| {
        let tile = screen.tile(col, row);
        (tile.x, tile.y)
    };
    let from = point(0, 6);
    board.gesture(
        &screen,
        Gesture::Drag {
            from,
            at: (80, 200),
        },
    );
    assert_eq!(verify(&board), 3);
    board.gesture(
        &screen,
        Gesture::Drag {
            from,
            at: (90, 190),
        },
    );
    assert_eq!(verify(&board), 0);
    board.gesture(&screen, Gesture::Cancel);
    assert_eq!(verify(&board), 3);
    board.gesture(
        &screen,
        Gesture::Drop {
            from,
            at: point(0, 4),
        },
    );
    assert_eq!(verify(&board), 2);
    board.flipped = true;
    verify(&board);
    let mut board = Board::from_fen("1r5k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
    verify(&board);
    board.gesture(
        &screen,
        Gesture::Drag {
            from: point(0, 1),
            at: point(1, 0),
        },
    );
    verify(&board);
    board.gesture(
        &screen,
        Gesture::Drop {
            from: point(0, 1),
            at: point(1, 0),
        },
    );
    verify(&board);
    let (x, y) = point(1, 0);
    board.tap(&screen, x, y);
    verify(&board);
    assert_eq!(
        board.position().board().role_at(Square::B8),
        Some(Role::Queen)
    );
}

#[test]
fn symmetric_move_markers_follow_circular_boundaries() {
    for side in [39usize, 40, 158] {
        for capture in [true, false] {
            let percent = if capture { 80 } else { 22 };
            for y in 0..side {
                let mut row = vec![false; side];
                marker_runs(side, y, capture, |run| row[run].fill(true));
                for (x, &painted) in row.iter().enumerate() {
                    let d2 = (2 * x + 1).abs_diff(side).pow(2) + (2 * y + 1).abs_diff(side).pow(2);
                    let inside = d2 * 10000 <= 2 * side * side * percent * percent;
                    assert_eq!(painted, inside != capture);
                }
            }
        }
    }
}
