//! Reusable grayscale modal dialog layout and painting.
//!
//! Dialogs are centered within `navigation::content_bounds`, keep the bottom
//! navigation strip visible, and have a header title with an optional close
//! button. Actions are either list rows or footer buttons. Calling code owns
//! semantics and pressed-state inversion.
pub use crate::ui::button::{Action, ActionStyle, paint_action};
use crate::ui::{
    Button, DEFAULT_WIDTH, DialogFrame, HEADER_HEIGHT,
    button::{LABEL_INSET, LABEL_SIZE},
    fill,
    frame::{BORDER, HEADER_RULE},
    text, text_left, unit, wrap_text,
};
use crate::{Region, Screen, navigation};

const BODY_TOP: usize = 24;
const BODY_BOTTOM: usize = 22;
const ROW_HEIGHT: usize = 80;
const ROW_RULE_INSET: usize = 24;
const MESSAGE_HEIGHT: usize = 44;
const MESSAGE_SIZE: usize = 30;
const SECTION_GAP: usize = 26;
const FOOTER_INSET: usize = 32;
const ACTION_HEIGHT: usize = 68;
const ACTION_GAP: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Arrangement {
    Stacked,
    Footer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hit {
    Close,
    Action(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dialog<'a> {
    title: &'a str,
    message: &'a [&'a str],
    actions: &'a [Action<'a>],
    arrangement: Arrangement,
    width: usize,
    dismissible: bool,
}

