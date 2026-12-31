//! Centered panel, header, close target and shadow shared by all app dialogs.
use super::{Button, SHADOW, border_thick, draw_diagonal, fill, paint_shadow, text_left, unit};
use crate::{Region, Screen};

pub(crate) const DEFAULT_WIDTH: usize = 760;
pub(crate) const BORDER: usize = 2;
pub(crate) const HEADER_HEIGHT: usize = 56;
pub(crate) const HEADER_RULE: usize = 2;
const CLOSE_WIDTH: usize = 58;

const CLOSE_STROKE: usize = 2;
const TITLE_INSET: usize = 24;
const TITLE_SIZE: usize = 34;
const HEADER_FILL: u8 = 235;

#[derive(Clone, Copy)]
pub(crate) struct DialogFrame {
    pub panel: Region,
    pub bounds: Region,
    pub header: Region,
    pub close: Button,
}

impl DialogFrame {
    pub fn panel_width(screen: Screen, content: Region, width: usize) -> usize {
        unit(screen, width).min(content.width().saturating_sub(unit(screen, SHADOW)))
    }

    pub fn centered(screen: Screen, content: Region, width: usize, height: usize) -> Self {
        let shadow = unit(screen, SHADOW);
        let width = Self::panel_width(screen, content, width);
        let height = unit(screen, height).min(content.height().saturating_sub(shadow));
        let x = content.x + content.width().saturating_sub(width + shadow) / 2;
        let y = content.y + content.height().saturating_sub(height + shadow) / 2;
        Self::new(
            screen,
            Region {
                x,
                y,
                right: x + width,
                bottom: y + height,
            },
        )
    }

    pub fn new(screen: Screen, panel: Region) -> Self {
        let shadow = unit(screen, SHADOW);
        let bounds = Region {
            right: panel.right + shadow,
            bottom: panel.bottom + shadow,
            ..panel
        };
        let header = Region {
            bottom: (panel.y + unit(screen, HEADER_HEIGHT)).min(panel.bottom),
            ..panel
        };
        let target = Region {
            x: panel
                .right
                .saturating_sub(unit(screen, CLOSE_WIDTH))
                .max(panel.x),
            ..header
        };
        Self {
            panel,
            header,
            bounds,
            close: close_button(screen, target),
        }
    }

    pub fn paint_close_pressed(&self, screen: Screen, pixels: &mut [u8]) {
        Button::square(self.close.target)
            .with_feedback(self.close.feedback)
            .paint_pressed(screen, pixels);
    }

    pub fn paint(&self, screen: Screen, title: &str, close_size: Option<usize>, pixels: &mut [u8]) {
        let panel = self.panel;
        let header_bottom = self.header.bottom;
        paint_shadow(screen, panel, self.bounds, pixels);
        fill(screen, panel, pixels, 255);
        let border = unit(screen, BORDER).max(1);
        if panel.y + border < header_bottom && panel.x + border < panel.right.saturating_sub(border)
        {
            fill(
                screen,
                Region {
                    x: panel.x + border,
                    y: panel.y + border,
                    right: panel.right.saturating_sub(border),
                    bottom: header_bottom,
                },
                pixels,
                HEADER_FILL,
            );
        }
        border_thick(screen, panel, pixels, BORDER);
        let close = close_size.map(|_| self.close.target);
        let title_left = panel.x + unit(screen, TITLE_INSET);
        let title_right = close
            .map_or(panel.right, |region| region.x)
            .saturating_sub(unit(screen, TITLE_INSET))
            .max(title_left);
        text_left(
            screen,
            Region {
                x: title_left,
                y: panel.y,
                right: title_right,
                bottom: header_bottom,
            },
            title,
            TITLE_SIZE,
            pixels,
        );
        if let Some(size) = close_size {
            let close = self.close.target;
            let separator = unit(screen, BORDER).max(1);
            fill(
                screen,
                Region {
                    x: close.x,
                    y: panel.y,
                    right: (close.x + separator).min(panel.right),
                    bottom: header_bottom,
                },
                pixels,
                0,
            );
            draw_close(screen, close, size, pixels);
        }
        let rule = unit(screen, HEADER_RULE).max(1);
        if header_bottom + rule <= panel.bottom {
            fill(
                screen,
                Region {
                    x: panel.x,
                    y: header_bottom,
                    right: panel.right,
                    bottom: header_bottom + rule,
                },
                pixels,
                0,
            );
        }
    }
}
pub(crate) fn close_button(screen: Screen, close: Region) -> Button {
    // The header rule starts below the hit box.
    let border = unit(screen, BORDER).max(1);
    let x = (close.x + border).min(close.right);
    Button::borderless(close).with_feedback(Region {
        x,
        y: (close.y + border).min(close.bottom),
        right: close.right.saturating_sub(border).max(x),
        ..close
    })
}

fn draw_close(screen: Screen, region: Region, size: usize, pixels: &mut [u8]) {
    let side = unit(screen, size).min(region.width()).min(region.height());
    if side == 0 {
        return;
    }
    let left = region.x + (region.width() - side) / 2;
    let right = left + side;
    let top = region.y + (region.height() - side) / 2;
    let bottom = top + side;
    let thick = unit(screen, CLOSE_STROKE)
        .max(1)
        .min(region.width())
        .min(region.height());
    draw_diagonal(screen, (left, top), (right, bottom), thick, pixels);
    draw_diagonal(screen, (right, top), (left, bottom), thick, pixels);
}
