//! Shared grayscale on-screen keyboard for portrait e-readers and the dev tools.
//! Every printable ASCII character plus space is reachable across its pages.
use crate::ui;
use crate::{Region, Screen};

const KEY_HEIGHT: usize = 82;
const GAP: usize = 10;
const COLUMNS: usize = 10;
const ROWS: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Letters,
    Numbers,
    Symbols,
    NumberPad,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shift {
    Off,
    Once,
    Locked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Char(char),
    Shift,
    Backspace,
    Page(Page),
    Space,
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Output {
    Char(char),
    Backspace,
    Done,
    Changed,
    Ignored,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Keyboard {
    page: Page,
    shift: Shift,
}

/// The keyboard sits above the bottom edge independently of the focused field.
pub struct Panel {
    keyboard: Keyboard,
    screen: Screen,
    pub bounds: Region,
    keys: Region,
}

impl Panel {
    pub fn hit(&self, x: usize, y: usize) -> Option<(Key, Region)> {
        self.keyboard
            .keys(self.screen, self.keys)
            .find(|(_, r)| r.contains(x, y))
    }

    pub fn key_region(&self, key: Key) -> Option<Region> {
        self.keyboard.key_region(self.screen, self.keys, key)
    }

    pub fn paint(&self, pixels: &mut [u8]) {
        let s = self.screen;
        ui::fill(s, self.bounds, pixels, 255);
        ui::fill(
            s,
            Region {
                bottom: (self.bounds.y + ui::unit(s, 2).max(1)).min(self.bounds.bottom),
                ..self.bounds
            },
            pixels,
            0,
        );
        self.keyboard.paint(s, self.keys, pixels);
    }
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            page: Page::Letters,
            shift: Shift::Off,
        }
    }
}

#[derive(Debug)]
struct Slot {
    key: Key,
    span: u8,
}

const fn c(ch: char) -> Slot {
    Slot {
        key: Key::Char(ch),
        span: 1,
    }
}

const fn s(key: Key, span: u8) -> Slot {
    Slot { key, span }
}

const LETTERS: &[&[Slot]] = &[
    &[
        c('q'),
        c('w'),
        c('e'),
        c('r'),
        c('t'),
        c('y'),
        c('u'),
        c('i'),
        c('o'),
        c('p'),
    ],
    &[
        c('a'),
        c('s'),
        c('d'),
        c('f'),
        c('g'),
        c('h'),
        c('j'),
        c('k'),
        c('l'),
    ],
    &[
        s(Key::Shift, 1),
        c('z'),
        c('x'),
        c('c'),
        c('v'),
        c('b'),
        c('n'),
        c('m'),
        s(Key::Backspace, 1),
    ],
    &[
        s(Key::Char('@'), 2),
        s(Key::Char('.'), 2),
        s(Key::Char('_'), 2),
        s(Key::Char('-'), 2),
        s(Key::Char('+'), 2),
    ],
    &[
        s(Key::Page(Page::Numbers), 2),
        s(Key::Space, 5),
        s(Key::Done, 3),
    ],
];

const NUMBER_PAD: &[&[Slot]] = &[
    &[c('1'), c('2'), c('3')],
    &[c('4'), c('5'), c('6')],
    &[c('7'), c('8'), c('9')],
    &[s(Key::Backspace, 1), c('0'), s(Key::Done, 1)],
];

const NUMBERS: &[&[Slot]] = &[
    &[
        c('1'),
        c('2'),
        c('3'),
        c('4'),
        c('5'),
        c('6'),
        c('7'),
        c('8'),
        c('9'),
        c('0'),
    ],
    &[
        c('@'),
        c('#'),
        c('$'),
        c('%'),
        c('&'),
        c('*'),
        c('('),
        c(')'),
        c('-'),
        c('+'),
    ],
    &[
        c('.'),
        c(','),
        c('_'),
        c('/'),
        c(':'),
        c(';'),
        c('='),
        c('?'),
        c('!'),
        c('\''),
    ],
    &[
        c('"'),
        c('<'),
        c('>'),
        c('['),
        c('\\'),
        c(']'),
        c('^'),
        c('`'),
        c('{'),
        c('}'),
    ],
    &[
        s(Key::Page(Page::Letters), 2),
        s(Key::Space, 2),
        s(Key::Page(Page::Symbols), 2),
        s(Key::Backspace, 2),
        s(Key::Done, 2),
    ],
];