impl<'a> Dialog<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            message: &[],
            actions: &[],
            arrangement: Arrangement::Stacked,
            width: DEFAULT_WIDTH,
            dismissible: true,
        }
    }

    pub fn message(mut self, message: &'a [&'a str]) -> Self {
        self.message = message;
        self
    }

    pub fn actions(mut self, actions: &'a [Action<'a>]) -> Self {
        self.actions = actions;
        self
    }

    pub fn footer(mut self) -> Self {
        self.arrangement = Arrangement::Footer;
        self
    }

    pub fn width(mut self, width: usize) -> Self {
        self.width = width;
        self
    }

    pub fn dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    fn header_bottom(&self, screen: Screen, area: Region) -> usize {
        (area.y + unit(screen, HEADER_HEIGHT)).min(area.bottom)
    }

    fn rule_thickness(&self, screen: Screen) -> usize {
        unit(screen, HEADER_RULE).max(1)
    }

    fn list_only(&self) -> bool {
        self.arrangement == Arrangement::Stacked
            && !self.actions.is_empty()
            && self.message.is_empty()
    }

    fn body_top(&self, screen: Screen, area: Region) -> usize {
        let base = self.header_bottom(screen, area) + self.rule_thickness(screen);
        if self.list_only() {
            base
        } else {
            base + unit(screen, BODY_TOP)
        }
    }

    fn wrapped_messages(&self, screen: Screen) -> Vec<&'a str> {
        let width =
            DialogFrame::panel_width(screen, navigation::content_bounds(screen), self.width)
                .saturating_sub(2 * unit(screen, BORDER));
        wrap_text(screen, self.message, MESSAGE_SIZE, width)
    }

    fn height(&self, message_lines: usize) -> usize {
        if self.list_only() {
            return HEADER_HEIGHT + HEADER_RULE + self.actions.len() * ROW_HEIGHT;
        }
        let mut height = HEADER_HEIGHT + HEADER_RULE + BODY_TOP + BODY_BOTTOM;
        if message_lines > 0 {
            height += message_lines * MESSAGE_HEIGHT;
        }
        if !self.actions.is_empty() {
            if message_lines > 0 {
                height += SECTION_GAP;
            }
            height += match self.arrangement {
                Arrangement::Stacked => self.actions.len() * ROW_HEIGHT,
                Arrangement::Footer => ACTION_HEIGHT,
            };
        }
        height
    }

    fn actions_top(&self, screen: Screen, area: Region, message_lines: usize) -> usize {
        let mut y = self.body_top(screen, area);
        if message_lines > 0 {
            y += message_lines * unit(screen, MESSAGE_HEIGHT);
            if !self.actions.is_empty() {
                y += unit(screen, SECTION_GAP);
            }
        }
        y
    }

    fn inner_x(&self, screen: Screen, area: Region) -> (usize, usize) {
        let inner = area.inset_x(unit(screen, BORDER));
        (inner.x, inner.right)
    }

    fn footer_inner_x(&self, screen: Screen, area: Region) -> (usize, usize) {
        let inner = area.inset_x(unit(screen, FOOTER_INSET));
        (inner.x, inner.right)
    }

    fn frame(&self, screen: Screen, lines: usize) -> Option<DialogFrame> {
        let content = navigation::content_bounds(screen);
        let height = self.height(lines);
        let frame = DialogFrame::centered(screen, content, self.width, height);
        (frame.panel.width() > 0
            && frame.panel.height() > 0
            && frame.panel.height() == unit(screen, height))
        .then_some(frame)
    }

    pub fn bounds(&self, screen: Screen) -> Option<Region> {
        Some(
            self.frame(screen, self.wrapped_messages(screen).len())?
                .bounds,
        )
    }

    pub fn close_bounds(&self, screen: Screen) -> Option<Region> {
        if !self.dismissible {
            return None;
        }
        Some(
            self.frame(screen, self.wrapped_messages(screen).len())?
                .close
                .target,
        )
    }

    pub fn action_bounds(&self, screen: Screen, index: usize) -> Option<Region> {
        let lines = self.wrapped_messages(screen).len();
        let area = self.frame(screen, lines)?.panel;
        self.action_region(screen, area, lines, index)
    }

    pub(crate) fn button(&self, screen: Screen, hit: Hit) -> Option<Button> {
        let lines = self.wrapped_messages(screen).len();
        let frame = self.frame(screen, lines)?;
        match hit {
            Hit::Close => self
                .dismissible
                .then(|| Button::square(frame.close.target).with_feedback(frame.close.feedback)),
            Hit::Action(index) => {
                let row = self.action_region(screen, frame.panel, lines, index)?;
                if self.arrangement == Arrangement::Footer {
                    return Some(self.actions[index].style.button(row));
                }
                // Keep the divider and panel outline outside the inverted row.
                let bottom = if index + 1 < self.actions.len() {
                    row.bottom.saturating_sub(unit(screen, 1).max(1))
                } else {
                    row.bottom.min(
                        frame
                            .panel
                            .bottom
                            .saturating_sub(unit(screen, BORDER).max(1)),
                    )
                };
                Some(Button::square(row).with_feedback(Region {
                    bottom: bottom.max(row.y),
                    ..row
                }))
            }
        }
    }

    fn action_region(
        &self,
        screen: Screen,
        area: Region,
        lines: usize,
        index: usize,
    ) -> Option<Region> {
        self.actions.get(index)?;
        let row_height = unit(screen, ROW_HEIGHT).max(1);
        let region = match self.arrangement {
            Arrangement::Stacked => {
                let (left, right) = self.inner_x(screen, area);
                let y = self.actions_top(screen, area, lines) + index * row_height;
                Region {
                    x: left,
                    y,
                    right,
                    bottom: (y + row_height).min(area.bottom),
                }
            }
            Arrangement::Footer => {
                let (left, right) = self.footer_inner_x(screen, area);
                let y = self.actions_top(screen, area, lines);
                let count = self.actions.len().max(1);
                let gap = unit(screen, ACTION_GAP);
                let available = right.saturating_sub(left).saturating_sub(gap * (count - 1));
                let width = available / count;
                let x = left + index * (width + gap);
                let end = if index + 1 == count {
                    right
                } else {
                    (x + width).min(right)
                };
                Region {
                    x,
                    y,
                    right: end.max(x),
                    bottom: (y + unit(screen, ACTION_HEIGHT)).min(area.bottom),
                }
            }
        };
        (region.x < region.right && region.y < region.bottom).then_some(region)
    }

    pub fn hit(&self, screen: Screen, x: usize, y: usize) -> Option<Hit> {
        let lines = self.wrapped_messages(screen).len();
        let frame = self.frame(screen, lines)?;
        if self.dismissible && frame.close.target.contains(x, y) {
            return Some(Hit::Close);
        }
        (0..self.actions.len()).find_map(|index| {
            self.action_region(screen, frame.panel, lines, index)
                .is_some_and(|region| region.contains(x, y))
                .then_some(Hit::Action(index))
        })
    }

    pub fn paint(&self, screen: Screen, area: Region, pixels: &mut [u8]) {
        let panel = crate::ui::panel_from_area(screen, area);
        DialogFrame::new(screen, panel).paint(
            screen,
            self.title,
            self.dismissible.then_some(10),
            pixels,
        );
        let (left, right) = self.inner_x(screen, panel);
        let body_top = self.body_top(screen, panel);
        let messages = self.wrapped_messages(screen);
        let lines = messages.len();
        if self.arrangement == Arrangement::Stacked {
            for (index, action) in self.actions.iter().enumerate() {
                let Some(region) = self.action_region(screen, panel, lines, index) else {
                    continue;
                };
                let label_region = region.inset_x(unit(screen, LABEL_INSET));
                text_left(screen, label_region, action.label, LABEL_SIZE, pixels);
                if index + 1 < self.actions.len() {
                    let rule_y = region.bottom.saturating_sub(unit(screen, 1).max(1));
                    let inset = unit(screen, ROW_RULE_INSET);
                    let rule_left = (region.x + inset).min(region.right);
                    let rule_right = region.right.saturating_sub(inset).max(rule_left);
                    let thickness = unit(screen, 1).max(1);
                    if rule_y + thickness <= panel.bottom {
                        fill(
                            screen,
                            Region {
                                x: rule_left,
                                y: rule_y,
                                right: rule_right,
                                bottom: rule_y + thickness,
                            },
                            pixels,
                            160,
                        );
                    }
                }
            }
        }
        if !self.message.is_empty() {
            let line_height = unit(screen, MESSAGE_HEIGHT);
            let mut y = body_top;
            for line in messages {
                text(
                    screen,
                    Region {
                        x: left,
                        y,
                        right,
                        bottom: (y + line_height).min(panel.bottom),
                    },
                    line,
                    MESSAGE_SIZE,
                    pixels,
                );
                y = y.saturating_add(line_height);
            }
        }
        if self.arrangement == Arrangement::Footer {
            for (index, action) in self.actions.iter().enumerate() {
                let Some(region) = self.action_region(screen, panel, lines, index) else {
                    continue;
                };
                paint_action(screen, region, *action, false, pixels);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_wrap_within_the_dialog() {
        let screen = Screen::new(1264, 1680);
        let short = Dialog::new("Title")
            .message(&["Short."])
            .footer()
            .width(420);
        let long = Dialog::new("Title")
            .message(&["Sign in with another device is unavailable right now."])
            .footer()
            .width(420);
        assert!(long.bounds(screen).unwrap().height() > short.bounds(screen).unwrap().height());
        let lines = long.wrapped_messages(screen);
        assert!(lines.len() > 1);
        assert_eq!(
            lines.join(" "),
            "Sign in with another device is unavailable right now."
        );
    }

    #[test]
    fn oversized_dialog_wraps_to_available_width_and_keeps_actions_inside() {
        use crate::StatusLine;
        let actions = [Action::new("Try again", ActionStyle::Primary)];
        let dialog = Dialog::new("Account").width(2000).footer().actions(&actions)
            .message(&["Sign in with another device is unavailable right now. Try again with a new code or return to the previous page and check your connection before trying again."]);
        for (w, h) in [(600, 800), (757, 1023), (1264, 1680), (1440, 1920)] {
            let screen = Screen::new(w, h);
            for screen in [
                screen,
                screen.with_status(StatusLine {
                    battery: Some(0),
                    ..StatusLine::EMPTY
                }),
            ] {
                let content = navigation::content_bounds(screen);
                let area = dialog.bounds(screen).unwrap();
                assert_eq!(area.width(), content.width());
                assert!(area.y >= content.y && area.bottom <= content.bottom);
                assert!(dialog.wrapped_messages(screen).len() > 1);
                let action = dialog.action_bounds(screen, 0).unwrap();
                let mut pixels = vec![255; w * h];
                dialog.paint(screen, area, &mut pixels);
                for (x, y) in [(action.x, action.y), (action.right - 1, action.bottom - 1)] {
                    assert_eq!(dialog.hit(screen, x, y), Some(Hit::Action(0)));
                    assert_eq!(pixels[y * w + x], 0);
                }
                assert_eq!(dialog.hit(screen, action.right, action.y), None);
                assert!(
                    pixels[..area.y * w]
                        .iter()
                        .chain(&pixels[area.bottom * w..])
                        .all(|&v| v == 255)
                );
            }
        }
    }

    #[test]
    fn stacked_and_footer_actions_fit_without_overlap() {
        for (width, height) in [(1264, 1680), (1072, 1448), (1440, 1920)] {
            let screen = Screen::new(width, height);
            let actions = [
                Action::new("First row", ActionStyle::Default),
                Action::new("Second row", ActionStyle::Default),
                Action::new("Third row", ActionStyle::Primary),
            ];
            for footer in [false, true] {
                let mut dialog = Dialog::new("Choose an option")
                    .message(&["A short explanation."])
                    .actions(&actions);
                if footer {
                    dialog = dialog.footer().width(700);
                }
                let area = dialog.bounds(screen).unwrap();
                let content = navigation::content_bounds(screen);
                assert!(content.contains(area.center().0, area.center().1));
                let close = dialog.close_bounds(screen).unwrap();
                assert!(area.contains(close.center().0, close.center().1));
                assert_eq!(
                    dialog.hit(screen, close.center().0, close.center().1),
                    Some(Hit::Close)
                );
                let mut regions: Vec<Region> = Vec::new();
                for (index, _) in actions.iter().enumerate() {
                    let region = dialog.action_bounds(screen, index).unwrap();
                    assert!(area.contains(region.center().0, region.center().1));
                    assert_eq!(
                        dialog.hit(screen, region.center().0, region.center().1),
                        Some(Hit::Action(index))
                    );
                    for other in &regions {
                        let overlap_x = region.x.max(other.x) < region.right.min(other.right);
                        let overlap_y = region.y.max(other.y) < region.bottom.min(other.bottom);
                        assert!(!(overlap_x && overlap_y), "{screen:?}");
                    }
                    regions.push(region);
                }
                assert_eq!(dialog.hit(screen, area.x, area.y), None);
                assert_eq!(dialog.action_bounds(screen, actions.len()), None);
            }
        }
    }

    #[test]
    fn dismissible_controls_close_hit_and_title_does_not_overlap() {
        let screen = Screen::new(1264, 1680);
        let actions = [Action::new("Try again", ActionStyle::Primary)];
        let dialog = Dialog::new("Account")
            .message(&["Message"])
            .actions(&actions)
            .footer();
        let area = dialog.bounds(screen).unwrap();
        let close = dialog.close_bounds(screen).unwrap();
        assert!(area.contains(close.center().0, close.center().1));
        assert_eq!(
            dialog.hit(screen, close.center().0, close.center().1),
            Some(Hit::Close)
        );
        let locked = dialog.dismissible(false);
        assert_eq!(locked.close_bounds(screen), None);
        assert_ne!(
            locked.hit(screen, close.center().0, close.center().1),
            Some(Hit::Close)
        );
    }

    #[test]
    fn painted_actions_and_close_have_visible_ink() {
        let screen = Screen::new(1264, 1680);
        let actions = [
            Action::new("Default", ActionStyle::Default),
            Action::new("Primary", ActionStyle::Primary),
        ];
        let dialog = Dialog::new("Title")
            .message(&["Message"])
            .actions(&actions)
            .footer();
        let area = dialog.bounds(screen).unwrap();
        let mut pixels = vec![255; screen.width * screen.height];
        dialog.paint(screen, area, &mut pixels);
        assert_eq!(pixels[area.y * screen.width + area.center().0], 0);
        let close = dialog.close_bounds(screen).unwrap();
        assert!(close.rows(screen.width).any(|row| pixels[row].contains(&0)));
        for index in 0..actions.len() {
            let region = dialog.action_bounds(screen, index).unwrap();
            assert!(
                region
                    .rows(screen.width)
                    .any(|row| pixels[row].iter().any(|&pixel| pixel < 255))
            );
        }
        let primary = dialog.action_bounds(screen, 1).unwrap();
        let corner = pixels[primary.y * screen.width + primary.x];
        assert_eq!(corner, 0);

        let stacked_actions = [
            Action::new("First", ActionStyle::Default),
            Action::new("Second", ActionStyle::Default),
        ];
        let stacked = Dialog::new("Choices").actions(&stacked_actions);
        let stacked_area = stacked.bounds(screen).unwrap();
        let mut pixels = vec![255; screen.width * screen.height];
        stacked.paint(screen, stacked_area, &mut pixels);
        let first = stacked.action_bounds(screen, 0).unwrap();
        let second = stacked.action_bounds(screen, 1).unwrap();
        assert!(
            first
                .rows(screen.width)
                .any(|row| { pixels[row].iter().any(|&pixel| pixel < 255) })
        );
        assert!(
            second
                .rows(screen.width)
                .any(|row| { pixels[row].iter().any(|&pixel| pixel < 255) })
        );
    }
}
