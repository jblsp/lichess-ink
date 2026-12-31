use super::*;
mod presentation;

/// Native pixel coordinates, with exclusive right and bottom bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub right: usize,
    pub bottom: usize,
}
impl Region {
    pub fn width(self) -> usize {
        self.right - self.x
    }
    pub fn height(self) -> usize {
        self.bottom - self.y
    }
    pub(crate) fn inset_x(self, inset: usize) -> Self {
        let inset = inset.min(self.width() / 2);
        Self {
            x: self.x + inset,
            right: self.right - inset,
            ..self
        }
    }
    pub fn center(self) -> Point {
        (self.x + self.width() / 2, self.y + self.height() / 2)
    }
    pub fn contains(self, x: usize, y: usize) -> bool {
        (self.x..self.right).contains(&x) && (self.y..self.bottom).contains(&y)
    }
    pub fn rows(self, stride: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        (self.y..self.bottom).map(move |y| y * stride + self.x..y * stride + self.right)
    }
}
impl Screen {
    /// Usable app area, excluding the strip and separator only when readings exist.
    pub fn content_bounds(self) -> Region {
        Region {
            y: self.status_height(),
            ..self.bounds()
        }
    }
    /// Drawing and dragging share the same clip, including any analysis panel.
    pub fn board_bounds(self) -> Region {
        self.board_area.unwrap_or_else(|| self.content_bounds())
    }
    pub fn side(self) -> usize {
        let area = self.board_bounds();
        area.width().min(area.height()) / 8
    }
    pub fn bounds(self) -> Region {
        Region {
            x: 0,
            y: 0,
            right: self.width,
            bottom: self.height,
        }
    }
    pub fn tile(self, col: usize, row: usize) -> Region {
        let area = self.board_bounds();
        let s = self.side();
        let x = area.x + (area.width() - 8 * s) / 2 + col * s;
        let y = area.y + (area.height() - 8 * s) / 2 + row * s;
        Region {
            x,
            y,
            right: x + s,
            bottom: y + s,
        }
    }
    pub fn square(self, sq: Square) -> Region {
        self.tile(usize::from(sq.file()), 7 - usize::from(sq.rank()))
    }
}

// Coalesce overlapping or aligned adjacent rectangles. A pixel must only
// receive the ghost blend once, even where the two sprite footprints overlap.
pub fn merge(regions: &mut Vec<Region>, mut r: Region) {
    let mut i = 0;
    while i < regions.len() {
        let other = regions[i];
        let horizontal = r.y == other.y && r.bottom == other.bottom;
        let vertical = r.x == other.x && r.right == other.right;
        let w = r.right.min(other.right).cmp(&r.x.max(other.x));
        let h = r.bottom.min(other.bottom).cmp(&r.y.max(other.y));
        if (w.is_gt() && h.is_gt()) || (horizontal && w.is_eq()) || (vertical && h.is_eq()) {
            regions.swap_remove(i);
            r = Region {
                x: r.x.min(other.x),
                y: r.y.min(other.y),
                right: r.right.max(other.right),
                bottom: r.bottom.max(other.bottom),
            };
            i = 0;
        } else {
            i += 1
        }
    }
    regions.push(r)
}

#[derive(Default)]
pub struct Surface {
    layer: BoardLayer,
    pixels: Vec<u8>,
    presented: Vec<u8>,
    updates: Vec<Region>,
    screen: Screen,
    selection: Option<(Region, u8)>,
    footprint: Option<Region>,
    under_sprite: Vec<u8>,
    chart: bool,
    menu: Option<Navigation>,
    game: Option<otb::Info>,
    history: Option<analysis::History>,
    engine: Option<cloud::EngineView>,
    chrome: Option<analysis::ChromeView>,
}
fn clear(pixels: &mut [u8], stride: usize, region: Region) {
    for row in region.rows(stride) {
        pixels[row].fill(255);
    }
}

fn intersection(a: Region, b: Region) -> Option<Region> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.right.min(b.right);
    let bottom = a.bottom.min(b.bottom);
    (x < right && y < bottom).then_some(Region {
        x,
        y,
        right,
        bottom,
    })
}

#[derive(Clone, Copy)]
enum AnalysisOverlay<'a> {
    Settings(&'a cloud::EngineView),
    Options(analysis::ChromeView),
    Menu(analysis::ChromeView),
}