const SYMBOLS: &[&[Slot]] = &[
    &[
        c('!'),
        c('@'),
        c('#'),
        c('$'),
        c('%'),
        c('^'),
        c('&'),
        c('*'),
    ],
    &[
        c('('),
        c(')'),
        c('-'),
        c('_'),
        c('='),
        c('+'),
        c('['),
        c(']'),
    ],
    &[
        c('{'),
        c('}'),
        c('\\'),
        c('|'),
        c(';'),
        c(':'),
        c('\''),
        c('"'),
    ],
    &[
        c(','),
        c('.'),
        c('<'),
        c('>'),
        c('/'),
        c('?'),
        c('~'),
        c('`'),
    ],
    &[
        s(Key::Page(Page::Letters), 2),
        s(Key::Space, 2),
        s(Key::Page(Page::Numbers), 2),
        s(Key::Backspace, 2),
        s(Key::Done, 2),
    ],
];

fn rows(page: Page) -> &'static [&'static [Slot]] {
    match page {
        Page::Letters => LETTERS,
        Page::Numbers => NUMBERS,
        Page::Symbols => SYMBOLS,
        Page::NumberPad => NUMBER_PAD,
    }
}

#[derive(Clone, Copy)]
struct Metrics {
    gap: usize,
    cell: usize,
    row_height: usize,
}

fn layout(screen: Screen, area: Region, page: Page) -> Option<Metrics> {
    let columns = if page == Page::NumberPad { 3 } else { COLUMNS };
    let count = rows(page).len();
    let gap = ui::unit(screen, GAP);
    let cell = area.width().saturating_sub(gap * (columns - 1)) / columns;
    let row_height = area.height().saturating_sub(gap * (count - 1)) / count;
    (cell > 0 && row_height > 0).then_some(Metrics {
        gap,
        cell,
        row_height,
    })
}

impl Keyboard {
    pub const fn number_pad() -> Self {
        Self {
            page: Page::NumberPad,
            shift: Shift::Off,
        }
    }

    pub fn height(screen: Screen) -> usize {
        ui::unit(screen, ROWS * KEY_HEIGHT + (ROWS - 1) * GAP)
    }

