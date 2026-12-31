use super::*;
use lichess_ink::{SELECTED_GRAY, sprite_pixels};

#[derive(Default)]
pub(super) struct Native {
    sprite: Option<(shakmaty::Piece, TextureHandle)>,
    drag: Option<(shakmaty::Piece, Point)>,
}

impl Display {
    // Any timing or panel effects still go through the simulation pipeline.
    pub fn fast_path(&self) -> bool {
        let s = self.eink;
        self.performance.clock_mhz == Performance::UNLIMITED
            && !self.highlight
            && s.levels == 256
            && self.performance.fps == 0
            && s.ghost == 0
            && s.partial == 0
            && s.full == 0
    }

    #[cfg(test)]
    pub fn patch_board(&mut self, ctx: &Context, board: &Board, screen: &Screen, from_input: bool) {
        self.patch(ctx, screen, from_input, |surface, regions| {
            surface.draw(&board.view(), *screen, false, |r| regions.push(r));
        });
    }

    pub fn patch_game(
        &mut self,
        ctx: &Context,
        app: &Application,
        screen: Screen,
        from_input: bool,
    ) {
        self.patch(ctx, &screen, from_input, |surface, regions| {
            surface.game(
                app.navigation.clone(),
                &app.game.view(),
                screen,
                false,
                |r| regions.push(r),
            );
        });
    }

    pub fn patch_analysis(
        &mut self,
        ctx: &Context,
        board: &Analysis,
        menu: Navigation,
        screen: Screen,
        from_input: bool,
    ) {
        self.patch(ctx, &screen, from_input, |surface, regions| {
            surface.analysis(menu, &board.view(), screen, false, |r| regions.push(r));
        });
    }

    pub fn patch_menu(
        &mut self,
        ctx: &Context,
        menu: lichess_ink::Navigation,
        screen: &Screen,
        from_input: bool,
    ) {
        self.patch(ctx, screen, from_input, |surface, regions| {
            surface.menu(menu, *screen, |r| regions.push(r));
        });
    }

    fn patch(
        &mut self,
        ctx: &Context,
        screen: &Screen,
        from_input: bool,
        draw: impl FnOnce(&mut Surface, &mut Vec<Region>),
    ) {
        let start = Instant::now();
        // Native replaces the raw surface without updating simulated pixels.
        // The next timed frame or display chart must rebuild those pixels.
        self.reset_optics();
        self.size = [screen.width, screen.height];
        let redraw = std::mem::take(&mut self.redraw);
        self.regions.clear();
        draw(&mut self.surface, &mut self.regions);
        let changed = self.regions.len();
        let full = redraw || changed >= 64 || self.texture.is_none();
        if full {
            self.record_uploads(screen.width * screen.height, 1)
        } else {
            self.record_uploads(
                self.regions.iter().map(|r| r.width() * r.height()).sum(),
                changed,
            )
        }
        let raw = self.surface.pixels();
        self.render_ms = start.elapsed().as_secs_f32() * 1000.;
        let prep = Instant::now();
        let output = self.eink.panel.color_output();
        let lut = gray_lut(256);
        let accent = output.and_then(|o| selection_color(&self.surface, o));
        let visible = self.surface.board_ink_visible();
        if full {
            let mut image = ColorImage::from_gray(self.size, raw);
            if let Some(color) = accent
                && let Some(selection) = self.surface.selection()
            {
                for i in selection.rows(screen.width).flatten() {
                    if raw[i] == SELECTED_GRAY && visible(i % screen.width, i / screen.width) {
                        image.pixels[i] = color
                    }
                }
            }
            if let Some(output) = output {
                tint_board(output, &self.surface, screen.bounds(), &mut image, &lut);
            }
            if let Some(tex) = &mut self.texture {
                tex.set(image, TextureOptions::LINEAR)
            } else {
                self.texture = Some(ctx.load_texture("device", image, TextureOptions::LINEAR))
            }
        } else if let Some(tex) = &mut self.texture {
            for &r in &self.regions {
                let (x, y) = (r.x, r.y);
                let selection = self.surface.selection();
                let mut patch = ColorImage::filled([r.width(), r.height()], Color32::WHITE);
                for (row, out) in patch.pixels.chunks_exact_mut(r.width()).enumerate() {
                    let offset = (row + y) * screen.width + x;
                    for (col, (pixel, &v)) in out
                        .iter_mut()
                        .zip(&raw[offset..offset + r.width()])
                        .enumerate()
                    {
                        *pixel = if v == SELECTED_GRAY
                            && let Some(color) = accent
                            && selection.is_some_and(|a| a.contains(x + col, y + row))
                            && visible(x + col, y + row)
                        {
                            color
                        } else {
                            Color32::from_gray(v)
                        };
                    }
                }
                if let Some(output) = output {
                    tint_board(output, &self.surface, r, &mut patch, &lut);
                }
                tex.set_partial([x, y], patch, TextureOptions::LINEAR);
            }
        }
        self.process_ms = prep.elapsed().as_secs_f32() * 1000.;
        if !from_input {
            self.input_ms = 0.;
        }
        self.cpu_ms = self.render_ms + self.input_ms;
        if full || changed > 0 {
            self.preview_updated(ctx, Instant::now());
        }
    }

