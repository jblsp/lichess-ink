use super::*;
use crate::{
    pieces::Sprite,
    ui::{self, unit},
};
use std::cell::RefCell;

impl Screen {
    pub fn for_game(mut self) -> Self {
        let area = playing_area(self);
        let side = area
            .width()
            .min(area.height().saturating_sub(unit(self, 216)))
            / 8
            * 8;
        let (cx, cy) = area.center();
        self.board_area = Some(Region {
            x: cx - side / 2,
            right: cx + side / 2,
            y: cy - side / 2,
            bottom: cy + side / 2,
        });
        self
    }
}
fn playing_area(s: Screen) -> Region {
    Region {
        bottom: analysis::Layout::new(s).footer.y,
        ..s.content_bounds()
    }
}
const SETTINGS_TITLE: &str = "OTB Settings";
pub(super) type PreferencesLayout = ui::form::OptionsLayout<2>;

pub(super) fn short_menu(s: Screen) -> ui::ActionMenu<4> {
    ui::ActionMenu::new(s, playing_area(s))
}
pub(super) fn menu(s: Screen) -> ui::ActionMenu<5> {
    ui::ActionMenu::new(s, playing_area(s))
}

impl Finish {
    pub(super) fn dialog(self) -> dialog::Dialog<'static> {
        use dialog::{Action, ActionStyle::Quiet};
        const NEW: Action<'static> = Action::new("New Game", Quiet);
        const ANALYSIS: Action<'static> = Action::new("Analysis Board", Quiet);
        const EXIT: Action<'static> = Action::new("Exit Game", Quiet);
        const CONTINUE: &[Action<'static>] =
            &[NEW, ANALYSIS, Action::new("Continue Game", Quiet), EXIT];
        const UNDO: &[Action<'static>] = &[
            NEW,
            ANALYSIS,
            Action::new("Take Back and Continue", Quiet),
            EXIT,
        ];
        let title = match self {
            Self::Win(Color::White) => "White wins",
            Self::Win(Color::Black) => "Black wins",
            Self::Timeout(Color::White) => "White wins on time",
            Self::Timeout(Color::Black) => "Black wins on time",
            Self::Stalemate => "Draw by stalemate",
            Self::Draw | Self::CalledDraw => "Draw",
        };
        dialog::Dialog::new(title).actions(if self == Self::CalledDraw {
            CONTINUE
        } else {
            UNDO
        })
    }
}

impl Overlay {
    pub(crate) fn keyboard(self, s: Screen) -> Option<keyboard::Panel> {
        matches!(self, Self::Setup(draft) if draft.focus().is_some())
            .then(|| keyboard::Keyboard::number_pad().panel(s))
    }

    pub(crate) fn retained(old: Option<Self>, new: Option<Self>) -> bool {
        match (old, new) {
            (Some(Self::Setup(a)), Some(Self::Setup(b))) => a.control.enabled == b.control.enabled,
            _ => old == new,
        }
    }
    pub(crate) fn bounds(self, s: Screen) -> Option<Region> {
        match self {
            Self::Menu { can_draw: false } => Some(short_menu(s).bounds),
            Self::Menu { can_draw: true } => Some(menu(s).bounds),
            Self::Preferences(_) => Some(PreferencesLayout::new(s).frame.bounds),
            Self::Setup(control) => Some(setup::Layout::new(s, control).frame.bounds),
            Self::Result(result) => result.dialog().bounds(s),
        }
    }

    pub(super) fn hit(self, s: Screen, x: usize, y: usize) -> (Hit, Option<Region>) {
        if let Some(panel) = self.keyboard(s)
            && panel.bounds.contains(x, y)
        {
            return panel
                .hit(x, y)
                .map_or((Hit::Outside, None), |(key, region)| {
                    (Hit::Key(key), Some(region))
                });
        }
        let hit = match self {
            Self::Setup(control) => return setup::Layout::new(s, control).hit(x, y),
            Self::Preferences(_) => {
                let layout = PreferencesLayout::new(s);
                if !layout.frame.bounds.contains(x, y) {
                    return (Hit::ClosePreferences, None);
                }
                if layout.frame.close.target.contains(x, y) {
                    Hit::ClosePreferences
                } else {
                    layout
                        .rows
                        .iter()
                        .position(|row| row.contains(x, y))
                        .map_or(Hit::Outside, Hit::Preference)
                }
            }
            Self::Menu { can_draw: true } => menu(s).hit(x, y).map_or(Hit::Outside, |i| {
                [
                    Hit::NewGame,
                    Hit::Preferences,
                    Hit::GlobalPreferences,
                    Hit::CallDraw,
                    Hit::Exit,
                ][i]
            }),
            Self::Menu { can_draw: false } => short_menu(s).hit(x, y).map_or(Hit::Outside, |i| {
                [
                    Hit::NewGame,
                    Hit::Preferences,
                    Hit::GlobalPreferences,
                    Hit::Exit,
                ][i]
            }),
            Self::Result(result) => result
                .dialog()
                .hit(s, x, y)
                .map_or(Hit::Outside, Hit::Dialog),
        };
        (hit, self.button(s, hit).map(|b| b.target))
    }