    pub fn panel(self, screen: Screen) -> Panel {
        let content = screen.content_bounds();
        let inset = ui::unit(screen, 20);
        // Keep the panel height stable across pages and leave room for the form.
        let height = (Self::height(screen) + 2 * inset).min(content.height() * 3 / 10);
        let bounds = Region {
            y: content.bottom - height,
            ..content
        };
        let inset = inset.min(height / 2);
        let keys = Region {
            y: bounds.y + inset,
            bottom: bounds.bottom - inset,
            ..bounds.inset_x(inset)
        };
        Panel {
            keyboard: self,
            screen,
            bounds,
            keys,
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    fn keys(&self, screen: Screen, area: Region) -> impl Iterator<Item = (Key, Region)> {
        layout(screen, area, self.page)
            .into_iter()
            .flat_map(move |metrics| {
                rows(self.page)
                    .iter()
                    .enumerate()
                    .flat_map(move |(index, row)| {
                        let total = row.iter().map(|slot| usize::from(slot.span)).sum();
                        let mut col = 0;
                        row.iter().map(move |slot| {
                            let span = usize::from(slot.span);
                            let region = row_region(area, index, col, span, total, metrics);
                            col += span;
                            (slot.key, region)
                        })
                    })
            })
    }

    pub fn hit(&self, screen: Screen, area: Region, x: usize, y: usize) -> Option<Key> {
        self.keys(screen, area)
            .find_map(|(key, r)| r.contains(x, y).then_some(key))
    }

    pub fn key_region(&self, screen: Screen, area: Region, key: Key) -> Option<Region> {
        self.keys(screen, area)
            .find_map(|(candidate, r)| (candidate == key).then_some(r))
    }

    pub fn press(&mut self, key: Key) -> Output {
        if self.page == Page::NumberPad
            && !matches!(key, Key::Char('0'..='9') | Key::Backspace | Key::Done)
        {
            return Output::Ignored;
        }
        match key {
            Key::Char(ch) => {
                if ch.is_ascii_alphabetic() && self.shift != Shift::Off {
                    let shifted = ch.to_ascii_uppercase();
                    if self.shift == Shift::Once {
                        self.shift = Shift::Off;
                    }
                    Output::Char(shifted)
                } else {
                    Output::Char(ch)
                }
            }
            Key::Shift => {
                self.shift = match self.shift {
                    Shift::Off => Shift::Once,
                    Shift::Once => Shift::Locked,
                    Shift::Locked => Shift::Off,
                };
                Output::Changed
            }
            Key::Backspace => Output::Backspace,
            Key::Page(page) => {
                self.page = page;
                Output::Changed
            }
            Key::Space => Output::Char(' '),
            Key::Done => Output::Done,
        }
    }

    /// Region that changed when moving between two keyboard states.
    pub fn changed_region(&self, old: &Self, area: Region) -> Option<Region> {
        (self != old).then_some(area)
    }

    pub fn paint(&self, screen: Screen, area: Region, pixels: &mut [u8]) {
        let pad = self.page == Page::NumberPad;
        for (key, region) in self.keys(screen, area) {
            if !ui::visible(region) {
                continue;
            }
            ui::border(screen, region, pixels);
            let shifted = self.shift != Shift::Off;
            match key {
                Key::Char(ch) => {
                    let ch = if shifted && ch.is_ascii_alphabetic() {
                        ch.to_ascii_uppercase()
                    } else {
                        ch
                    };
                    let mut buffer = [0u8; 4];
                    ui::text(
                        screen,
                        region,
                        ch.encode_utf8(&mut buffer),
                        if pad {
                            44
                        } else if ch.is_ascii_alphabetic() {
                            32
                        } else {
                            30
                        },
                        pixels,
                    );
                }
                Key::Shift => {
                    ui::text(
                        screen,
                        region,
                        if self.shift == Shift::Locked {
                            "Caps"
                        } else {
                            "Shift"
                        },
                        24,
                        pixels,
                    );
                    if shifted {
                        ui::Button::square(region).paint_pressed(screen, pixels);
                    }
                }
                Key::Backspace => {
                    ui::text(screen, region, "Del", if pad { 32 } else { 24 }, pixels);
                }
                Key::Page(target) => {
                    let label = match target {
                        Page::Letters => "ABC",
                        Page::Numbers => "?123",
                        Page::Symbols => "#+=",
                        Page::NumberPad => "123",
                    };
                    ui::text(screen, region, label, 24, pixels);
                }
                Key::Space => {
                    ui::text(screen, region, "Space", 24, pixels);
                }
                Key::Done => {
                    ui::text(screen, region, "Done", if pad { 32 } else { 26 }, pixels);
                }
            }
        }
    }
}

fn row_region(
    area: Region,
    row_index: usize,
    col: usize,
    span: usize,
    total: usize,
    metrics: Metrics,
) -> Region {
    let gap = metrics.gap;
    let row_width = total * metrics.cell + (total - 1) * gap;
    let offset = area.x + (area.width().saturating_sub(row_width)) / 2;
    let x = offset + col * (metrics.cell + gap);
    let y = area.y + row_index * (metrics.row_height + gap);
    let width = span * metrics.cell + (span - 1) * gap;
    Region {
        x,
        y,
        right: (x + width).min(area.right),
        bottom: (y + metrics.row_height).min(area.bottom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_printable_ascii_character_is_reachable() {
        let mut produced = std::collections::BTreeSet::new();
        produced.insert(' ');
        for (page, shift) in [
            (Page::Letters, Shift::Off),
            (Page::Letters, Shift::Locked),
            (Page::Numbers, Shift::Off),
            (Page::Symbols, Shift::Off),
        ] {
            for row in rows(page) {
                for slot in row.iter() {
                    if let Key::Char(ch) = slot.key {
                        let mut keyboard = Keyboard { page, shift };
                        if let Output::Char(out) = keyboard.press(Key::Char(ch)) {
                            produced.insert(out);
                        }
                    }
                }
            }
        }
        for ch in ' '..='~' {
            assert!(produced.contains(&ch), "missing {ch:?}");
        }
        assert_eq!(produced.len(), 95);
    }

    #[test]
    fn shift_cycles_one_shot_caps_and_off() {
        let mut keyboard = Keyboard::default();
        let a = Key::Char('a');
        assert_eq!(keyboard.press(a), Output::Char('a'));
        assert_eq!(keyboard.press(Key::Shift), Output::Changed); // Once
        assert_eq!(keyboard.press(a), Output::Char('A'));
        assert_eq!(keyboard.press(a), Output::Char('a')); // consumed
        assert_eq!(keyboard.press(Key::Shift), Output::Changed); // Once
        assert_eq!(keyboard.press(Key::Shift), Output::Changed); // Locked
        assert_eq!(keyboard.press(a), Output::Char('A'));
        assert_eq!(keyboard.press(a), Output::Char('A'));
        assert_eq!(keyboard.press(Key::Shift), Output::Changed); // Off
        assert_eq!(keyboard.press(a), Output::Char('a'));
    }

    #[test]
    fn number_pad_only_accepts_digits_delete_and_done() {
        let mut pad = Keyboard::number_pad();
        for digit in '0'..='9' {
            assert_eq!(pad.press(Key::Char(digit)), Output::Char(digit));
        }
        for key in [
            Key::Char('x'),
            Key::Char('.'),
            Key::Space,
            Key::Page(Page::Letters),
            Key::Shift,
        ] {
            assert_eq!(pad.press(key), Output::Ignored);
        }
        assert_eq!(pad.page(), Page::NumberPad);
        assert_eq!(pad.press(Key::Backspace), Output::Backspace);
        assert_eq!(pad.press(Key::Done), Output::Done);
    }

    #[test]
    fn keys_fill_the_area_without_overlap_and_hit() {
        for (width, height) in [(1264, 1680), (1072, 1448)] {
            let screen = Screen::new(width, height);
            for (page, shift) in [
                (Page::Letters, Shift::Off),
                (Page::Numbers, Shift::Off),
                (Page::Symbols, Shift::Off),
                (Page::NumberPad, Shift::Off),
            ] {
                let keyboard = Keyboard { page, shift };
                let area = Region {
                    x: 40,
                    y: 100,
                    right: width - 40,
                    bottom: 100 + Keyboard::height(screen),
                };
                let mut regions: Vec<Region> = Vec::new();
                for row in rows(page) {
                    for slot in row.iter() {
                        let region = keyboard.key_region(screen, area, slot.key).unwrap();
                        assert!(area.contains(region.center().0, region.center().1));
                        assert_eq!(
                            keyboard.hit(screen, area, region.center().0, region.center().1),
                            Some(slot.key)
                        );
                        for other in &regions {
                            let overlap_x = region.x.max(other.x) < region.right.min(other.right);
                            let overlap_y = region.y.max(other.y) < region.bottom.min(other.bottom);
                            assert!(!(overlap_x && overlap_y), "{screen:?} {page:?} {slot:?}");
                        }
                        regions.push(region);
                    }
                }
            }
        }
    }
}