    pub fn paint_drag(&mut self, ui: &Ui, board: &Board) {
        let Some(rect) = self.viewport else {
            return;
        };
        let drag = board
            .drag_sprite()
            .filter(|_| !self.surface.pieces_hidden());
        if self.native.drag != drag {
            self.native.drag = drag;
            self.preview_updated(ui.ctx(), Instant::now());
        }
        let Some((piece, (x, y))) = drag else {
            return;
        };
        let [w, h] = self.size;
        let screen = self.surface.screen();
        let side = screen.side();
        if self
            .native
            .sprite
            .as_ref()
            .is_none_or(|(cached, texture)| *cached != piece || texture.size()[0] != side)
        {
            let mut image = ColorImage::filled([side, side], Color32::TRANSPARENT);
            for (p, (gray, alpha)) in image.pixels.iter_mut().zip(sprite_pixels(piece, side)) {
                *p = Color32::from_rgba_premultiplied(gray, gray, gray, alpha)
            }
            self.native.sprite = Some((
                piece,
                ui.ctx().load_texture("drag", image, TextureOptions::LINEAR),
            ));
        }
        let scale = rect.size() / vec2(w as f32, h as f32);
        let center = rect.min + vec2(x as f32, y as f32) * scale;
        let target = Rect::from_center_size(center, scale * side as f32);
        let texture = &self.native.sprite.as_ref().unwrap().1;
        let area = screen.board_bounds();
        let clip = Rect::from_min_max(
            rect.min + vec2(area.x as f32, area.y as f32) * scale,
            rect.min + vec2(area.right as f32, area.bottom as f32) * scale,
        );
        let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        if self.surface.piece_upside_down(piece) {
            std::mem::swap(&mut uv.min, &mut uv.max);
        }
        ui.painter()
            .with_clip_rect(clip)
            .image(texture.id(), target, uv, Color32::WHITE);
    }
}

#[test]
fn simulated_drag_uses_panel_pipeline() {
    let mut display = Display::default();
    assert!(display.fast_path());
    display.eink.panel = Panel::Monochrome;
    assert!(display.fast_path());
    display.performance.fps = 20;
    assert!(!display.fast_path());
    for preset in [Preset::Libra2, Preset::Colour] {
        display.performance = preset.performance();
        display.eink = Preset::Native.eink();
        assert!(!display.fast_path());
        display.performance = Preset::Native.performance();
        display.eink = preset.eink();
        assert!(!display.fast_path());
    }
}

#[test]
fn native_markers_match_full_and_partial_uploads() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    for color in [true, false] {
        let mut board = Board::from_fen("7k/8/8/8/8/1p6/P7/7K w - - 0 1").unwrap();
        let mut d = Display::default();
        d.eink.panel = if color {
            Panel::Color
        } else {
            Panel::Monochrome
        };
        let _ = ctx.run(Default::default(), |ctx| {
            d.patch_board(ctx, &board, &screen, false)
        });
        let top = screen.tile(0, 0).y;
        board.tap(&screen, 20, top + 260);
        for full in [false, true] {
            d.redraw = full;
            let out = ctx.run(Default::default(), |ctx| {
                d.patch_board(ctx, &board, &screen, true)
            });
            let id = d.texture.as_ref().unwrap().id();
            let sample = |x: usize, y: usize| {
                let y = y + top;
                out.textures_delta
                    .set
                    .iter()
                    .find_map(|(key, delta)| {
                        let [l, t] = delta.pos.unwrap_or_default();
                        let ImageData::Color(img) = &delta.image;
                        (*key == id
                            && (l..l + img.width()).contains(&x)
                            && (t..t + img.height()).contains(&y))
                        .then(|| img[(x - l, y - t)])
                    })
                    .unwrap()
            };
            assert_eq!(
                sample(20, 220),
                if color {
                    Color32::from_rgb(95, 128, 100)
                } else {
                    Color32::from_gray(51)
                }
            );
            assert_eq!(
                sample(40, 200),
                if color {
                    Color32::from_rgb(185, 204, 179)
                } else {
                    Color32::from_gray(51)
                }
            );
            assert_eq!(sample(60, 200), Color32::WHITE);
        }
    }
}

