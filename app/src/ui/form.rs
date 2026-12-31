//! Form controls take display values and geometry. Screens own the settings.
use super::{self as ui, Button, draw_diagonal, unit};
use crate::{Region, Screen};

const ROW_SIZE: usize = 30;
const SECTION_SIZE: usize = 26;
const CHECKBOX_AREA: usize = 54;
const DROPDOWN_ROW_H: usize = 44;

const PAD_TOP: usize = 14;
const PAD_BOTTOM: usize = 24;
const SECTION_H: usize = 44;
const SECTION_GAP: usize = 18;
const ROW_H: usize = 64;
const INSET: usize = 16;

pub(crate) struct OptionsLayout<const N: usize, const BOARD_COUNT: usize = N> {
    pub frame: ui::DialogFrame,
    pub board_title: Region,
    pub general_title: Region,
    pub rows: [Region; N],
}

impl<const N: usize, const BOARD_COUNT: usize> OptionsLayout<N, BOARD_COUNT> {
    pub(crate) fn new(screen: Screen) -> Self {
        let general = if N > BOARD_COUNT {
            SECTION_H + SECTION_GAP
        } else {
            0
        };
        let height = ui::HEADER_HEIGHT + PAD_TOP + SECTION_H + ROW_H * N + general + PAD_BOTTOM;
        let frame =
            ui::DialogFrame::centered(screen, screen.content_bounds(), ui::DEFAULT_WIDTH, height);
        let panel = frame.panel;
        let header = frame.header;
        let inner = panel.inset_x(unit(screen, INSET));
        let board_title = Region {
            x: inner.x,
            y: (header.bottom + unit(screen, PAD_TOP)).min(panel.bottom),
            right: inner.right,
            bottom: (header.bottom + unit(screen, PAD_TOP) + unit(screen, SECTION_H))
                .min(panel.bottom),
        };
        let board_top = board_title.bottom;
        let general_title_top = board_top
            .saturating_add(unit(screen, ROW_H) * BOARD_COUNT)
            .saturating_add(unit(screen, SECTION_GAP));
        let general_title = Region {
            x: inner.x,
            y: general_title_top.min(panel.bottom),
            right: inner.right,
            bottom: (general_title_top + unit(screen, SECTION_H)).min(panel.bottom),
        };
        let general_top = general_title.bottom;
        let row_height = unit(screen, ROW_H);
        let rows = std::array::from_fn(|index| {
            let top = if index < BOARD_COUNT {
                board_top + row_height * index
            } else {
                general_top + row_height * (index - BOARD_COUNT)
            };
            Region {
                x: inner.x,
                y: top.min(panel.bottom),
                right: inner.right,
                bottom: (top + row_height).min(panel.bottom),
            }
        });
        Self {
            frame,
            board_title,
            general_title,
            rows,
        }
    }

    pub fn paint_frame(&self, screen: Screen, title: &str, pixels: &mut [u8]) {
        self.frame.paint(screen, title, Some(20), pixels);
        let mut paint = |area, label, count: usize| {
            let bottom =
                (self.rows[count - 1].bottom + unit(screen, 8)).min(self.frame.panel.bottom);
            section(screen, area, label, bottom, pixels);
        };
        paint(self.board_title, "Board options", BOARD_COUNT);
        if N > BOARD_COUNT {
            paint(self.general_title, "General options", N);
        }
    }
}

pub(crate) fn section(screen: Screen, title: Region, text: &str, bottom: usize, pixels: &mut [u8]) {
    let frame = Region {
        y: title.center().1,
        bottom,
        ..title
    };
    ui::rounded_border(screen, frame, pixels);
    let label = Region {
        x: (title.x + unit(screen, 24)).min(title.right),
        ..title
    };
    let width = ui::measure(screen, text, SECTION_SIZE, label.width());
    let gap = unit(screen, 8);
    ui::fill(
        screen,
        Region {
            x: label.x.saturating_sub(gap).max(title.x),
            right: (label.x + width + gap).min(title.right),
            ..title
        },
        pixels,
        255,
    );
    ui::text_left(screen, label, text, SECTION_SIZE, pixels);
}

