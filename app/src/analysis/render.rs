//! Grayscale artwork and damage for the standalone analysis page.
use super::{Control, History, Layout};
use crate::{
    Point, Region, Screen,
    cloud::{DeeperAction, EngineSource, EngineState, EngineView, MoveNumber},
    ui::{self, unit},
};
use std::cell::RefCell;

// The strip and footer share the large sheet. The deeper glyph uses a
// second size. Keep both hot across redraws and evict older preview sizes.
const ICON_SHEETS: usize = 2;
const SWITCH_OFF: usize = 9;
const SWITCH_ON: usize = 11;
const DEEPER_PLUS: usize = 13;
const DEEPER_STOP: usize = 14;
const CELLS: usize = 16;
/// Slight diameter trim for the settings and threat press circles.
const ICON_HIGHLIGHT_TRIM: usize = 4;
thread_local! {
    static ICONS: RefCell<Vec<(usize, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

fn engine_icon_button(s: Screen, cell: Region) -> ui::Button {
    let side = unit(s, 58)
        .min(cell.width())
        .min(cell.height())
        .saturating_sub(unit(s, ICON_HIGHLIGHT_TRIM));
    ui::Button::borderless(cell).centered_icon(side)
}

fn icon(s: Screen, area: Region, index: usize, enabled: bool, pixels: &mut [u8]) {
    icon_at(s, area, index, unit(s, 52), enabled, pixels);
}

fn icon_at(s: Screen, area: Region, index: usize, side: usize, enabled: bool, pixels: &mut [u8]) {
    let width = if index == SWITCH_OFF || index == SWITCH_ON {
        2 * side
    } else {
        side
    };
    if side == 0 || area.width() < width || area.height() < side {
        return;
    }
    ICONS.with_borrow_mut(|cache| {
        if let Some(index) = cache.iter().position(|(cached, _)| *cached == side) {
            cache.swap(0, index);
        } else {
            cache.truncate(ICON_SHEETS - 1);
            let stride = CELLS * side;
            let scale = side as f32 / 64.;
            let image = crate::artwork::ANALYSIS.raster(
                stride,
                side,
                tiny_skia::Transform::from_scale(scale, scale),
            );
            // The artwork is monochrome, with white switch thumbs over black tracks.
            let sheet = image
                .pixels()
                .iter()
                .map(|p| 255 - p.alpha() + p.red())
                .collect();
            cache.insert(0, (side, sheet));
        }
        let sheet = &cache[0].1;
        let stride = CELLS * side;
        let x = area.center().0 - width / 2;
        let y = area.center().1 - side / 2;
        for row in 0..side {
            let offset = row * stride + index * side;
            let dest = (row + y) * s.width + x;
            let src = &sheet[offset..offset + width];
            let dst = &mut pixels[dest..dest + width];
            if enabled {
                dst.copy_from_slice(src);
            } else {
                for (p, &shade) in dst.iter_mut().zip(src) {
                    *p = shade.max(112);
                }
            }
        }
    });
}

pub(crate) fn footer_button(
    s: Screen,
    cell: Region,
    glyph: usize,
    enabled: bool,
    pressed: bool,
    p: &mut [u8],
) {
    ui::fill(s, cell, p, 255);
    icon(s, cell, glyph, enabled, p);
    if pressed {
        ui::Button::square(cell).paint_pressed(s, p);
    }
    rule(s, cell, p);
    if glyph > 0 {
        ui::fill(
            s,
            Region {
                right: (cell.x + unit(s, 2).max(1)).min(cell.right),
                ..cell
            },
            p,
            0,
        );
    }
}
fn rule(s: Screen, area: Region, pixels: &mut [u8]) {
    ui::fill(
        s,
        Region {
            bottom: (area.y + unit(s, 2).max(1)).min(area.bottom),
            ..area
        },
        pixels,
        0,
    );
}

/// Regions whose ink takes an analysis accent in color output: the enabled
/// engine switch track (green) and the go-deeper plus/stop glyph (blue).
/// Bounds match the drawn artwork so the tint never reaches adjacent text.
#[cfg(feature = "color")]
pub(crate) fn engine_accent_regions(s: Screen, view: &EngineView) -> [Option<Region>; 2] {
    let layout = Layout::new(s);
    let toggle = if view.enabled {
        let cell = layout.engine_toggle(s);
        let side = unit(s, 52);
        let width = 2 * side;
        if side == 0 || cell.width() < width || cell.height() < side {
            None
        } else {
            // Switch track within the two-cell artwork: SVG x 24..104, y 8..56
            // of 128x64, rounded outward to keep antialiased edges covered.
            let x = cell.center().0.saturating_sub(width / 2);
            let y = cell.center().1.saturating_sub(side / 2);
            Some(Region {
                x: (x + 24 * side / 64).min(s.width),
                y: (y + 8 * side / 64).min(s.height),
                right: (x + (104 * side).div_ceil(64)).min(s.width),
                bottom: (y + (56 * side).div_ceil(64)).min(s.height),
            })
        }
    } else {
        None
    };
    let glyph = if view.deeper_action().is_some() {
        layout.engine_strip(s, view).deeper.and_then(|deeper| {
            let button = deeper.button;
            let side = unit(s, 34);
            if side == 0 || button.width() < side || button.height() < side {
                return None;
            }
            Some(ui::Button::square(button).centered_icon(side).feedback)
        })
    } else {
        None
    };
    [toggle, glyph]
}

pub(crate) fn paint_static(s: Screen, pixels: &mut [u8]) {
    let layout = Layout::new(s);
    let engine = layout.engine_bottom_rule(s);
    if engine.height() > 0 {
        ui::fill(s, engine, pixels, 0);
    }
    let board = layout.board_bottom_rule();
    if board.height() > 0 {
        ui::fill(s, board, pixels, 0);
    }
}

fn pixels_mut<'a>(pixels: &'a mut Option<&mut [u8]>) -> Option<&'a mut [u8]> {
    pixels.as_mut().map(|slice| &mut **slice)
}

