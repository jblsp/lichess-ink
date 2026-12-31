use super::*;
use lichess_ink::{SELECTED_GRAY, merge};

impl Display {
    pub(super) fn present(&mut self, ctx: &Context, refresh: Refresh) {
        let start = Instant::now();
        let frame = refresh.frame;
        let ms = |t: Duration| t.as_secs_f32() * 1000.;
        self.render_ms = ms(frame.measured);
        self.cpu_ms = ms(frame.simulated);
        self.input_ms = ms(frame.input);
        self.queue_ms = ms(frame.queued);
        self.panel_ms = ms(start.saturating_duration_since(refresh.start));
        let [w, h] = self.size;
        let new = &frame.surface;
        let screen = new.screen();
        let bounds = screen.bounds();
        let chart_midpoint = screen.content_bounds().y + screen.content_bounds().height() / 2;
        let pixels = new.pixels();
        let shown = self.surface.pixels();
        let s = self.eink;
        let output = s.panel.color_output();
        let selected_color = output.and_then(|o| selection_color(new, o));
        let visible = new.board_ink_visible();
        let rebuild = self.previous.len() != pixels.len()
            || self.targets.len() != pixels.len()
            || self.optics_size != [w, h]
            || self.optics_levels != s.levels;
        let reset_optics = refresh.full || rebuild;
        let ghost_reset = s.ghost == 0 && self.optics_ghost != 0;
        let reset_display = reset_optics || ghost_reset;
        self.previous.resize(pixels.len(), 255);
        self.targets.resize(pixels.len(), 255);
        let lut = gray_lut(s.levels);
        let tile = (w.min(h) / 200).max(1);
        // Keep real presentation damage separate from desktop-only redraw
        // expansion: only driven pixels may advance optical history.
        let mut damage_regions = std::mem::take(&mut self.damage_regions);
        new.damage_since(&self.surface, &mut damage_regions);
        let mut regions = std::mem::take(&mut self.regions);
        regions.clear();
        regions.extend_from_slice(&damage_regions);
        if refresh.full || rebuild || self.redraw || self.texture.is_none() || ghost_reset {
            regions.clear();
            regions.push(bounds);
            self.debug_regions.clear();
        } else if self.highlight {
            // Remove last frame's diagnostic tint, even on now-unchanged tiles.
            let current = regions.clone();
            for r in self.debug_regions.drain(..) {
                merge(&mut regions, r)
            }
            self.debug_regions = current;
        }
        let dimmed = new.dimmed_board().filter(|_| s.levels == 2);
        let menu = new.menu_bounds();
        let destination_menu = menu.is_some();
        let menu = menu.filter(|_| s.levels == 2);
        let old_dimmed = self.surface.dimmed_board().filter(|_| s.levels == 2);
        let old_menu = self.surface.menu_bounds().filter(|_| s.levels == 2);
        let (left, top, cell_w, cell_h) = if destination_menu {
            (0, 0, w.div_ceil(8), h.div_ceil(8))
        } else {
            let first = screen.tile(0, 0);
            (first.x, first.y, first.width(), first.height())
        };
        let status_height = screen.status_height();
        let highlight = self.highlight;
        let chart = self.chart;
        let full = refresh.full;
        let ghost = s.ghost;
        let levels = s.levels;
        let quantize = |raw: u8, x: usize, y: usize| -> u8 {
            if menu.is_some_and(|r| (r.y..r.bottom).contains(&y)) {
                // One-pixel ordered stippling keeps small outlines legible.
                let threshold = [[32, 160], [224, 96]][y % 2][x % 2];
                if raw > threshold { 255 } else { 0 }
            } else if dimmed.is_some_and(|r| r.contains(x, y)) {
                promotion_bw(raw, x, y, tile)
            } else {
                lut[raw as usize]
            }
        };
        let mut area = 0;
        let mut damage = RefreshDamage::default();
        {
            let previous = &mut self.previous;
            let targets = &mut self.targets;
            for &r in &regions {
                area += r.width() * r.height();
                let mut image = ColorImage::filled([r.width(), r.height()], Color32::WHITE);
                for y in r.y..r.bottom {
                    let menu_row = menu.is_some_and(|r| (r.y..r.bottom).contains(&y));
                    let menu_changed =
                        menu_row != old_menu.is_some_and(|r| (r.y..r.bottom).contains(&y));
                    let mut render_run = |start, end| {
                        let mut changed = false;
                        for x in start..end {
                            let i = y * w + x;
                            let raw = pixels[i];
                            let gray = quantize(raw, x, y);
                            let delta = shown.get(i) != Some(&raw)
                                || menu_changed
                                || (dimmed != old_dimmed
                                    && (dimmed.is_some_and(|r| r.contains(x, y))
                                        || old_dimmed.is_some_and(|r| r.contains(x, y))));
                            let before = previous[i];
                            let old_target = targets[i];
                            // Cleaning debt follows the requested panel shade, not
                            // simulated residue or desktop-only repaints.
                            let target_changed = if reset_optics {
                                delta
                            } else {
                                gray != old_target
                            };
                            changed |= target_changed;
                            if reset_display {
                                previous[i] = gray;
                                targets[i] = gray;
                            } else if target_changed {
                                if ghost == 0 {
                                    previous[i] = gray;
                                } else {
                                    // Read one pixel of immutable old targets and the
                                    // new surface around this pixel before writing.
                                    let mut lost = 0;
                                    if x > 0 {
                                        let j = i - 1;
                                        lost += optics::lost_contrast(
                                            old_target,
                                            gray,
                                            targets[j],
                                            quantize(pixels[j], x - 1, y),
                                        );
                                    }
                                    if x + 1 < w {
                                        let j = i + 1;
                                        lost += optics::lost_contrast(
                                            old_target,
                                            gray,
                                            targets[j],
                                            quantize(pixels[j], x + 1, y),
                                        );
                                    }
                                    if y > 0 {
                                        let j = i - w;
                                        lost += optics::lost_contrast(
                                            old_target,
                                            gray,
                                            targets[j],
                                            quantize(pixels[j], x, y - 1),
                                        );
                                    }
                                    if y + 1 < h {
                                        let j = i + w;
                                        lost += optics::lost_contrast(
                                            old_target,
                                            gray,
                                            targets[j],
                                            quantize(pixels[j], x, y + 1),
                                        );
                                    }
                                    let edge = optics::edge_error(old_target, gray, lost);
                                    previous[i] = optics::displayed(
                                        levels, ghost, before, old_target, gray, edge,
                                    );
                                }
                            } else if damage_regions.iter().any(|r| r.contains(x, y)) {
                                // Held at the same shade inside genuine partial
                                // damage. Recovery is disabled pending calibration.
                                previous[i] = optics::held(ghost, before, old_target, gray);
                            }
                            // Otherwise the pixel was repainted solely for desktop
                            // presentation (debug tint removal, redraw or texture
                            // rebuild); leave its displayed shade and history alone.
                            let displayed = previous[i];
                            let accent = raw == SELECTED_GRAY
                                && new.selection().is_some_and(|a| a.contains(x, y))
                                && visible(x, y);
                            image.pixels[(y - r.y) * r.width() + x - r.x] =
                                if highlight && delta && !full {
                                    Color32::from_rgb(230, gray / 2, 40)
                                } else if output.is_some() && chart && y >= chart_midpoint {
                                    chart_color(x, w, displayed)
                                } else if accent && let Some(color) = selected_color {
                                    color
                                } else if accent && s.levels == 2 {
                                    if (x / tile + y / tile).is_multiple_of(2) {
                                        Color32::WHITE
                                    } else {
                                        Color32::BLACK
                                    }
                                } else {
                                    Color32::from_gray(displayed)
                                };
                        }
                        changed
                    };
                    // Split merged rectangles into runs while converting pixels.
                    // Board margins and navigation chrome never count as squares.
                    if full || y < status_height || !(top..top + 8 * cell_h).contains(&y) {
                        if render_run(r.x, r.right) && y < status_height {
                            damage.include_status();
                        }
                        continue;
                    }
                    let mut x = r.x;
                    if x < left {
                        render_run(x, left.min(r.right));
                        x = left;
                    }
                    let row = (y - top) / cell_h;
                    while x < r.right && x < left + 8 * cell_w {
                        let col = (x - left) / cell_w;
                        let end = (left + (col + 1) * cell_w).min(r.right);
                        if render_run(x, end) {
                            if destination_menu {
                                damage.include_ui_cell(row * 8 + col);
                            } else {
                                damage.include_square(row * 8 + col);
                            }
                        }
                        x = end;
                    }
                    render_run(x, r.right);
                }
                if output.is_none() && s.levels == 2 {
                    for (square, bg) in new.last_move_squares() {
                        for y in square.y.max(r.y)..square.bottom.min(r.bottom) {
                            for x in square.x.max(r.x)..square.right.min(r.right) {
                                let pixel = &mut image[(x - r.x, y - r.y)];
                                if pixels[y * w + x] == bg
                                    && pixel.r() == pixel.g()
                                    && visible(x, y)
                                {
                                    *pixel = if (x / tile + y / tile).is_multiple_of(2) {
                                        Color32::WHITE
                                    } else {
                                        Color32::BLACK
                                    };
                                }
                            }
                        }
                    }
                }
                if let Some(output) = output {
                    tint_board(output, new, r, &mut image, &lut);
                }
                match &mut self.texture {
                    Some(t) if r != bounds => {
                        t.set_partial([r.x, r.y], image, TextureOptions::LINEAR)
                    }
                    Some(t) => t.set(image, TextureOptions::LINEAR),
                    None => {
                        self.texture =
                            Some(ctx.load_texture("device", image, TextureOptions::LINEAR))
                    }
                }
            }
        }
        // Publish the new targets only after every neighbor read finished.
        if !reset_display {
            let targets = &mut self.targets;
            for &r in &regions {
                for y in r.y..r.bottom {
                    for x in r.x..r.right {
                        let i = y * w + x;
                        targets[i] = quantize(pixels[i], x, y);
                    }
                }
            }
        }
        self.cleaning.presented(damage, refresh.full);
        if self.boundary.as_ref().is_some_and(|b| frame.id >= b.first) {
            self.boundary = None;
        }
        if self
            .ui_opportunity
            .is_some_and(|(first, _)| frame.id >= first)
        {
            self.ui_opportunity = None;
        }
        self.redraw = false;
        self.regions = regions;
        self.damage_regions = damage_regions;
        self.optics_size = [w, h];
        self.optics_levels = s.levels;
        self.optics_ghost = s.ghost;
        self.record_uploads(area, self.regions.len());
        self.workers
            .recycle(std::mem::replace(&mut self.surface, frame.surface));
        let now = Instant::now();
        self.process_ms = ms(now - start);
        self.last = Some(now);
        if let Some(tap) = frame.tap {
            self.tap_ms = Some(ms(now - tap))
        }
        self.preview_updated(ctx, now);
    }
}