    fn button(self, s: Screen, hit: Hit) -> Option<ui::Button> {
        match (self, hit) {
            (Self::Setup(control), Hit::Setup(hit)) => setup::Layout::new(s, control).button(hit),
            (Self::Menu { can_draw }, hit) => {
                let i = match hit {
                    Hit::NewGame => 0,
                    Hit::Preferences => 1,
                    Hit::GlobalPreferences => 2,
                    Hit::CallDraw if can_draw => 3,
                    Hit::Exit => 3 + usize::from(can_draw),
                    _ => return None,
                };
                Some(if can_draw {
                    menu(s).button(s, i)
                } else {
                    short_menu(s).button(s, i)
                })
            }
            (Self::Preferences(_), Hit::ClosePreferences) => {
                let close = PreferencesLayout::new(s).frame.close;
                Some(ui::Button::square(close.target).with_feedback(close.feedback))
            }
            (Self::Preferences(_), Hit::Preference(i)) => {
                let row = PreferencesLayout::new(s).rows[i];
                Some(ui::Button::square(row).with_feedback(row.inset_x(unit(s, 8))))
            }
            (Self::Result(result), Hit::Dialog(hit)) => result.dialog().button(s, hit),
            _ => None,
        }
    }

    fn paint(self, s: Screen, bounds: Region, dark: bool, p: &mut [u8]) {
        match self {
            Self::Menu { can_draw: true } => menu(s).paint(
                s,
                [
                    "New Game",
                    SETTINGS_TITLE,
                    crate::preferences::TITLE,
                    "Call Draw",
                    "Exit Game",
                ],
                p,
            ),
            Self::Menu { can_draw: false } => short_menu(s).paint(
                s,
                [
                    "New Game",
                    SETTINGS_TITLE,
                    crate::preferences::TITLE,
                    "Exit Game",
                ],
                p,
            ),
            Self::Preferences(prefs) => {
                let layout = PreferencesLayout::new(s);
                layout.paint_frame(s, SETTINGS_TITLE, p);
                ui::form::checkbox_row(
                    s,
                    layout.rows[0],
                    "Flip pieces after move",
                    prefs.flip_pieces_after_move,
                    false,
                    p,
                );
                ui::form::checkbox_row(s, layout.rows[1], "Blindfold", prefs.blindfold, false, p);
            }
            Self::Setup(control) => setup::Layout::new(s, control).paint(dark, p),
            Self::Result(result) => result.dialog().paint(s, bounds, p),
        }
    }
}

impl Info {
    pub(crate) fn update_overlay(
        self,
        old: Option<Self>,
        s: Screen,
        dark: bool,
        mut pixels: Option<&mut [u8]>,
        background: &[Region],
        mut changed: impl FnMut(Region),
    ) {
        let previous = old.and_then(|o| o.overlay);
        let retained = Overlay::retained(previous, self.overlay);
        if !retained && let Some(r) = previous.and_then(|o| o.bounds(s)) {
            changed(r);
        }
        let before = previous.and_then(|o| o.keyboard(s));
        let keyboard = self.overlay.and_then(|o| o.keyboard(s));
        if let Some(panel) = &keyboard {
            if before.is_none() || !background.is_empty() {
                changed(panel.bounds);
                if let Some(p) = pixels.as_deref_mut() {
                    panel.paint(p);
                }
            }
        } else if let Some(panel) = before {
            changed(panel.bounds);
        }
        let Some(overlay) = self.overlay else { return };
        let button = |info: Self| match info.pressed? {
            Hit::Key(key) => keyboard.as_ref()?.key_region(key).map(ui::Button::square),
            hit => info.overlay?.button(s, hit),
        };
        if retained && background.is_empty() {
            // Press feedback inverts the same pixels on contact and release.
            if old.is_some_and(|o| o.pressed != self.pressed) {
                for b in [old.and_then(button), button(self)].into_iter().flatten() {
                    changed(b.feedback);
                    if let Some(p) = pixels.as_deref_mut() {
                        b.paint_pressed(s, p);
                    }
                }
            }
            if let (Some(Overlay::Setup(a)), Overlay::Setup(b)) = (previous, overlay)
                && a != b
            {
                let layout = setup::Layout::new(s, b);
                let mut repaint = |region: Region, paint: &dyn Fn(&mut [u8])| {
                    changed(region);
                    if let Some(p) = pixels.as_deref_mut() {
                        ui::with_clip(Some(region), || {
                            paint(p);
                            if let Some(pressed) = button(self) {
                                pressed.paint_pressed(s, p);
                            }
                        });
                    }
                };
                for (row, field) in layout
                    .rows
                    .into_iter()
                    .zip([setup::Field::Minutes, setup::Field::Increment])
                {
                    if a.row_changed(b, field) {
                        repaint(row, &|p| layout.paint_row(field, p));
                    }
                }
                if a.side != b.side {
                    for side in [a.side, b.side] {
                        repaint(layout.side_button(side), &|p| {
                            layout.paint_side(side, dark, p)
                        });
                    }
                }
                if a.label() != b.label() {
                    repaint(layout.start, &|p| layout.paint_start(p));
                }
            }
        } else if let Some(bounds) = overlay.bounds(s) {
            changed(bounds);
            if let Some(p) = pixels {
                let panel = retained.then(|| ui::panel_from_area(s, bounds));
                ui::with_clip(panel, || overlay.paint(s, bounds, dark, p));
                if let Some(panel) = panel {
                    ui::repaint_shadow(s, panel, p, background);
                }
                if let Some(b) = button(self) {
                    b.paint_pressed(s, p);
                }
            }
        }
    }
}

