//! Draft settings are independent of the game until Start Game is tapped.
use super::*;
use crate::keyboard::Output;
use crate::ui::{self, Button, DialogFrame, unit};

#[cfg_attr(
    any(feature = "preview", feature = "kobo"),
    derive(serde::Serialize, serde::Deserialize)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TimeControl {
    pub enabled: bool,
    pub minutes: u8,
    pub increment: u8,
}

impl Default for TimeControl {
    fn default() -> Self {
        Self {
            enabled: false,
            minutes: 10,
            increment: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetupHit {
    Close,
    Toggle,
    Side(Side),
    Field(Field),
    Minutes(bool),
    Increment(bool),
    Start,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    White,
    Random,
    Black,
}

impl Side {
    const ALL: [Self; 3] = [Self::White, Self::Random, Self::Black];

    pub(super) fn flipped(self, now: Instant) -> bool {
        match self {
            Self::White => false,
            Self::Black => true,
            Self::Random => {
                use std::hash::{BuildHasher, RandomState};
                RandomState::new().hash_one(now) & 1 != 0
            }
        }
    }
}

impl TimeControl {
    pub(super) fn initial(self) -> Duration {
        if self.enabled {
            Duration::from_secs(u64::from(self.minutes) * 60)
        } else {
            Duration::ZERO
        }
    }

    pub(super) fn valid(self) -> bool {
        (1..=180).contains(&self.minutes) && self.increment <= 180
    }

    pub(super) fn adjust(&mut self, hit: SetupHit) {
        let (value, up) = match hit {
            SetupHit::Toggle => {
                self.enabled = !self.enabled;
                return;
            }
            SetupHit::Minutes(up) => (&mut self.minutes, up),
            SetupHit::Increment(up) => (&mut self.increment, up),
            _ => return,
        };
        *value = if up {
            value.saturating_add(1)
        } else {
            value.saturating_sub(1)
        };
    }

    fn can_adjust(self, hit: SetupHit) -> bool {
        let mut next = self;
        next.adjust(hit);
        next != self && next.valid()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Minutes,
    Increment,
}

impl Field {
    fn index(self) -> usize {
        usize::from(self == Self::Increment)
    }

    fn value(self, control: TimeControl) -> u8 {
        match self {
            Self::Minutes => control.minutes,
            Self::Increment => control.increment,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Selected,
    Empty,
    Digits(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub control: TimeControl,
    pub side: Side,
    edit: Option<(Field, Entry)>,
}

impl Draft {
    pub fn new(control: TimeControl, flipped: bool) -> Self {
        Self {
            control,
            side: if flipped { Side::Black } else { Side::White },
            edit: None,
        }
    }

    pub fn focus(self) -> Option<Field> {
        self.edit.map(|(field, _)| field)
    }

    fn entry(self, field: Field) -> Option<Entry> {
        self.edit
            .filter(|(active, _)| *active == field)
            .map(|(_, entry)| entry)
    }

    pub fn value(self) -> Option<TimeControl> {
        let mut control = self.control;
        match self.edit {
            Some((_, Entry::Empty)) => return None,
            Some((field, Entry::Digits(n))) => {
                let n = u8::try_from(n).ok()?;
                match field {
                    Field::Minutes => control.minutes = n,
                    Field::Increment => control.increment = n,
                }
            }
            _ => {}
        }
        control.valid().then_some(control)
    }

    pub fn cancel_edit(&mut self) -> bool {
        self.edit.take().is_some()
    }

    fn commit(&mut self) {
        if let Some(control) = self.value() {
            self.control = control;
        }
        self.edit = None;
    }

    pub fn adjust(&mut self, hit: SetupHit) {
        match hit {
            SetupHit::Side(side) => self.side = side,
            SetupHit::Field(field) if self.focus() == Some(field) => self.commit(),
            SetupHit::Field(field) => {
                self.commit();
                self.edit = Some((field, Entry::Selected));
            }
            _ => {
                self.commit();
                self.control.adjust(hit);
            }
        }
    }

    pub fn input(&mut self, output: Output) {
        let Some((_, entry)) = &mut self.edit else {
            return;
        };
        match output {
            Output::Char(ch) => {
                let old = match *entry {
                    Entry::Digits(n) => n,
                    _ => 0,
                };
                if old < 100 {
                    *entry = Entry::Digits(old * 10 + u16::from(ch as u8 - b'0'));
                }
            }
            Output::Backspace => {
                *entry = match *entry {
                    Entry::Digits(n) if n >= 10 => Entry::Digits(n / 10),
                    _ => Entry::Empty,
                }
            }
            Output::Done => self.commit(),
            Output::Changed | Output::Ignored => {}
        }
    }

    pub fn label(self) -> &'static str {
        use crate::session::Speed;
        let Some(control) = self.value() else {
            return if self.focus() == Some(Field::Minutes) {
                "Enter 1 to 180 minutes"
            } else {
                "Enter 0 to 180 seconds"
            };
        };
        if !control.enabled {
            return "Start Game";
        }
        match Speed::from_clock(u32::from(control.minutes) * 60, control.increment.into()) {
            Speed::UltraBullet => "Start UltraBullet Game",
            Speed::Bullet => "Start Bullet Game",
            Speed::Blitz => "Start Blitz Game",
            Speed::Rapid => "Start Rapid Game",
            Speed::Classical => "Start Classical Game",
        }
    }

    pub fn row_changed(self, other: Self, field: Field) -> bool {
        self.entry(field) != other.entry(field)
            || field.value(self.control) != field.value(other.control)
    }
}

pub(super) struct Layout {
    pub frame: DialogFrame,
    pub toggle: Region,
    pub rows: [Region; 2],
    side_row: Region,
    pub start: Region,
    draft: Draft,
    screen: Screen,
}

impl Layout {
    pub fn new(s: Screen, draft: Draft) -> Self {
        let side = if draft.control.enabled { 328 } else { 152 };
        let side_height = 112;
        let start = side + side_height + 24;
        let frame = DialogFrame::centered(
            s,
            crate::navigation::content_bounds(s),
            ui::DEFAULT_WIDTH,
            start + 100,
        );
        let inner = frame.panel.inset_x(unit(s, 32));
        let row = |top, height| Region {
            y: (inner.y + unit(s, top)).min(inner.bottom),
            bottom: (inner.y + unit(s, top + height)).min(inner.bottom),
            ..inner
        };
        Self {
            frame,
            toggle: row(72, 72),
            rows: [row(152, 72), row(240, 72)],
            side_row: row(side, side_height),
            start: row(start, 72),
            draft,
            screen: s,
        }
    }

    pub fn side_button(&self, side: Side) -> Region {
        let row = self.side_row;
        let left = (row.x + unit(self.screen, 160)).min(row.right);
        let gap = unit(self.screen, 8).min((row.right - left) / 3);
        let edge = |i| left + (row.right - left + gap) * i / 3;
        Region {
            x: edge(side as usize),
            right: edge(side as usize + 1) - gap,
            ..row
        }
    }

    fn stepper(&self, index: usize, up: bool) -> Region {
        let row = self.rows[index];
        let right = row
            .right
            .saturating_sub(unit(self.screen, if up { 0 } else { 208 }))
            .max(row.x);
        Region {
            x: right.saturating_sub(unit(self.screen, 72)).max(row.x),
            right,
            ..row
        }
    }

    fn field(&self, i: usize) -> Region {
        let gap = unit(self.screen, 12);
        let plus = self.stepper(i, true);
        let right = plus.x.saturating_sub(gap).max(self.rows[i].x);
        Region {
            x: (self.stepper(i, false).right + gap).min(right),
            right,
            ..self.rows[i]
        }
    }

    pub fn button(&self, hit: SetupHit) -> Option<Button> {
        let s = self.screen;
        let target = match hit {
            SetupHit::Close => {
                let close = self.frame.close;
                return Some(Button::square(close.target).with_feedback(close.feedback));
            }
            SetupHit::Side(side) => self.side_button(side),
            SetupHit::Toggle => {
                let row = self.toggle;
                return Some(Button::square(row).with_feedback(row.inset_x(unit(s, 8))));
            }
            SetupHit::Start => self.draft.value().map(|_| self.start)?,
            SetupHit::Field(field) => self
                .draft
                .control
                .enabled
                .then(|| self.field(field.index()))?,
            SetupHit::Minutes(up) | SetupHit::Increment(up) => {
                if !self.draft.control.enabled
                    || !self
                        .draft
                        .value()
                        .unwrap_or(self.draft.control)
                        .can_adjust(hit)
                {
                    return None;
                }
                self.stepper(usize::from(matches!(hit, SetupHit::Increment(_))), up)
            }
        };
        Some(Button::square(target))
    }

    pub fn hit(&self, x: usize, y: usize) -> (Hit, Option<Region>) {
        use SetupHit::{Close, Increment, Minutes, Start, Toggle};
        for hit in [
            Close,
            Toggle,
            SetupHit::Side(Side::White),
            SetupHit::Side(Side::Random),
            SetupHit::Side(Side::Black),
            Start,
            SetupHit::Field(Field::Minutes),
            SetupHit::Field(Field::Increment),
            Minutes(false),
            Minutes(true),
            Increment(false),
            Increment(true),
        ] {
            if let Some(button) = self.button(hit)
                && button.target.contains(x, y)
            {
                return (Hit::Setup(hit), Some(button.target));
            }
        }
        (Hit::Outside, None)
    }

    pub fn paint(&self, dark: bool, p: &mut [u8]) {
        let s = self.screen;
        self.frame.paint(s, "New Game", Some(10), p);
        ui::form::checkbox_row(
            s,
            self.toggle,
            "Time control",
            self.draft.control.enabled,
            false,
            p,
        );
        if self.draft.control.enabled {
            self.paint_row(Field::Minutes, p);
            self.paint_row(Field::Increment, p);
        }
        let row = self.side_row;
        ui::text_left(s, row.inset_x(unit(s, 20)), "Side", 30, p);
        for side in Side::ALL {
            self.paint_side(side, dark, p);
        }
        self.paint_start(p);
    }

    pub fn paint_side(&self, side: Side, dark: bool, p: &mut [u8]) {
        let s = self.screen;
        let area = self.side_button(side);
        let selected = self.draft.side == side;
        ui::fill(s, area, p, if selected { 176 } else { 255 });
        ui::border_thick(s, area, p, if selected { 5 } else { 2 });
        let split = (area.y + unit(s, 66)).min(area.bottom);
        render::side_king(
            s,
            Region {
                y: (area.y + unit(s, 6)).min(split),
                bottom: split,
                ..area
            },
            side,
            dark,
            p,
        );
        let label = match side {
            Side::White => "White",
            Side::Random => "Random",
            Side::Black => "Black",
        };
        ui::text(s, Region { y: split, ..area }, label, 28, p);
    }

    pub fn paint_start(&self, p: &mut [u8]) {
        let s = self.screen;
        ui::fill(s, self.start, p, 255);
        if self.draft.value().is_none() {
            ui::text(s, self.start, self.draft.label(), 30, p);
        } else {
            dialog::paint_action(
                s,
                self.start,
                dialog::Action::new(self.draft.label(), dialog::ActionStyle::Primary),
                false,
                p,
            );
        }
    }

    pub fn paint_row(&self, field: Field, p: &mut [u8]) {
        let s = self.screen;
        let i = field.index();
        let row = self.rows[i];
        let (label, action): (_, fn(bool) -> SetupHit) = match field {
            Field::Minutes => ("Minutes per side", SetupHit::Minutes),
            Field::Increment => ("Increment in seconds", SetupHit::Increment),
        };
        ui::fill(s, row, p, 255);
        let minus = self.stepper(i, false);
        let plus = self.stepper(i, true);
        ui::text_left(
            s,
            Region {
                x: (row.x + unit(s, 20)).min(minus.x),
                right: minus.x,
                ..row
            },
            label,
            30,
            p,
        );
        let area = self.field(i);
        let edit = self.draft.entry(field);
        let number = match edit {
            Some(Entry::Digits(n)) => n.to_string(),
            Some(Entry::Empty) => String::new(),
            _ => field.value(self.draft.control).to_string(),
        };
        ui::border_thick(s, area, p, if edit.is_some() { 5 } else { 2 });
        ui::text(s, area, &number, 36, p);
        if edit == Some(Entry::Selected) {
            ui::invert(s, area, p);
        }
        for (up, r) in [(false, minus), (true, plus)] {
            ui::border(s, r, p);
            let (x, y) = r.center();
            let half = unit(s, 14).min(r.width() / 2).min(r.height() / 2);
            let stroke = unit(s, 2).max(1).min(half);
            let ink = if self
                .draft
                .value()
                .unwrap_or(self.draft.control)
                .can_adjust(action(up))
            {
                0
            } else {
                160
            };
            ui::fill(
                s,
                Region {
                    x: x - half,
                    right: x + half,
                    y: y - stroke,
                    bottom: y + stroke,
                },
                p,
                ink,
            );
            if up {
                ui::fill(
                    s,
                    Region {
                        x: x - stroke,
                        right: x + stroke,
                        y: y - half,
                        bottom: y + half,
                    },
                    p,
                    ink,
                );
            }
        }
    }
}