#[cfg(test)]
fn apply_uploads(display: &Display, out: FullOutput, shown: &mut ColorImage) {
    let id = display.texture.as_ref().unwrap().id();
    for (key, delta) in out.textures_delta.set {
        if key != id {
            continue;
        }
        let [left, top] = delta.pos.unwrap_or_default();
        let ImageData::Color(image) = delta.image;
        for y in 0..image.height() {
            for x in 0..image.width() {
                shown[(left + x, top + y)] = image[(x, y)];
            }
        }
    }
}

#[test]
fn preferences_cover_last_move_in_native_and_timed_color_uploads() {
    use lichess_ink::{Page, StatusLine, Theme, navigation};
    use shakmaty::Square::{D5, D7, E2, E4};
    let s = Screen::new(768, 1018).with_status(StatusLine {
        battery: Some(87),
        ..Default::default()
    });
    let board = s.for_game();
    let (cx, cy) = navigation::content_bounds(s).center();
    let unit = |n: usize| n * s.width / 1264;
    for native in [true, false] {
        let mut app = Application {
            navigation: Page::OverTheBoard.into(),
            ..Default::default()
        };
        app.gesture(&s, Gesture::Tap((cx, cy - unit(88))));
        app.gesture(&s, Gesture::Tap((cx, cy + unit(216))));
        assert!(app.game.timed());
        for (from, to) in [(E2, E4), (D7, D5)] {
            app.gesture(
                &s,
                Gesture::Drop {
                    from: board.square(from).center(),
                    at: board.square(to).center(),
                },
            );
        }
        let ctx = Context::default();
        let mut d = Display {
            size: [s.width, s.height],
            ..Default::default()
        };
        d.eink.panel = Panel::Color;
        d.eink.levels = 256;
        d.eink.ghost = 0;
        let mut shown = ColorImage::filled(d.size, Color32::WHITE);
        let mut render = |app: &Application, full: bool| {
            let out = ctx.run(Default::default(), |ctx| {
                if native {
                    d.redraw = full;
                    d.patch_game(ctx, app, s, true);
                } else {
                    let mut frame = super::tests::frame(0);
                    frame
                        .surface
                        .game(app.navigation.clone(), &app.game.view(), s, true, |_| {});
                    let now = Instant::now();
                    d.present(
                        ctx,
                        Refresh {
                            frame,
                            start: now,
                            end: now,
                            full,
                        },
                    );
                }
            });
            apply_uploads(&d, out, &mut shown);
            let last_move = if app.game.board().progress().0 == 1 {
                [E2, E4]
            } else {
                [D7, D5]
            };
            for square in last_move {
                let r = board.square(square);
                if app.navigation.preferences_open() {
                    for i in r.rows(s.width).flatten() {
                        assert_eq!(
                            shown.pixels[i],
                            Color32::from_gray(d.surface.pixels()[i]),
                            "{square} native={native} full={full} index={i}"
                        );
                    }
                } else {
                    let p = shown[(r.x, r.y)];
                    assert_ne!(p.r(), p.g(), "missing highlight at {square}");
                }
            }
        };
        render(&app, true);
        assert!(app.step_history(-1));
        render(&app, false);
        assert!(app.step_history(1));
        render(&app, false);
        for y in [39, 287] {
            app.gesture(&s, Gesture::Tap((s.width - unit(50), s.height - unit(y))));
        }
        assert!(app.navigation.preferences_open());
        assert!(!app.step_history(-1));
        render(&app, false);
        render(&app, true);
        app.navigation.set_theme(Theme::Dark);
        render(&app, false);
        app.dismiss_overlay();
        render(&app, false);
    }
}

