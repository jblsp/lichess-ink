//! Shared account views. Render snapshots contain only public display data.
use crate::dialog::{self, ActionStyle, Dialog};
use crate::ui::*;
use crate::{Region, Screen, navigation};
use qrcode::{Color, EcLevel, QrCode};
use std::sync::Arc;

pub const SIGN_IN_URL: &str = "https://lichess-ink.jblsp.com/auth/";
pub const PAIRING_SECONDS: u64 = 300;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountNotice {
    Unavailable,
    Expired,
    Denied,
    Storage,
    SignOutStorage,
    Revocation,
    RevocationSkipped,
}

impl AccountNotice {
    pub(crate) fn can_retry(self) -> bool {
        !matches!(
            self,
            Self::Revocation | Self::RevocationSkipped | Self::SignOutStorage
        )
    }

    pub(crate) fn message_lines(self) -> &'static [&'static str] {
        match self {
            Self::Unavailable => &["Sign-in is unavailable. Try again later."],
            Self::Expired => &["This code has expired."],
            Self::Denied => &["Sign-in was cancelled on Lichess."],
            Self::Storage | Self::SignOutStorage => &["Could not update the saved sign-in."],
            Self::Revocation => &[
                "Signed out on this reader.",
                "Lichess token revocation failed.",
            ],
            Self::RevocationSkipped => &[
                "Signed out on this reader.",
                "Offline. The Lichess token was not revoked.",
            ],
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct PairingCard {
    url: String,
    width: usize,
    modules: Vec<Color>,
}

impl PairingCard {
    pub fn new(code: &str) -> Option<Arc<Self>> {
        if code.len() != 10
            || !code
                .bytes()
                .all(|c| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&c))
        {
            return None;
        }
        let url = format!("{SIGN_IN_URL}#{}-{}", &code[..5], &code[5..]);
        let qr = QrCode::with_error_correction_level(&url, EcLevel::M).ok()?;
        let width = qr.width();
        Some(Arc::new(Self {
            url,
            width,
            modules: qr.into_colors(),
        }))
    }

    fn url(&self) -> &str {
        &self.url
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Overlay {
    Account,
    Connecting,
    Pairing(Arc<PairingCard>),
    Notice(AccountNotice),
    SignInNotice(AccountNotice),
    Finishing,
    SigningOut,
}

const PAGE_COLUMN_WIDTH: usize = 920;
const PAGE_TITLE_TOP: usize = 64;
const PAGE_TITLE_BOTTOM: usize = 128;
const PAGE_TITLE_SIZE: usize = 38;
const PAGE_SUBTITLE_TOP: usize = 132;
const PAGE_SUBTITLE_LINE: usize = 38;
const PAGE_SUBTITLE_SIZE: usize = 26;
const PAGE_SUBTITLE_RULE_GAP: usize = 18;
const PAGE_HEADER_RULE: usize = 198;
const SIGN_IN_SUBTITLES: [&str; 3] = [
    "Signing in to lichess.org. No extra permissions; this device stores your token until you sign out.",
    "By signing in, you accept lichess.org's Terms of Service and Privacy Policy.",
    "Lichess Ink is not affiliated with Lichess.",
];
const SIGN_IN_HEADER_RULE: usize =
    PAGE_SUBTITLE_TOP + SIGN_IN_SUBTITLES.len() * PAGE_SUBTITLE_LINE + PAGE_SUBTITLE_RULE_GAP;
const PAGE_FOOTER_BOTTOM: usize = 44;
const PAGE_ACTION_HEIGHT: usize = 70;
const PAGE_ACTION_GAP: usize = 20;
const PAGE_SINGLE_ACTION_WIDTH: usize = 360;
const PAGE_ACTION_RULE_GAP: usize = 22;
const PAIRING_QR_TOP: usize = 56;
const PAIRING_QR_MAX: usize = 540;
const PAIRING_QR_MARGIN: usize = 120;
const PAIRING_CAPTION_GAP: usize = 24;
const PAIRING_CAPTION_HEIGHT: usize = 44;
const PAIRING_DIVIDER_GAP: usize = 20;
const PAIRING_DIVIDER_HEIGHT: usize = 48;
const PAIRING_DIVIDER_X_GAP: usize = 22;
const PAIRING_INSTRUCTION_GAP: usize = 28;
const PAIRING_INSTRUCTION_HEIGHT: usize = 44;
const PAIRING_URL_GAP: usize = 8;
const PAIRING_URL_HEIGHT: usize = 48;
const PAIRING_CAPTION_SIZE: usize = 26;
const PAIRING_DIVIDER_SIZE: usize = 28;
const PAIRING_INSTRUCTION_SIZE: usize = 26;
const PAIRING_URL_SIZE: usize = 27;
const PAIRING_CAPTION: &str = "Scan to continue on your phone";
const PAIRING_DIVIDER: &str = "or";
const PAIRING_INSTRUCTION: &str = "Enter this URL in your browser:";

const NOTICE_RETRY_ACTIONS: &[dialog::Action<'static>] =
    &[dialog::Action::new("Try again", ActionStyle::Primary)];
const NOTICE_PAGE_RETRY_ACTIONS: &[dialog::Action<'static>] = &[
    dialog::Action::new("Try again", ActionStyle::Primary),
    dialog::Action::new("Cancel", ActionStyle::Quiet),
];
const NOTICE_DONE_ACTIONS: &[dialog::Action<'static>] =
    &[dialog::Action::new("Done", ActionStyle::Default)];
const NO_ACTIONS: &[dialog::Action<'static>] = &[];
const SIGNING_OUT_MESSAGE: &[&str] = &["Signing out…"];
fn notice_title(notice: AccountNotice) -> &'static str {
    if notice.can_retry() {
        "Sign in"
    } else {
        "Account"
    }
}

fn notice_dialog(notice: AccountNotice) -> Dialog<'static> {
    let actions = match notice {
        _ if notice.can_retry() => NOTICE_RETRY_ACTIONS,
        _ => NO_ACTIONS,
    };
    Dialog::new(notice_title(notice))
        .message(notice.message_lines())
        .actions(actions)
        .footer()
}

fn signing_out_dialog() -> Dialog<'static> {
    Dialog::new("Sign out")
        .message(SIGNING_OUT_MESSAGE)
        .dismissible(false)
}

pub(crate) fn account_menu(screen: Screen) -> ActionMenu {
    ActionMenu::new(screen, navigation::content_bounds(screen))
}

pub(crate) fn bounds(screen: Screen, overlay: &Overlay) -> Option<Region> {
    match overlay {
        Overlay::Account => Some(account_menu(screen).bounds),
        Overlay::Notice(notice) => notice_dialog(*notice).bounds(screen),
        Overlay::SigningOut => signing_out_dialog().bounds(screen),
        Overlay::Connecting
        | Overlay::Pairing(_)
        | Overlay::SignInNotice(_)
        | Overlay::Finishing => {
            let page = navigation::page_bounds(screen);
            (page.width() > 0 && page.height() > 0).then_some(page)
        }
    }
}

fn page_column(screen: Screen, page: Region) -> Region {
    let width = unit(screen, PAGE_COLUMN_WIDTH).min(page.width());
    let x = page.x + (page.width() - width) / 2;
    Region {
        x,
        y: page.y,
        right: x + width,
        bottom: page.bottom,
    }
}

fn page_line(screen: Screen, page: Region, top: usize, bottom: usize) -> Region {
    let column = page_column(screen, page);
    Region {
        x: column.x,
        right: column.right,
        y: (page.y + unit(screen, top)).min(page.bottom),
        bottom: (page.y + unit(screen, bottom)).min(page.bottom),
    }
}

fn page_actions(screen: Screen, page: Region) -> (Region, Region) {
    let column = page_column(screen, page);
    let height = unit(screen, PAGE_ACTION_HEIGHT);
    let bottom = page.bottom.saturating_sub(unit(screen, PAGE_FOOTER_BOTTOM));
    let y = bottom.saturating_sub(height);
    let gap = unit(screen, PAGE_ACTION_GAP);
    let width = column.width().saturating_sub(gap) / 2;
    let first = Region {
        x: column.x,
        y,
        right: (column.x + width).min(column.right),
        bottom,
    };
    let second = Region {
        x: column.right.saturating_sub(width),
        y,
        right: column.right,
        bottom,
    };
    (first, second)
}

fn page_single_action(screen: Screen, page: Region) -> Region {
    let column = page_column(screen, page);
    let height = unit(screen, PAGE_ACTION_HEIGHT);
    let bottom = page.bottom.saturating_sub(unit(screen, PAGE_FOOTER_BOTTOM));
    let y = bottom.saturating_sub(height);
    let width = unit(screen, PAGE_SINGLE_ACTION_WIDTH).min(column.width());
    let x = column.center().0.saturating_sub(width / 2);
    Region {
        x,
        y,
        right: (x + width).min(column.right),
        bottom,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OverlayHit {
    Close,
    Button(usize),
}

pub(crate) fn hit(screen: Screen, overlay: &Overlay, x: usize, y: usize) -> Option<OverlayHit> {
    match overlay {
        Overlay::Notice(notice) => match notice_dialog(*notice).hit(screen, x, y) {
            Some(dialog::Hit::Close) => Some(OverlayHit::Close),
            Some(dialog::Hit::Action(index)) => Some(OverlayHit::Button(index)),
            None => None,
        },
        _ => {
            let (first, second) = buttons(screen, overlay)?;
            if first.contains(x, y) {
                Some(OverlayHit::Button(0))
            } else if second.contains(x, y) {
                Some(OverlayHit::Button(1))
            } else {
                None
            }
        }
    }
}

pub(crate) fn hit_region(screen: Screen, overlay: &Overlay, hit: OverlayHit) -> Option<Region> {
    match hit {
        OverlayHit::Close => match overlay {
            Overlay::Notice(notice) => notice_dialog(*notice).close_bounds(screen),
            _ => None,
        },
        OverlayHit::Button(which) => {
            let (first, second) = buttons(screen, overlay)?;
            Some(if which == 0 { first } else { second })
        }
    }
}

fn notice_dialog_buttons(screen: Screen, notice: AccountNotice) -> Option<(Region, Region)> {
    let dialog = notice_dialog(notice);
    let first = dialog.action_bounds(screen, 0)?;
    let second = dialog.action_bounds(screen, 1).unwrap_or(first);
    Some((first, second))
}

fn notice_page_buttons(screen: Screen, notice: AccountNotice) -> Option<(Region, Region)> {
    let page = navigation::page_bounds(screen);
    if notice.can_retry() {
        Some(page_actions(screen, page))
    } else {
        let done = page_single_action(screen, page);
        Some((done, done))
    }
}

pub(crate) fn action_style(overlay: &Overlay, index: usize) -> ActionStyle {
    let actions = match overlay {
        Overlay::Notice(_) => NOTICE_RETRY_ACTIONS,
        Overlay::SignInNotice(notice) if notice.can_retry() => NOTICE_PAGE_RETRY_ACTIONS,
        Overlay::SignInNotice(_) => NOTICE_DONE_ACTIONS,
        _ => return ActionStyle::Quiet,
    };
    actions[index].style
}

pub(crate) fn buttons(screen: Screen, overlay: &Overlay) -> Option<(Region, Region)> {
    match overlay {
        Overlay::Finishing | Overlay::SigningOut => None,
        Overlay::Account => None,
        Overlay::Connecting | Overlay::Pairing(_) => {
            let cancel = page_single_action(screen, navigation::page_bounds(screen));
            Some((cancel, cancel))
        }
        Overlay::Notice(notice) => notice_dialog_buttons(screen, *notice),
        Overlay::SignInNotice(notice) => notice_page_buttons(screen, *notice),
    }
}

fn paint_page_header(
    screen: Screen,
    page: Region,
    title: &str,
    subtitle: &[&str],
    pixels: &mut [u8],
) {
    text(
        screen,
        page_line(screen, page, PAGE_TITLE_TOP, PAGE_TITLE_BOTTOM),
        title,
        PAGE_TITLE_SIZE,
        pixels,
    );
    for (index, line) in subtitle.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let top = PAGE_SUBTITLE_TOP + index * PAGE_SUBTITLE_LINE;
        text(
            screen,
            page_line(screen, page, top, top + PAGE_SUBTITLE_LINE),
            line,
            PAGE_SUBTITLE_SIZE,
            pixels,
        );
    }
    let column = page_column(screen, page);
    let rule_design = if subtitle.is_empty() {
        PAGE_HEADER_RULE
    } else {
        PAGE_SUBTITLE_TOP + subtitle.len() * PAGE_SUBTITLE_LINE + PAGE_SUBTITLE_RULE_GAP
    };
    let rule_y = page.y + unit(screen, rule_design);
    let thick = unit(screen, 1).max(1);
    if rule_y + thick <= page.bottom {
        fill(
            screen,
            Region {
                x: column.x,
                y: rule_y,
                right: column.right,
                bottom: rule_y + thick,
            },
            pixels,
            160,
        );
    }
}

fn paint_page_footer_rule(screen: Screen, page: Region, action_y: usize, pixels: &mut [u8]) {
    let column = page_column(screen, page);
    let rule_y = action_y.saturating_sub(unit(screen, PAGE_ACTION_RULE_GAP));
    let thick = unit(screen, 1).max(1);
    if rule_y >= page.y && rule_y + thick <= page.bottom {
        fill(
            screen,
            Region {
                x: column.x,
                y: rule_y,
                right: column.right,
                bottom: rule_y + thick,
            },
            pixels,
            160,
        );
    }
}

fn paint_connecting_page(screen: Screen, page: Region, pixels: &mut [u8]) {
    fill(screen, page, pixels, 255);
    paint_page_header(screen, page, "Sign in with another device", &[], pixels);
    let cancel = page_single_action(screen, page);
    let region = Region {
        x: page.x,
        y: page.y + unit(screen, PAGE_HEADER_RULE),
        right: page.right,
        bottom: cancel.y.saturating_sub(unit(screen, PAGE_ACTION_RULE_GAP)),
    };
    text(screen, region, "Connecting…", 30, pixels);
    paint_page_footer_rule(screen, page, cancel.y, pixels);
    dialog::paint_action(
        screen,
        cancel,
        dialog::Action::new("Cancel", ActionStyle::Quiet),
        false,
        pixels,
    );
}

struct PairingLayout {
    qr: Region,
    caption: Region,
    divider: Region,
    instruction: Region,
    url: Region,
}

impl PairingLayout {
    fn new(screen: Screen, page: Region, cancel_y: usize) -> Self {
        let column = page_column(screen, page);
        let header_bottom = page.y + unit(screen, SIGN_IN_HEADER_RULE);
        let footer_top = cancel_y.saturating_sub(unit(screen, PAGE_ACTION_RULE_GAP));
        let available = footer_top.saturating_sub(header_bottom);
        let information = PAIRING_CAPTION_GAP
            + PAIRING_CAPTION_HEIGHT
            + PAIRING_DIVIDER_GAP
            + PAIRING_DIVIDER_HEIGHT
            + PAIRING_INSTRUCTION_GAP
            + PAIRING_INSTRUCTION_HEIGHT
            + PAIRING_URL_GAP
            + PAIRING_URL_HEIGHT;
        let top = unit(screen, PAIRING_QR_TOP);
        let max_qr = unit(screen, PAIRING_QR_MAX)
            .min(page.width().saturating_sub(unit(screen, PAIRING_QR_MARGIN)));
        let qr_side = max_qr.min(available.saturating_sub(unit(screen, information) + top));
        let center = column.center().0;
        let qr_left = center.saturating_sub(qr_side / 2);
        let qr_top = header_bottom.saturating_add(top).min(page.bottom);
        let qr = Region {
            x: qr_left,
            y: qr_top,
            right: (qr_left + qr_side).min(column.right),
            bottom: (qr_top + qr_side).min(page.bottom),
        };
        let mut y = qr.bottom;
        let mut line = |gap: usize, height: usize| {
            y = y.saturating_add(unit(screen, gap));
            let top = y.min(page.bottom);
            let bottom = (y.saturating_add(unit(screen, height))).min(page.bottom);
            let region = Region {
                x: column.x,
                y: top,
                right: column.right,
                bottom,
            };
            y = bottom;
            region
        };
        let caption = line(PAIRING_CAPTION_GAP, PAIRING_CAPTION_HEIGHT);
        let divider = line(PAIRING_DIVIDER_GAP, PAIRING_DIVIDER_HEIGHT);
        let instruction = line(PAIRING_INSTRUCTION_GAP, PAIRING_INSTRUCTION_HEIGHT);
        let url = line(PAIRING_URL_GAP, PAIRING_URL_HEIGHT);
        Self {
            qr,
            caption,
            divider,
            instruction,
            url,
        }
    }
}

fn paint_or_divider(screen: Screen, region: Region, pixels: &mut [u8]) {
    if region.width() == 0 || region.height() == 0 {
        return;
    }
    let text_width = measure(
        screen,
        PAIRING_DIVIDER,
        PAIRING_DIVIDER_SIZE,
        region.width(),
    );
    let text_left = region.x + region.width().saturating_sub(text_width) / 2;
    let gap = unit(screen, PAIRING_DIVIDER_X_GAP);
    let thick = unit(screen, 1).max(1).min(region.height());
    let rule_y = region.y + (region.height() - thick) / 2;
    let left_right = text_left.saturating_sub(gap).max(region.x);
    if left_right > region.x {
        fill(
            screen,
            Region {
                x: region.x,
                y: rule_y,
                right: left_right,
                bottom: rule_y + thick,
            },
            pixels,
            160,
        );
    }
    let right_left = (text_left + text_width + gap).min(region.right);
    if right_left < region.right {
        fill(
            screen,
            Region {
                x: right_left,
                y: rule_y,
                right: region.right,
                bottom: rule_y + thick,
            },
            pixels,
            160,
        );
    }
    text(
        screen,
        region,
        PAIRING_DIVIDER,
        PAIRING_DIVIDER_SIZE,
        pixels,
    );
}

pub(crate) fn qr_bounds(screen: Screen) -> Region {
    let page = navigation::page_bounds(screen);
    PairingLayout::new(screen, page, page_single_action(screen, page).y).qr
}

fn paint_pairing_page(screen: Screen, page: Region, card: &PairingCard, pixels: &mut [u8]) {
    fill(screen, page, pixels, 255);
    paint_page_header(
        screen,
        page,
        "Sign in with another device",
        &SIGN_IN_SUBTITLES,
        pixels,
    );
    let cancel = page_single_action(screen, page);
    let layout = PairingLayout::new(screen, page, cancel.y);
    qr(screen, layout.qr, card, pixels);
    text(
        screen,
        layout.caption,
        PAIRING_CAPTION,
        PAIRING_CAPTION_SIZE,
        pixels,
    );
    paint_or_divider(screen, layout.divider, pixels);
    text(
        screen,
        layout.instruction,
        PAIRING_INSTRUCTION,
        PAIRING_INSTRUCTION_SIZE,
        pixels,
    );
    mono_text(screen, layout.url, card.url(), PAIRING_URL_SIZE, pixels);
    paint_page_footer_rule(screen, page, cancel.y, pixels);
    dialog::paint_action(
        screen,
        cancel,
        dialog::Action::new("Cancel", ActionStyle::Quiet),
        false,
        pixels,
    );
}

fn paint_finishing_page(screen: Screen, page: Region, pixels: &mut [u8]) {
    fill(screen, page, pixels, 255);
    paint_page_header(screen, page, "Sign in", &[], pixels);
    let region = Region {
        x: page.x,
        y: page.y + unit(screen, PAGE_HEADER_RULE),
        right: page.right,
        bottom: page.bottom,
    };
    text(screen, region, "Finishing sign-in…", 30, pixels);
}

fn paint_sign_in_notice_page(
    screen: Screen,
    page: Region,
    notice: AccountNotice,
    pixels: &mut [u8],
) {
    fill(screen, page, pixels, 255);
    paint_page_header(screen, page, notice_title(notice), &[], pixels);
    let (first, second) = if notice.can_retry() {
        page_actions(screen, page)
    } else {
        let done = page_single_action(screen, page);
        (done, done)
    };
    let top = page.y + unit(screen, PAGE_HEADER_RULE);
    let bottom = first.y.saturating_sub(unit(screen, PAGE_ACTION_RULE_GAP));
    let lines = notice.message_lines();
    let line_height = unit(screen, 44);
    let total = lines.len() * line_height;
    let mut y = top + bottom.saturating_sub(top).saturating_sub(total) / 2;
    let column = page_column(screen, page);
    for line in lines {
        let region = Region {
            x: column.x,
            y,
            right: column.right,
            bottom: (y + line_height).min(page.bottom),
        };
        text(screen, region, line, 28, pixels);
        y = y.saturating_add(line_height);
    }
    paint_page_footer_rule(screen, page, first.y, pixels);
    let actions = if notice.can_retry() {
        NOTICE_PAGE_RETRY_ACTIONS
    } else {
        NOTICE_DONE_ACTIONS
    };
    for (index, action) in actions.iter().enumerate() {
        let region = if index == 0 { first } else { second };
        dialog::paint_action(screen, region, *action, false, pixels);
    }
}

pub(crate) fn paint(screen: Screen, area: Region, overlay: &Overlay, pixels: &mut [u8]) {
    match overlay {
        Overlay::Notice(notice) => notice_dialog(*notice).paint(screen, area, pixels),
        Overlay::SigningOut => signing_out_dialog().paint(screen, area, pixels),
        Overlay::Connecting => paint_connecting_page(screen, area, pixels),
        Overlay::Pairing(card) => paint_pairing_page(screen, area, card, pixels),
        Overlay::SignInNotice(notice) => {
            paint_sign_in_notice_page(screen, area, *notice, pixels);
        }
        Overlay::Finishing => paint_finishing_page(screen, area, pixels),
        Overlay::Account => account_menu(screen).paint(
            screen,
            [crate::preferences::TITLE, "Sign out", "Quit"],
            pixels,
        ),
    }
}

fn qr(screen: Screen, area: Region, card: &PairingCard, pixels: &mut [u8]) {
    let step = area.height().min(area.width()) / (card.width + 8);
    let (cx, cy) = area.center();
    let x = cx - (step * card.width) / 2;
    let y = cy - (step * card.width) / 2;
    if step == 0 {
        return;
    }
    for (i, module) in card.modules.iter().enumerate() {
        if *module == Color::Dark {
            let x = x + i % card.width * step;
            let y = y + i / card.width * step;
            fill(
                screen,
                Region {
                    x,
                    y,
                    right: x + step,
                    bottom: y + step,
                },
                pixels,
                0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_card_url_carries_the_reader_token() {
        let card = PairingCard::new("K0B0123ABC").unwrap();
        assert_eq!(
            card.url(),
            "https://lichess-ink.jblsp.com/auth/#K0B01-23ABC"
        );
        assert!(PairingCard::new("k0b0123abc").is_none());
        assert!(PairingCard::new("K0B0123ABI").is_none());
    }

    #[test]
    fn sign_in_headers_fit_larger_titles_and_legal_subtitles() {
        let with_status = Screen::new(1264, 1680).with_status(crate::StatusLine {
            time: Some((9, 15)),
            battery: Some(87),
            ..crate::StatusLine::default()
        });
        for screen in [
            Screen::new(1072, 1448),
            Screen::new(1264, 1680),
            Screen::new(1440, 1920),
            with_status,
        ] {
            let page = navigation::page_bounds(screen);
            let column = page_column(screen, page);
            for title in ["Sign in", "Sign in with another device"] {
                let width = measure(screen, title, PAGE_TITLE_SIZE, column.width());
                assert!(
                    width < column.width(),
                    "title truncated at {screen:?}: {title}"
                );
            }
            for line in SIGN_IN_SUBTITLES {
                let width = measure(screen, line, PAGE_SUBTITLE_SIZE, column.width());
                assert!(
                    width < column.width(),
                    "subtitle truncated at {screen:?}: {line}"
                );
            }
            let subtitle_bottom = PAGE_SUBTITLE_TOP + SIGN_IN_SUBTITLES.len() * PAGE_SUBTITLE_LINE;
            assert!(subtitle_bottom < SIGN_IN_HEADER_RULE);
        }
    }

    #[test]
    fn pairing_page_layout_orders_sections_and_fits_the_token_url() {
        let card = PairingCard::new("K0B0123ABC").unwrap();
        let with_status = Screen::new(1264, 1680).with_status(crate::StatusLine {
            time: Some((9, 15)),
            battery: Some(87),
            ..crate::StatusLine::default()
        });
        for screen in [
            Screen::new(1072, 1448),
            Screen::new(1264, 1680),
            Screen::new(1440, 1920),
            with_status,
        ] {
            let page = navigation::page_bounds(screen);
            let cancel = page_single_action(screen, page);
            let layout = PairingLayout::new(screen, page, cancel.y);
            assert_eq!(
                SIGN_IN_HEADER_RULE,
                PAGE_SUBTITLE_TOP
                    + SIGN_IN_SUBTITLES.len() * PAGE_SUBTITLE_LINE
                    + PAGE_SUBTITLE_RULE_GAP
            );
            let header_rule = page.y + unit(screen, SIGN_IN_HEADER_RULE);
            let footer_rule = cancel.y - unit(screen, PAGE_ACTION_RULE_GAP);
            let mut previous = header_rule;
            for region in [
                layout.qr,
                layout.caption,
                layout.divider,
                layout.instruction,
                layout.url,
            ] {
                assert!(
                    region.x < region.right && region.y < region.bottom,
                    "{screen:?}"
                );
                assert!(region.y >= previous, "{screen:?}");
                assert!(region.bottom <= footer_rule, "{screen:?}");
                assert!(
                    page.x <= region.x && region.right <= page.right,
                    "{screen:?}"
                );
                previous = region.bottom;
            }
            let url_width =
                crate::ui::mono_measure(screen, card.url(), PAIRING_URL_SIZE, layout.url.width());
            assert!(
                url_width < layout.url.width(),
                "URL truncated at {screen:?}"
            );
            let overlay = Overlay::Pairing(card.clone());
            assert_eq!(buttons(screen, &overlay), Some((cancel, cancel)));
            assert_eq!(
                hit(screen, &overlay, cancel.center().0, cancel.center().1),
                Some(OverlayHit::Button(0))
            );
        }
    }

    #[test]
    fn account_menu_paints_a_drop_shadow_matching_dialogs() {
        for screen in [
            Screen::new(1072, 1448),
            Screen::new(1264, 1680),
            Screen::new(1440, 1920),
        ] {
            let area = bounds(screen, &Overlay::Account).unwrap();
            let panel = account_menu(screen).panel;
            let shadow = unit(screen, SHADOW);
            assert_eq!(area.right, panel.right + shadow);
            assert_eq!(area.bottom, panel.bottom + shadow);
            let mut pixels = vec![255; screen.width * screen.height];
            paint(screen, area, &Overlay::Account, &mut pixels);
            let at = |x: usize, y: usize| pixels[y * screen.width + x];
            for row in &account_menu(screen).rows()[1..] {
                assert_eq!(at(panel.center().0, row.y), 128);
            }
            for y in panel.y + shadow..panel.bottom + shadow {
                for x in panel.right..area.right {
                    assert_eq!(at(x, y), SHADOW_FILL, "{screen:?} at {x},{y}");
                }
            }
            for y in panel.bottom..area.bottom {
                for x in panel.x + shadow..area.right {
                    assert_eq!(at(x, y), SHADOW_FILL, "{screen:?} at {x},{y}");
                }
            }

            for overlay in [
                Overlay::Account,
                Overlay::Notice(AccountNotice::Unavailable),
            ] {
                let area = bounds(screen, &overlay).unwrap();
                let panel = panel_from_area(screen, area);
                pixels.fill(128);
                pixels[panel.bottom * screen.width + panel.right] = 0;
                paint(screen, area, &overlay, &mut pixels);
                let at = |x: usize, y: usize| pixels[y * screen.width + x];
                assert_eq!(at(panel.right, panel.y), 128);
                assert_eq!(at(panel.x, panel.bottom), 128);
                assert_eq!(at(panel.right, panel.y + shadow), 100);
                assert_eq!(at(panel.x + shadow, panel.bottom), 100);
                assert_eq!(at(panel.right, panel.bottom), 0);
                assert_eq!(at(area.right - 1, area.bottom - 1), 100);
            }
        }
    }

    #[test]
    fn retry_pages_paint_each_interactive_action() {
        for screen in [Screen::new(1264, 1680), Screen::new(1072, 1448)] {
            let overlay = Overlay::SignInNotice(AccountNotice::Expired);
            let area = bounds(screen, &overlay).unwrap();
            let (retry, cancel) = buttons(screen, &overlay).unwrap();
            assert_ne!(retry, cancel);
            assert_eq!(
                hit(screen, &overlay, retry.center().0, retry.center().1),
                Some(OverlayHit::Button(0))
            );
            assert_eq!(
                hit(screen, &overlay, cancel.center().0, cancel.center().1),
                Some(OverlayHit::Button(1))
            );
            let mut pixels = vec![255; screen.width * screen.height];
            paint(screen, area, &overlay, &mut pixels);
            for region in [retry, cancel] {
                assert!(
                    region
                        .rows(screen.width)
                        .any(|row| pixels[row].iter().any(|&pixel| pixel < 255)),
                    "{screen:?} {region:?}"
                );
            }
        }
    }
}