impl EngineView {
    pub(crate) fn update(
        &self,
        old: Option<&Self>,
        s: Screen,
        mut pixels: Option<&mut [u8]>,
        mut changed: impl FnMut(Region),
    ) {
        if old == Some(self) {
            return;
        }
        let layout = Layout::new(s);
        if old.is_none_or(|prev| prev.enabled != self.enabled) {
            let toggle = layout.engine_toggle(s);
            changed(toggle);
            if let Some(p) = pixels_mut(&mut pixels) {
                ui::fill(s, toggle, p, 255);
                icon(
                    s,
                    toggle,
                    if self.enabled { SWITCH_ON } else { SWITCH_OFF },
                    self.enabled,
                    p,
                );
            }
        }
        let strip_relaid = old.is_none_or(|prev| prev.threat_available != self.threat_available);
        let threat_changed = old.is_none_or(|prev| {
            prev.threat_active != self.threat_active
                || prev.threat_button_pressed != self.threat_button_pressed
        });
        let info_changed = old.is_none_or(|prev| {
            prev.state != self.state
                || prev.threat_active != self.threat_active
                || prev.threat != self.threat
                || prev.source != self.source
                || prev.deeper_available != self.deeper_available
                || prev.deeper_active != self.deeper_active
                || prev.deeper_button_pressed != self.deeper_button_pressed
                || (prev.move_number != self.move_number
                    && matches!(self.strip_state(), EngineState::Ready(_)))
        });
        if strip_relaid {
            // Hiding the threat toggle widens the engine info and its
            // continuation row into the freed space. Repaint the full middle
            // span so the vacated gap returns to the background.
            let middle = layout.engine_info(s, false);
            changed(middle);
            if let Some(p) = pixels_mut(&mut pixels) {
                ui::fill(s, middle, p, 255);
                if self.threat_available {
                    paint_threat(s, &layout, self, p);
                }
                paint_engine_info(s, &layout, self, p);
            }
        } else if old.is_some() {
            if self.threat_available && threat_changed {
                let threat = layout
                    .engine_threat(s, true)
                    .expect("available threat toggle has a cell");
                changed(threat);
                if let Some(p) = pixels_mut(&mut pixels) {
                    paint_threat(s, &layout, self, p);
                }
            }
            if info_changed {
                let info = layout.engine_info(s, self.threat_available);
                changed(info);
                if let Some(p) = pixels_mut(&mut pixels) {
                    paint_engine_info(s, &layout, self, p);
                }
            } else if !self.threat_active
                && matches!(self.state, EngineState::Ready(_))
                && let Some(prev) = old
                && prev.pv_pressed != self.pv_pressed
            {
                let (area, _) = layout.engine_pv_line(s, self, 0);
                changed(area);
                if let Some(p) = pixels_mut(&mut pixels) {
                    paint_pv_row(s, &layout, self, 0, p);
                }
            }
        }
        if old.is_none_or(|prev| {
            prev.settings_button_pressed != self.settings_button_pressed
                || prev.settings_open != self.settings_open
        }) {
            let cog = layout.settings_toggle(s);
            changed(cog);
            if let Some(p) = pixels_mut(&mut pixels) {
                ui::fill(s, cog, p, 255);
                let selected = self.settings_open || self.settings_button_pressed;
                icon(s, cog, 8, true, p);
                if selected {
                    engine_icon_button(s, cog).paint_pressed(s, p);
                }
            }
        }
        if old.is_none_or(|prev| prev.bar != self.bar || prev.flipped != self.flipped) {
            let bar = layout.eval_bar();
            changed(bar);
            if let Some(p) = pixels_mut(&mut pixels) {
                paint_eval_bar(s, bar, self.bar, self.flipped, p);
            }
        }
    }
}

