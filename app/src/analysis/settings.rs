//! Modal engine settings layout and painting. The dialog overlays the analysis
//! page and uses a single dropdown for the local engine plus direct rows for
//! the search options.
use crate::{
    Region, Screen,
    cloud::{EngineSource, EngineView, SettingKind, SettingsHit},
    ui::{self, DialogFrame, HEADER_HEIGHT, unit},
};

const PAD_TOP: usize = 14;
const PAD_BOTTOM: usize = 14;
const ENGINE_ROW_H: usize = 68;
const FIELD_H: usize = 46;
const FIELD_START: usize = 236;
const SETTING_H: usize = 64;
const INSET: usize = 16;
const ROW_SIZE: usize = 30;
const TRACK_START: usize = 236;
const TRACK_END: usize = 588;
const VALUE_START: usize = 600;
const HEIGHT: usize =
    HEADER_HEIGHT + PAD_TOP + ENGINE_ROW_H + SETTING_H * SettingKind::ALL.len() + PAD_BOTTOM;

#[derive(Clone, Copy)]
pub(crate) struct SettingsLayout {
    screen: Screen,
    pub frame: DialogFrame,
    engine_field: Region,
    engine_label: Region,
    local_top: usize,
}

impl SettingsLayout {
    pub(crate) fn new(screen: Screen) -> Self {
        let frame =
            DialogFrame::centered(screen, screen.content_bounds(), ui::DEFAULT_WIDTH, HEIGHT);
        let panel = frame.panel;
        let header = frame.header;
        let inner = panel.inset_x(unit(screen, INSET));
        let engine_top = header.bottom + unit(screen, PAD_TOP);
        let engine_row = Region {
            x: inner.x,
            y: engine_top,
            right: inner.right,
            bottom: (engine_top + unit(screen, ENGINE_ROW_H)).min(panel.bottom),
        };
        let field_height = unit(screen, FIELD_H);
        let field_y = engine_row.y + engine_row.height().saturating_sub(field_height) / 2;
        let engine_field = Region {
            x: (panel.x + unit(screen, FIELD_START)).min(inner.right),
            y: field_y,
            right: inner.right,
            bottom: (field_y + field_height).min(engine_row.bottom),
        };
        let engine_label = Region {
            right: engine_field.x,
            ..engine_row
        }
        .inset_x(unit(screen, 8));
        let local_top = engine_row.bottom;
        Self {
            screen,
            frame,
            engine_field,
            engine_label,
            local_top,
        }
    }

    #[cfg(all(test, feature = "development"))]
    pub(crate) fn engine_field(&self) -> Region {
        self.engine_field
    }

    pub(super) fn select(&self) -> ui::form::Select {
        ui::form::Select::new(
            self.screen,
            self.frame.panel,
            self.engine_field,
            EngineSource::LOCAL.len(),
        )
    }

    fn setting_index(kind: SettingKind) -> usize {
        SettingKind::ALL
            .iter()
            .position(|candidate| *candidate == kind)
            .unwrap_or(0)
    }

    pub(crate) fn setting_row(&self, kind: SettingKind) -> Region {
        let inner = self.frame.panel.inset_x(unit(self.screen, INSET));
        let height = unit(self.screen, SETTING_H);
        let top = self.local_top + height * Self::setting_index(kind);
        Region {
            y: top.min(inner.bottom),
            bottom: (top + height).min(inner.bottom),
            ..inner
        }
    }

    pub(crate) fn slider_track(&self, kind: SettingKind) -> Region {
        let row = self.setting_row(kind);
        Region {
            x: (self.frame.panel.x + unit(self.screen, TRACK_START)).min(row.right),
            y: row.y,
            right: (self.frame.panel.x + unit(self.screen, TRACK_END)).min(row.right),
            bottom: row.bottom,
        }
    }

    pub(crate) fn value_region(&self, kind: SettingKind) -> Region {
        let row = self.setting_row(kind);
        Region {
            x: (self.frame.panel.x + unit(self.screen, VALUE_START)).min(row.right),
            y: row.y,
            right: row.right,
            bottom: row.bottom,
        }
    }

    pub(crate) fn label_region(&self, kind: SettingKind) -> Region {
        let row = self.setting_row(kind);
        Region {
            right: self.slider_track(kind).x,
            ..row
        }
        .inset_x(unit(self.screen, 8))
    }

    pub(crate) fn slider(&self, kind: SettingKind) -> ui::form::Slider {
        ui::form::Slider::new(self.screen, self.slider_track(kind), kind.count())
    }