impl<'a> AnalysisOverlay<'a> {
    fn new(
        engine: Option<&'a cloud::EngineView>,
        chrome: Option<analysis::ChromeView>,
    ) -> Option<Self> {
        if let Some(engine) = engine.filter(|engine| engine.settings_open) {
            Some(Self::Settings(engine))
        } else if let Some(chrome) = chrome.filter(|chrome| chrome.options_open) {
            Some(Self::Options(chrome))
        } else {
            chrome.filter(|chrome| chrome.menu_open).map(Self::Menu)
        }
    }

    fn bounds(self, s: Screen) -> Region {
        match self {
            Self::Settings(_) => analysis::SettingsLayout::new(s).frame.bounds,
            Self::Options(_) => analysis::OptionsLayout::new(s).frame.bounds,
            Self::Menu(_) => analysis::menu_layout(s).bounds,
        }
    }

    fn retained(self, next: Option<Self>) -> bool {
        next.is_some_and(|new| std::mem::discriminant(&self) == std::mem::discriminant(&new))
    }

    fn paint(self, s: Screen, pixels: &mut [u8]) {
        match self {
            Self::Settings(view) => analysis::paint_settings_dialog(s, view, pixels),
            Self::Options(view) => analysis::paint_options_dialog(s, &view, pixels),
            Self::Menu(view) => analysis::paint_menu(s, &view, pixels),
        }
    }

    // Derive paint and presentation damage from the same pair of snapshots.
    // Intermediate worker frames may never have reached the display.
    fn damage(self, old: Option<Self>, s: Screen, mut changed: impl FnMut(Region)) {
        match (self, old) {
            (Self::Settings(new), Some(Self::Settings(old))) => {
                analysis::SettingsLayout::new(s).damage(old, new, changed)
            }
            (Self::Options(new), Some(Self::Options(old))) => {
                analysis::OptionsLayout::new(s).damage(old, new, changed)
            }
            (Self::Menu(new), Some(Self::Menu(old))) => {
                if new.menu_pressed != old.menu_pressed {
                    let rows = analysis::menu_layout(s).rows();
                    for hit in [old.menu_pressed, new.menu_pressed].into_iter().flatten() {
                        changed(rows[hit as usize]);
                    }
                }
            }
            _ => changed(self.bounds(s)),
        }
    }
}

impl Surface {
    /// Geometry and status readings belonging to this exact rendered image.
    pub fn screen(&self) -> Screen {
        self.screen
    }
    pub fn piece_upside_down(&self, piece: shakmaty::Piece) -> bool {
        self.layer.orientation.rotates(piece.color)
    }
    pub fn pieces_hidden(&self) -> bool {
        self.layer.blindfold
    }
    pub fn pixels(&self) -> &[u8] {
        if self.presented.is_empty() {
            &self.pixels
        } else {
            &self.presented
        }
    }
    pub fn menu_bounds(&self) -> Option<Region> {
        self.menu
            .as_ref()
            .filter(|menu| !menu.shows_board())
            .map(|_| navigation::bounds(self.screen))
    }
    pub fn ui_scene(&self) -> Option<navigation::UiScene> {
        self.menu.as_ref().map(|menu| menu.ui_scene())
    }
    /// Undoes the grayscale arrow blend at one pixel. Returns `None` when the
    /// pixel was overwritten by a modal overlay instead of carrying arrow ink.
    #[cfg(feature = "color")]
    fn unarrow_value(&self, x: usize, y: usize, tile: &Tile, area: Region) -> Option<f32> {
        let raw = self.pixels[y * self.screen.width + x];
        if tile.arrows.is_empty()
            || motif_covers_pixel(
                self.screen.side(),
                tile.motifs,
                x.saturating_sub(area.x),
                y.saturating_sub(area.y),
            )
        {
            return None;
        }
        let px = x as f32 + 0.5;
        let py = y as f32 + 0.5;
        let mut value = f32::from(raw);
        let mut covered = false;
        for geometry in tile.arrows.iter().rev() {
            let alpha = geometry.coverage(px, py);
            if alpha > 0.0 {
                covered = true;
                value = (value - f32::from(geometry.brush.gray()) * alpha) / (1.0 - alpha);
            }
        }
        (covered && (-1.0..=256.0).contains(&value)).then_some(value.clamp(0.0, 255.0))
    }

    /// Removes the composited grayscale arrow ink from one pixel, recovering
    /// the underlying board/piece gray that arrows were blended over.
    #[cfg(feature = "color")]
    fn unarrow_pixel(&self, x: usize, y: usize, tile: &Tile, area: Region) -> u8 {
        self.unarrow_value(x, y, tile, area)
            .map_or(self.pixels[y * self.screen.width + x], |value| {
                value.round() as u8
            })
    }