pub(super) fn side_king(s: Screen, area: Region, side: setup::Side, dark: bool, p: &mut [u8]) {
    use setup::Side;
    // Keep these upright, independent of the size and orientation of the live board.
    thread_local! {
        static KINGS: RefCell<Option<[Sprite; 2]>> = const { RefCell::new(None) };
    }
    let size = area.height().min(area.width());
    if size == 0 {
        return;
    }
    KINGS.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|k| k[0].0.len() != size * size) {
            *cache = Some([
                Sprite::new(crate::artwork::WK, size),
                Sprite::new(crate::artwork::BK, size),
            ]);
        }
        let [white, black] = cache.as_ref().unwrap();
        // Lichess's split king uses the left half of White and the right half of Black.
        let split = match side {
            Side::White => size,
            Side::Random => size / 2,
            Side::Black => 0,
        };
        let x = area.center().0 - size / 2;
        for y in 0..size {
            let at = (area.y + y) * s.width + x;
            for col in 0..size {
                // The surrounding dialog will be inverted for dark presentation.
                let king = if (col < split) ^ dark { white } else { black };
                let (ink, alpha) = king.0[y * size + col];
                p[at + col] = crate::pieces::Pieces::blend(ink, alpha, p[at + col]);
            }
        }
    });
}

const GLYPHS: [crate::artwork::Art; 5] = [
    crate::artwork::Q,
    crate::artwork::R,
    crate::artwork::B,
    crate::artwork::N,
    crate::artwork::P,
];
thread_local! {
    static MATERIAL: RefCell<(usize, Vec<Sprite>)> = const { RefCell::new((0, Vec::new())) };
}
fn material(s: Screen, area: Region, diff: [i8; 5], p: &mut [u8]) {
    let side = unit(s, 52).min(area.height());
    if side == 0 || !diff.iter().any(|&n| n > 0) {
        return;
    }
    let score: i16 = diff
        .iter()
        .zip([9, 5, 3, 3, 1])
        .map(|(&n, v)| i16::from(n) * v)
        .sum();
    let mut x = area.x;
    let y = area.center().1 - side / 2;
    MATERIAL.with_borrow_mut(|cache| {
        if cache.0 != side {
            *cache = (
                side,
                GLYPHS.into_iter().map(|g| Sprite::new(g, side)).collect(),
            );
        }
        // Left bearings in each Lichess glyph's 45-unit viewBox.
        for ((glyph, n), bearing) in cache.1.iter().zip(diff).zip([2, 8, 5, 5, 9]) {
            if n > 0 && x == area.x {
                x = x.saturating_sub(side * bearing / 45);
            }
            for i in 0..n {
                if x + side > area.right {
                    return;
                }
                for row in 0..side {
                    let at = (y + row) * s.width + x;
                    for col in 0..side {
                        let (_, alpha) = glyph.0[row * side + col];
                        p[at + col] = p[at + col].min(alpha);
                    }
                }
                x += if i + 1 < n { side / 2 } else { side };
            }
        }
    });
    if score > 0 {
        ui::text_left(s, Region { x, ..area }, &format!("+{score}"), 46, p);
    }
}

fn player_label(s: Screen, area: Region, white: bool, diff: [i8; 5], p: &mut [u8]) {
    let mid = area.center().1;
    // Reserve the material row even when the position is balanced.
    let name = Region {
        y: mid.saturating_sub(unit(s, 60)).max(area.y),
        bottom: (mid + unit(s, 12)).min(area.bottom),
        ..area
    };
    ui::player_name(s, name, white, p);
    material(
        s,
        Region {
            y: mid.saturating_sub(unit(s, 3)).max(area.y),
            bottom: (mid + unit(s, 49)).min(area.bottom),
            ..area
        },
        diff,
        p,
    );
}

