//! Shared grayscale drawing primitives and cached Noto Sans text.
pub(crate) mod button;
pub(crate) use button::Button;
pub(crate) mod frame;
pub(crate) use frame::{DEFAULT_WIDTH, DialogFrame, HEADER_HEIGHT};
mod action_menu;
pub(crate) mod form;
pub(crate) use action_menu::ActionMenu;

use crate::{Region, Screen};
use ab_glyph::{Font, FontRef, PxScaleFont, ScaleFont, point};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::OnceLock,
};

pub(crate) const DESIGN_SIDE: usize = 1264;

pub(crate) fn scaled(short: usize, value: usize) -> usize {
    short * value / DESIGN_SIDE
}

pub(crate) fn unit(screen: Screen, value: usize) -> usize {
    scaled(screen.width.min(screen.height), value)
}

pub(crate) const SHADOW: usize = 4;
pub(crate) const SHADOW_FILL: u8 = 200;

pub(crate) fn panel_from_area(screen: Screen, area: Region) -> Region {
    let shadow = unit(screen, SHADOW);
    Region {
        right: area.right.saturating_sub(shadow).max(area.x),
        bottom: area.bottom.saturating_sub(shadow).max(area.y),
        ..area
    }
}

/// The two exposed strips of an offset rectangle, with the corner counted once.
fn shadow_strips(screen: Screen, panel: Region, bounds: Region) -> [Region; 2] {
    let offset = unit(screen, SHADOW);
    let right = panel.right.saturating_add(offset).min(bounds.right);
    let bottom = panel.bottom.saturating_add(offset).min(bounds.bottom);
    let x = panel.x.saturating_add(offset).max(bounds.x).min(right);
    let y = panel.y.saturating_add(offset).max(bounds.y).min(bottom);
    let split = panel.bottom.clamp(y, bottom);
    [
        Region {
            x: panel.right.max(x).min(right),
            y,
            right,
            bottom: split,
        },
        Region {
            x,
            y: split,
            right,
            bottom,
        },
    ]
}

pub(crate) fn paint_shadow(screen: Screen, panel: Region, bounds: Region, pixels: &mut [u8]) {
    shade(screen, panel, bounds, pixels, |_, _| true);
}

fn shade(
    screen: Screen,
    panel: Region,
    bounds: Region,
    pixels: &mut [u8],
    include: impl Fn(usize, usize) -> bool,
) {
    for strip in shadow_strips(screen, panel, bounds) {
        let strip = clipped(strip);
        if strip.width() == 0 {
            continue;
        }
        for (y, row) in strip.rows(screen.width).enumerate() {
            for (x, gray) in pixels[row].iter_mut().enumerate() {
                if include(strip.x + x, strip.y + y) {
                    *gray = ((u16::from(*gray) * u16::from(SHADOW_FILL) + 127) / 255) as u8;
                }
            }
        }
    }
}

/// Repeated presses retain the shadow. Only freshly painted background needs shading.
pub(crate) fn repaint_shadow(screen: Screen, panel: Region, pixels: &mut [u8], damage: &[Region]) {
    if !damage.is_empty() {
        shade(screen, panel, screen.content_bounds(), pixels, |x, y| {
            damage.iter().any(|r| r.contains(x, y))
        });
    }
}

pub(crate) fn fill(screen: Screen, region: Region, pixels: &mut [u8], value: u8) {
    let region = clipped(region);
    if region.x >= region.right || region.y >= region.bottom {
        return;
    }
    for row in region.rows(screen.width) {
        pixels[row].fill(value);
    }
}

thread_local! {
    static CLIP: Cell<Option<Region>> = const { Cell::new(None) };
}

/// Restricts shared drawing primitives to one damaged region.
pub(crate) fn with_clip<R>(clip: Option<Region>, draw: impl FnOnce() -> R) -> R {
    struct Restore(Option<Region>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CLIP.with(|clip| clip.set(self.0));
        }
    }
    let previous = CLIP.with(|cell| cell.replace(clip));
    let _restore = Restore(previous);
    draw()
}

