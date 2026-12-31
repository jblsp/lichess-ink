//! Analysis settings dialog, action menu, and their shared chrome
//! snapshot. Layout and painting use the same dialog and menu styling as the
//! engine settings and account profile menus.
use super::AnalysisSettings;
use crate::{Region, Screen, ui};

const SETTINGS_TITLE: &str = "Analysis Settings";
const BOARD_COUNT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnalysisOption {
    BestMoveArrows,
    CheckableKing,
    TrappedPieces,
    PinnedPieces,
    UndefendedPieces,
    MainlineAnalysis,
    Gauge,
}

impl AnalysisOption {
    pub const ALL: [Self; 7] = [
        Self::BestMoveArrows,
        Self::CheckableKing,
        Self::TrappedPieces,
        Self::PinnedPieces,
        Self::UndefendedPieces,
        Self::MainlineAnalysis,
        Self::Gauge,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::BestMoveArrows => "Show best move arrows",
            Self::CheckableKing => "Show checkable king",
            Self::TrappedPieces => "Show trapped pieces",
            Self::PinnedPieces => "Show pinned pieces",
            Self::UndefendedPieces => "Show undefended pieces",
            Self::MainlineAnalysis => "Show mainline analysis",
            Self::Gauge => "Show evaluation gauge",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0)
    }

    pub(crate) fn get(self, settings: &AnalysisSettings) -> bool {
        match self {
            Self::BestMoveArrows => settings.show_best_move_arrows,
            Self::CheckableKing => settings.show_checkable_king,
            Self::TrappedPieces => settings.show_trapped_pieces,
            Self::PinnedPieces => settings.show_pinned_pieces,
            Self::UndefendedPieces => settings.show_undefended_pieces,
            Self::MainlineAnalysis => settings.show_mainline_analysis,
            Self::Gauge => settings.show_gauge,
        }
    }

    pub(crate) fn set(self, settings: &mut AnalysisSettings, value: bool) {
        match self {
            Self::BestMoveArrows => settings.show_best_move_arrows = value,
            Self::CheckableKing => settings.show_checkable_king = value,
            Self::TrappedPieces => settings.show_trapped_pieces = value,
            Self::PinnedPieces => settings.show_pinned_pieces = value,
            Self::UndefendedPieces => settings.show_undefended_pieces = value,
            Self::MainlineAnalysis => settings.show_mainline_analysis = value,
            Self::Gauge => settings.show_gauge = value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptionsHit {
    Close,
    Toggle(AnalysisOption),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuHit {
    Settings,
    Preferences,
    ExitAnalysis,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChromeView {
    pub settings: AnalysisSettings,
    pub menu_open: bool,
    pub menu_pressed: Option<MenuHit>,
    pub options_open: bool,
    pub options_pressed: Option<OptionsHit>,
}

pub(crate) type OptionsLayout = ui::form::OptionsLayout<{ AnalysisOption::ALL.len() }, BOARD_COUNT>;

impl OptionsLayout {
    pub(crate) fn row(&self, option: AnalysisOption) -> Region {
        self.rows[option.index()]
    }

    pub(crate) fn damage(&self, old: ChromeView, new: ChromeView, mut changed: impl FnMut(Region)) {
        let press_changed =
            |hit| (old.options_pressed == Some(hit)) != (new.options_pressed == Some(hit));
        if press_changed(OptionsHit::Close) {
            changed(self.frame.close.target);
        }
        for option in AnalysisOption::ALL {
            if option.get(&old.settings) != option.get(&new.settings)
                || press_changed(OptionsHit::Toggle(option))
            {
                changed(self.row(option));
            }
        }
    }

    pub(crate) fn hit(&self, x: usize, y: usize) -> Option<(OptionsHit, Region)> {
        if self.frame.close.target.contains(x, y) {
            return Some((OptionsHit::Close, self.frame.close.target));
        }
        for option in AnalysisOption::ALL {
            if self.row(option).contains(x, y) {
                return Some((OptionsHit::Toggle(option), self.row(option)));
            }
        }
        None
    }
}

pub(crate) fn menu_layout(screen: Screen) -> ui::ActionMenu {
    ui::ActionMenu::new(
        screen,
        Region {
            bottom: super::Layout::new(screen).footer.y,
            ..screen.content_bounds()
        },
    )
}

pub(super) fn menu_hit(screen: Screen, point: (usize, usize)) -> Option<(MenuHit, Region)> {
    let menu = menu_layout(screen);
    menu.hit(point.0, point.1).map(|index| {
        (
            [
                MenuHit::Settings,
                MenuHit::Preferences,
                MenuHit::ExitAnalysis,
            ][index],
            menu.rows()[index],
        )
    })
}

pub(crate) fn paint_options_dialog(screen: Screen, view: &ChromeView, pixels: &mut [u8]) {
    let layout = OptionsLayout::new(screen);
    layout.paint_frame(screen, SETTINGS_TITLE, pixels);
    if view.options_pressed == Some(OptionsHit::Close) {
        layout.frame.paint_close_pressed(screen, pixels);
    }
    for option in AnalysisOption::ALL {
        if !ui::visible(layout.row(option)) {
            continue;
        }
        ui::form::checkbox_row(
            screen,
            layout.row(option),
            option.label(),
            option.get(&view.settings),
            view.options_pressed == Some(OptionsHit::Toggle(option)),
            pixels,
        );
    }
}

pub(crate) fn paint_menu(screen: Screen, view: &ChromeView, pixels: &mut [u8]) {
    let menu = menu_layout(screen);
    menu.paint(
        screen,
        [
            SETTINGS_TITLE,
            crate::preferences::TITLE,
            "Exit analysis board",
        ],
        pixels,
    );
    if let Some(hit) = view.menu_pressed {
        let index = hit as usize;
        menu.button(screen, index).paint_pressed(screen, pixels);
    }
}

#[test]
fn menu_keeps_the_divider_visible_and_each_row_tappable_to_its_edges() {
    for (width, height) in [(758, 1024), (1264, 1680), (1440, 1920)] {
        let bare = Screen::new(width, height);
        let status = bare.with_status(crate::StatusLine {
            battery: Some(50),
            ..Default::default()
        });
        for screen in [bare, status] {
            let panel = menu_layout(screen).panel;
            let split = menu_layout(screen).rows()[1].y;
            let mut pixels = vec![255; width * height];
            for pressed in [
                None,
                Some(MenuHit::Settings),
                Some(MenuHit::Preferences),
                Some(MenuHit::ExitAnalysis),
            ] {
                let view = ChromeView {
                    menu_pressed: pressed,
                    ..Default::default()
                };
                paint_menu(screen, &view, &mut pixels);
                if let Some(hit) = pressed {
                    let row = menu_layout(screen).highlight_region(screen, hit as usize);
                    for y in [row.y, row.bottom - 1] {
                        for x in [row.x, row.right - 1] {
                            assert_eq!(pixels[y * width + x], 0);
                        }
                    }
                }
                assert!(
                    pixels[split * width + panel.x..split * width + panel.right]
                        .iter()
                        .all(|&gray| gray == 128)
                );
            }
            for x in [panel.x, panel.right - 1] {
                assert_eq!(
                    menu_hit(screen, (x, split - 1)).map(|(hit, _)| hit),
                    Some(MenuHit::Settings)
                );
                assert_eq!(
                    menu_hit(screen, (x, split)).map(|(hit, _)| hit),
                    Some(MenuHit::Preferences)
                );
            }
            assert_eq!(menu_hit(screen, (panel.right, split)), None);
            assert_eq!(menu_hit(screen, (panel.x, panel.bottom)), None);
        }
    }
}

#[test]
fn section_frames_preserve_row_edges_and_leave_titles_clear() {
    use crate::ui::unit;
    for (width, height) in [(758, 1024), (1264, 1680), (1440, 1920)] {
        let screen = Screen::new(width, height);
        let layout = OptionsLayout::new(screen);
        let mut pixels = vec![255; width * height];
        for (title, option) in [
            (layout.board_title, AnalysisOption::BestMoveArrows),
            (layout.general_title, AnalysisOption::MainlineAnalysis),
        ] {
            let hit = OptionsHit::Toggle(option);
            let view = ChromeView {
                options_pressed: Some(hit),
                ..ChromeView::default()
            };
            paint_options_dialog(screen, &view, &mut pixels);
            let pixel = |x, y| pixels[y * width + x];
            let y = title.center().1;
            assert_eq!(pixel(title.x, y), 255);
            assert_eq!(pixel(title.x + unit(screen, 20), y), 255);
            assert_eq!(pixel(title.center().0, y), 0);
            assert_eq!(layout.hit(title.x, y), None);
            let row = layout.row(option);
            for x in [row.x, row.right - 1] {
                assert_eq!(layout.hit(x, row.center().1), Some((hit, row)));
                assert_eq!(pixel(x, row.center().1), 0);
            }
        }
    }
}