impl Info {
    pub(crate) fn update(
        self,
        old: Option<Self>,
        s: Screen,
        mut pixels: Option<&mut [u8]>,
        mut changed: impl FnMut(Region),
    ) {
        if old == Some(self) {
            return;
        }
        let layout = analysis::Layout::new(s);
        let area = playing_area(s);
        let board = s.board_bounds();
        let keyboard_closed = old.and_then(|o| o.overlay?.keyboard(s)).is_some()
            && self.overlay.and_then(|o| o.keyboard(s)).is_none();
        for top in [true, false] {
            let strip = if top {
                Region {
                    bottom: board.y,
                    ..area
                }
            } else {
                Region {
                    y: board.bottom,
                    ..area
                }
            };
            let side = usize::from(top ^ self.flipped);
            let w = if self.timed {
                unit(s, 104).min(strip.width())
            } else {
                0
            };
            let clock = if top {
                Region { right: w, ..strip }
            } else {
                Region {
                    x: strip.right - w,
                    ..strip
                }
            };
            let player = if top {
                Region { x: w, ..strip }
            } else {
                Region {
                    right: clock.x,
                    ..strip
                }
            };
            let redraw = old.is_none_or(|o| {
                o.flipped != self.flipped
                    || o.timed != self.timed
                    || (!top
                        && (keyboard_closed
                            || (matches!(o.overlay, Some(Overlay::Menu { .. }))
                                && o.overlay != self.overlay)))
            });
            let active =
                |info: Self| !info.finished && info.progress.1 >= 2 && info.progress.1 % 2 == side;
            let time_changed = self.timed
                && (redraw
                    || old.is_none_or(|o| {
                        o.seconds[side] != self.seconds[side] || active(o) != active(self)
                    }));
            let name_changed = redraw
                || old.is_none_or(|o| {
                    o.material != self.material
                        || (o.progress != self.progress
                            && (o.progress.0 != o.progress.1 || self.progress.0 != self.progress.1))
                });
            if name_changed {
                changed(player);
                if let Some(p) = pixels.as_deref_mut() {
                    ui::fill(s, player, p, 255);
                    let inner = player.inset_x(unit(s, 30));
                    let diff = self.material.map(|n| if side == 0 { n } else { -n });
                    player_label(s, inner, side == 0, diff, p);
                    if self.progress.0 != self.progress.1 {
                        ui::text(
                            s,
                            inner,
                            &format!("{} / {}", self.progress.0, self.progress.1),
                            44,
                            p,
                        );
                    }
                    if top {
                        for i in 0..player.height().div_ceil(2) {
                            let a = (player.y + i) * s.width + player.x;
                            let b = (player.bottom - 1 - i) * s.width + player.x;
                            let count = if a == b {
                                player.width() / 2
                            } else {
                                player.width()
                            };
                            for j in 0..count {
                                p.swap(a + j, b + player.width() - 1 - j);
                            }
                        }
                    }
                }
            }
            if time_changed {
                changed(clock);
                if let Some(p) = pixels.as_deref_mut() {
                    ui::fill(s, clock, p, 255);
                    let t = self.seconds[side];
                    ui::vertical_clock(s, clock, t, top, p);
                    let inset = unit(s, 8).min(clock.height() / 2);
                    let badge = Region {
                        y: clock.y + inset,
                        bottom: clock.bottom - inset,
                        ..clock.inset_x(unit(s, 12))
                    };
                    if active(self) {
                        ui::highlight(s, badge, p);
                    } else {
                        ui::rounded_border(s, badge, p);
                    }
                }
            }
            if (time_changed || name_changed)
                && let Some(p) = pixels.as_deref_mut()
            {
                let h = unit(s, 2).min(strip.height());
                let line = if top {
                    Region {
                        y: strip.bottom - h,
                        ..strip
                    }
                } else {
                    Region {
                        bottom: strip.y + h,
                        ..strip
                    }
                };
                for (dirty, region) in [(time_changed, clock), (name_changed, player)] {
                    if dirty {
                        ui::fill(
                            s,
                            Region {
                                x: region.x,
                                right: region.right,
                                ..line
                            },
                            p,
                            0,
                        );
                    }
                }
            }
        }
        for i in 0..7 {
            let state = |info: Self| {
                (
                    enabled(info.progress, info.finished, i),
                    info.pressed == Some(Hit::Button(i)),
                )
            };
            let (active, pressed) = state(self);
            if keyboard_closed || old.map(state) != Some((active, pressed)) {
                let r = layout.button(i);
                changed(r);
                if let Some(p) = pixels.as_deref_mut() {
                    analysis::footer_button(s, r, if i == 1 { 15 } else { i }, active, pressed, p);
                }
            }
        }
    }
}