#[test]
fn last_move_matches_native_timed_and_full_uploads() {
    use shakmaty::Square::*;
    for base in [Screen::new(320, 400), Screen::new(400, 320)] {
        for screen in [
            base,
            base.with_status(lichess_ink::StatusLine {
                battery: Some(73),
                ..Default::default()
            }),
        ] {
            for (panel, levels) in [
                (Panel::Color, 256),
                (Panel::Monochrome, 256),
                (Panel::Monochrome, 16),
                (Panel::Monochrome, 2),
            ] {
                for native in [true, false] {
                    if native && levels != 256 {
                        continue;
                    }
                    let ctx = Context::default();
                    let mut d = Display {
                        size: [screen.width, screen.height],
                        ..Default::default()
                    };
                    d.eink.panel = panel;
                    d.eink.levels = levels;
                    d.eink.ghost = 0;
                    let mut b = Board::default();
                    let mut shown = ColorImage::filled(d.size, Color32::WHITE);
                    let mut render = |b: &Board, full: bool| {
                        let out = ctx.run(Default::default(), |ctx| {
                            if native {
                                d.redraw = full;
                                d.patch_board(ctx, b, &screen, true);
                            } else {
                                let mut frame = super::tests::frame(0);
                                frame.surface.draw(&b.view(), screen, true, |_| {});
                                let now = Instant::now();
                                d.present(
                                    ctx,
                                    Refresh {
                                        frame,
                                        start: now,
                                        end: now,
                                        full,
                                    },
                                );
                            }
                        });
                        apply_uploads(&d, out, &mut shown);
                        shown.clone()
                    };
                    render(&b, true);
                    for (from, to) in [(E2, E4), (C7, C5)] {
                        b.gesture(
                            &screen,
                            Gesture::Drop {
                                from: screen.square(from).center(),
                                at: screen.square(to).center(),
                            },
                        )
                        .unwrap();
                        let partial = render(&b, false);
                        assert_eq!(partial, render(&b, true));
                        let r = screen.square(to);
                        if panel.supports_color() {
                            // rgba(155, 199, 0, 0.41) over the board shade.
                            let [red, green, blue] = if to.is_dark() {
                                [164, 182, 100]
                            } else {
                                [214, 232, 150]
                            };
                            assert_eq!(partial[(r.x, r.y)], Color32::from_rgb(red, green, blue));
                        } else if levels == 2 {
                            assert_ne!(partial[(r.x, r.y)], partial[(r.x + 1, r.y)]);
                            assert_eq!(partial[(r.x, r.y)], partial[(r.x, r.y + 2)]);
                        } else {
                            let bg = if to.is_dark() { 136 } else { 204 };
                            assert_eq!(
                                partial[(r.x, r.y)],
                                Color32::from_gray(gray_lut(levels)[bg])
                            );
                        }
                    }
                    b.step(-1);
                    let reviewed = render(&b, false);
                    assert_eq!(reviewed, render(&b, true));
                    b.flipped = true;
                    let rotated = render(&b, false);
                    assert_eq!(rotated, render(&b, true));
                }
            }
        }
    }
}