fn paint_threat(s: Screen, layout: &Layout, view: &EngineView, pixels: &mut [u8]) {
    let threat = layout
        .engine_threat(s, true)
        .expect("available threat toggle has a cell");
    ui::fill(s, threat, pixels, 255);
    icon(s, threat, 7, true, pixels);
    if view.threat_active || view.threat_button_pressed {
        engine_icon_button(s, threat).paint_pressed(s, pixels);
    }
}

fn paint_engine_info(s: Screen, layout: &Layout, view: &EngineView, pixels: &mut [u8]) {
    let info = layout.engine_info(s, view.threat_available);
    ui::fill(s, info, pixels, 255);
    let name = view.source.short_label();
    match (view.threat_active, view.strip_state()) {
        (false, EngineState::Off) => {
            ui::text_left(s, info, super::ENGINE_OFF_LABEL, 36, pixels);
        }
        (false, EngineState::Missing) => {
            let label = if view.source == EngineSource::Cloud {
                format!("{name} / No cloud evaluation")
            } else {
                format!("{name} / Engine unavailable")
            };
            ui::text_left(s, info, &label, 36, pixels);
        }
        (false, EngineState::Failed) => {
            let label = if view.source == EngineSource::Cloud {
                format!("{name} / Cloud unavailable")
            } else {
                format!("{name} / Engine failed")
            };
            ui::text_left(s, info, &label, 36, pixels);
        }
        (_, EngineState::Ready(eval)) => {
            let strip = layout.engine_strip(s, view);
            ui::bold_left(s, strip.score, &eval.score.to_string(), 44, pixels);
            paint_engine_name(s, &strip, view, pixels);
            paint_pv_row(s, layout, view, 0, pixels);
        }
        (true, _) | (false, EngineState::Loading) => {
            let strip = layout.engine_strip(s, view);
            ui::bold_left(s, strip.score, "…", 44, pixels);
            ui::text_left(s, strip.name, &super::engine_name_label(view), 34, pixels);
            ui::text_left(s, strip.pv, "…", 34, pixels);
        }
    }
}

fn paint_engine_name(s: Screen, strip: &super::EngineStrip, view: &EngineView, pixels: &mut [u8]) {
    let (Some(action), Some(deeper)) = (view.deeper_action(), strip.deeper.as_ref()) else {
        ui::text_left(s, strip.name, &super::engine_name_label(view), 34, pixels);
        return;
    };
    let prefix = format!("{} /", view.source.short_label());
    let suffix = match &view.state {
        EngineState::Ready(eval) => format!("Depth {}", eval.depth),
        _ => String::new(),
    };
    ui::text_left(s, deeper.prefix, &prefix, 34, pixels);
    let index = if action == DeeperAction::Go {
        DEEPER_PLUS
    } else {
        DEEPER_STOP
    };
    let side = unit(s, 34);
    icon_at(s, deeper.button, index, side, true, pixels);
    if view.deeper_button_pressed {
        ui::Button::square(deeper.button)
            .centered_icon(side)
            .paint_pressed(s, pixels);
    }
    ui::text_left(s, deeper.suffix, &suffix, 34, pixels);
}

fn pv_limit(s: Screen) -> usize {
    unit(s, 180)
}