fn clipped(region: Region) -> Region {
    CLIP.with(|cell| {
        cell.get().map_or(region, |clip| {
            let x = region.x.max(clip.x);
            let y = region.y.max(clip.y);
            let right = region.right.min(clip.right).max(x);
            let bottom = region.bottom.min(clip.bottom).max(y);
            Region {
                x,
                y,
                right,
                bottom,
            }
        })
    })
}

pub(crate) fn visible(region: Region) -> bool {
    let region = clipped(region);
    region.x < region.right && region.y < region.bottom
}

/// Borderless controls use a circle for square artwork, otherwise rounded corners.
/// Compute each span against the full shape, even during clipped overlay repaints.
pub(crate) fn highlight(screen: Screen, area: Region, pixels: &mut [u8]) {
    let side = area.width().min(area.height());
    let radius = if area.width() == area.height() {
        side / 2
    } else {
        unit(screen, 12).min(side / 2)
    };
    rounded_spans(screen, area, radius, pixels, |span| {
        for pixel in span {
            *pixel = 255 - *pixel;
        }
    });
}

pub(crate) fn fill_rounded(screen: Screen, area: Region, pixels: &mut [u8], gray: u8) {
    let radius = unit(screen, 12).min(area.width().min(area.height()) / 2);
    rounded_spans(screen, area, radius, pixels, |span| span.fill(gray));
}

fn rounded_spans(
    screen: Screen,
    area: Region,
    radius: usize,
    pixels: &mut [u8],
    mut draw: impl FnMut(&mut [u8]),
) {
    let clip = clipped(area);
    for y in clip.y..clip.bottom {
        let edge = (y - area.y).min(area.bottom - y - 1);
        let inset = corner_inset(radius, edge);
        let start = clip.x.max(area.x + inset);
        let end = clip.right.min(area.right - inset);
        if start < end {
            let row = y * screen.width;
            draw(&mut pixels[row + start..row + end]);
        }
    }
}

fn corner_inset(radius: usize, edge: usize) -> usize {
    if edge < radius {
        // Sample at pixel centers, doubled to keep both axes integral.
        let dy = 2 * (radius - edge) - 1;
        radius - (4 * radius * radius - dy * dy).isqrt().div_ceil(2)
    } else {
        0
    }
}

pub(crate) fn rounded_border(screen: Screen, area: Region, pixels: &mut [u8]) {
    let clip = clipped(area);
    let radius = unit(screen, 12).min(area.width().min(area.height()) / 2);
    let stroke = unit(screen, 2).max(1).min(radius);
    if stroke == 0 {
        return border(screen, area, pixels);
    }
    for y in clip.y..clip.bottom {
        let edge = (y - area.y).min(area.bottom - y - 1);
        let outer = corner_inset(radius, edge);
        let mut span = |left: usize, right: usize| {
            let start = left.max(clip.x);
            let end = right.min(clip.right);
            if start < end {
                pixels[y * screen.width + start..y * screen.width + end].fill(0);
            }
        };
        if edge < stroke {
            span(area.x + outer, area.right - outer);
        } else {
            let inner = stroke + corner_inset(radius - stroke, edge - stroke);
            span(area.x + outer, area.x + inner);
            span(area.right - inner, area.right - outer);
        }
    }
}

pub(crate) fn invert(screen: Screen, region: Region, pixels: &mut [u8]) {
    let region = clipped(region);
    if region.x >= region.right || region.y >= region.bottom {
        return;
    }
    for row in region.rows(screen.width) {
        for pixel in &mut pixels[row] {
            *pixel = 255 - *pixel;
        }
    }
}

pub(crate) fn border(screen: Screen, region: Region, pixels: &mut [u8]) {
    border_thick(screen, region, pixels, 2);
}