#[test]
fn online_dot_matches_native_timed_and_full_uploads() {
    use lichess_ink::Navigation;
    for screen in [Screen::new(1264, 1680), Screen::new(1072, 1448)] {
        for (panel, levels) in [
            (Panel::Color, 256),
            (Panel::Color, 16),
            (Panel::Monochrome, 256),
            (Panel::Monochrome, 16),
            (Panel::Monochrome, 2),
        ] {
            for native in [true, false] {
                if native && levels != 256 {
                    continue;
                }
                let ctx = Context::default();
                let mut d = Display {
                    size: [screen.width, screen.height],
                    ..Default::default()
                };
                d.eink.panel = panel;
                d.eink.levels = levels;
                d.eink.ghost = 0;
                let mut shown = ColorImage::filled(d.size, Color32::WHITE);
                let mut render = |online: bool, full: bool| -> (ColorImage, (usize, usize)) {
                    let mut nav = Navigation::default();
                    nav.signed_in("LichessInkTester".into());
                    nav.set_online(online);
                    let out = ctx.run(Default::default(), |ctx| {
                        if native {
                            d.redraw = full;
                            d.patch_menu(ctx, nav.clone(), &screen, true);
                        } else {
                            let mut frame = super::tests::frame(0);
                            frame.surface.menu(nav.clone(), screen, |_| {});
                            let now = Instant::now();
                            d.present(
                                ctx,
                                Refresh {
                                    frame,
                                    start: now,
                                    end: now,
                                    full,
                                },
                            );
                        }
                    });
                    apply_uploads(&d, out, &mut shown);
                    (shown.clone(), d.board_uploads())
                };
                let (offline, _) = render(false, true);
                let (online_partial, uploads) = render(true, false);
                assert_eq!(uploads.0, 1, "{panel:?} {levels} {screen:?}");
                assert!(uploads.1 <= 4096);
                let (online, _) = render(true, true);
                assert_eq!(online_partial, online, "{panel:?} {levels} {screen:?}");
                let (offline_again, _) = render(false, false);
                assert_eq!(offline_again, offline, "{panel:?} {levels} {screen:?}");
                let green = Color32::from_rgb(52, 168, 83);
                let green_count =
                    |image: &ColorImage| image.pixels.iter().filter(|&&p| p == green).count();
                if panel.supports_color() {
                    assert!(green_count(&online) > 10, "{screen:?}");
                    assert_eq!(green_count(&offline), 0, "{screen:?}");
                } else {
                    assert_eq!(green_count(&online), 0, "{screen:?}");
                    assert!(
                        online
                            .pixels
                            .iter()
                            .all(|p| p.r() == p.g() && p.g() == p.b())
                    );
                }
                let (mut min_x, mut min_y, mut max_x, mut max_y, mut diff) =
                    (usize::MAX, usize::MAX, 0, 0, 0);
                for y in 0..screen.height {
                    for x in 0..screen.width {
                        if offline[(x, y)] != online[(x, y)] {
                            min_x = min_x.min(x);
                            min_y = min_y.min(y);
                            max_x = max_x.max(x);
                            max_y = max_y.max(y);
                            diff += 1;
                        }
                    }
                }
                assert!(diff > 4, "{panel:?} {levels} {screen:?}");
                assert!(
                    max_x - min_x < 16 && max_y - min_y < 16,
                    "{panel:?} {levels} {screen:?} bbox {min_x}..{max_x},{min_y}..{max_y}"
                );
            }
        }
    }
}