fn pv_gap(s: Screen) -> usize {
    unit(s, 8)
}

fn pv_pressed(view: &EngineView, row: usize) -> Option<usize> {
    view.pv_pressed
        .filter(|&(pressed_row, _)| !view.threat_active && pressed_row == row)
        .map(|(_, index)| index)
}

fn line_pv(view: &EngineView, row: usize) -> &[String] {
    let EngineState::Ready(eval) = view.strip_state() else {
        return &[];
    };
    if row == 0 {
        &eval.pv
    } else {
        eval.lines.get(row).map_or(&[], |line| line.pv.as_slice())
    }
}

fn pv_move_number(view: &EngineView) -> MoveNumber {
    let mut number = view.move_number;
    if view.showing_threat() {
        if number.black_to_move {
            number.fullmove = number.fullmove.saturating_add(1);
        }
        number.black_to_move = !number.black_to_move;
    }
    number
}

pub(super) struct PvPlacement {
    pub(super) number: Option<String>,
    pub(super) number_x: usize,
    pub(super) san_x: usize,
    pub(super) san_width: usize,
}

pub(super) fn pv_layout(
    s: Screen,
    area: Region,
    moves: &[String],
    move_number: MoveNumber,
    design_size: usize,
) -> Vec<PvPlacement> {
    let limit = pv_limit(s);
    let gap = pv_gap(s);
    let mut x = area.x;
    let mut fullmove = move_number.fullmove.max(1);
    let mut black = move_number.black_to_move;
    let mut placements = Vec::new();
    if area.x >= area.right || area.y >= area.bottom {
        return placements;
    }
    for (index, san) in moves.iter().enumerate() {
        let number = if !black {
            Some(format!("{fullmove}."))
        } else if index == 0 {
            Some(format!("{fullmove}..."))
        } else {
            None
        };
        let number_width = number
            .as_deref()
            .map_or(0, |text| ui::measure(s, text, design_size, limit));
        let san_x = if number.is_some() {
            x.saturating_add(number_width).saturating_add(gap)
        } else {
            x
        };
        let san_width = ui::measure(s, san, design_size, limit);
        // Stop at a complete move instead of clipping it or leaving an orphan number.
        if san_x.saturating_add(san_width) > area.right {
            break;
        }
        placements.push(PvPlacement {
            number,
            number_x: x,
            san_x,
            san_width,
        });
        x = san_x.saturating_add(san_width).saturating_add(gap);
        if black {
            fullmove = fullmove.saturating_add(1);
            black = false;
        } else {
            black = true;
        }
    }
    placements
}

pub(super) fn pv_token_region(s: Screen, area: Region, placement: &PvPlacement) -> Region {
    let pad = unit(s, 4);
    Region {
        x: placement.san_x.saturating_sub(pad).max(area.x),
        right: placement
            .san_x
            .saturating_add(placement.san_width)
            .saturating_add(pad)
            .min(area.right),
        ..area
    }
}

pub(super) fn pv_hit(
    view: &EngineView,
    s: Screen,
    layout: &Layout,
    (x, y): Point,
) -> Option<((usize, usize), Region)> {
    if view.threat_active {
        return None;
    }
    let moves = line_pv(view, 0);
    if moves.is_empty() {
        return None;
    }
    let (area, size) = layout.engine_pv_line(s, view, 0);
    if !area.contains(x, y) {
        return None;
    }
    for (index, placement) in pv_layout(s, area, moves, view.move_number, size)
        .iter()
        .enumerate()
    {
        let token = pv_token_region(s, area, placement);
        if token.contains(x, y) {
            return Some(((0, index), token));
        }
    }
    None
}

fn paint_pv(
    s: Screen,
    area: Region,
    moves: &[String],
    move_number: MoveNumber,
    design_size: usize,
    pressed: Option<usize>,
    pixels: &mut [u8],
) {
    let limit = pv_limit(s);
    let placements = pv_layout(s, area, moves, move_number, design_size);
    for (index, (san, placement)) in moves.iter().zip(&placements).enumerate() {
        if let Some(number) = &placement.number {
            ui::text_left(
                s,
                Region {
                    x: placement.number_x,
                    right: placement.number_x + limit,
                    ..area
                },
                number,
                design_size,
                pixels,
            );
        }
        ui::text_left(
            s,
            Region {
                x: placement.san_x,
                right: placement.san_x + limit,
                ..area
            },
            san,
            design_size,
            pixels,
        );
        if pressed == Some(index) {
            let pad = unit(s, 3);
            let region = pv_token_region(s, area, placement);
            ui::Button::borderless(region)
                .with_feedback(Region {
                    x: region.x + pad,
                    right: region.right - pad,
                    y: region.y + pad,
                    bottom: region.bottom - pad,
                })
                .paint_pressed(s, pixels);
        }
    }
}