pub(crate) fn border_thick(screen: Screen, r: Region, pixels: &mut [u8], design: usize) {
    let thick = unit(screen, design).max(1).min(r.width()).min(r.height());
    if thick == 0 {
        return;
    }
    fill(
        screen,
        Region {
            bottom: r.y + thick,
            ..r
        },
        pixels,
        0,
    );
    fill(
        screen,
        Region {
            y: r.bottom - thick,
            ..r
        },
        pixels,
        0,
    );
    fill(
        screen,
        Region {
            right: r.x + thick,
            ..r
        },
        pixels,
        0,
    );
    fill(
        screen,
        Region {
            x: r.right - thick,
            ..r
        },
        pixels,
        0,
    );
}

/// Shared grayscale checkbox: black border when empty, filled with a white
/// checkmark when checked. `area` is the touch/target region; the box is
/// centered inside it at the same visual weight as Lichess's form check.
pub(crate) fn checkbox(screen: Screen, area: Region, checked: bool, pixels: &mut [u8]) {
    let side = unit(screen, 30).min(area.width()).min(area.height());
    if side == 0 {
        return;
    }
    let x = area.x + (area.width() - side) / 2;
    let y = area.y + (area.height() - side) / 2;
    let region = Region {
        x,
        y,
        right: x + side,
        bottom: y + side,
    };
    fill(screen, region, pixels, if checked { 0 } else { 255 });
    if !checked {
        border_thick(screen, region, pixels, 2);
        return;
    }
    let side = side as f32;
    let thick = (side * 0.12).max(1.5);
    let point = |fx: f32, fy: f32| (x as f32 + side * fx, y as f32 + side * fy);
    draw_segment(
        screen,
        region,
        point(0.23, 0.52),
        point(0.43, 0.72),
        thick,
        pixels,
        255,
    );
    draw_segment(
        screen,
        region,
        point(0.43, 0.72),
        point(0.78, 0.28),
        thick,
        pixels,
        255,
    );
}

pub(crate) fn draw_diagonal(
    screen: Screen,
    start: (usize, usize),
    end: (usize, usize),
    thick: usize,
    pixels: &mut [u8],
) {
    let steps = start.0.abs_diff(end.0).max(start.1.abs_diff(end.1));
    if steps == 0 {
        return;
    }
    let half = thick / 2;
    for step in 0..=steps {
        let x =
            start.0 as isize + (end.0 as isize - start.0 as isize) * step as isize / steps as isize;
        let y =
            start.1 as isize + (end.1 as isize - start.1 as isize) * step as isize / steps as isize;
        let x0 = (x - half as isize).max(0) as usize;
        let y0 = (y - half as isize).max(0) as usize;
        let x1 = (x + (thick - half - 1) as isize + 1).max(0) as usize;
        let y1 = (y + (thick - half - 1) as isize + 1).max(0) as usize;
        let region = Region {
            x: x0.min(screen.width),
            y: y0.min(screen.height),
            right: x1.max(x0 + 1).min(screen.width),
            bottom: y1.max(y0 + 1).min(screen.height),
        };
        if region.x < region.right && region.y < region.bottom {
            fill(screen, region, pixels, 0);
        }
    }
}

