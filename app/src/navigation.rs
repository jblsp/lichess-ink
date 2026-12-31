use crate::account::{self, AccountNotice, Overlay, PairingCard};
use crate::dialog::{self, Action, ActionStyle};
use crate::ui::unit;
use crate::ui::{Button, DESIGN_SIDE, fill, measure, scaled, text_right};
use crate::{Gesture, Region, Screen};
use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

const DESIGN_HEIGHT: usize = 96;
const LABEL_ROWS: Range<usize> = 32..68;
const UNDERLINE_HEIGHT: usize = 5;
const MARGIN: usize = 16;
// Cell boundaries match the 112.5%-scale navigation artwork.
const HOME_END: usize = 72;
const PLAY_END: usize = 167;
#[cfg(feature = "development")]
const LEFT_END: usize = 803;
const ACTIONS_WIDTH: usize = 224;
const AUTH_ACTIONS_WIDTH: usize = 360;
const SIGN_IN_END: usize = 106;
const PREFERENCES_START: usize = 110;
const PREFERENCES_END: usize = 276;
const QUIT_START: usize = 280;
const ACTION_ROWS: Range<usize> = 16..80;
// The touch targets stay full cells; the inverted feedback hugs the artwork.
const PRESS_ROWS: Range<usize> = 32..70;
const SIGN_IN_PRESS: Range<usize> = 9..96;
const PREFERENCES_PRESS: Range<usize> = 121..266;
const QUIT_PRESS: Range<usize> = 291..351;
#[cfg(feature = "development")]
const TABS_END: usize = LEFT_END;
#[cfg(not(feature = "development"))]
const TABS_END: usize = PLAY_END;
const ACCOUNT_GAP: usize = 8;
const ACCOUNT_PRESS_ROWS: Range<usize> = 22..74;
const ACCOUNT_PRESS_PAD: usize = 6;
const PROFILE_ICON: usize = 42;
const PROFILE_MARGIN: usize = 8;
const ACCOUNT_FONT: usize = 34;
const ONLINE_DOT_RADIUS: usize = 8;
const ONLINE_DOT_RING: usize = 2;
const ONLINE_FILL_GRAY: u8 = 128;
// profile.svg's outer circle spans 1..35 of its 36-unit square.
const PROFILE_VIEWBOX: usize = 36;
const PROFILE_CIRCLE_MAX: usize = 35;
const ACTION_MENU_ARROW_WIDTH: usize = 14;
const ACTION_MENU_ARROW_HEIGHT: usize = 8;
const ACTION_MENU_ARROW_STROKE: usize = 3;
const ACTION_MENU_ARROW_GAP: usize = 6;
const ACTION_MENU_ARROW_SPACE: usize = ACTION_MENU_ARROW_WIDTH + ACTION_MENU_ARROW_GAP;
const LEFT_TABS: &[(Page, usize)] = &[
    (Page::Home, HOME_END),
    (Page::Play, PLAY_END),
    #[cfg(feature = "development")]
    (Page::Puzzles, 293),
    #[cfg(feature = "development")]
    (Page::Learn, 398),
    #[cfg(feature = "development")]
    (Page::Watch, 511),
    #[cfg(feature = "development")]
    (Page::Community, 698),
    #[cfg(feature = "development")]
    (Page::Tools, LEFT_END),
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Page {
    #[default]
    Home,
    Play,
    OverTheBoard,
    #[cfg(feature = "development")]
    Puzzles,
    #[cfg(feature = "development")]
    Learn,
    #[cfg(feature = "development")]
    Watch,
    #[cfg(feature = "development")]
    Community,
    #[cfg(feature = "development")]
    Tools,
    Analysis,
}

struct PageLink {
    area: Region,
    target: Page,
}

impl Page {
    fn link(self, screen: Screen) -> Option<PageLink> {
        let target = match self {
            Self::Play => Self::OverTheBoard,
            #[cfg(feature = "development")]
            Self::Tools => Self::Analysis,
            _ => return None,
        };
        let area = content_bounds(screen);
        let width = unit(screen, 400).min(area.width());
        let height = unit(screen, 80).min(area.height());
        let x = area.center().0 - width / 2;
        let y = area.center().1 - height / 2;
        Some(PageLink {
            area: Region {
                x,
                y,
                right: x + width,
                bottom: y + height,
            },
            target,
        })
    }
}

/// Structural window state for cleaning eligibility, independent of pressed controls and status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UiScene(Scene);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scene {
    Page(Page),
    Preferences,
    Account,
    Connecting,
    Pairing,
    Notice,
    FullPageNotice,
    Finishing,
    SigningOut,
}

impl UiScene {
    pub fn safe_transition_to(self, next: Self) -> bool {
        self != next
    }

