//! A read-only snapshot. No device I/O or timers in the drawing path.
mod glyphs;
use super::{Region, Screen};
use glyphs::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusLine {
    /// Local hour and minute in 24-hour notation.
    pub time: Option<(u8, u8)>,
    /// Charge and signal strengths in percent. None means unknown.
    pub battery: Option<u8>,
    pub wifi: Option<u8>,
    pub cellular: Option<u8>,
}
impl StatusLine {
    fn indicators(self) -> [Option<u8>; 3] {
        [self.cellular, self.wifi, self.battery]
    }
    pub const EMPTY: Self = Self {
        time: None,
        battery: None,
        wifi: None,
        cellular: None,
    };
}

impl Screen {
    pub const fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            status: StatusLine::EMPTY,
            board_area: None,
        }
    }
    /// Show the strip only while at least one valid reading is available.
    pub fn with_status(mut self, mut status: StatusLine) -> Self {
        status.time = status.time.filter(|&(h, m)| h < 24 && m < 60);
        for field in [&mut status.battery, &mut status.wifi, &mut status.cellular] {
            *field = field.filter(|&n| n <= 100);
        }
        self.status = status;
        if self.board_area.is_some() {
            self.for_analysis()
        } else {
            self
        }
    }
    fn content_height(self) -> usize {
        self.width.min(self.height).div_ceil(28)
    }
    /// Horizontal inset used by the status readings and the engine strip.
    pub(crate) fn status_margin(self) -> usize {
        self.content_height() / 3
    }
    /// Total inset, including the thin rule below the readings.
    pub fn status_height(self) -> usize {
        if self.status == StatusLine::EMPTY {
            return 0;
        }
        (self.content_height() + self.width.min(self.height).div_ceil(1000)).min(self.height)
    }
    pub(crate) fn same_layout(self, other: Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.board_area == other.board_area
            && self.status_height() == other.status_height()
    }
    pub(crate) fn status_damage(self, old: StatusLine, mut changed: impl FnMut(Region)) {
        if self.status_height() == 0 {
            return;
        }
        let h = self.content_height();
        if self.status.time != old.time {
            changed(Region {
                x: 0,
                y: 0,
                right: (3 * h).min(self.width),
                bottom: h,
            });
        }
        if self.status.indicators() != old.indicators() {
            changed(Region {
                x: self.width.saturating_sub(5 * h),
                y: 0,
                right: self.width,
                bottom: h,
            });
        }
    }
    pub(crate) fn paint_status(self, previous: Option<StatusLine>, pixels: &mut [u8]) {
        if self.status_height() == 0 {
            return;
        }
        let h = self.content_height();
        if previous.is_none() {
            pixels[..h * self.width].fill(255);
            pixels[h * self.width..self.status_height() * self.width].fill(96);
        }
        let old = previous.unwrap_or_default();
        if self.status == old {
            return;
        }
        self.status_damage(old, |r| {
            for row in r.rows(self.width) {
                pixels[row].fill(255)
            }
        });
        GLYPHS.with_borrow_mut(|cache| {
            if cache.height != h {
                *cache = Glyphs::new(h)
            }
            if self.status.time != old.time
                && let Some((hour, minute)) = self.status.time
            {
                let hour = hour as usize;
                let n = (hour + 11) % 12 + 1;
                let mut left = self.status_margin();
                let mut put = |glyph: usize| {
                    cache.blit(glyph, left, self.width, pixels);
                    left += cache.width(glyph);
                };
                if n >= 10 {
                    put(1)
                }
                put(n % 10);
                put(COLON);
                put(minute as usize / 10);
                put(minute as usize % 10);
                put(if hour < 12 { AM } else { PM });
            }
            if self.status.indicators() == old.indicators() {
                return;
            }
            let mut right = self.width.saturating_sub(self.status_margin());
            // Pack from the right. Missing readings reserve no space.
            if let Some(n) = self.status.battery {
                let width = cache.width(BATTERY);
                right = right.saturating_sub(width);
                cache.blit(BATTERY, right, self.width, pixels);
                let count = if n == 100 {
                    3
                } else if n >= 10 {
                    2
                } else {
                    1
                };
                let step = cache.width(SMALL);
                let mut x = right + (width.saturating_sub(count * step)) / 2;
                for i in (0..count).rev() {
                    let digit = (n as usize / 10usize.pow(i as u32)) % 10;
                    cache.blit(SMALL + digit, x, self.width, pixels);
                    x += step;
                }
            }
            for (base, levels, value) in
                [(WIFI, 4, self.status.wifi), (CELL, 5, self.status.cellular)]
            {
                if let Some(percent) = value {
                    let bars = (percent as usize * levels).div_ceil(100);
                    let x = right.saturating_sub(cache.width(base + bars));
                    cache.blit(base + bars, x, self.width, pixels);
                    right = x;
                }
            }
        });
    }
}