fn draw_segment(
    screen: Screen,
    clip: Region,
    start: (f32, f32),
    end: (f32, f32),
    thick: f32,
    pixels: &mut [u8],
    value: u8,
) {
    let clip = clipped(clip);
    if clip.x >= clip.right || clip.y >= clip.bottom {
        return;
    }
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len2 = dx * dx + dy * dy;
    let radius = thick * 0.5;
    for y in clip.y..clip.bottom {
        let py = y as f32 + 0.5;
        let row = y * screen.width;
        for x in clip.x..clip.right {
            let px = x as f32 + 0.5;
            let t = if len2 <= f32::EPSILON {
                0.0
            } else {
                (((px - start.0) * dx + (py - start.1) * dy) / len2).clamp(0.0, 1.0)
            };
            let cx = start.0 + dx * t;
            let cy = start.1 + dy * t;
            let distance = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
            let coverage = (0.5 + radius - distance).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let base = f32::from(pixels[row + x]);
            let mixed = base + (f32::from(value) - base) * coverage;
            pixels[row + x] = mixed.round().clamp(0.0, 255.0) as u8;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Sans,
    Player,
    Bold,
    Mono,
}

impl Face {
    fn font(self) -> &'static FontRef<'static> {
        static FONTS: [OnceLock<FontRef<'static>>; 4] = [const { OnceLock::new() }; 4];
        FONTS[self as usize]
            .get_or_init(|| FontRef::try_from_slice(self.data()).expect("embedded Noto font"))
    }

    fn data(self) -> &'static [u8] {
        match self {
            Self::Sans => include_bytes!("../assets/navigation/account-text.ttf"),
            Self::Player => include_bytes!("../assets/navigation/players-medium.ttf"),
            Self::Bold => include_bytes!("../assets/navigation/text-bold.ttf"),
            Self::Mono => include_bytes!("../assets/navigation/url-text.ttf"),
        }
    }
}

pub(crate) struct Text {
    value: String,
    face: Face,
    size: usize,
    pub(crate) width: usize,
    limit: usize,
    height: usize,
    ink: Vec<u8>,
}

thread_local! {
    static TEXT: RefCell<VecDeque<Text>> = const { RefCell::new(VecDeque::new()) };
}

// Use the same advances and padding as rasterize without caching every candidate line.
const TEXT_PADDING: usize = 4;

pub(crate) fn wrap_text<'a>(
    screen: Screen,
    paragraphs: &[&'a str],
    size: usize,
    width: usize,
) -> Vec<&'a str> {
    let mut lines = Vec::new();
    if paragraphs.is_empty() {
        return lines;
    }
    let font = Face::Sans.font().as_scaled(unit(screen, size) as f32);
    let available = width.saturating_sub(TEXT_PADDING) as f32;
    for &paragraph in paragraphs {
        let mut start = 0;
        let mut advance = 0.0;
        let mut gap = 0.0;
        let measure = |text: &str| {
            text.chars()
                .map(|c| font.h_advance(font.glyph_id(c)))
                .sum::<f32>()
        };
        let mut offset = 0;
        for chunk in paragraph.split_inclusive(char::is_whitespace) {
            let word = chunk.trim_end();
            let next = measure(word);
            if !word.is_empty() && advance > 0.0 && advance + gap + next > available {
                lines.push(paragraph[start..offset].trim_end());
                start = offset;
                advance = 0.0;
                gap = 0.0;
            }
            if !word.is_empty() {
                advance += gap + next;
                gap = 0.0;
            }
            gap += measure(&chunk[word.len()..]);
            offset += chunk.len();
        }
        lines.push(&paragraph[start..]);
    }
    lines
}

// Keep fractional advances until the final rounding, including the ellipsis.
fn layout_text<'a>(
    value: &'a str,
    font: &PxScaleFont<&FontRef<'_>>,
    limit: usize,
) -> (impl Iterator<Item = char> + 'a, usize) {
    let advance = |ch| font.h_advance(font.glyph_id(ch));
    let available = limit.saturating_sub(TEXT_PADDING) as f32;
    let mut width = value.chars().map(advance).sum::<f32>();
    let mut prefix = value;
    let clipped = width > available;
    if clipped {
        let ellipsis = advance('…');
        let mut remaining = available - ellipsis;
        width = 0.;
        for (offset, ch) in value.char_indices() {
            let step = advance(ch);
            remaining -= step;
            if remaining < 0. {
                prefix = &value[..offset];
                break;
            }
            width += step;
        }
        width += ellipsis;
    }
    let chars = prefix.chars().chain(clipped.then_some('…'));
    (chars, (width.ceil() as usize + TEXT_PADDING).min(limit))
}