pub(crate) fn checkbox_row(
    screen: Screen,
    row: Region,
    text: &str,
    checked: bool,
    pressed: bool,
    pixels: &mut [u8],
) {
    let side = unit(screen, CHECKBOX_AREA).min(row.height());
    let right = row.right.saturating_sub(unit(screen, 8));
    let checkbox = Region {
        x: right.saturating_sub(side).max(row.x),
        y: row.y,
        right: right.max(row.x),
        bottom: row.bottom,
    };
    let right = checkbox.x.saturating_sub(unit(screen, 8)).max(row.x);
    let label = Region {
        x: (row.x + unit(screen, 20)).min(right),
        right,
        ..row
    };
    ui::text_left(screen, label, text, ROW_SIZE, pixels);
    ui::checkbox(screen, checkbox, checked, pixels);
    if pressed {
        let inset = unit(screen, 8);
        Button::square(row)
            .with_feedback(row.inset_x(inset))
            .paint_pressed(screen, pixels);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Select {
    pub field: Region,
    pub list: Region,
    height: usize,
}

impl Select {
    pub fn new(screen: Screen, panel: Region, field: Region, count: usize) -> Self {
        let gap = unit(screen, 2);
        let below = panel.bottom.saturating_sub(field.bottom + gap);
        let above = field.y.saturating_sub(panel.y + gap);
        let preferred = unit(screen, DROPDOWN_ROW_H);
        let upward = below < preferred * count && above > below;
        let space = if upward { above } else { below };
        let height = preferred.min(space / count.max(1));
        let y = if upward {
            field.y - gap - height * count
        } else {
            (field.bottom + gap).min(panel.bottom)
        };
        let list = Region {
            y,
            bottom: y + height * count,
            ..field
        };
        Self {
            field,
            list,
            height,
        }
    }

    pub fn row(self, index: usize) -> Region {
        let y = self.list.y + self.height * index;
        Region {
            y,
            bottom: y + self.height,
            ..self.list
        }
    }

    pub fn hit(self, x: usize, y: usize) -> Option<usize> {
        self.list
            .contains(x, y)
            .then(|| (y - self.list.y) / self.height)
    }

    pub fn paint_field(
        self,
        screen: Screen,
        label: &str,
        open: bool,
        pressed: bool,
        pixels: &mut [u8],
    ) {
        let field = self.field;
        ui::fill(screen, field, pixels, 255);
        let right = field.right.saturating_sub(unit(screen, 44)).max(field.x);
        let text = Region {
            x: (field.x + unit(screen, 14)).min(right),
            right,
            ..field
        };
        ui::text_left(screen, text, label, ROW_SIZE, pixels);
        let arrow_right = field.right - unit(screen, 16).min(field.width() / 2);
        let arrow_width = unit(screen, 18)
            .min(arrow_right - field.x)
            .min(field.height());
        let arrow_left = arrow_right.saturating_sub(arrow_width).max(field.x);
        let center_x = (arrow_left + arrow_right) / 2;
        let center_y = (field.y + field.bottom) / 2;
        let half = arrow_width / 3;
        let thick = unit(screen, 2).max(1);
        let top = center_y.saturating_sub(half / 2);
        let bottom = center_y + half / 2;
        let (base, tip) = if open { (bottom, top) } else { (top, bottom) };
        draw_diagonal(
            screen,
            (center_x.saturating_sub(half), base),
            (center_x, tip),
            thick,
            pixels,
        );
        draw_diagonal(
            screen,
            (center_x, tip),
            (center_x + half, base),
            thick,
            pixels,
        );
        ui::border_thick(screen, field, pixels, if open { 3 } else { 2 });
        if pressed {
            Button::square(field).paint_pressed(screen, pixels);
        }
    }

    pub fn paint_list<'a>(
        self,
        screen: Screen,
        panel: Region,
        rows: impl Iterator<Item = (&'a str, bool)>,
        pixels: &mut [u8],
    ) {
        if self.height == 0 {
            return;
        }
        ui::paint_shadow(screen, self.list, panel, pixels);
        for (index, (label, inverted)) in rows.take(self.list.height() / self.height).enumerate() {
            paint_row(screen, self.row(index), label, inverted, pixels);
        }
        ui::border(screen, self.list, pixels);
    }
}

fn paint_row(screen: Screen, region: Region, label: &str, inverted: bool, pixels: &mut [u8]) {
    ui::fill(screen, region, pixels, 255);
    let text_region = region.inset_x(unit(screen, 14));
    ui::text_left(screen, text_region, label, ROW_SIZE, pixels);
    if inverted {
        Button::square(region).paint_pressed(screen, pixels);
    }
    let line = unit(screen, 1).max(1);
    if region.height() >= line {
        ui::fill(
            screen,
            Region {
                x: region.x + unit(screen, 8),
                y: region.bottom - line,
                right: region.right.saturating_sub(unit(screen, 8)),
                bottom: region.bottom,
            },
            pixels,
            if inverted { 255 } else { 160 },
        );
    }
}

pub(crate) struct Slider {
    track: Region,
    count: usize,
    side: usize,
    first: usize,
    span: usize,
}

impl Slider {
    pub fn new(screen: Screen, track: Region, count: usize) -> Self {
        let end = track.right.saturating_sub(1);
        let side = unit(screen, 26)
            .max(1)
            .min(track.width())
            .min(track.height());
        let first = track.x.saturating_add(side / 2).min(end);
        let last = end.saturating_sub(side / 2).max(first);

        Self {
            track,
            count: count.max(1),
            side,
            first,
            span: last - first,
        }
    }

    pub fn index(&self, x: usize) -> usize {
        let offset = x.saturating_sub(self.first).min(self.span);
        ((offset as f32 / self.span.max(1) as f32) * (self.count - 1) as f32).round() as usize
    }

    pub fn thumb(&self, index: usize) -> Region {
        let Self {
            track,
            side,
            first,
            span,
            count,
        } = *self;
        let offset = if count <= 1 {
            0
        } else {
            span * index.min(count - 1) / (count - 1)
        };
        let center = first + offset;
        let center_y = (track.y + track.bottom) / 2;
        Region {
            x: center.saturating_sub(side / 2).max(track.x),
            y: center_y.saturating_sub(side / 2).max(track.y),
            right: (center.saturating_add(side - side / 2)).min(track.right),
            bottom: (center_y.saturating_add(side - side / 2)).min(track.bottom),
        }
    }

    pub fn paint(&self, screen: Screen, selected: usize, pressed: bool, pixels: &mut [u8]) {
        let track = self.track;
        if track.width() == 0 || track.height() == 0 {
            return;
        }
        let center_y = (track.y + track.bottom) / 2;
        let thickness = unit(screen, 3).max(1).min(track.height());
        ui::fill(
            screen,
            Region {
                x: track.x,
                y: center_y.saturating_sub(thickness / 2),
                right: track.right,
                bottom: center_y.saturating_add(thickness - thickness / 2),
            },
            pixels,
            0,
        );
        let tick_w = unit(screen, 2).max(1);
        for index in 0..self.count {
            if index == selected {
                continue;
            }
            let center_x = self.thumb(index).center().0;
            ui::fill(
                screen,
                Region {
                    x: center_x.saturating_sub(tick_w / 2).max(track.x),
                    y: center_y.saturating_sub(unit(screen, 5)).max(track.y),
                    right: center_x
                        .saturating_add(tick_w - tick_w / 2)
                        .min(track.right),
                    bottom: center_y.saturating_add(unit(screen, 5)).min(track.bottom),
                },
                pixels,
                0,
            );
        }
        let thumb = self.thumb(selected);
        if pressed {
            ui::fill(screen, thumb, pixels, 255);
            ui::border_thick(screen, thumb, pixels, 2);
        } else {
            ui::fill(screen, thumb, pixels, 0);
        }
    }
}

#[test]
fn select_fits_the_parent_and_hits_the_painted_rows_in_both_directions() {
    for (w, h) in [(600, 800), (757, 1023), (1264, 1680), (1440, 1920)] {
        let screen = Screen::new(w, h);
        let panel = Region {
            x: w / 4,
            right: w * 3 / 4,
            y: h / 4,
            bottom: h * 3 / 4,
        };
        let height = unit(screen, 46);
        for y in [panel.y, panel.bottom - height] {
            let field = Region {
                y,
                bottom: y + height,
                ..panel
            };
            let select = Select::new(screen, panel, field, 2);
            assert!(select.list.y >= panel.y && select.list.bottom <= panel.bottom);
            assert!(select.list.bottom <= field.y || select.list.y >= field.bottom);
            let mut pixels = vec![255; w * h];
            select.paint_list(
                screen,
                panel,
                [("First", false), ("Second", true)].into_iter(),
                &mut pixels,
            );
            for i in 0..2 {
                let row = select.row(i);
                assert_eq!(select.hit(row.x, row.y), Some(i));
                assert_eq!(select.hit(row.right - 1, row.bottom - 1), Some(i));
                assert!(row.rows(w).any(|range| pixels[range].contains(&0)));
            }
            assert_eq!(select.hit(field.x, field.y), None);
        }
    }
}

#[test]
fn slider_stops_round_trip_and_clamp_at_both_edges() {
    for (width, height) in [(758, 1024), (1264, 1680), (1440, 1920)] {
        let screen = Screen::new(width, height);
        let track = Region {
            x: 25,
            y: 100,
            right: 25 + unit(screen, 352),
            bottom: 100 + unit(screen, 64),
        };
        for count in [1, 2, 5, 16] {
            let slider = Slider::new(screen, track, count);
            for index in 0..count {
                assert_eq!(slider.index(slider.thumb(index).center().0), index);
            }
            assert_eq!(slider.index(0), 0);
            assert_eq!(slider.index(usize::MAX), count - 1);
        }
    }
}