// A single grayscale strip per render thread, replaced on size changes.
thread_local! {static GLYPHS:std::cell::RefCell<Glyphs>=Default::default();}
struct Glyphs {
    height: usize,
    offsets: [usize; COUNT + 1],
    ink: Vec<u8>,
}
impl Default for Glyphs {
    fn default() -> Self {
        Self {
            height: 0,
            offsets: [0; COUNT + 1],
            ink: Vec::new(),
        }
    }
}
impl Glyphs {
    fn width(&self, id: usize) -> usize {
        self.offsets[id + 1] - self.offsets[id]
    }
    fn blit(&self, id: usize, x: usize, stride: usize, pixels: &mut [u8]) {
        let src = self.offsets[id];
        if x >= stride {
            return;
        }
        let width = self.width(id).min(stride - x);
        for (dst, row) in pixels
            .chunks_exact_mut(stride)
            .take(self.height)
            .zip(self.ink.chunks_exact(self.offsets[COUNT]))
        {
            for (p, &gray) in dst[x..x + width].iter_mut().zip(&row[src..src + width]) {
                *p = (*p).min(gray);
            }
        }
    }
    fn new(height: usize) -> Self {
        let mut offsets = [0; COUNT + 1];
        let scale = height as f32 / DESIGN_HEIGHT as f32;
        for id in 0..COUNT {
            let units = units(id);
            // Round each advance once. Every state of an icon (and each
            // digit) occupies the same width even at fractional scales.
            let width = ((units * height + DESIGN_HEIGHT / 2) / DESIGN_HEIGHT).max(1);
            offsets[id + 1] = offsets[id] + width;
        }
        let mut img =
            tiny_skia::Pixmap::new(offsets[COUNT] as u32, height as u32).expect("status strip");
        for (id, glyph) in crate::artwork::STATUS.iter().enumerate() {
            let width = offsets[id + 1] - offsets[id];
            let x = offsets[id] as f32 + (width as f32 - units(id) as f32 * scale) / 2.;
            glyph.draw(
                tiny_skia::Transform::from_scale(scale, scale).post_translate(x, 0.),
                &mut img,
            );
        }
        let ink = img
            .pixels()
            .iter()
            .map(|p| 255 - p.alpha() + p.red())
            .collect();
        Self {
            height,
            offsets,
            ink,
        }
    }
}

#[cfg(test)]
#[path = "../build/status.rs"]
mod reference;

#[test]
fn compiled_status_matches_the_svg_strip() {
    use std::fmt::Write;
    for height in [22, 29, 39, 46, 52, 78] {
        let atlas = Glyphs::new(height);
        let scale = height as f32 / DESIGN_HEIGHT as f32;
        let mut paths = String::new();
        for id in 0..COUNT {
            let x =
                atlas.offsets[id] as f32 + (atlas.width(id) as f32 - units(id) as f32 * scale) / 2.;
            write!(
                paths,
                r#"<g transform="translate({x}) scale({scale})">{}</g>"#,
                reference::paths(id)
            )
            .unwrap();
        }
        let width = atlas.offsets[COUNT];
        let svg = reference::svg(width, height, &paths);
        let tree =
            resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).unwrap();
        let mut image = tiny_skia::Pixmap::new(width as u32, height as u32).unwrap();
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut image.as_mut());
        assert!(
            atlas
                .ink
                .iter()
                .copied()
                .eq(image.pixels().iter().map(|p| 255 - p.alpha() + p.red())),
            "height {height}"
        );
    }
}

#[test]
fn all_status_glyphs_are_visible() {
    for h in [22, 29, 39, 46, 52, 78] {
        let atlas = Glyphs::new(h);
        for id in (0..=PM).chain(SMALL..COUNT) {
            let mut mask = vec![255; h * atlas.width(id)];
            atlas.blit(id, 0, atlas.width(id), &mut mask);
            assert!(mask.iter().any(|&v| v < 128));
        }
    }
}

#[test]
fn meridiem_spacing() {
    for h in [22, 29, 39, 46, 52, 78] {
        let atlas = Glyphs::new(h);
        for id in [AM, PM] {
            let width = atlas.width(id);
            let mut mask = vec![255; h * width];
            atlas.blit(id, 0, width, &mut mask);
            let mut columns = (0..width)
                .map(|x| mask[x..].iter().step_by(width).any(|&v| v < 128))
                .skip_while(|&ink| !ink)
                .skip_while(|&ink| ink);
            let gap = columns.by_ref().take_while(|&ink| !ink).count();
            assert!(gap > 0, "touching meridiem letters at height {h}");
            assert_eq!(columns.next(), Some(true), "missing M");
            assert_eq!(columns.last(), Some(false), "clipped M");
        }
    }
}

#[test]
fn indicator_edges_align_at_every_strength() {
    for height in [22, 29, 39, 43, 46, 52, 58, 78] {
        let atlas = Glyphs::new(height);
        for slots in [0..10, AM..BATTERY, WIFI..CELL, CELL..SMALL, SMALL..COUNT] {
            let advance = atlas.width(slots.start);
            assert!(slots.clone().all(|id| atlas.width(id) == advance));
        }
        let edges = |id: usize| {
            let mut ink = atlas
                .ink
                .chunks_exact(atlas.offsets[COUNT])
                .enumerate()
                .filter_map(|(y, row)| {
                    row[atlas.offsets[id]..atlas.offsets[id + 1]]
                        .iter()
                        .any(|&v| v < 250)
                        .then_some(y)
                });
            (ink.next().unwrap(), ink.next_back().unwrap())
        };
        // Rounded caps can cover one fewer antialiasing pixel than a
        // flat edge at fractional scales. Keep exact bounds on the presets.
        let tolerance = usize::from(!matches!(height, 39 | 46 | 52));
        let (top, bottom) = edges(BATTERY);
        for id in WIFI..SMALL {
            assert!(
                atlas.ink.chunks_exact(atlas.offsets[COUNT]).any(|row| {
                    row[atlas.offsets[id]..atlas.offsets[id + 1]]
                        .iter()
                        .any(|&v| v < 128)
                }),
                "radio state {id} must remain visible on a binary panel at height {height}"
            );
            let (a, b) = edges(id);
            assert!(
                a.abs_diff(top) <= tolerance && b.abs_diff(bottom) <= tolerance,
                "height {height}, slot {id}"
            );
        }
    }
}
