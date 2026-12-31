//! Action menu anchored above a footer or navigation bar.
use super::{SHADOW, border, fill, paint_shadow, text, unit};
use crate::{Region, Screen};

pub(crate) struct ActionMenu<const N: usize = 3> {
    pub panel: Region,
    pub bounds: Region,
}

impl<const N: usize> ActionMenu<N> {
    pub fn new(screen: Screen, content: Region) -> Self {
        let right = content
            .right
            .saturating_sub(unit(screen, 16))
            .max(content.x);
        let bottom = content
            .bottom
            .saturating_sub(unit(screen, 8))
            .max(content.y);
        let panel = Region {
            x: right.saturating_sub(unit(screen, 360)).max(content.x),
            y: bottom.saturating_sub(unit(screen, 80 * N)).max(content.y),
            right,
            bottom,
        };
        let shadow = unit(screen, SHADOW);
        let bounds = Region {
            right: (right + shadow).min(content.right),
            bottom: (bottom + shadow).min(content.bottom),
            ..panel
        };
        Self { panel, bounds }
    }

    pub fn rows(&self) -> [Region; N] {
        let panel = self.panel;
        let edge = |i| panel.y + panel.height() * i / N;
        std::array::from_fn(|i| Region {
            y: edge(i),
            bottom: edge(i + 1),
            ..panel
        })
    }

    pub fn hit(&self, x: usize, y: usize) -> Option<usize> {
        self.rows().iter().position(|row| row.contains(x, y))
    }

    // Keep the border and divider visible without shrinking the touch targets.
    pub fn highlight_region(&self, screen: Screen, index: usize) -> Region {
        let row = self.rows()[index];
        let inset = unit(screen, 2)
            .max(1)
            .min(row.width() / 2)
            .min(row.height() / 2);
        Region {
            x: row.x + inset,
            right: row.right - inset,
            y: row.y + if index == 0 { inset } else { inset.min(1) },
            bottom: if index + 1 < N {
                row.bottom
            } else {
                row.bottom - inset
            },
        }
    }

    pub fn button(&self, screen: Screen, index: usize) -> super::Button {
        super::Button::square(self.rows()[index])
            .with_feedback(self.highlight_region(screen, index))
    }

    pub fn paint(&self, screen: Screen, labels: [&str; N], pixels: &mut [u8]) {
        paint_shadow(screen, self.panel, self.bounds, pixels);
        fill(screen, self.panel, pixels, 255);
        border(screen, self.panel, pixels);
        for (index, (row, label)) in self.rows().into_iter().zip(labels).enumerate() {
            if index > 0 {
                fill(
                    screen,
                    Region {
                        bottom: (row.y + 1).min(row.bottom),
                        ..row
                    },
                    pixels,
                    128,
                );
            }
            text(screen, row, label, 34, pixels);
        }
    }
}