fn paint_pv_row(s: Screen, layout: &Layout, view: &EngineView, row: usize, pixels: &mut [u8]) {
    let (area, size) = layout.engine_pv_line(s, view, row);
    ui::fill(s, area, pixels, 255);
    paint_pv(
        s,
        area,
        line_pv(view, row),
        pv_move_number(view),
        size,
        pv_pressed(view, row),
        pixels,
    );
}

fn paint_eval_bar(
    s: Screen,
    bar: Region,
    visual: crate::cloud::BarView,
    flipped: bool,
    pixels: &mut [u8],
) {
    if bar.height() == 0 || bar.width() == 0 {
        return;
    }
    let share = visual.share.clamp(0.0, 1.0);
    let gray = visual.gray.clamp(0.0, 1.0);
    let top_share = if flipped { share } else { 1.0 - share };
    let split = bar.y + (bar.height() as f32 * top_share).round() as usize;
    let split = split.clamp(bar.y, bar.bottom);
    let blend = |value: u8| -> u8 {
        (f32::from(value) * (1.0 - gray) + 128.0 * gray)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    let (top, bottom) = if flipped {
        (blend(255), blend(0))
    } else {
        (blend(0), blend(255))
    };
    ui::fill(
        s,
        Region {
            bottom: split,
            ..bar
        },
        pixels,
        top,
    );
    ui::fill(s, Region { y: split, ..bar }, pixels, bottom);

    // Inset the side strokes inside the bar so they never change the board
    // gap. Each segment's stroke takes the opposite tone; the split stays clean.
    let stroke = unit(s, 2).max(1).min(bar.width()).min(bar.height());
    let sides = |y: usize, bottom: usize, value: u8, pixels: &mut [u8]| {
        ui::fill(
            s,
            Region {
                right: bar.x + stroke,
                y,
                bottom,
                ..bar
            },
            pixels,
            value,
        );
        ui::fill(
            s,
            Region {
                x: bar.right - stroke,
                y,
                bottom,
                ..bar
            },
            pixels,
            value,
        );
    };
    sides(bar.y, split, bottom, pixels);
    sides(split, bar.bottom, top, pixels);
}

const CHIP_SAN_SIZE: usize = 40;
const CHIP_SCORE_SIZE: usize = 28;
const CHIP_PADDING_X: usize = 12;
const CHIP_MARGIN_X: usize = 12;
const CHIP_MARGIN_Y: usize = 8;
const CHIP_GAP: usize = 8;
const CHIP_HEIGHT: usize = 56;
const CHIP_EVAL_HEIGHT: usize = 82;
const CHIP_SAN_HEIGHT: usize = 48;
const CHIP_FILL: u8 = 235;

pub(super) struct NotationChip {
    pub(super) index: usize,
    pub(super) region: Region,
    label: String,
    score: Option<String>,
}

pub(super) struct Notation {
    pub(super) chips: Vec<NotationChip>,
}

struct ChipDraft {
    index: usize,
    label: String,
    score: Option<String>,
    width: usize,
    row: usize,
    x: usize,
}

/// Lay the visible page out as inline notation wrapped into rows. The page
/// window stays fixed in `History`; if a long page overflows the list, keep
/// the cursor and the rows just before it visible instead of dropping chips.
pub(super) fn notation(s: Screen, layout: &Layout, history: &History) -> Notation {
    let area = layout.list;
    let mut chips = Vec::new();
    if area.width() == 0
        || area.height() == 0
        || history.moves.is_empty()
        || unit(s, CHIP_HEIGHT) == 0
    {
        return Notation { chips };
    }
    let has_evals = !history.evals.is_empty();
    let chip_height = unit(
        s,
        if has_evals {
            CHIP_EVAL_HEIGHT
        } else {
            CHIP_HEIGHT
        },
    );
    let gap = unit(s, CHIP_GAP);
    let margin_x = unit(s, CHIP_MARGIN_X);
    let margin_y = unit(s, CHIP_MARGIN_Y);
    let padding_x = unit(s, CHIP_PADDING_X);
    let left = area.x.saturating_add(margin_x);
    let right = area.right.saturating_sub(margin_x).max(left);
    let available = right.saturating_sub(left);
    if available == 0 {
        return Notation { chips };
    }

    let mut drafts = Vec::with_capacity(history.moves.len());
    let mut x = 0usize;
    let mut row = 0usize;
    for (index, san) in history.moves.iter().enumerate() {
        let ply = history.start + index;
        let label = if ply.is_multiple_of(2) {
            format!("{}. {san}", ply / 2 + 1)
        } else {
            san.to_string()
        };
        let score = history
            .evals
            .get(index)
            .and_then(Option::as_ref)
            .map(ToString::to_string);
        let label_width = ui::measure(s, &label, CHIP_SAN_SIZE, available);
        let score_width = score.as_deref().map_or(0, |text| {
            ui::measure_numeric_bold(s, text, CHIP_SCORE_SIZE, available)
        });
        let width = label_width
            .max(score_width)
            .saturating_add(padding_x * 2)
            .min(available);
        if x > 0 && x.saturating_add(width) > available {
            row += 1;
            x = 0;
        }
        drafts.push(ChipDraft {
            index,
            label,
            score,
            width,
            row,
            x,
        });
        x = x.saturating_add(width).saturating_add(gap);
    }

    let total_rows = drafts.last().map_or(0, |draft| draft.row + 1);
    let available_height = area.height().saturating_sub(margin_y * 2);
    let rows_fit = ((available_height + gap) / (chip_height + gap))
        .max(1)
        .min(total_rows);
    let first_row = if total_rows > rows_fit {
        let cursor = history.cursor.checked_sub(history.start + 1);
        let cursor_row = cursor
            .and_then(|index| drafts.get(index))
            .map_or(0, |draft| draft.row);
        cursor_row
            .saturating_sub(rows_fit - 1)
            .min(total_rows - rows_fit)
    } else {
        0
    };
    let total_height = rows_fit * chip_height + rows_fit.saturating_sub(1) * gap;
    let top = area.y + area.height().saturating_sub(total_height) / 2;
    for draft in drafts {
        if draft.row < first_row || draft.row >= first_row + rows_fit {
            continue;
        }
        let y = top + (draft.row - first_row) * (chip_height + gap);
        chips.push(NotationChip {
            index: draft.index,
            region: Region {
                x: left + draft.x,
                y,
                right: left + draft.x + draft.width,
                bottom: y + chip_height,
            },
            label: draft.label,
            score: draft.score,
        });
    }
    Notation { chips }
}

pub(super) fn notation_locate(
    s: Screen,
    layout: &Layout,
    history: &History,
    (x, y): Point,
) -> Option<(usize, Region)> {
    if !layout.list.contains(x, y) {
        return None;
    }
    notation(s, layout, history)
        .chips
        .into_iter()
        .find(|chip| chip.region.contains(x, y))
        .map(|chip| (chip.index, chip.region))
}

fn overlaps(a: Region, b: Region) -> bool {
    a.x < b.right && b.x < a.right && a.y < b.bottom && b.y < a.bottom
}

fn paint_chip(s: Screen, history: &History, chip: &NotationChip, pixels: &mut [u8]) {
    ui::fill_rounded(s, chip.region, pixels, CHIP_FILL);
    if history.evals.is_empty() {
        ui::text(s, chip.region, &chip.label, CHIP_SAN_SIZE, pixels);
    } else {
        let san = Region {
            bottom: (chip.region.y + unit(s, CHIP_SAN_HEIGHT)).min(chip.region.bottom),
            ..chip.region
        };
        ui::text(s, san, &chip.label, CHIP_SAN_SIZE, pixels);
        if let Some(score) = &chip.score {
            ui::numeric_bold(
                s,
                Region {
                    y: san.bottom,
                    ..chip.region
                },
                score,
                CHIP_SCORE_SIZE,
                pixels,
            );
        }
    }
    if history.highlighted(chip.index) {
        ui::Button::borderless(chip.region).paint_pressed(s, pixels);
    }
}

fn paint_notation(
    s: Screen,
    layout: &Layout,
    history: &History,
    notation: &Notation,
    pixels: &mut [u8],
) {
    ui::fill(s, layout.list, pixels, 255);
    for chip in &notation.chips {
        paint_chip(s, history, chip, pixels);
    }
}

fn repaint_chips(
    s: Screen,
    history: &History,
    notation: &Notation,
    damage: &[Region],
    pixels: &mut [u8],
) {
    for &region in damage {
        ui::fill(s, region, pixels, 255);
    }
    for chip in &notation.chips {
        if damage.iter().any(|&region| overlaps(region, chip.region)) {
            paint_chip(s, history, chip, pixels);
        }
    }
}

impl History {
    fn highlighted(&self, index: usize) -> bool {
        self.cursor == self.start + index + 1 || self.pressed == Some(Control::Move(index))
    }

    // Shared by retained painting and comparison against the last presented
    // frame: a timed worker may have skipped any number of history changes.
    pub(crate) fn update(
        &self,
        old: Option<&Self>,
        s: Screen,
        mut pixels: Option<&mut [u8]>,
        mut changed: impl FnMut(Region),
    ) {
        if old == Some(self) {
            return;
        }
        let layout = Layout::new(s);
        for i in 0..=6 {
            let enabled = |h: &Self| h.button_enabled(i);
            let pressed =
                |h: &Self| (i == 1 && h.annotating) || h.pressed == Some(Control::Button(i));
            let changed_state = old.is_none_or(|prev| {
                enabled(prev) != enabled(self) || pressed(prev) != pressed(self)
            });
            if !changed_state {
                continue;
            }
            let cell = layout.button(i);
            changed(cell);
            if let Some(p) = pixels_mut(&mut pixels) {
                footer_button(s, cell, i, enabled(self), pressed(self), p);
            }
        }
        let notation_now = notation(s, &layout, self);
        let reframe = old.is_none_or(|prev| {
            prev.start != self.start || prev.evals.is_empty() != self.evals.is_empty()
        });
        if reframe {
            changed(layout.list);
            if let Some(p) = pixels_mut(&mut pixels) {
                paint_notation(s, &layout, self, &notation_now, p);
            }
            return;
        }
        let old = old.expect("checked above");
        let previous = notation(s, &layout, old);
        let mut damage = Vec::new();
        let max_len = old.moves.len().max(self.moves.len());
        for index in 0..max_len {
            let old_chip = previous.chips.iter().find(|chip| chip.index == index);
            let new_chip = notation_now.chips.iter().find(|chip| chip.index == index);
            let differs = match (old_chip, new_chip) {
                (Some(a), Some(b)) => {
                    a.region != b.region
                        || a.label != b.label
                        || a.score != b.score
                        || old.highlighted(index) != self.highlighted(index)
                }
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };
            if differs {
                for chip in [old_chip, new_chip].into_iter().flatten() {
                    if !damage.contains(&chip.region) {
                        damage.push(chip.region);
                    }
                }
            }
        }
        for &region in &damage {
            changed(region);
        }
        if let Some(p) = pixels_mut(&mut pixels) {
            repaint_chips(s, self, &notation_now, &damage, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::{CloudEval, Score};

    #[test]
    fn icon_cache_retains_both_active_sizes_and_evicts_old_artwork() {
        ICONS.with_borrow_mut(Vec::clear);
        let screen = Screen::new(128, 128);
        let draw = |side| {
            let mut pixels = vec![255; screen.width * screen.height];
            icon_at(screen, screen.bounds(), SWITCH_ON, side, true, &mut pixels);
            assert!(pixels.contains(&0));
            pixels
        };
        let original = draw(52);
        let small = draw(34);
        assert_eq!(original, draw(52));
        draw(48);
        ICONS.with_borrow(|cache| {
            assert_eq!(cache.len(), ICON_SHEETS);
            assert_eq!((cache[0].0, cache[1].0), (48, 52));
            assert_eq!(
                cache.iter().map(|(_, sheet)| sheet.len()).sum::<usize>(),
                CELLS * (48 * 48 + 52 * 52)
            );
        });
        assert_eq!(small, draw(34), "eviction must not change the raster");
        for side in 24..36 {
            draw(side);
            ICONS.with_borrow(|cache| assert!(cache.len() <= ICON_SHEETS));
        }
    }

    fn ready(depth: u32, cp: i32, san: &str) -> EngineState {
        EngineState::Ready(
            CloudEval {
                depth,
                knodes: 1,
                score: Score::Cp(cp),
                pv: vec![san.to_owned()],
                lines: Vec::new(),
            }
            .into(),
        )
    }

    fn threat_view() -> EngineView {
        EngineView {
            enabled: true,
            source: EngineSource::Stockfish19Small,
            state: ready(22, 50, "e4"),
            threat_available: true,
            threat_active: true,
            threat: EngineState::Loading,
            deeper_available: true,
            move_number: MoveNumber {
                fullmove: 17,
                black_to_move: false,
            },
            ..EngineView::default()
        }
    }

    fn assert_strip(view: &EngineView, label: &str, score: &str, pv: Option<(&str, MoveNumber)>) {
        let s = Screen::new(1072, 1448);
        let layout = Layout::new(s);
        let strip = layout.engine_strip(s, view);
        assert!(strip.deeper.is_none());
        assert_eq!(super::super::engine_name_label(view), label);
        let mut actual = vec![255; s.width * s.height];
        let mut expected = actual.clone();
        paint_engine_info(s, &layout, view, &mut actual);
        ui::bold_left(s, strip.score, score, 44, &mut expected);
        ui::text_left(s, strip.name, label, 34, &mut expected);
        if let Some((san, number)) = pv {
            paint_pv(
                s,
                strip.pv,
                &[san.to_owned()],
                number,
                36,
                None,
                &mut expected,
            );
        } else {
            ui::text_left(s, strip.pv, "…", 34, &mut expected);
        }
        assert!(actual == expected, "{label}: expected {score}, {pv:?}");
    }

    #[test]
    fn pending_and_failed_threats_keep_the_normal_score_and_pv_but_not_depth() {
        let mut view = threat_view();
        let normal = Some(("e4", view.move_number));
        assert_strip(&view, "Show threat / Depth …", "+0.5", normal);
        view.threat = EngineState::Failed;
        assert_strip(&view, "Show threat / Engine failed", "+0.5", normal);
        view.state = EngineState::Failed;
        assert_strip(&view, "Show threat / Engine failed", "…", None);
        view.threat = EngineState::Loading;
        assert_strip(&view, "Show threat / Depth …", "…", None);
    }

    #[test]
    fn ready_threats_show_the_opponents_score_and_numbered_moves() {
        let mut view = threat_view();
        let s = Screen::new(1072, 1448);
        let layout = Layout::new(s);
        let normal_width = layout.engine_strip(s, &view).score.width();
        view.threat = ready(13, -1230, "d5");
        assert!(layout.engine_strip(s, &view).score.width() > normal_width);
        let black = MoveNumber {
            fullmove: 17,
            black_to_move: true,
        };
        assert_strip(
            &view,
            "Show threat / Depth 13",
            "-12.3",
            Some(("d5", black)),
        );
        view.move_number = black;
        view.state = EngineState::Failed;
        view.threat = ready(14, 80, "d4");
        let white = MoveNumber {
            fullmove: 18,
            black_to_move: false,
        };
        assert_strip(&view, "Show threat / Depth 14", "+0.8", Some(("d4", white)));
    }

    #[test]
    fn threat_mode_disables_pv_hits_and_both_deeper_controls() {
        let s = Screen::new(1264, 1680);
        let layout = Layout::new(s);
        let hit = |view: &EngineView| {
            let (area, size) = layout.engine_pv_line(s, view, 0);
            let moves = pv_layout(s, area, line_pv(view, 0), pv_move_number(view), size);
            pv_hit(
                view,
                s,
                &layout,
                pv_token_region(s, area, &moves[0]).center(),
            )
        };
        let mut view = threat_view();
        for threat in [
            EngineState::Loading,
            EngineState::Failed,
            ready(13, -40, "d5"),
        ] {
            view.threat = threat;
            assert_eq!(hit(&view), None);
            for active in [false, true] {
                view.deeper_active = active;
                assert_eq!(layout.engine_deeper(s, &view), None);
                #[cfg(feature = "color")]
                assert_eq!(engine_accent_regions(s, &view)[1], None);
            }
        }
        view.threat_active = false;
        view.threat = EngineState::Off;
        view.deeper_active = false;
        assert_eq!(hit(&view).map(|(hit, _)| hit), Some((0, 0)));
        assert!(layout.engine_deeper(s, &view).is_some());
    }
}