fn rasterize(value: &str, face: Face, size: usize, limit: usize) -> Text {
    let font = face.font().as_scaled(size as f32);
    let (chars, width) = layout_text(value, &font, limit);
    let height = font.height().ceil() as usize + 4;
    let mut ink = vec![255; width * height];
    let mut x = 2.;
    for ch in chars {
        let mut glyph = font.scaled_glyph(ch);
        glyph.position = point(x, font.ascent() + 2.);
        x += font.h_advance(glyph.id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|col, row, coverage| {
                let col = bounds.min.x as i32 + col as i32;
                let row = bounds.min.y as i32 + row as i32;
                if col >= 0 && row >= 0 && (col as usize) < width && (row as usize) < height {
                    let p = &mut ink[row as usize * width + col as usize];
                    *p = (*p).min((255. * (1. - coverage)).round() as u8);
                }
            });
        }
    }
    Text {
        value: value.to_owned(),
        face,
        size,
        width,
        limit,
        height,
        ink,
    }
}

const TEXT_CAPACITY: usize = 96;

#[derive(Clone, Copy)]
enum Align {
    Center,
    Right,
    Left,
}

fn draw_text(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    face: Face,
    align: Align,
    pixels: &mut [u8],
) -> (usize, usize) {
    let size = unit(screen, design_size);
    if size == 0 || area.width() == 0 || area.height() == 0 {
        return (area.x, 0);
    }
    TEXT.with_borrow_mut(|cache| {
        let limit = area.width();
        let index = cache
            .iter()
            .position(|t| t.face == face && t.value == value && t.size == size && t.limit == limit);
        let text = index
            .and_then(|i| cache.remove(i))
            .unwrap_or_else(|| rasterize(value, face, size, limit));
        let x = match align {
            Align::Right => area.right.saturating_sub(text.width),
            Align::Left => area.x,
            Align::Center => area.x + (area.width() - text.width) / 2,
        };
        let y = area.y + area.height().saturating_sub(text.height) / 2;
        let rows = text.height.min(area.bottom - y);
        let visible = clipped(Region {
            x,
            y,
            right: x + text.width,
            bottom: y + rows,
        });
        if visible.x < visible.right && visible.y < visible.bottom {
            let columns = visible.x - x..visible.right - x;
            for row in visible.y - y..visible.bottom - y {
                let dest = (y + row) * screen.width + x;
                let src = row * text.width;
                for col in columns.clone() {
                    let ink = text.ink[src + col];
                    if ink < 255 {
                        let target = &mut pixels[dest + col];
                        *target = ((u16::from(*target) * u16::from(ink) + 127) / 255) as u8;
                    }
                }
            }
        }
        let drawn = (x, text.width);
        cache.push_front(text);
        cache.truncate(TEXT_CAPACITY);
        drawn
    })
}