#[test]
fn timed_board_submits_only_changed_regions() {
    let s = Screen::new(320, 400);
    let mut d = Display {
        size: [320, 400],
        performance: Preset::Libra2.performance(),
        eink: Preset::Libra2.eink(),
        ..Default::default()
    };
    let ctx = Context::default();
    let mut b = Board::default();
    let mut render = |b: &Board, full: bool| {
        let mut f = super::tests::frame(0);
        f.surface.draw(&b.view(), s, true, |_| {});
        let now = Instant::now();
        let mut pending = Some(Refresh {
            frame: f,
            start: now,
            end: now,
            full,
        });
        let output = ctx.run(Default::default(), |ctx| {
            if let Some(r) = pending.take() {
                d.present(ctx, r)
            }
        });
        let id = d.texture.as_ref().unwrap().id();
        let patches = output
            .textures_delta
            .set
            .into_iter()
            .filter(|(t, _)| *t == id)
            .map(|(_, patch)| patch)
            .collect::<Vec<_>>();
        let bytes = patches
            .iter()
            .map(|p| p.image.size().iter().product::<usize>() * 4)
            .sum();
        assert_eq!(d.board_uploads(), (patches.len(), bytes));
        patches
    };
    assert_eq!(render(&b, true)[0].image.size(), [320, 400]);
    let pawn = s.tile(4, 6);
    b.tap(&s, pawn.x, pawn.y);
    let changed = render(&b, false);
    assert!(changed.iter().all(|p| p.pos.is_some()));
    assert_eq!(
        changed
            .iter()
            .map(|p| p.image.size().iter().product::<usize>())
            .sum::<usize>(),
        3 * 40 * 40
    );
    assert!(render(&b, false).is_empty());
    assert_eq!(render(&b, true)[0].image.size(), [320, 400]);
}

