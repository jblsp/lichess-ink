//! Global preferences. Device adapters supply a theme only for a device-wide setting.
use crate::{
    Navigation, Point, Region, Screen,
    ui::{self, DialogFrame, form::Select, unit},
};

#[cfg(test)]
mod tests;

pub(crate) const TITLE: &str = "Preferences";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    #[default]
    System,
}

impl Theme {
    fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "System",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Preferences {
    mode: Theme,
    system_dark: Option<bool>,
    pub dialog: Option<Dialog>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Dialog {
    about: bool,
    pub expanded: bool,
    pub pressed: Option<Hit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    Close,
    Display,
    About,
    Field,
    Mode(Theme),
}

impl Navigation {
    /// None means the adapter cannot supply a device-wide theme.
    pub fn set_system_dark(&mut self, dark: Option<bool>) {
        if self.prefs.system_dark.is_some() != dark.is_some() {
            if let Some(dialog) = &mut self.prefs.dialog {
                *dialog = Dialog::default();
            }
            self.input_revision = self.input_revision.wrapping_add(1);
        }
        self.prefs.system_dark = dark;
    }

    pub fn theme(&self) -> Theme {
        self.prefs.mode()
    }

    pub fn set_theme(&mut self, mode: Theme) {
        if self.prefs.modes().contains(&mode) {
            self.prefs.mode = mode;
        }
    }

    pub fn preferences_open(&self) -> bool {
        self.prefs.dialog.is_some()
    }
}

impl Preferences {
    fn modes(self) -> &'static [Theme] {
        use Theme::*;
        if self.system_dark.is_some() {
            &[Dark, Light, System]
        } else {
            &[Dark, Light]
        }
    }

    fn mode(self) -> Theme {
        match self.mode {
            Theme::System if self.system_dark.is_none() => Theme::Light,
            mode => mode,
        }
    }

    pub fn dark(self) -> bool {
        match self.mode() {
            Theme::System => self.system_dark.unwrap_or(false),
            Theme::Dark => true,
            Theme::Light => false,
        }
    }

    pub fn bounds(self, s: Screen) -> Option<Region> {
        self.dialog.map(|_| Layout::new(s, self).frame.bounds)
    }

    pub fn hit(self, s: Screen, (x, y): Point) -> Option<(Hit, Region)> {
        let dialog = self.dialog?;
        let layout = Layout::new(s, self);
        let close = layout.frame.close.target;
        if close.contains(x, y) {
            return Some((Hit::Close, close));
        }
        if dialog.about {
            return layout
                .tab
                .contains(x, y)
                .then_some((Hit::Display, layout.tab));
        }
        if layout.about.contains(x, y) {
            return Some((Hit::About, layout.about));
        }
        let select = layout.select;
        if select.field.contains(x, y) {
            return Some((Hit::Field, select.field));
        }
        if dialog.expanded
            && let Some(i) = select.hit(x, y)
        {
            return Some((Hit::Mode(self.modes()[i]), select.row(i)));
        }
        None
    }

    pub fn tap(&mut self, s: Screen, at: Point) {
        let hit = self.hit(s, at);
        let outside = !Layout::new(s, *self).frame.bounds.contains(at.0, at.1);
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        match hit.map(|(h, _)| h) {
            Some(Hit::Close) => self.dialog = None,
            Some(tab @ (Hit::About | Hit::Display)) => {
                *dialog = Dialog {
                    about: tab == Hit::About,
                    ..Default::default()
                };
            }
            Some(Hit::Field) => dialog.expanded = !dialog.expanded,
            Some(Hit::Mode(mode)) => {
                self.mode = mode;
                dialog.expanded = false;
            }
            None if outside => self.dialog = None,
            None => dialog.expanded = false,
        }
    }

    pub fn damage(self, old: Self, s: Screen, mut changed: impl FnMut(Region)) {
        if self == old {
            return;
        }
        if self.dark() != old.dark() {
            changed(s.bounds());
        } else if let (Some(a), Some(b)) = (old.dialog, self.dialog) {
            let layout = Layout::new(s, self);
            if a.about != b.about {
                changed(layout.frame.bounds);
                return;
            }
            for (hit, area) in [(Hit::Display, layout.tab), (Hit::About, layout.about)] {
                if (a.pressed == Some(hit)) != (b.pressed == Some(hit)) {
                    changed(area);
                }
            }
            if a.expanded != b.expanded
                || self.mode() != old.mode()
                || (a.pressed == Some(Hit::Field)) != (b.pressed == Some(Hit::Field))
            {
                changed(layout.select.field);
            }
            if a.expanded || b.expanded {
                let list = if a.expanded {
                    Layout::new(s, old).select.list
                } else {
                    layout.select.list
                };
                let shadow = unit(s, ui::SHADOW);
                changed(Region {
                    right: (list.right + shadow).min(s.width),
                    bottom: (list.bottom + shadow).min(s.height),
                    ..list
                });
            }
            if (a.pressed == Some(Hit::Close)) != (b.pressed == Some(Hit::Close)) {
                changed(layout.frame.close.target);
            }
        } else if let Some(bounds) = self.bounds(s).or_else(|| old.bounds(s)) {
            changed(bounds);
        }
    }

    pub fn paint(self, s: Screen, pixels: &mut [u8]) {
        let Some(dialog) = self.dialog else { return };
        let layout = Layout::new(s, self);
        let frame = layout.frame;
        frame.paint(s, TITLE, Some(20), pixels);
        if dialog.pressed == Some(Hit::Close) {
            frame.paint_close_pressed(s, pixels);
        }
        let tab = layout.tab;
        ui::fill(
            s,
            Region {
                x: tab.right,
                right: (tab.right + unit(s, 2).max(1)).min(frame.panel.right),
                bottom: frame.panel.bottom,
                ..tab
            },
            pixels,
            0,
        );
        ui::text(s, tab, "Display", 32, pixels);
        ui::text(s, layout.about, "About", 32, pixels);
        if !dialog.about || dialog.pressed == Some(Hit::Display) {
            ui::invert(s, tab, pixels);
        }
        if dialog.about || dialog.pressed == Some(Hit::About) {
            ui::invert(s, layout.about, pixels);
        }
        if dialog.about {
            let column = layout.section.inset_x(unit(s, 24));
            let mut top = column.y + unit(s, 24);
            let mut row = |gap, height| {
                let y = (top + unit(s, gap)).min(frame.panel.bottom);
                top = (y + unit(s, height)).min(frame.panel.bottom);
                Region {
                    y,
                    bottom: top,
                    ..column
                }
            };
            ui::bold_left(s, row(0, 72), "Lichess Ink", 58, pixels);
            ui::text_left(
                s,
                row(4, 44),
                concat!("Version ", env!("INK_VERSION")),
                32,
                pixels,
            );
            ui::text_left(s, row(0, 44), "© 2027 Joseph Sparma", 30, pixels);
            for (gap, line) in [
                (36, "You may redistribute this software"),
                (0, "under the GNU GPL version 3 or later."),
                (0, "This software comes without warranty."),
            ] {
                ui::text_left(s, row(gap, 46), line, 34, pixels);
            }
            ui::text_left(s, row(24, 48), "gnu.org/licenses/gpl-3.0.html", 32, pixels);
            return;
        }
        ui::form::section(
            s,
            layout.section,
            "Appearance",
            layout.label.bottom + unit(s, 20),
            pixels,
        );
        ui::text_left(s, layout.label, "Theme", 30, pixels);
        let select = layout.select;
        select.paint_field(
            s,
            self.mode().label(),
            dialog.expanded,
            dialog.pressed == Some(Hit::Field),
            pixels,
        );
        if dialog.expanded {
            let rows = self.modes().iter().map(|&mode| {
                (
                    mode.label(),
                    self.mode() == mode || dialog.pressed == Some(Hit::Mode(mode)),
                )
            });
            select.paint_list(s, frame.panel, rows, pixels);
        }
    }
}

struct Layout {
    frame: DialogFrame,
    tab: Region,
    about: Region,
    section: Region,
    label: Region,
    select: Select,
}

impl Layout {
    fn new(s: Screen, prefs: Preferences) -> Self {
        let content = s.content_bounds();
        let margin = content.height() / 12;
        let frame = DialogFrame::new(
            s,
            Region {
                y: content.y + margin,
                bottom: content.bottom - margin,
                ..content.inset_x(content.width() / 16)
            },
        );
        let panel = frame.panel;
        let top = (frame.header.bottom + unit(s, 2)).min(panel.bottom);
        let tab = Region {
            x: (panel.x + unit(s, 2)).min(panel.right),
            y: top,
            right: panel.x + panel.width() / 4,
            bottom: (top + unit(s, 82)).min(panel.bottom),
        };
        let section = Region {
            x: tab.right,
            y: (top + unit(s, 18)).min(panel.bottom),
            bottom: (top + unit(s, 62)).min(panel.bottom),
            ..panel
        }
        .inset_x(unit(s, 24));
        let row = Region {
            y: (section.bottom + unit(s, 10)).min(panel.bottom),
            bottom: (section.bottom + unit(s, 68)).min(panel.bottom),
            ..section
        }
        .inset_x(unit(s, 24));
        let field = Region {
            x: row.center().0,
            ..row
        };
        let label = Region {
            right: field.x,
            ..row
        };
        let select = Select::new(s, panel, field, prefs.modes().len());
        Self {
            frame,
            tab,
            about: Region {
                y: tab.bottom,
                bottom: (tab.bottom + tab.height()).min(panel.bottom),
                ..tab
            },
            section,
            label,
            select,
        }
    }
}
