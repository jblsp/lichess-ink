//! A control keeps its entire touch target even when only its artwork changes.
use super::{border_thick, highlight, invert, text, text_left, unit};
use crate::{Region, Screen};

/// One contact owns its original button. Leaving it cancels the whole tap,
/// even if the pointer returns or crosses another button before release.
#[derive(Debug)]
pub struct ButtonPress {
    target: Option<Region>,
}

impl ButtonPress {
    pub(crate) fn new(target: Region) -> Self {
        Self {
            target: Some(target),
        }
    }

    pub fn update(&mut self, point: Option<crate::Point>) -> bool {
        self.target = self
            .target
            .filter(|r| point.is_some_and(|(x, y)| r.contains(x, y)));
        self.target.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Button {
    pub target: Region,
    pub feedback: Region,
    rounded: bool,
}

impl Button {
    pub fn square(target: Region) -> Self {
        Self {
            target,
            feedback: target,
            rounded: false,
        }
    }

    pub fn borderless(target: Region) -> Self {
        Self {
            rounded: true,
            ..Self::square(target)
        }
    }

    pub fn with_feedback(self, feedback: Region) -> Self {
        Self { feedback, ..self }
    }

    pub fn centered_icon(self, side: usize) -> Self {
        let target = self.target;
        let side = side.min(target.width()).min(target.height());
        let x = target.center().0 - side / 2;
        let y = target.center().1 - side / 2;
        self.with_feedback(Region {
            x,
            y,
            right: x + side,
            bottom: y + side,
        })
    }

    pub fn paint_pressed(self, screen: Screen, pixels: &mut [u8]) {
        if self.rounded {
            highlight(screen, self.feedback, pixels);
        } else {
            invert(screen, self.feedback, pixels);
        }
    }
}

pub(crate) const LABEL_INSET: usize = 32;
pub(crate) const LABEL_SIZE: usize = 34;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionStyle {
    Default,
    Primary,
    Quiet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Action<'a> {
    pub label: &'a str,
    pub style: ActionStyle,
}

impl<'a> Action<'a> {
    pub const fn new(label: &'a str, style: ActionStyle) -> Self {
        Self { label, style }
    }
}

impl ActionStyle {
    pub(crate) fn button(self, target: Region) -> Button {
        match self {
            Self::Quiet => Button::borderless(target),
            Self::Default | Self::Primary => Button::square(target),
        }
    }
}
/// Paints one shared dialog/full-page action in an already white region.
pub fn paint_action(
    screen: Screen,
    region: Region,
    action: Action<'_>,
    align_left: bool,
    pixels: &mut [u8],
) {
    let label_region = if align_left {
        region.inset_x(unit(screen, LABEL_INSET))
    } else {
        region
    };
    match action.style {
        ActionStyle::Default => border_thick(screen, region, pixels, 2),
        ActionStyle::Primary => border_thick(screen, region, pixels, 3),
        ActionStyle::Quiet => {}
    }
    if align_left && action.style != ActionStyle::Quiet {
        text_left(screen, label_region, action.label, LABEL_SIZE, pixels);
    } else {
        text(screen, label_region, action.label, LABEL_SIZE, pixels);
    }
}

#[test]
fn capture_uses_the_full_target_and_cannot_be_rearmed_by_motion() {
    let target = Region {
        x: 10,
        y: 10,
        right: 90,
        bottom: 60,
    };
    let button = Button::borderless(target).centered_icon(20);
    let mut press = ButtonPress::new(button.target);
    assert!(!button.feedback.contains(10, 10));
    assert!(press.update(Some((10, 10))));
    assert!(press.update(Some((89, 59))));
    assert!(!press.update(Some((90, 59))));
    assert!(!press.update(Some(target.center())));
    assert!(!ButtonPress::new(target).update(None));
}

#[test]
fn clipped_button_feedback_matches_the_same_part_of_a_full_draw() {
    let screen = Screen::new(758, 1024);
    let target = Region {
        x: 40,
        y: 60,
        right: 193,
        bottom: 128,
    };
    let clip = Region {
        x: 53,
        bottom: 100,
        ..target
    };
    for button in [
        Button::square(target),
        Button::borderless(target),
        Button::borderless(target).centered_icon(50),
    ] {
        let mut full = vec![210; screen.width * screen.height];
        let mut patch = full.clone();
        button.paint_pressed(screen, &mut full);
        super::with_clip(Some(clip), || button.paint_pressed(screen, &mut patch));
        for y in target.y..target.bottom {
            for x in target.x..target.right {
                let i = y * screen.width + x;
                assert_eq!(patch[i], if clip.contains(x, y) { full[i] } else { 210 });
            }
        }
    }
}