// Dither the two dimmed square shades. Keep the bright discs and the
// black artwork solid so the picker remains distinct on a binary panel.
fn promotion_bw(raw: u8, x: usize, y: usize, step: usize) -> u8 {
    let threshold = match raw {
        85 | 127 => [32, 160, 224, 96][(x / step) % 2 + 2 * ((y / step) % 2)],
        _ => 128,
    };
    if raw >= threshold { 255 } else { 0 }
}
#[test]
fn binary_promotion_keeps_contrast() {
    let whites = |v| {
        (0..4)
            .filter(|i| promotion_bw(v, i % 2, i / 2, 1) == 255)
            .count()
    };
    assert_eq!(
        [whites(0), whites(85), whites(127), whites(183)],
        [0, 1, 2, 4]
    );
}

#[test]
fn checked_white_king_on_timed_panels() {
    let s = Screen::new(400, 320);
    let mut board = Board::from_fen("k3r3/8/8/8/8/8/8/4K3 w - - 0 1").unwrap();
    let king = s.tile(4, 7);
    board.tap(&s, king.x + 20, king.y + 20);
    for (panel, levels) in [
        (Panel::Monochrome, 2),
        (Panel::Monochrome, 16),
        (Panel::Color, 16),
    ] {
        let ctx = Context::default();
        let mut d = Display {
            size: [400, 320],
            eink: EInk {
                panel,
                levels,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut f = super::tests::frame(0);
        f.surface.draw(&board.view(), s, true, |_| {});
        let mut frame = Some(f);
        let output = ctx.run(Default::default(), |ctx| {
            if let Some(frame) = frame.take() {
                let now = Instant::now();
                d.present(
                    ctx,
                    Refresh {
                        frame,
                        full: true,
                        start: now,
                        end: now,
                    },
                );
            }
        });
        let id = d.texture.unwrap().id();
        let delta = &output
            .textures_delta
            .set
            .iter()
            .find(|(key, _)| *key == id)
            .unwrap()
            .1;
        let ImageData::Color(image) = &delta.image;
        let glow = image[(king.x + 2, king.y + 20)];
        if panel.supports_color() {
            assert_eq!(image[(king.x, king.y)], Color32::from_rgb(95, 128, 100));
            assert!(glow.r() > glow.g() + 50 && glow.g() > glow.b());
        } else {
            assert_eq!(glow.r(), glow.g());
            assert!(glow.r() < 100);
        }
        assert_eq!(image[(king.x + 12, king.y + 20)], Color32::WHITE);
    }
}