/// Cache eleven glyphs at the current clock size instead of hundreds of time strings.
pub(crate) fn vertical_clock(s: Screen, area: Region, seconds: u64, top: bool, p: &mut [u8]) {
    // Opposing clocks can have different minute widths after an increment.
    thread_local! {
        static DIGITS: RefCell<[Vec<Text>; 2]> = const { RefCell::new([Vec::new(),Vec::new()]) };
    }
    let mut minutes = seconds / 60;
    let mut digits = [0usize; 24];
    digits[21..].copy_from_slice(&[10, (seconds / 10 % 6) as usize, (seconds % 10) as usize]);
    let mut first = 21;
    loop {
        first -= 1;
        digits[first] = (minutes % 10) as usize;
        minutes /= 10;
        if minutes == 0 {
            break;
        }
    }
    let digits = &digits[first..];
    let available = area.height().saturating_sub(unit(s, 24));
    // Reserve room for MM:SS so 10:00 → 9:59 keeps the same cached glyphs.
    let digit_count = (digits.len() - 1).max(4);
    let size = unit(s, 76)
        .min(area.height() / 2)
        .min(available * 100 / (43 * digit_count + 21));
    if size == 0 {
        return;
    }
    DIGITS.with_borrow_mut(|sets| {
        let cache = &mut sets[usize::from(top)];
        if cache.first().is_none_or(|t| t.size != size) {
            *cache = (0..11)
                .map(|i| rasterize(&"0123456789:"[i..=i], Face::Sans, size, size + TEXT_PADDING))
                .collect();
        }
        let length: usize = digits.iter().map(|&i| cache[i].width - TEXT_PADDING).sum();
        let width = cache[0].height;
        if length > area.height() || width > area.width() {
            return;
        }
        let x = area.center().0 - width / 2;
        let y = area.center().1 - length / 2;
        let mut offset = 0;
        for &i in digits {
            let glyph = &cache[i];
            for col in TEXT_PADDING / 2..glyph.width - TEXT_PADDING / 2 {
                let dy = if top { length - 1 - offset } else { offset };
                let start = (y + dy) * s.width + x;
                for row in 0..width {
                    let dx = if top { row } else { width - 1 - row };
                    p[start + dx] = glyph.ink[row * glyph.width + col];
                }
                offset += 1;
            }
        }
    });
}

/// Draws centered text and returns its left edge and drawn width.
pub(crate) fn text(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Sans,
        Align::Center,
        pixels,
    )
}

pub(crate) fn player_name(screen: Screen, area: Region, white: bool, pixels: &mut [u8]) {
    // Align the visible W and B despite their different left bearings in Noto Medium.
    let bearing = TEXT_PADDING / 2 + if white { 0 } else { unit(screen, 4) };
    draw_text(
        screen,
        Region {
            x: area.x.saturating_sub(bearing),
            ..area
        },
        if white { "White" } else { "Black" },
        68,
        Face::Player,
        Align::Left,
        pixels,
    );
}

/// Draws centered bold evaluation digits/signs.
pub(crate) fn numeric_bold(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Bold,
        Align::Center,
        pixels,
    )
}

/// Draws left-aligned bold text for the app name and evaluation scores.
pub(crate) fn bold_left(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Bold,
        Align::Left,
        pixels,
    )
}

/// Draws centered monospaced text and returns its left edge and drawn width.
pub(crate) fn mono_text(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Mono,
        Align::Center,
        pixels,
    )
}

/// Draws right-aligned text and returns its left edge and drawn width.
pub(crate) fn text_right(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Sans,
        Align::Right,
        pixels,
    )
}

pub(crate) fn text_left(
    screen: Screen,
    area: Region,
    value: &str,
    design_size: usize,
    pixels: &mut [u8],
) -> (usize, usize) {
    draw_text(
        screen,
        area,
        value,
        design_size,
        Face::Sans,
        Align::Left,
        pixels,
    )
}

fn measure_face(
    screen: Screen,
    value: &str,
    design_size: usize,
    face: Face,
    limit: usize,
) -> usize {
    let size = unit(screen, design_size);
    if size == 0 || limit == 0 {
        return 0;
    }
    TEXT.with_borrow_mut(|cache| {
        if let Some(index) = cache
            .iter()
            .position(|t| t.face == face && t.value == value && t.size == size && t.limit == limit)
        {
            let width = cache[index].width;
            if index > 0
                && let Some(text) = cache.remove(index)
            {
                cache.push_front(text);
            }
            return width;
        }
        let font = face.font().as_scaled(size as f32);
        layout_text(value, &font, limit).1
    })
}

/// Width of text clipped to the same limit that `text` would draw.
pub(crate) fn measure(screen: Screen, value: &str, design_size: usize, limit: usize) -> usize {
    measure_face(screen, value, design_size, Face::Sans, limit)
}

/// Width of bold numeric text clipped to the same limit that `numeric_bold` would draw.
pub(crate) fn measure_numeric_bold(
    screen: Screen,
    value: &str,
    design_size: usize,
    limit: usize,
) -> usize {
    measure_face(screen, value, design_size, Face::Bold, limit)
}