    pub fn dense_exit_to(self, next: Self) -> bool {
        matches!(self.0, Scene::Pairing) && self.safe_transition_to(next)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pressed {
    PageLink,
    SignIn,
    Preferences,
    Quit,
    Account,
    ActionMenuRow(usize),
    Close,
    DialogButton(usize),
}

#[derive(Clone, Debug, Default, Eq)]
pub struct Navigation {
    page: Page,
    pub(crate) prefs: crate::preferences::Preferences,
    username: Option<Arc<str>>,
    online: bool,
    pressed: Option<Pressed>,
    overlay: Option<Overlay>,
    // Distinguish successive account sessions and dialogs even at identical coordinates.
    pub(crate) input_revision: u64,
}

// Retained rendering compares visible state. Input revisions are intentionally
// independent: a closed and reopened dialog can be visually identical.
impl PartialEq for Navigation {
    fn eq(&self, other: &Self) -> bool {
        self.page == other.page
            && self.prefs == other.prefs
            && self.username == other.username
            && self.online == other.online
            && self.pressed == other.pressed
            && self.overlay == other.overlay
    }
}

impl From<Page> for Navigation {
    fn from(page: Page) -> Self {
        Self {
            page,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationAction {
    PageChanged,
    OverlayChanged,
    SignIn,
    CancelSignIn,
    SignOut,
    Quit,
}

impl Navigation {
    pub(crate) fn pairing_qr(&self, s: Screen) -> Option<Region> {
        matches!(self.overlay, Some(Overlay::Pairing(_))).then(|| account::qr_bounds(s))
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn shows_game(&self) -> bool {
        self.page == Page::OverTheBoard
    }
    pub(crate) fn shows_board(&self) -> bool {
        self.shows_analysis() || self.shows_game()
    }

    pub(crate) fn board_page(&self) -> Option<Page> {
        self.shows_board().then_some(self.page)
    }

    pub fn shows_analysis(&self) -> bool {
        self.page == Page::Analysis
    }

    /// Leave analysis via Tools when available, or Play on readers without that tab.
    pub fn exit_analysis(&mut self) -> Option<NavigationAction> {
        if self.page == Page::Analysis {
            #[cfg(feature = "development")]
            self.change_page(Page::Tools);
            #[cfg(not(feature = "development"))]
            self.change_page(Page::Play);
            return Some(NavigationAction::PageChanged);
        }
        None
    }

    fn link_at(&self, screen: Screen, x: usize, y: usize) -> Option<Page> {
        self.page
            .link(screen)
            .filter(|link| link.area.contains(x, y))
            .map(|link| link.target)
    }

    pub(crate) fn link_bounds(&self, screen: Screen) -> Option<Region> {
        self.page.link(screen).map(|link| link.area)
    }

    pub(crate) fn paint_link(&self, screen: Screen, pixels: &mut [u8]) {
        if let Some(link) = self.page.link(screen) {
            fill(screen, link.area, pixels, 255);
            dialog::paint_action(
                screen,
                link.area,
                Action::new(
                    if self.page == Page::Play {
                        "Over the board"
                    } else {
                        "Analysis board"
                    },
                    ActionStyle::Default,
                ),
                false,
                pixels,
            );
            if self.pressed == Some(Pressed::PageLink) {
                ActionStyle::Default
                    .button(link.area)
                    .paint_pressed(screen, pixels);
            }
        }
    }

    pub(crate) fn analysis_visible(&self) -> bool {
        self.overlay.is_none() && !self.preferences_open() && self.shows_analysis()
    }

    pub(crate) fn game_visible(&self) -> bool {
        !self.preferences_open() && self.shows_game()
    }

    pub(crate) fn open_preferences(&mut self) -> NavigationAction {
        self.clear_overlay();
        self.prefs.dialog = Some(Default::default());
        NavigationAction::OverlayChanged
    }

    /// A gesture belongs to the page it started on, never to a control under the drop.
    pub fn analysis_input(&self, screen: Screen, gesture: Gesture) -> bool {
        self.analysis_visible()
            && match gesture {
                // The standalone page owns outside taps too: they dismiss its menu.
                Gesture::Tap(_) | Gesture::Cancel => true,
                Gesture::Drag { from: (x, y), .. } | Gesture::Drop { from: (x, y), .. } => {
                    crate::analysis::Layout::new(screen).board.contains(x, y)
                }
            }
    }

    pub fn ui_scene(&self) -> UiScene {
        if self.preferences_open() {
            return UiScene(Scene::Preferences);
        }
        UiScene(match &self.overlay {
            None => Scene::Page(self.page),
            Some(Overlay::Account) => Scene::Account,
            Some(Overlay::Connecting) => Scene::Connecting,
            Some(Overlay::Pairing(_)) => Scene::Pairing,
            Some(Overlay::Notice(_)) => Scene::Notice,
            Some(Overlay::SignInNotice(_)) => Scene::FullPageNotice,
            Some(Overlay::Finishing) => Scene::Finishing,
            Some(Overlay::SigningOut) => Scene::SigningOut,
        })
    }

    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// True only after a Lichess request has succeeded for the signed-in reader.
    pub fn online(&self) -> bool {
        self.online
    }

    /// Offline is the default until a successful Lichess request says otherwise.
    pub fn set_online(&mut self, online: bool) {
        self.online = online && self.username.is_some();
    }

    fn set_overlay(&mut self, overlay: Option<Overlay>) {
        self.input_revision = self.input_revision.wrapping_add(1);
        self.pressed = None;
        self.prefs.dialog = None;
        self.overlay = overlay;
    }

    pub(crate) fn change_page(&mut self, page: Page) {
        let previous = self.board_page();
        self.page = page;
        self.pressed = None;
        // A sequence of ordinary tab taps keeps the same navbar and targets.
        if self.preferences_open() || self.overlay.is_some() || self.board_page() != previous {
            self.clear_overlay();
        }
    }

    pub fn signed_in(&mut self, name: Arc<str>) {
        self.username = Some(name);
        self.online = false;
        if !self.preferences_open() {
            self.clear_overlay();
        }
    }

    pub fn signed_out(&mut self) {
        self.username = None;
        self.online = false;
        if !self.preferences_open() {
            self.clear_overlay();
        }
    }

    pub(crate) fn dismiss_overlay(&mut self) -> Option<NavigationAction> {
        if let Some(dialog) = &mut self.prefs.dialog {
            if dialog.expanded {
                *dialog = Default::default();
                self.input_revision = self.input_revision.wrapping_add(1);
            } else {
                self.clear_overlay();
            }
            return Some(NavigationAction::OverlayChanged);
        }
        let action = match self.overlay.as_ref()? {
            Overlay::Connecting | Overlay::Pairing(_) => NavigationAction::CancelSignIn,
            Overlay::Account | Overlay::Notice(_) | Overlay::SignInNotice(_) => {
                NavigationAction::OverlayChanged
            }
            Overlay::Finishing | Overlay::SigningOut => return None,
        };
        self.clear_overlay();
        Some(action)
    }

    pub fn clear_overlay(&mut self) {
        self.set_overlay(None);
    }

    pub fn return_home(&mut self) {
        self.page = Page::Home;
        self.clear_overlay();
    }

    pub fn finishing(&mut self) {
        self.set_overlay(Some(Overlay::Finishing));
    }

    pub fn pairing(&mut self, card: Arc<PairingCard>) {
        self.set_overlay(Some(Overlay::Pairing(card)));
    }

    pub fn notice(&mut self, notice: AccountNotice) {
        let full_page = matches!(
            self.overlay,
            Some(Overlay::Connecting | Overlay::Pairing(_) | Overlay::Finishing)
        );
        self.set_overlay(Some(if full_page {
            Overlay::SignInNotice(notice)
        } else {
            Overlay::Notice(notice)
        }));
    }

    fn begin_sign_in(&mut self) -> NavigationAction {
        self.set_overlay(Some(Overlay::Connecting));
        NavigationAction::SignIn
    }

    fn control_at(&self, screen: &Screen, x: usize, y: usize) -> Option<Pressed> {
        if let Some(overlay) = &self.overlay {
            return match overlay {
                Overlay::Notice(_)
                | Overlay::SignInNotice(_)
                | Overlay::Connecting
                | Overlay::Pairing(_) => match account::hit(*screen, overlay, x, y) {
                    Some(account::OverlayHit::Close) => Some(Pressed::Close),
                    Some(account::OverlayHit::Button(which)) => Some(Pressed::DialogButton(which)),
                    _ => None,
                },
                Overlay::Account => account::account_menu(*screen)
                    .hit(x, y)
                    .map(Pressed::ActionMenuRow),
                _ => None,
            };
        }
        if self.link_at(*screen, x, y).is_some() {
            return Some(Pressed::PageLink);
        }
        if self.shows_board() {
            return None;
        }
        if self.username.is_some() {
            return button(Pressed::Account, *screen, self)?
                .target
                .contains(x, y)
                .then_some(Pressed::Account);
        }
        [Pressed::Quit, Pressed::Preferences, Pressed::SignIn]
            .into_iter()
            .find(|&control| {
                button(control, *screen, self).is_some_and(|button| button.target.contains(x, y))
            })
    }

    /// Tabs have full contact targets even though they do not invert on press.
    pub(crate) fn target_at(&self, screen: Screen, (x, y): crate::Point) -> Option<Region> {
        if self.preferences_open() {
            return self.prefs.hit(screen, (x, y)).map(|(_, region)| region);
        }
        self.target(screen, (x, y), self.control_at(&screen, x, y))
    }

    fn target(
        &self,
        screen: Screen,
        (x, y): crate::Point,
        control: Option<Pressed>,
    ) -> Option<Region> {
        if let Some(control) = control {
            return button(control, screen, self).map(|button| button.target);
        }
        if self.overlay.is_some() || self.shows_board() {
            return None;
        }
        let layout = Layout::new(screen);
        if !layout.bar.contains(x, y) {
            return None;
        }
        layout
            .tabs()
            .find(|(_, range)| range.contains(&x))
            .map(|(_, range)| Region {
                x: range.start,
                right: range.end,
                ..layout.bar
            })
    }

    /// Highlight the button under a touch while the finger or pointer is down.
    pub fn press(&mut self, screen: &Screen, (x, y): (usize, usize)) -> bool {
        let prefs = self.prefs;
        if let Some(dialog) = &mut self.prefs.dialog {
            let pressed = prefs.hit(*screen, (x, y)).map(|(hit, _)| hit);
            let changed = dialog.pressed != pressed;
            dialog.pressed = pressed;
            return changed;
        }
        let pressed = self.control_at(screen, x, y);
        let changed = self.pressed != pressed;
        self.pressed = pressed;
        changed
    }

    pub(crate) fn capture(&mut self, screen: Screen, point: crate::Point) -> Option<Region> {
        self.press(&screen, point);
        if self.preferences_open() {
            return self.target_at(screen, point);
        }
        self.target(screen, point, self.pressed)
    }

    pub fn release_pressed(&mut self) -> bool {
        self.pressed.take().is_some()
            | self
                .prefs
                .dialog
                .as_mut()
                .is_some_and(|d| d.pressed.take().is_some())
    }

    pub(crate) fn pressed(&self) -> Option<Pressed> {
        self.pressed
    }

    pub(crate) fn shadow_panel(&self, screen: Screen) -> Option<Region> {
        match self.overlay.as_ref()? {
            Overlay::Account | Overlay::Notice(_) | Overlay::SigningOut => {
                let area = self.overlay_bounds(screen)?;
                Some(crate::ui::panel_from_area(screen, area))
            }
            _ => None,
        }
    }

    pub(crate) fn overlay_bounds(&self, screen: Screen) -> Option<Region> {
        self.overlay
            .as_ref()
            .and_then(|overlay| account::bounds(screen, overlay))
    }

    pub fn gesture(&mut self, screen: &Screen, gesture: Gesture) -> Option<NavigationAction> {
        self.release_pressed();
        let Gesture::Tap((x, y)) = gesture else {
            return None;
        };
        if self.preferences_open() {
            self.prefs.tap(*screen, (x, y));
            self.input_revision = self.input_revision.wrapping_add(1);
            return Some(NavigationAction::OverlayChanged);
        }
        if let Some(overlay) = self.overlay.clone() {
            return match overlay {
                Overlay::Account => match account::account_menu(*screen).hit(x, y) {
                    Some(0) => Some(self.open_preferences()),
                    Some(1) => {
                        self.set_overlay(Some(Overlay::SigningOut));
                        Some(NavigationAction::SignOut)
                    }
                    Some(_) => Some(NavigationAction::Quit),
                    None => self.dismiss_overlay(),
                },
                Overlay::Notice(notice) | Overlay::SignInNotice(notice) => {
                    if matches!(
                        account::hit(*screen, &overlay, x, y),
                        Some(account::OverlayHit::Close)
                    ) {
                        return self.dismiss_overlay();
                    }
                    let (first, second) = account::buttons(*screen, &overlay)?;
                    if first.contains(x, y) && notice.can_retry() && self.username.is_none() {
                        Some(self.begin_sign_in())
                    } else if first.contains(x, y) || second.contains(x, y) {
                        self.dismiss_overlay()
                    } else {
                        None
                    }
                }
                Overlay::Connecting | Overlay::Pairing(_) => {
                    let (first, second) = account::buttons(*screen, &overlay)?;
                    if first.contains(x, y) || second.contains(x, y) {
                        self.dismiss_overlay()
                    } else {
                        None
                    }
                }
                _ => None,
            };
        }
        if let Some(page) = self.link_at(*screen, x, y) {
            self.change_page(page);
            return Some(NavigationAction::PageChanged);
        }
        if self.shows_board() {
            return None;
        }
        let layout = Layout::new(*screen);
        if !layout.bar.contains(x, y) {
            return None;
        }
        match self.control_at(screen, x, y) {
            Some(Pressed::Account) => {
                self.set_overlay(Some(Overlay::Account));
                return Some(NavigationAction::OverlayChanged);
            }
            Some(Pressed::Quit) => return Some(NavigationAction::Quit),
            Some(Pressed::Preferences) => return Some(self.open_preferences()),
            Some(Pressed::SignIn) => return Some(self.begin_sign_in()),
            _ => {}
        }
        let (page, _) = layout.tabs().find(|(_, target)| target.contains(&x))?;
        if page == self.page {
            return None;
        }
        self.change_page(page);
        Some(NavigationAction::PageChanged)
    }
}

/// The bottom navigation strip, including its top separator.
pub fn bounds(screen: Screen) -> Region {
    let height = scaled(screen.width.min(screen.height), DESIGN_HEIGHT)
        .min(screen.height.saturating_sub(screen.status_height()));
    Region {
        x: 0,
        y: screen.height - height,
        right: screen.width,
        bottom: screen.height,
    }
}

/// Page space between the optional status strip and the navigation strip.
pub fn content_bounds(screen: Screen) -> Region {
    Region {
        x: 0,
        y: screen.status_height(),
        right: screen.width,
        bottom: bounds(screen).y,
    }
}

/// Full-page space below the optional status strip, covering the navigation
/// strip when a full-page flow intentionally hides it.
pub fn page_bounds(screen: Screen) -> Region {
    Region {
        x: 0,
        y: screen.status_height(),
        right: screen.width,
        bottom: screen.height,
    }
}

struct AccountLayout {
    profile: Region,
    text: Region,
    arrow_x: usize,
    hit: Region,
    highlight: Region,
}

struct Layout {
    screen: Screen,
    short: usize,
    bar: Region,
    left: usize,
}

impl Layout {
    fn new(screen: Screen) -> Self {
        let short = screen.width.min(screen.height);
        Self {
            screen,
            short,
            bar: bounds(screen),
            left: scaled(short, MARGIN),
        }
    }

    fn actions(&self) -> Region {
        let right = self.bar.right - self.left;
        Region {
            x: right - scaled(self.short, ACTIONS_WIDTH),
            right,
            ..self.bar
        }
    }

    fn auth_actions(&self) -> Region {
        let right = self.bar.right - self.left;
        Region {
            x: right - scaled(self.short, AUTH_ACTIONS_WIDTH),
            right,
            ..self.bar
        }
    }

    fn rows_for(&self, actions: Region) -> Region {
        Region {
            y: actions.y + scaled(self.short, ACTION_ROWS.start),
            bottom: (actions.y + scaled(self.short, ACTION_ROWS.end)).min(actions.bottom),
            ..actions
        }
    }

    fn action_rows(&self) -> Region {
        self.rows_for(self.actions())
    }

    fn sign_in(&self) -> Region {
        let actions = self.auth_actions();
        let x = actions.x;
        Region {
            x,
            right: (x + scaled(self.short, SIGN_IN_END)).min(actions.right),
            ..self.action_rows()
        }
    }

    fn preferences(&self) -> Region {
        let actions = self.auth_actions();
        let x = actions.x + scaled(self.short, PREFERENCES_START);
        Region {
            x,
            right: (actions.x + scaled(self.short, PREFERENCES_END))
                .min(actions.right)
                .max(x),
            ..self.action_rows()
        }
    }

    fn quit(&self) -> Region {
        Region {
            x: self.auth_actions().x + scaled(self.short, QUIT_START),
            ..self.action_rows()
        }
    }

    fn profile_icon(&self) -> Region {
        let actions = self.actions();
        let side = scaled(self.short, PROFILE_ICON).max(1);
        let x = actions
            .right
            .saturating_sub(side + scaled(self.short, PROFILE_MARGIN));
        let y = self.bar.y + self.bar.height().saturating_sub(side) / 2;
        Region {
            x,
            y,
            right: x + side,
            bottom: y + side,
        }
    }

    fn account(&self, name: &str) -> AccountLayout {
        let profile = self.profile_icon();
        let margin = scaled(self.short, PROFILE_MARGIN);
        let right = profile.x.saturating_sub(margin);
        let tabs_end = self.left + scaled(self.short, TABS_END);
        let left_limit = tabs_end + scaled(self.short, ACCOUNT_GAP);
        let x = left_limit
            .saturating_add(scaled(self.short, ACTION_MENU_ARROW_SPACE))
            .min(right);
        let text = Region {
            x,
            y: self.bar.y,
            right: right.max(x),
            bottom: self.bar.bottom,
        };
        let text_width = measure(self.screen, name, ACCOUNT_FONT, text.width());
        let text_x = text.right.saturating_sub(text_width);
        let arrow_x = text_x
            .saturating_sub(scaled(
                self.short,
                ACTION_MENU_ARROW_GAP + ACTION_MENU_ARROW_WIDTH,
            ))
            .max(left_limit);
        let actions = self.actions();
        let hit = Region {
            x: arrow_x.saturating_sub(margin).min(actions.x),
            right: actions.right.max(actions.x),
            ..self.action_rows()
        };
        let pad = scaled(self.short, ACCOUNT_PRESS_PAD);
        let press_left = arrow_x.saturating_sub(pad).max(tabs_end);
        let press_right = (profile.right + pad).min(self.screen.width);
        let press_y = self.bar.y + scaled(self.short, ACCOUNT_PRESS_ROWS.start);
        let press_bottom = self.bar.y + scaled(self.short, ACCOUNT_PRESS_ROWS.end);
        let highlight = Region {
            x: press_left,
            y: press_y,
            right: press_right.max(press_left),
            bottom: press_bottom.max(press_y),
        };
        AccountLayout {
            profile,
            text,
            arrow_x,
            hit,
            highlight,
        }
    }

    fn tabs(&self) -> impl Iterator<Item = (Page, Range<usize>)> + '_ {
        LEFT_TABS.iter().scan(self.left, |start, &(page, end)| {
            let end = self.left + scaled(self.short, end);
            let target = *start..end;
            *start = end;
            Some((page, target))
        })
    }
}

// Cache only the strips compiled into this build, at one size per thread.
thread_local! {
    static ARTWORK: RefCell<Option<Artwork>> = const { RefCell::new(None) };
}

struct Artwork {
    short: usize,
    left: Raster,
    bold_play: Raster,
    #[cfg(feature = "development")]
    left_development: Raster,
    #[cfg(feature = "development")]
    bold_development: Raster,
    actions: Raster,
    profile: Option<Raster>,
}

impl Artwork {
    fn new(short: usize) -> Self {
        Self {
            short,
            left: Raster::new(crate::artwork::LEFT, PLAY_END, short, 0..DESIGN_HEIGHT),
            bold_play: Raster::new(crate::artwork::LEFT_BOLD, PLAY_END, short, LABEL_ROWS),
            #[cfg(feature = "development")]
            left_development: Raster::new(
                crate::artwork::LEFT_DEVELOPMENT,
                LEFT_END - PLAY_END,
                short,
                0..DESIGN_HEIGHT,
            ),
            #[cfg(feature = "development")]
            bold_development: Raster::new(
                crate::artwork::LEFT_DEVELOPMENT_BOLD,
                LEFT_END - PLAY_END,
                short,
                LABEL_ROWS,
            ),
            profile: None,
            actions: Raster::new(
                crate::artwork::RIGHT,
                AUTH_ACTIONS_WIDTH,
                short,
                0..DESIGN_HEIGHT,
            ),
        }
    }
}

struct Raster {
    width: usize,
    height: usize,
    top: usize,
    pixels: Vec<u8>,
}

impl Raster {
    fn new(
        art: crate::artwork::Art,
        design_width: usize,
        short: usize,
        rows: Range<usize>,
    ) -> Self {
        let width = scaled(short, design_width);
        let top = scaled(short, rows.start);
        let height = (scaled(short, rows.end) - top).max(1);
        let scale = short as f32 / DESIGN_SIDE as f32;
        let pixmap = art.raster(
            width,
            height,
            tiny_skia::Transform::from_scale(scale, scale).post_translate(0., -(top as f32)),
        );
        let pixels = Self::gray(&pixmap);
        Self {
            width,
            height,
            top,
            pixels,
        }
    }

    /// Standalone icons are scaled to fill their target square.
    fn icon(art: crate::artwork::Art, design_side: usize, short: usize) -> Self {
        let side = scaled(short, design_side).max(1);
        let pixmap = art.square(side);
        Self {
            width: side,
            height: side,
            top: 0,
            pixels: Self::gray(&pixmap),
        }
    }

    fn gray(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
        pixmap
            .pixels()
            .iter()
            .map(|p| {
                let gray = (u32::from(p.red()) * 54
                    + u32::from(p.green()) * 183
                    + u32::from(p.blue()) * 19
                    + 128)
                    / 256;
                (gray + u32::from(255 - p.alpha())) as u8
            })
            .collect()
    }

    fn blit(&self, screen: Screen, x: usize, clip: Region, pixels: &mut [u8]) {
        let left = x.max(clip.x);
        let right = (x + self.width).min(clip.right);
        if left >= right {
            return;
        }
        let width = right - left;
        for y in self.top..(self.top + self.height).min(clip.height()) {
            let from = (y - self.top) * self.width + left - x;
            let to = (clip.y + y) * screen.width + left;
            pixels[to..to + width].copy_from_slice(&self.pixels[from..from + width]);
        }
    }
}

pub(crate) fn paint(menu: &Navigation, screen: Screen, pixels: &mut [u8]) {
    if menu.shows_board() {
        return;
    }
    let page = menu.page();
    let layout = Layout::new(screen);
    let bar = layout.bar;
    if bar.width() == 0 || bar.height() == 0 {
        return;
    }
    let (_, target) = layout
        .tabs()
        .find(|(tab, _)| *tab == page)
        .expect("every page has a navigation tab");
    for row in bar.rows(screen.width) {
        pixels[row].fill(255);
    }
    ARTWORK.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|art| art.short != layout.short) {
            *cache = Some(Artwork::new(layout.short));
        }
        let art = cache.as_mut().expect("navigation artwork initialized");
        art.left.blit(screen, layout.left, bar, pixels);
        #[cfg(feature = "development")]
        art.left_development
            .blit(screen, layout.left + art.left.width, bar, pixels);
        let bold = match page {
            Page::Home | Page::OverTheBoard | Page::Analysis => None,
            Page::Play => Some((&art.bold_play, layout.left)),
            #[cfg(feature = "development")]
            _ => Some((&art.bold_development, layout.left + art.left.width)),
        };
        if let Some((label, x)) = bold {
            // Replace the text band inside the selected tab.
            let cell = Region {
                x: target.start,
                right: target.end,
                ..bar
            };
            label.blit(screen, x, cell, pixels);
        }
        if let Some(name) = menu.username() {
            let icon = art.profile.get_or_insert_with(|| {
                Raster::icon(crate::artwork::PROFILE, PROFILE_ICON, layout.short)
            });
            let account = layout.account(name);
            let profile = account.profile;
            icon.blit(
                screen,
                profile.x,
                Region {
                    x: profile.x,
                    y: profile.y,
                    ..bar
                },
                pixels,
            );
            let (_text_x, text_width) =
                text_right(screen, account.text, name, ACCOUNT_FONT, pixels);
            let _ = draw_action_menu_arrow(
                screen,
                &layout,
                profile,
                account.arrow_x,
                text_width,
                pixels,
            );
            if let Some(dot) = online_dot(screen, &layout, profile) {
                for y in dot.bounds.y..dot.bounds.bottom {
                    for x in dot.bounds.x..dot.bounds.right {
                        if dot.fill(x, y) {
                            pixels[y * screen.width + x] =
                                if menu.online() { ONLINE_FILL_GRAY } else { 255 };
                        } else if dot.ring(x, y) {
                            pixels[y * screen.width + x] = 0;
                        }
                    }
                }
            }
        } else {
            art.actions
                .blit(screen, layout.auth_actions().x, bar, pixels);
        }
    });

    if let Some(pressed) = menu.pressed
        && matches!(
            pressed,
            Pressed::SignIn | Pressed::Preferences | Pressed::Quit | Pressed::Account
        )
        && let Some(button) = button(pressed, screen, menu)
    {
        button.paint_pressed(screen, pixels);
    }
    let separator = scaled(layout.short, 1).max(1).min(bar.height());
    pixels[bar.y * screen.width..(bar.y + separator) * screen.width].fill(96);
    let underline = Region {
        x: target.start,
        y: bar.bottom
            - scaled(layout.short, UNDERLINE_HEIGHT)
                .max(1)
                .min(bar.height()),
        right: target.end,
        bottom: bar.bottom,
    };
    for row in underline.rows(screen.width) {
        pixels[row].fill(0);
    }
}

pub(crate) struct OnlineDot {
    cx: isize,
    cy: isize,
    outer: isize,
    fill: isize,
    bounds: Region,
}

impl OnlineDot {
    fn fill(&self, x: usize, y: usize) -> bool {
        let dx = x as isize - self.cx;
        let dy = y as isize - self.cy;
        dx * dx + dy * dy <= self.fill * self.fill
    }

    fn ring(&self, x: usize, y: usize) -> bool {
        let dx = x as isize - self.cx;
        let dy = y as isize - self.cy;
        dx * dx + dy * dy <= self.outer * self.outer
    }

    pub(crate) fn bounds(&self) -> Region {
        self.bounds
    }

    #[cfg(feature = "color")]
    pub(crate) fn fill_pixels(&self, clip: Region) -> impl Iterator<Item = (usize, usize)> + '_ {
        let bounds = self.bounds;
        (bounds.y.max(clip.y)..bounds.bottom.min(clip.bottom)).flat_map(move |y| {
            (bounds.x.max(clip.x)..bounds.right.min(clip.right))
                .filter(move |&x| self.fill(x, y))
                .map(move |x| (x, y))
        })
    }
}

fn profile_circle_edge(origin: usize, end: usize, side: usize) -> isize {
    // Rightmost/bottommost drawn pixel of the profile circle.
    let offset = (PROFILE_CIRCLE_MAX * side).saturating_sub(PROFILE_VIEWBOX / 2) / PROFILE_VIEWBOX;
    (origin + offset).min(end.saturating_sub(1)) as isize
}

/// Centers the green fill so its right and bottom edges stay tangent to the
/// profile circle regardless of the dot size.
fn online_dot_center(icon: Region, radius: isize) -> (isize, isize) {
    let right = profile_circle_edge(icon.x, icon.right, icon.width());
    let bottom = profile_circle_edge(icon.y, icon.bottom, icon.width());
    (right - radius, bottom - radius)
}

fn online_dot(screen: Screen, layout: &Layout, icon: Region) -> Option<OnlineDot> {
    let outer = scaled(layout.short, ONLINE_DOT_RADIUS) as isize;
    let ring = scaled(layout.short, ONLINE_DOT_RING).max(1) as isize;
    let fill = outer - ring;
    if outer < 2 || fill < 1 || icon.width() == 0 {
        return None;
    }
    let (cx, cy) = online_dot_center(icon, fill);
    let bounds = Region {
        x: (cx - outer).max(0) as usize,
        y: (cy - outer).max(0) as usize,
        right: ((cx + outer + 1).max(0) as usize).min(screen.width),
        bottom: ((cy + outer + 1).max(0) as usize).min(screen.height),
    };
    (bounds.width() > 0 && bounds.height() > 0).then_some(OnlineDot {
        cx,
        cy,
        outer,
        fill,
        bounds,
    })
}

#[cfg(feature = "color")]
pub(crate) fn online_dot_parts(screen: Screen) -> Option<OnlineDot> {
    let layout = Layout::new(screen);
    online_dot(screen, &layout, layout.profile_icon())
}

pub(crate) fn online_dot_bounds(screen: Screen) -> Option<Region> {
    let layout = Layout::new(screen);
    online_dot(screen, &layout, layout.profile_icon()).map(|dot| dot.bounds())
}

fn segment_distance((x1, y1): (f32, f32), (x2, y2): (f32, f32), px: f32, py: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let length = dx * dx + dy * dy;
    let t = if length == 0. {
        0.
    } else {
        (((px - x1) * dx + (py - y1) * dy) / length).clamp(0.0, 1.0)
    };
    let x = x1 + t * dx;
    let y = y1 + t * dy;
    ((px - x) * (px - x) + (py - y) * (py - y)).sqrt()
}

fn draw_action_menu_arrow(
    screen: Screen,
    layout: &Layout,
    icon: Region,
    arrow_x: usize,
    text_width: usize,
    pixels: &mut [u8],
) -> Option<Region> {
    if text_width == 0 || icon.width() == 0 {
        return None;
    }
    let width = scaled(layout.short, ACTION_MENU_ARROW_WIDTH);
    let height = scaled(layout.short, ACTION_MENU_ARROW_HEIGHT);
    let stroke = scaled(layout.short, ACTION_MENU_ARROW_STROKE).max(2);
    if width < 4 || height < 3 {
        return None;
    }
    let arrow_x = arrow_x.min(screen.width.saturating_sub(width));
    let top = layout.bar.y + layout.bar.height().saturating_sub(height) / 2;
    let region = Region {
        x: arrow_x,
        y: top,
        right: (arrow_x + width).min(screen.width),
        bottom: (top + height).min(screen.height),
    };
    let cx = arrow_x as f32 + width as f32 / 2.0;
    let stroke = stroke.min(height) as f32;
    let half = (width as f32 - stroke) / 2.0;
    let apex = top as f32 + stroke / 2.0;
    let base = (top + height) as f32 - stroke / 2.0;
    let radius = stroke / 2.0 + 0.35;
    for y in region.y..region.bottom {
        for x in region.x..region.right {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let distance = segment_distance((cx, apex), (cx - half, base), px, py)
                .min(segment_distance((cx, apex), (cx + half, base), px, py));
            if distance <= radius {
                pixels[y * screen.width + x] = 0;
            }
        }
    }
    Some(region)
}

fn button(control: Pressed, screen: Screen, navigation: &Navigation) -> Option<Button> {
    let layout = Layout::new(screen);
    match control {
        Pressed::PageLink => navigation.link_bounds(screen).map(Button::square),
        Pressed::SignIn | Pressed::Preferences | Pressed::Quit => {
            let actions = layout.auth_actions();
            let (target, columns) = match control {
                Pressed::SignIn => (layout.sign_in(), &SIGN_IN_PRESS),
                Pressed::Preferences => (layout.preferences(), &PREFERENCES_PRESS),
                _ => (layout.quit(), &QUIT_PRESS),
            };
            let x = actions.x + scaled(layout.short, columns.start);
            let right = (actions.x + scaled(layout.short, columns.end)).min(actions.right);
            let y = layout.bar.y + scaled(layout.short, PRESS_ROWS.start);
            let bottom = layout.bar.y + scaled(layout.short, PRESS_ROWS.end);
            Some(Button::borderless(target).with_feedback(Region {
                x,
                y,
                right: right.max(x),
                bottom: bottom.max(y),
            }))
        }
        Pressed::Account => {
            let account = layout.account(navigation.username()?);
            Some(Button::borderless(account.hit).with_feedback(account.highlight))
        }
        Pressed::ActionMenuRow(index) => Some(account::account_menu(screen).button(screen, index)),
        Pressed::Close => account::hit_region(
            screen,
            navigation.overlay.as_ref()?,
            account::OverlayHit::Close,
        )
        .map(|close| crate::ui::frame::close_button(screen, close)),
        Pressed::DialogButton(which) => {
            let overlay = navigation.overlay.as_ref()?;
            let target = account::hit_region(screen, overlay, account::OverlayHit::Button(which))?;
            Some(account::action_style(overlay, which).button(target))
        }
    }
}

fn pressed_region(control: Pressed, screen: Screen, navigation: &Navigation) -> Option<Region> {
    Some(button(control, screen, navigation)?.feedback)
}

pub(crate) fn damage(
    old: &Navigation,
    new: &Navigation,
    screen: Screen,
    mut changed: impl FnMut(Region),
) {
    if old.page != new.page {
        for area in [old.link_bounds(screen), new.link_bounds(screen)]
            .into_iter()
            .flatten()
        {
            changed(area);
        }
    }
    if !new.shows_board() && (old.page != new.page || old.username != new.username) {
        changed(bounds(screen));
    } else if !new.shows_board()
        && old.online != new.online
        && new.username.is_some()
        && let Some(region) = online_dot_bounds(screen)
    {
        changed(region);
    }
    if old.pressed != new.pressed {
        for (control, navigation) in [(old.pressed, old), (new.pressed, new)] {
            if let Some(control) = control
                && let Some(region) = pressed_region(control, screen, navigation)
            {
                changed(region);
            }
        }
    }
    if old.overlay != new.overlay {
        let before = old.overlay_bounds(screen);
        let after = new.overlay_bounds(screen);
        if let Some(region) = before {
            changed(region);
        }
        if let Some(region) = after.filter(|region| Some(*region) != before) {
            changed(region);
        }
    }
}

pub(crate) fn paint_overlay(menu: &Navigation, screen: Screen, pixels: &mut [u8]) {
    if let Some(overlay) = &menu.overlay
        && let Some(region) = account::bounds(screen, overlay)
    {
        account::paint(screen, region, overlay, pixels);
        if let Some(pressed) = menu.pressed
            && let Some(button) = button(pressed, screen, menu)
        {
            button.paint_pressed(screen, pixels);
        }
    }
}

pub(crate) fn paint_overlay_region(
    menu: &Navigation,
    screen: Screen,
    pixels: &mut [u8],
    clip: Region,
) {
    if clip.x >= clip.right || clip.y >= clip.bottom {
        return;
    }
    crate::ui::with_clip(Some(clip), || paint_overlay(menu, screen, pixels));
}

#[cfg(test)]
mod tests;