#[test]
fn optional_status_layouts_match_native_and_timed_previews() {
    for device in [Device::Libra2, Device::Sage] {
        for fps in [0, 120] {
            let ctx = Context::default();
            let mut lab = Lab {
                device,
                fixture: true,
                ..Default::default()
            };
            lab.display.performance.fps = fps;
            lab.readings = lichess_ink::StatusLine {
                battery: Some(0),
                ..Default::default()
            };
            for enabled in [true, false, true] {
                let previous = lab.screen();
                lab.status_preview.enabled = enabled;
                lab.update_layout(previous);
                let start = Instant::now();
                loop {
                    let _ = ctx.run(Default::default(), |ctx| lab.draw(ctx));
                    if lab.display.ready() {
                        break;
                    }
                    assert!(start.elapsed() < Duration::from_secs(3));
                    std::thread::sleep(Duration::from_millis(1));
                }
                let screen = lab.screen();
                assert_eq!(screen.status_height() > 0, enabled);
                assert_eq!(
                    lab.display.surface.pixels(),
                    lab.board.render(&screen),
                    "device={device:?}, fps={fps}, enabled={enabled}"
                );
                assert_eq!(lab.board.progress(), (0, 0));
            }
        }
    }
}

#[test]
fn clock_tick_uploads_one_narrow_patch() {
    let ctx = Context::default();
    let mut d = Display::default();
    let b = Board::default();
    for m in [58, 59] {
        let s = Screen::new(1264, 1680).with_status(lichess_ink::StatusLine {
            time: Some((11, m)),
            ..Default::default()
        });
        let _ = ctx.run(Default::default(), |ctx| d.patch_board(ctx, &b, &s, false));
    }
    assert_eq!(d.board_uploads(), (1, 138 * 46 * 4));
}

#[test]
fn check_halo_tracks_blocks_review_and_rotation() {
    let ctx = Context::default();
    let s = Screen::new(320, 400);
    let mut board = Board::from_fen("4k3/3r4/8/8/8/8/8/K2R4 w - - 0 1").unwrap();
    let mut d = Display::default();
    let top = s.tile(0, 0).y;
    let mut sample = |board: &Board, full: bool| {
        d.redraw = full;
        let out = ctx.run(Default::default(), |ctx| {
            d.patch_board(ctx, board, &s, true)
        });
        let id = d.texture.as_ref().unwrap().id();
        let (x, y) = if board.flipped { (122, 300) } else { (162, 20) };
        let y = y + top;
        out.textures_delta
            .set
            .iter()
            .find_map(|(key, delta)| {
                let [l, t] = delta.pos.unwrap_or_default();
                let ImageData::Color(img) = &delta.image;
                (*key == id
                    && (l..l + img.width()).contains(&x)
                    && (t..t + img.height()).contains(&y))
                .then(|| img[(x - l, y - t)])
            })
            .expect("king square needs an upload")
    };
    let plain = sample(&board, true);
    assert_eq!(plain.r(), plain.g());
    board.tap(&s, 140, top + 300);
    board.tap(&s, 180, top + 300);
    let check = sample(&board, false);
    assert!(check.r() > check.g() + 50);
    assert_eq!(check, sample(&board, true));
    board.tap(&s, 180, top + 20);
    let selected = sample(&board, false);
    assert!(selected.r() > selected.g() && selected.g() > selected.b());
    assert_eq!(selected, sample(&board, true));
    board.tap(&s, 180, top + 20);
    assert_eq!(sample(&board, false), check);
    board.tap(&s, 140, top + 60);
    board.tap(&s, 180, top + 60);
    assert_eq!(sample(&board, false), plain);
    board.step(-1);
    assert_eq!(sample(&board, false), check);
    board.flipped = true;
    assert_eq!(sample(&board, false), check);
}