    #[cfg(feature = "color")]
    pub fn pixel_without_arrows(&self, x: usize, y: usize) -> u8 {
        let raw = self.pixels[y * self.screen.width + x];
        if self.chart || self.layer.arrow_geoms.is_empty() {
            return raw;
        }
        let side = self.screen.side();
        if side == 0 {
            return raw;
        }
        let area = self.screen.board_bounds();
        let left = area.x + (area.width().saturating_sub(8 * side)) / 2;
        let top = area.y + (area.height().saturating_sub(8 * side)) / 2;
        let Some(offset_x) = x.checked_sub(left) else {
            return raw;
        };
        let Some(offset_y) = y.checked_sub(top) else {
            return raw;
        };
        if offset_x >= 8 * side || offset_y >= 8 * side {
            return raw;
        }
        let index = (offset_y / side) * 8 + offset_x / side;
        match &self.layer.tiles[index] {
            Some(tile) => self.unarrow_pixel(x, y, tile, self.screen.tile(index % 8, index / 8)),
            None => raw,
        }
    }

    /// Never tint a menu or dialog with highlights from the position underneath.
    #[cfg(feature = "color")]
    pub fn board_ink_visible(&self) -> impl Fn(usize, usize) -> bool + use<> {
        let [local, keyboard, account] = self.board_overlays();
        let overlays = [
            local,
            keyboard,
            account,
            self.menu
                .as_ref()
                .and_then(|nav| nav.prefs.bounds(self.screen)),
        ];
        let clear = overlays.iter().all(Option::is_none);
        move |x, y| clear || !overlays.iter().flatten().any(|area| area.contains(x, y))
    }

    #[cfg(feature = "color")]
    fn arrow_pixels(&self, clip: Region, mut visit: impl FnMut(usize, usize, &Tile, f32)) {
        if self.chart || self.layer.arrow_geoms.is_empty() {
            return;
        }
        let visible = self.board_ink_visible();
        for (index, tile) in self.layer.tiles.iter().enumerate() {
            let Some(tile) = tile else {
                continue;
            };
            if tile.arrows.is_empty() {
                continue;
            }
            let area = self.screen.tile(index % 8, index / 8);
            let Some(region) = intersection(area, clip) else {
                continue;
            };
            for y in region.y..region.bottom {
                for x in region.x..region.right {
                    if !visible(x, y) {
                        continue;
                    }
                    if let Some(value) = self.unarrow_value(x, y, tile, area) {
                        visit(x, y, tile, value);
                    }
                }
            }
        }
    }

    /// Restore the underlying grayscale image at arrow pixels before color
    /// highlights are applied, so arrow colors blend over the correct base.
    #[cfg(feature = "color")]
    pub fn restore_arrow_base_pixels(
        &self,
        clip: Region,
        lut: &[u8; 256],
        mut visit: impl FnMut(usize, usize, u8),
    ) {
        self.arrow_pixels(clip, |x, y, _, value| {
            visit(x, y, lut[value.round() as usize])
        });
    }

    /// Visit each arrow's covered pixels in draw order with its Lichess RGB
    /// brush color and effective alpha.
    #[cfg(feature = "color")]
    pub fn arrow_color_pixels(
        &self,
        clip: Region,
        mut visit: impl FnMut(usize, usize, [u8; 3], f32),
    ) {
        self.arrow_pixels(clip, |x, y, tile, _| {
            for geometry in &tile.arrows {
                let alpha = geometry.coverage(x as f32 + 0.5, y as f32 + 0.5);
                if alpha > 0.0 {
                    visit(x, y, geometry.brush.rgb(), alpha);
                }
            }
        });
    }