    /// Used for both retained painting and comparison with the displayed frame.
    pub(crate) fn damage(
        &self,
        old: &EngineView,
        new: &EngineView,
        mut changed: impl FnMut(Region),
    ) {
        let press_changed =
            |hit| (old.settings_pressed == Some(hit)) != (new.settings_pressed == Some(hit));
        if press_changed(SettingsHit::Close) {
            changed(self.frame.close.target);
        }
        let dropdown_changed = old.settings_dropdown_open != new.settings_dropdown_open;
        if dropdown_changed
            || old.settings.local_engine != new.settings.local_engine
            || press_changed(SettingsHit::EngineDropdown)
        {
            changed(self.engine_field);
        }
        if dropdown_changed {
            let list = self.select().list;
            let shadow = unit(self.screen, ui::SHADOW);
            changed(Region {
                right: (list.right + shadow).min(self.frame.panel.right),
                bottom: (list.bottom + shadow).min(self.frame.panel.bottom),
                ..list
            });
        } else if new.settings_dropdown_open {
            for (index, source) in EngineSource::LOCAL.into_iter().enumerate() {
                let highlighted = |view: &EngineView| {
                    view.settings.local_engine == source
                        || view.settings_pressed == Some(SettingsHit::Engine(source))
                };
                if highlighted(old) != highlighted(new) {
                    changed(self.select().row(index));
                }
            }
        }
        for kind in SettingKind::ALL {
            let value_changed = match kind {
                SettingKind::SearchTime => old.settings.search_secs != new.settings.search_secs,
                SettingKind::MultiPv => old.settings.multipv != new.settings.multipv,
                SettingKind::Threads => old.settings.threads != new.settings.threads,
                SettingKind::Memory => old.settings.hash_mb != new.settings.hash_mb,
            };
            if value_changed {
                changed(Region {
                    x: self.slider_track(kind).x,
                    ..self.setting_row(kind)
                });
            } else if press_changed(SettingsHit::Slider(kind)) {
                changed(self.slider_track(kind));
            }
        }
    }

    pub(crate) fn hit(
        &self,
        x: usize,
        y: usize,
        dropdown_open: bool,
    ) -> Option<(SettingsHit, Region)> {
        if self.frame.close.target.contains(x, y) {
            return Some((SettingsHit::Close, self.frame.close.target));
        }
        if self.engine_field.contains(x, y) {
            return Some((SettingsHit::EngineDropdown, self.engine_field));
        }
        if dropdown_open {
            let select = self.select();
            return select.hit(x, y).map(|index| {
                (
                    SettingsHit::Engine(EngineSource::LOCAL[index]),
                    select.row(index),
                )
            });
        }
        for kind in SettingKind::ALL {
            if self.slider_track(kind).contains(x, y) {
                return Some((SettingsHit::Slider(kind), self.slider_track(kind)));
            }
        }
        None
    }
}

pub(crate) fn paint_settings_dialog(screen: Screen, view: &EngineView, pixels: &mut [u8]) {
    let layout = SettingsLayout::new(screen);
    layout
        .frame
        .paint(screen, "Engine settings", Some(20), pixels);
    if view.settings_pressed == Some(SettingsHit::Close) {
        layout.frame.paint_close_pressed(screen, pixels);
    }
    ui::text_left(screen, layout.engine_label, "Engine", ROW_SIZE, pixels);
    let select = layout.select();
    select.paint_field(
        screen,
        view.settings.local_engine.label(),
        view.settings_dropdown_open,
        view.settings_pressed == Some(SettingsHit::EngineDropdown),
        pixels,
    );
    for kind in SettingKind::ALL {
        if ui::visible(layout.setting_row(kind)) {
            paint_slider(screen, &layout, view, kind, pixels);
        }
    }
    if view.settings_dropdown_open {
        let rows = EngineSource::LOCAL.iter().map(|&source| {
            let selected = source == view.settings.local_engine;
            let pressed = view.settings_pressed == Some(SettingsHit::Engine(source));
            (source.label(), selected || pressed)
        });
        select.paint_list(screen, layout.frame.panel, rows, pixels);
    }
}

fn paint_slider(
    screen: Screen,
    layout: &SettingsLayout,
    view: &EngineView,
    kind: SettingKind,
    pixels: &mut [u8],
) {
    let row = layout.setting_row(kind);
    ui::fill(screen, row, pixels, 255);
    ui::text_left(
        screen,
        layout.label_region(kind),
        kind.label(),
        ROW_SIZE,
        pixels,
    );
    let value = layout.value_region(kind);
    if ui::visible(value) {
        ui::text_right(
            screen,
            value,
            view.settings.slider_value(kind, &mut [0; 16]),
            ROW_SIZE,
            pixels,
        );
    }
    layout.slider(kind).paint(
        screen,
        view.settings.slider_index(kind),
        view.settings_pressed == Some(SettingsHit::Slider(kind)),
        pixels,
    );
}