#[cfg(test)]
pub(crate) fn mono_measure(screen: Screen, value: &str, design_size: usize, limit: usize) -> usize {
    measure_face(screen, value, design_size, Face::Mono, limit)
}

#[test]
fn measuring_text_preserves_clipping_without_caching_pixels() {
    TEXT.with_borrow_mut(VecDeque::clear);
    for screen in [Screen::new(1264, 1680), Screen::new(913, 1257)] {
        for (face, value) in [
            (Face::Sans, ""),
            (Face::Sans, "Élo_1234567890"),
            (Face::Sans, "Nxf7+"),
            (Face::Player, "White"),
            (Face::Bold, "-12.3"),
            (Face::Mono, crate::account::SIGN_IN_URL),
        ] {
            let size = unit(screen, 37);
            let font = face.font().as_scaled(size as f32);
            let full = value
                .chars()
                .map(|c| font.h_advance(font.glyph_id(c)))
                .sum::<f32>()
                .ceil() as usize
                + TEXT_PADDING;
            for limit in [0, 1, TEXT_PADDING, full / 2, full - 1, full, full + 1] {
                let measured = measure_face(screen, value, 37, face, limit);
                assert_eq!(measured, rasterize(value, face, size, limit).width);
                let drawn: String = layout_text(value, &font, limit).0.collect();
                if limit >= full || value.is_empty() {
                    assert_eq!(drawn, value);
                    assert_eq!(measured, full.min(limit));
                } else {
                    assert!(value.starts_with(drawn.strip_suffix('…').unwrap()));
                }
            }
        }
    }
    TEXT.with_borrow(|cache| assert!(cache.is_empty()));
}

#[test]
fn about_title_has_no_missing_glyphs() {
    for ch in "Lichess Ink".chars() {
        assert_ne!(
            Face::Bold.font().glyph_id(ch).0,
            0,
            "missing title glyph: {ch}"
        );
    }
}

#[test]
fn sign_in_url_has_no_missing_glyphs() {
    let font = Face::Mono.font();
    for ch in crate::account::SIGN_IN_URL.chars() {
        assert_ne!(font.glyph_id(ch).0, 0, "missing URL glyph: {ch}");
    }
}

#[cfg(test)]
mod checkbox_tests {
    use super::*;

    #[test]
    fn checkbox_has_distinct_empty_and_checked_artwork() {
        let screen = Screen::new(400, 100);
        let area = Region {
            x: 10,
            y: 10,
            right: 80,
            bottom: 80,
        };
        let mut empty = vec![255; screen.width * screen.height];
        checkbox(screen, area, false, &mut empty);
        let mut checked = vec![255; screen.width * screen.height];
        checkbox(screen, area, true, &mut checked);
        assert_ne!(empty, checked);
        assert!(empty.contains(&0));
        assert!(checked[area.center().1 * screen.width + area.center().0] != 255);
        assert!(checked.contains(&255));
    }
}

#[test]
fn overlapping_background_damage_shades_only_replaced_pixels_once() {
    let screen = Screen::new(1264, 1680);
    let panel = Region {
        x: 10,
        y: 10,
        right: 100,
        bottom: 100,
    };
    let mut pixels = vec![255; screen.width * screen.height];
    paint_shadow(screen, panel, screen.bounds(), &mut pixels);
    let patch = Region {
        x: 99,
        y: 99,
        right: 102,
        bottom: 102,
    };
    fill(screen, patch, &mut pixels, 128);
    repaint_shadow(screen, panel, &mut pixels, &[patch, patch]);
    let at = |x: usize, y: usize| pixels[y * screen.width + x];
    assert_eq!(at(99, 99), 128);
    assert_eq!(at(100, 99), 100);
    assert_eq!(at(99, 100), 100);
    assert_eq!(at(100, 100), 100);
    assert_eq!(at(102, 102), SHADOW_FILL);
}