    #[cfg(feature = "color")]
    pub fn check_pixels(
        &self,
        output: ColorOutput,
        clip: Region,
        mut visit: impl FnMut(usize, usize, [u8; 3]),
    ) {
        if self.chart {
            return;
        }
        let Some(check) = &self.layer.check else {
            return;
        };
        let r = check.region;
        let visible = self.board_ink_visible();
        let background = self
            .selection
            .filter(|(region, _)| *region == r)
            .map_or_else(
                || {
                    check
                        .last_move
                        .map_or([check.bg; 3], |bg| output.last_move(bg))
                },
                |(_, bg)| output.selection(bg),
            );
        if r.x >= clip.right || r.right <= clip.x {
            return;
        }
        for y in r.y.max(clip.y)..r.bottom.min(clip.bottom) {
            for x in r.x.max(clip.x)..r.right.min(clip.right) {
                if !visible(x, y) {
                    continue;
                }
                let index = (y - r.y) * r.width() + x - r.x;
                let (ink, inverse) = check.sprite.as_ref().map_or((0, 255), |s| s[index]);
                if inverse == 0 {
                    continue;
                }
                let blend = |bg| pieces::Pieces::blend(ink, inverse, bg) >> u32::from(check.dimmed);
                let radius = check_radius(r.width(), x - r.x, y - r.y);
                // Leave hints and any composited drag sprite intact.
                if radius >= 0.89
                    || self.pixel_without_arrows(x, y) != blend(check_gray(radius, check.bg))
                {
                    continue;
                }
                let alpha = ((0.89 - radius) / 0.64).min(1.);
                let red = 255. - 24. * (radius * 4.).min(1.);
                // Composite the glow over the selected square, then the king over both.
                let mut rgb = background.map(|channel| channel as f32 * (1. - alpha));
                rgb[0] += alpha * red;
                visit(x, y, rgb.map(|channel| blend(channel.round() as u8)));
            }
        }
    }
    /// Highlight metadata is retained with the pixels, including skipped frames.
    /// Selected squares use their stronger selection fill instead.
    pub fn last_move_squares(&self) -> impl Iterator<Item = (Region, u8)> + '_ {
        self.layer.tiles.iter().enumerate().filter_map(|(i, tile)| {
            let tile = tile.as_ref()?;
            (!self.chart && tile.last_move.is_some())
                .then(|| (self.screen.tile(i % 8, i / 8), tile.bg))
        })
    }

    #[cfg(feature = "color")]
    pub fn last_move_pixels(
        &self,
        output: ColorOutput,
        clip: Region,
        mut visit: impl FnMut(usize, usize, [u8; 3]),
    ) {
        if self.chart {
            return;
        }
        let side = self.screen.side();
        if side == 0 {
            return;
        }
        let visible = self.board_ink_visible();
        pieces::Pieces::with_orientation(side, self.layer.orientation, |set| {
            for (i, tile) in self.layer.tiles.iter().enumerate() {
                let Some(tile) = tile else { continue };
                let Some(base) = tile.last_move else { continue };
                let r = self.screen.tile(i % 8, i / 8);
                if r.x >= clip.right || r.right <= clip.x {
                    continue;
                }
                let rgb = output.last_move(base);
                let sprite = tile.piece.map(|p| set.sprite(p));
                for y in r.y.max(clip.y)..r.bottom.min(clip.bottom) {
                    for x in r.x.max(clip.x)..r.right.min(clip.right) {
                        let (ink, inverse) =
                            sprite.map_or((0, 255), |s| s[(y - r.y) * side + x - r.x]);
                        let blend =
                            |bg| pieces::Pieces::blend(ink, inverse, bg) >> u32::from(tile.dimmed);
                        // Preserve hints, legal markers, checks and moving sprites.
                        if visible(x, y) && self.unarrow_pixel(x, y, tile, r) == blend(tile.bg) {
                            visit(x, y, rgb.map(blend));
                        }
                    }
                }
            }
        });
    }

    /// Visit only legal marker spans intersecting a color upload. Grayscale
    /// consumers need neither a second framebuffer nor a separate mask.
    #[cfg(feature = "color")]
    pub fn marker_spans(
        &self,
        clip: Region,
        mut visit: impl FnMut(usize, std::ops::Range<usize>, u8, bool),
    ) {
        if self.chart {
            return;
        }
        let side = self.screen.side();
        for (i, tile) in self.layer.tiles.iter().enumerate() {
            let Some(Tile {
                legal: true,
                piece,
                bg,
                ..
            }) = *tile
            else {
                continue;
            };
            let r = self.screen.tile(i % 8, i / 8);
            if r.x >= clip.right || r.right <= clip.x {
                continue;
            }
            let capture = piece.is_some();
            for y in r.y.max(clip.y)..r.bottom.min(clip.bottom) {
                marker_runs(side, y - r.y, capture, |run| {
                    let left = (r.x + run.start).max(clip.x);
                    let right = (r.x + run.end).min(clip.right);
                    if left < right {
                        visit(y, left..right, bg, capture)
                    }
                });
            }
        }
    }
    /// The status line stays at normal contrast while promotion is active.
    pub fn dimmed_board(&self) -> Option<Region> {
        if self.chart || !self.layer.tiles[0].as_ref().is_some_and(|t| t.dimmed) {
            return None;
        }
        let first = self.screen.tile(0, 0);
        let last = self.screen.tile(7, 7);
        Some(Region {
            x: first.x,
            y: first.y,
            right: last.right,
            bottom: last.bottom,
        })
    }
    pub fn selection(&self) -> Option<Region> {
        self.selection.map(|(region, _)| region)
    }
    /// Visit the online indicator fill inside a color upload.
    #[cfg(feature = "color")]
    pub fn online_pixels(
        &self,
        output: ColorOutput,
        clip: Region,
        mut visit: impl FnMut(usize, usize, [u8; 3]),
    ) {
        // (existing body follows; kept intact)
        let Some(menu) = &self.menu else {
            return;
        };
        if menu.shows_board() || menu.username().is_none() || !menu.online() {
            return;
        }
        let Some(dot) = navigation::online_dot_parts(self.screen) else {
            return;
        };
        let color = output.online();
        for (x, y) in dot.fill_pixels(clip) {
            visit(x, y, color);
        }
    }
    /// Visit accent-colored analysis artwork: the enabled engine switch and
    /// go-deeper glyph. Coverage comes from the grayscale surface so icon
    /// edges stay antialiased.
    #[cfg(feature = "color")]
    pub fn engine_accent_pixels(
        &self,
        output: ColorOutput,
        clip: Region,
        mut visit: impl FnMut(usize, usize, [u8; 3]),
    ) {
        let Some(view) = &self.engine else {
            return;
        };
        if self.chart {
            return;
        }
        let visible = self.board_ink_visible();
        let bg = if self.dark() { 0.0 } else { 255.0 };
        let [toggle, glyph] = analysis::engine_accent_regions(self.screen, view);
        for (region, accent) in [
            (toggle, output.analysis_switch()),
            (glyph, output.analysis_glyph()),
        ] {
            let Some(region) = region else {
                continue;
            };
            let x0 = region.x.max(clip.x);
            let x1 = region.right.min(clip.right);
            let y0 = region.y.max(clip.y);
            let y1 = region.bottom.min(clip.bottom);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    if !visible(x, y) {
                        continue;
                    }
                    let raw = self.pixels[y * self.screen.width + x];
                    if raw == 255 {
                        continue;
                    }
                    let coverage = f32::from(255 - raw) / 255.0;
                    let rgb = accent
                        .map(|channel| (bg + (f32::from(channel) - bg) * coverage).round() as u8);
                    visit(x, y, rgb);
                }
            }
        }
    }
    #[cfg(feature = "color")]
    pub fn selection_rgb(&self, output: ColorOutput) -> Option<[u8; 3]> {
        self.selection.map(|(_, bg)| output.selection(bg))
    }
    pub fn chart(&mut self, s: Screen) -> &mut [u8] {
        self.presented.clear();
        let top = s.content_bounds().y * s.width;
        let preserve = self.chart && self.screen.same_layout(s);
        self.menu = None;
        self.history = None;
        self.engine = None;
        self.chrome = None;
        let old = self.screen.status;
        self.chart = true;
        self.screen = s;
        self.selection = None;
        self.footprint = None;
        self.pixels.resize(s.width * s.height, 255);
        s.paint_status(preserve.then_some(old), &mut self.pixels);
        &mut self.pixels[top..]
    }
    /// Tab pages share retained navbar artwork and damage only changed controls.
    fn draw_menu(&mut self, menu: Navigation, s: Screen, mut changed: impl FnMut(Region)) {
        self.game = None;
        self.history = None;
        self.engine = None;
        self.chrome = None;
        let previous = self
            .menu
            .as_ref()
            .filter(|old| !old.shows_board() && self.screen.same_layout(s));
        let old_status = self.screen.status;
        if let Some(old) = previous {
            s.status_damage(old_status, &mut changed);
            if old != &menu {
                let old_bounds = old.overlay_bounds(s);
                let new_bounds = menu.overlay_bounds(s);
                let partial = old_bounds.is_some() && old_bounds == new_bounds;
                let mut regions = Vec::new();
                navigation::damage(old, &menu, s, |region| {
                    changed(region);
                    if partial {
                        regions.push(region);
                    }
                });
                let navbar = navigation::bounds(s);
                let touches_navbar =
                    |region: Option<Region>| region.is_some_and(|region| region.bottom > navbar.y);
                let link = Some(navigation::Pressed::PageLink);
                let bar_press = |nav: &Navigation| nav.pressed().filter(|p| Some(*p) != link);
                let nav_state = old.page() != menu.page()
                    || old.username() != menu.username()
                    || old.online() != menu.online()
                    || ((old_bounds.is_none() || new_bounds.is_none())
                        && bar_press(old) != bar_press(&menu));
                if old.page() != menu.page()
                    && let Some(area) = old.link_bounds(s)
                {
                    clear(&mut self.pixels, s.width, area);
                }
                match (old_bounds, new_bounds) {
                    (None, None) => {
                        if old.page() != menu.page()
                            || old.pressed() == link
                            || menu.pressed() == link
                        {
                            menu.paint_link(s, &mut self.pixels);
                        }
                        if nav_state {
                            navigation::paint(&menu, s, &mut self.pixels);
                        }
                    }
                    (Some(old_bounds), None) => {
                        clear(&mut self.pixels, s.width, old_bounds);
                        menu.paint_link(s, &mut self.pixels);
                        if touches_navbar(Some(old_bounds)) || nav_state {
                            navigation::paint(&menu, s, &mut self.pixels);
                        }
                    }
                    (None, Some(new_bounds)) => {
                        if nav_state && !touches_navbar(Some(new_bounds)) {
                            navigation::paint(&menu, s, &mut self.pixels);
                        }
                        navigation::paint_overlay(&menu, s, &mut self.pixels);
                    }
                    (Some(old_bounds), Some(new_bounds)) if old_bounds == new_bounds => {
                        if nav_state && !touches_navbar(Some(new_bounds)) {
                            navigation::paint(&menu, s, &mut self.pixels);
                        }
                        let panel = menu.shadow_panel(s).unwrap_or(old_bounds);
                        for region in regions {
                            if let Some(clip) = intersection(region, panel) {
                                navigation::paint_overlay_region(&menu, s, &mut self.pixels, clip);
                            }
                        }
                    }
                    (Some(old_bounds), Some(_)) => {
                        clear(&mut self.pixels, s.width, old_bounds);
                        menu.paint_link(s, &mut self.pixels);
                        if touches_navbar(Some(old_bounds)) || nav_state {
                            navigation::paint(&menu, s, &mut self.pixels);
                        }
                        navigation::paint_overlay(&menu, s, &mut self.pixels);
                    }
                }
            }
        } else {
            self.pixels.resize(s.width * s.height, 255);
            self.pixels.fill(255);
            self.layer = BoardLayer::default();
            menu.paint_link(s, &mut self.pixels);
            navigation::paint(&menu, s, &mut self.pixels);
            navigation::paint_overlay(&menu, s, &mut self.pixels);
            changed(s.bounds());
        }
        s.paint_status(previous.map(|_| old_status), &mut self.pixels);
        self.screen = s;
        self.menu = Some(menu);
        self.chart = false;
        self.selection = None;
        self.footprint = None;
    }
    fn expose_board(&mut self, s: Screen, area: Region) {
        clear(&mut self.pixels, s.width, area);
        for (i, tile) in self.layer.tiles.iter_mut().enumerate() {
            if intersection(area, s.tile(i % 8, i / 8)).is_some() {
                *tile = None;
            }
        }
    }

    fn draw_game(
        &mut self,
        menu: Navigation,
        view: &GameView,
        s: Screen,
        composite: bool,
        mut changed: impl FnMut(Region),
    ) {
        let s = s.for_game();
        let dark = menu.prefs.dark();
        let old = self.game.take().filter(|_| {
            !self.chart
                && self.screen.same_layout(s)
                && self
                    .menu
                    .as_ref()
                    .is_some_and(|nav| nav.prefs.dark() == dark)
        });
        if old.is_some() {
            self.menu = None;
        }
        let previous = old.and_then(|info| info.overlay);
        let retained = otb::Overlay::retained(previous, view.info.overlay);
        if !retained && let Some(area) = previous.and_then(|o| o.bounds(s)) {
            self.expose_board(s, area);
        }
        let overlay = previous.filter(|_| retained).and_then(|o| o.bounds(s));
        let mut keyboard = previous.and_then(|o| o.keyboard(s)).map(|p| p.bounds);
        if let Some(area) = keyboard
            && view.info.overlay.and_then(|o| o.keyboard(s)).is_none()
        {
            self.expose_board(s, area);
            keyboard = None;
        }
        let mut background = Vec::new();
        let mut track = |r| {
            if overlay.is_some_and(|area| intersection(area, r).is_some())
                || keyboard.is_some_and(|area| intersection(area, r).is_some())
            {
                background.push(r);
            }
            if old.is_some() {
                changed(r);
            }
        };
        self.draw_with_marks(
            &view.board,
            &analysis::Drawing::default(),
            s,
            composite,
            &mut track,
        );
        view.info.update(old, s, Some(&mut self.pixels), track);
        view.info
            .update_overlay(old, s, dark, Some(&mut self.pixels), &background, |r| {
                if old.is_some() {
                    changed(r)
                }
            });
        if old.is_none() {
            changed(s.bounds());
        }
        self.game = Some(view.info);
        self.menu = Some(menu);
    }
    /// Composite the standalone analysis page in the retained board framebuffer.
    fn draw_analysis(
        &mut self,
        menu: Navigation,
        view: &AnalysisView,
        s: Screen,
        composite: bool,
        mut changed: impl FnMut(Region),
    ) {
        self.game = None;
        let s = s.for_analysis();
        let old_engine = self.engine.take();
        let previous = self
            .menu
            .take()
            .filter(|old| old.shows_analysis() && self.screen.same_layout(s));
        let fresh = previous.is_none();
        let overlay = menu.overlay_bounds(s);
        let old_overlay = previous.as_ref().and_then(|old| old.overlay_bounds(s));
        let dialog = AnalysisOverlay::new(Some(&view.engine), Some(view.chrome));
        let mut previous_engine = old_engine.as_ref().filter(|_| !fresh);
        let old_dialog = AnalysisOverlay::new(previous_engine, self.chrome).filter(|_| !fresh);
        let dialog_bounds = dialog.map(|dialog| dialog.bounds(s));
        let exposed = [
            old_overlay.filter(|&area| Some(area) != overlay),
            old_dialog
                .filter(|old| !old.retained(dialog))
                .map(|old| old.bounds(s)),
        ];
        // Restore exposed tiles from their descriptors. A menu can also cover
        // the notation list, and a constrained layout may expose the gauge.
        for area in exposed.into_iter().flatten() {
            self.expose_board(s, area);
            changed(area);
            let board = s.board_bounds();
            if area.bottom > board.bottom {
                self.history = None;
            }
            if area.y < board.y || intersection(area, analysis::Layout::new(s).eval_bar()).is_some()
            {
                previous_engine = None;
            }
        }
        let mut background = Vec::new();
        let mut track_background = |r| {
            if [overlay, dialog_bounds]
                .into_iter()
                .flatten()
                .any(|area| intersection(area, r).is_some())
            {
                background.push(r);
            }
        };
        self.draw_with_marks(&view.board, &view.drawing, s, composite, |r| {
            if !fresh {
                track_background(r);
                changed(r);
            }
        });
        if fresh || exposed.iter().any(Option::is_some) {
            analysis::paint_static(s, &mut self.pixels);
        }
        view.history.update(
            if fresh { None } else { self.history.as_ref() },
            s,
            Some(&mut self.pixels),
            |r| {
                if !fresh {
                    track_background(r);
                    changed(r);
                }
            },
        );
        self.history = Some(view.history.clone());
        view.engine
            .update(previous_engine, s, Some(&mut self.pixels), |r| {
                if !fresh {
                    track_background(r);
                    changed(r);
                }
            });
        self.engine = Some(view.engine.clone());
        let navigation_changed = previous.as_ref() != Some(&menu);
        if navigation_changed {
            if let Some(old) = &previous {
                navigation::damage(old, &menu, s, &mut changed);
            } else {
                changed(s.bounds());
            }
            menu.paint_link(s, &mut self.pixels);
        }
        if overlay.is_some() && (navigation_changed || !background.is_empty()) {
            let retained = !fresh && old_overlay == overlay;
            let panel = menu.shadow_panel(s).filter(|_| retained);
            ui::with_clip(panel, || {
                navigation::paint_overlay(&menu, s, &mut self.pixels)
            });
            if let Some(panel) = panel {
                ui::repaint_shadow(s, panel, &mut self.pixels, &background);
            }
        }
        self.menu = Some(menu);
        if let Some(dialog) = dialog {
            let retained = old_dialog.is_some_and(|old| old.retained(Some(dialog)));
            if retained && background.is_empty() {
                dialog.damage(old_dialog, s, |region| {
                    ui::with_clip(Some(region), || dialog.paint(s, &mut self.pixels));
                    changed(region);
                });
            } else {
                let bounds = dialog.bounds(s);
                let panel = retained.then(|| ui::panel_from_area(s, bounds));
                ui::with_clip(panel, || dialog.paint(s, &mut self.pixels));
                if let Some(panel) = panel {
                    ui::repaint_shadow(s, panel, &mut self.pixels, &background);
                }
                changed(bounds);
            }
        }
        self.chrome = Some(view.chrome);
    }

    /// Repaint this surface against its own cache. Native draws the sprite
    /// separately. Timed frames retain only the pixels underneath the sprite.
    pub fn draw(
        &mut self,
        view: &BoardView,
        s: Screen,
        composite: bool,
        changed: impl FnMut(Region),
    ) {
        self.presented.clear();
        self.game = None;
        self.draw_with_marks(view, &analysis::Drawing::default(), s, composite, changed);
    }

    fn draw_with_marks(
        &mut self,
        view: &BoardView,
        drawing: &analysis::Drawing,
        s: Screen,
        composite: bool,
        mut changed: impl FnMut(Region),
    ) {
        let side = s.side();
        let was_menu = self.menu.take().is_some();
        if was_menu {
            self.history = None;
            self.engine = None;
            self.chrome = None;
        }
        if !self.screen.same_layout(s) || self.chart || was_menu {
            self.screen = s;
            self.layer = BoardLayer::default();
            self.pixels.resize(s.width * s.height, 255);
            self.footprint = None;
            self.chart = false;
            // Geometry changes also expose margins outside the board tiles.
            changed(s.bounds());
        }
        s.status_damage(self.screen.status, &mut changed);
        self.screen = s;
        if let Some(old) = self.footprint.take() {
            for (row, src) in old
                .rows(s.width)
                .zip(self.under_sprite.chunks_exact(old.width()))
            {
                self.pixels[row].copy_from_slice(src);
            }
            changed(old);
        }
        self.selection = view
            .selected()
            .map(|sq| (s.square(view.orient(sq)), square_gray(sq)));
        view.update_with_drawing(&s, &mut self.layer, &mut self.pixels, drawing, |x, y, _| {
            changed(Region {
                x,
                y,
                right: x + side,
                bottom: y + side,
            });
        });
        if composite
            && side > 0
            && let Some((piece, (cx, cy))) = view.dragging()
        {
            let clip = s.board_bounds();
            let r = Region {
                x: cx.saturating_sub(side / 2).max(clip.x),
                y: cy.saturating_sub(side / 2).max(clip.y),
                right: cx.saturating_add(side - side / 2).min(clip.right),
                bottom: cy.saturating_add(side - side / 2).min(clip.bottom),
            };
            if r.x >= r.right || r.y >= r.bottom {
                return;
            }
            self.under_sprite.clear();
            self.under_sprite.reserve(side * side);
            pieces::Pieces::with_orientation(side, view.orientation, |set| {
                for (y, row) in r.rows(s.width).enumerate() {
                    let pixels = &mut self.pixels[row];
                    self.under_sprite.extend_from_slice(pixels);
                    for (x, p) in pixels.iter_mut().enumerate() {
                        *p = set.pixel(
                            piece,
                            x + (side / 2).saturating_sub(cx),
                            y + r.y + side / 2 - cy,
                            *p,
                        );
                    }
                }
            });
            self.footprint = Some(r);
            changed(r);
        }
    }

    /// A worker may have skipped a different set of frames than the panel.
    /// Compare tile descriptors to the last presented surface, never job N-1.
    pub fn damage_since(&self, shown: &Self, out: &mut Vec<Region>) {
        out.clear();
        if self.chart
            || shown.chart
            || !self.screen.same_layout(shown.screen)
            || self.menu_bounds().is_some() != shown.menu_bounds().is_some()
        {
            out.push(self.screen.bounds());
            return;
        }
        self.screen
            .status_damage(shown.screen.status, |r| merge(out, r));
        if self.menu != shown.menu {
            if let (Some(new), Some(old)) = (&self.menu, &shown.menu) {
                new.prefs.damage(old.prefs, self.screen, |r| merge(out, r));
                navigation::damage(old, new, self.screen, |region| merge(out, region));
            } else {
                out.clear();
                out.push(self.screen.bounds());
                return;
            }
        }
        if self.menu_bounds().is_some() {
            return;
        }
        if let Some(info) = self.game {
            info.update(shown.game, self.screen, None, |r| merge(out, r));
            info.update_overlay(shown.game, self.screen, self.dark(), None, &[], |r| {
                merge(out, r)
            });
        }
        let new = AnalysisOverlay::new(self.engine.as_ref(), self.chrome);
        let old = AnalysisOverlay::new(shown.engine.as_ref(), shown.chrome);
        if let Some(exposed) = old.filter(|old| !old.retained(new)) {
            merge(out, exposed.bounds(self.screen));
        }
        if let Some(dialog) = new {
            dialog.damage(old, self.screen, |region| merge(out, region));
        }
        if let Some(history) = &self.history {
            history.update(shown.history.as_ref(), self.screen, None, |r| merge(out, r));
        }
        if let Some(engine) = &self.engine {
            engine.update(shown.engine.as_ref(), self.screen, None, |r| merge(out, r));
        }
        for (i, (a, b)) in self.layer.tiles.iter().zip(&shown.layer.tiles).enumerate() {
            if a != b {
                merge(out, self.screen.tile(i % 8, i / 8))
            }
        }
        for r in [shown.footprint, self.footprint].into_iter().flatten() {
            merge(out, r)
        }
    }
}
