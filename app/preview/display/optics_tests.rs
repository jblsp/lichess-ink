use super::*;
use ink_protocol::Preset;
use lichess_ink::{Board, Gesture, Navigation, Page, StatusLine, Theme};

fn display(screen: Screen, ghost: u8) -> Display {
    Display {
        size: [screen.width, screen.height],
        eink: EInk {
            ghost,
            levels: 16,
            panel: Panel::Monochrome,
            partial: 100,
            full: 900,
            ..Preset::Libra2.eink()
        },
        performance: Preset::Libra2.performance(),
        ..Default::default()
    }
}

fn frame(surface: Surface) -> Frame {
    Frame {
        surface,
        measured: Duration::ZERO,
        simulated: Duration::ZERO,
        input: Duration::ZERO,
        queued: Duration::ZERO,
        tap: None,
        id: 0,
    }
}

fn chart_frame(screen: Screen, draw: impl Fn(usize, usize) -> u8) -> Frame {
    let mut surface = Surface::default();
    let pixels = surface.chart(screen);
    for y in 0..screen.height {
        for x in 0..screen.width {
            pixels[y * screen.width + x] = draw(x, y);
        }
    }
    frame(surface)
}

fn board_frame(board: &Board, screen: Screen) -> Frame {
    let mut surface = Surface::default();
    surface.draw(&board.view(), screen, true, |_| {});
    frame(surface)
}

fn menu_frame(navigation: &Navigation, screen: Screen) -> Frame {
    let mut surface = Surface::default();
    surface.menu(navigation.clone(), screen, |_| {});
    frame(surface)
}

fn present(d: &mut Display, ctx: &Context, frame: Frame, full: bool) -> FullOutput {
    let screen = frame.surface.screen();
    d.size = [screen.width, screen.height];
    let now = Instant::now();
    let mut refresh = Some(Refresh {
        frame,
        full,
        start: now,
        end: now,
    });
    ctx.run(Default::default(), |ctx| {
        if let Some(refresh) = refresh.take() {
            d.present(ctx, refresh);
        }
    })
}

fn gray_lut_vec(levels: u16, pixels: &[u8]) -> Vec<u8> {
    let lut = gray_lut(levels);
    pixels.iter().map(|&raw| lut[raw as usize]).collect()
}

// Independent full-frame reference replay. Partial presentation masks only
// decide which pixels were uploaded; with held-pixel recovery disabled, only
// requested target changes alter displayed shades.
struct Reference {
    displayed: Vec<u8>,
    targets: Vec<u8>,
    size: [usize; 2],
    levels: u16,
}

impl Reference {
    fn reset(size: [usize; 2], targets: Vec<u8>, levels: u16) -> Self {
        Self {
            displayed: targets.clone(),
            targets,
            size,
            levels,
        }
    }

    fn present(&mut self, screen: Screen, pixels: &[u8], ghost: u8, full: bool) {
        let [w, h] = self.size;
        assert_eq!([screen.width, screen.height], [w, h]);
        let lut = gray_lut(self.levels);
        if full || ghost == 0 {
            for i in 0..pixels.len() {
                let target = lut[pixels[i] as usize];
                self.targets[i] = target;
                self.displayed[i] = target;
            }
            return;
        }
        let old_displayed = self.displayed.clone();
        let old_targets = self.targets.clone();
        let mut new_targets = old_targets.clone();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let target = lut[pixels[i] as usize];
                new_targets[i] = target;
                if target == old_targets[i] {
                    continue;
                }
                let mut lost = 0;
                let edge_lost = |j: usize| {
                    let neighbor_target = lut[pixels[j] as usize];
                    optics::lost_contrast(old_targets[i], target, old_targets[j], neighbor_target)
                };
                if x > 0 {
                    lost += edge_lost(i - 1);
                }
                if x + 1 < w {
                    lost += edge_lost(i + 1);
                }
                if y > 0 {
                    lost += edge_lost(i - w);
                }
                if y + 1 < h {
                    lost += edge_lost(i + w);
                }
                let edge = optics::edge_error(old_targets[i], target, lost);
                self.displayed[i] = optics::displayed(
                    self.levels,
                    ghost,
                    old_displayed[i],
                    old_targets[i],
                    target,
                    edge,
                );
            }
        }
        self.targets = new_targets;
    }
}

fn assert_matches(display: &Display, reference: &Reference) {
    assert_eq!(display.previous, reference.displayed);
    assert_eq!(display.targets, reference.targets);
}

#[test]
fn partial_transitions_match_reference_replay_in_both_directions() {
    let ctx = Context::default();
    let screen = Screen::new(32, 24);
    let mut d = display(screen, 8);
    let patterns = [
        // Clean white with a black border-touching shape and mid-gray patch.
        |x: usize, y: usize| {
            if x < 4 || y < 3 || (6..10).contains(&x) && (5..12).contains(&y) {
                0
            } else if (16..24).contains(&x) && (4..16).contains(&y) {
                85
            } else {
                255
            }
        },
        // Reverse directions and intermediate shades.
        |x: usize, y: usize| {
            if x < 4 || y < 3 {
                255
            } else if (6..10).contains(&x) && (5..12).contains(&y) {
                170
            } else if (16..24).contains(&x) && (4..16).contains(&y) {
                51
            } else {
                136
            }
        },
        // Uniform fill with no contrast boundaries.
        |_: usize, _: usize| 204,
        // Back to a high-contrast pattern.
        |x: usize, y: usize| if (x + y).is_multiple_of(2) { 0 } else { 255 },
    ];
    let mut reference = None;
    let mut render = |d: &mut Display, pattern: usize, full: bool| {
        let frame = chart_frame(screen, patterns[pattern]);
        let pixels = frame.surface.pixels().to_vec();
        let _ = present(d, &ctx, frame, full);
        if full || reference.is_none() {
            let targets = gray_lut_vec(d.eink.levels, &pixels);
            reference = Some(Reference::reset(
                [screen.width, screen.height],
                targets,
                d.eink.levels,
            ));
        } else if let Some(reference) = reference.as_mut() {
            reference.present(screen, &pixels, d.eink.ghost, false);
        }
        assert_matches(d, reference.as_ref().unwrap());
    };
    render(&mut d, 0, true);
    for pattern in [1, 0, 1, 2, 0, 3, 1, 3, 0] {
        render(&mut d, pattern, false);
    }
    // A completed full refresh clears residue and restarts cleanly.
    render(&mut d, 1, true);
    assert_eq!(
        d.previous,
        gray_lut_vec(
            d.eink.levels,
            chart_frame(screen, patterns[1]).surface.pixels()
        )
    );
}

#[test]
fn edge_residue_appears_only_at_disappearing_high_contrast_boundaries() {
    let ctx = Context::default();
    let screen = Screen::new(20, 20);
    let mut d = display(screen, 20);
    let block = |x: usize, y: usize| {
        if (4..16).contains(&x) && (4..16).contains(&y) {
            0
        } else {
            255
        }
    };
    let white = |_: usize, _: usize| 255;
    let _ = present(&mut d, &ctx, chart_frame(screen, block), true);
    let frozen = d.previous.clone();
    let _ = present(&mut d, &ctx, chart_frame(screen, white), false);
    // Interior of the erased black square: no edge contribution.
    let interior = d.previous[10 * 20 + 10];
    assert_eq!(interior, optics::displayed(16, 20, 0, 0, 255, 0));
    // Boundary of the erased black square: extra darkening.
    let boundary = d.previous[10 * 20 + 4];
    assert_eq!(boundary, optics::displayed(16, 20, 0, 0, 255, -64));
    assert!(boundary < interior);
    // Pixels outside the update keep their clean target and never decay.
    assert_eq!(d.previous[0], frozen[0]);
    assert_eq!(d.previous[19 * 20 + 19], frozen[19 * 20 + 19]);

    // A shape touching the screen border clips its halo without panicking.
    let strip = |x: usize, y: usize| {
        if x < 4 && (4..16).contains(&y) {
            0
        } else {
            255
        }
    };
    let mut border = display(screen, 20);
    let _ = present(&mut border, &ctx, chart_frame(screen, strip), true);
    let _ = present(&mut border, &ctx, chart_frame(screen, white), false);
    assert_eq!(
        border.previous[10 * 20],
        optics::displayed(16, 20, 0, 0, 255, 0)
    );
    assert_eq!(
        border.previous[10 * 20 + 3],
        optics::displayed(16, 20, 0, 0, 255, -64)
    );

    // A newly appearing high-contrast shape has no disappearing contrast.
    let mut d = display(screen, 20);
    let _ = present(&mut d, &ctx, chart_frame(screen, white), true);
    let _ = present(&mut d, &ctx, chart_frame(screen, block), false);
    let interior = d.previous[10 * 20 + 10];
    let boundary = d.previous[10 * 20 + 4];
    assert_eq!(interior, optics::displayed(16, 20, 255, 255, 0, 0));
    assert_eq!(boundary, interior);
}

#[test]
fn equal_quantized_shades_from_different_raw_values_do_not_drive_or_add_debt() {
    let ctx = Context::default();
    let screen = Screen::new(16, 8);
    let mut d = display(screen, 20);
    let pixels = |raw: u8| chart_frame(screen, move |_, _| raw);
    let _ = present(&mut d, &ctx, pixels(0), true);
    assert_eq!(d.cleaning.peak_updates(), 0);
    assert_eq!(d.targets, vec![0; screen.width * screen.height]);
    // Raw 8 quantizes to the same zero shade on a 16-gray panel.
    let _ = present(&mut d, &ctx, pixels(8), false);
    assert_eq!(d.previous, vec![0; screen.width * screen.height]);
    assert_eq!(d.targets, vec![0; screen.width * screen.height]);
    assert_eq!(d.cleaning.peak_updates(), 0);
    // Raw 9 quantizes to the next shade and counts as a changed presentation.
    let _ = present(&mut d, &ctx, pixels(9), false);
    assert_eq!(d.targets[0], 17);
    assert!(d.cleaning.peak_updates() > 0);
}

#[test]
fn zero_strength_shows_exact_targets_and_revival_has_no_stale_error() {
    let ctx = Context::default();
    let screen = Screen::new(4, 4);
    let mut d = display(screen, 8);
    let white = || chart_frame(screen, |_, _| 255);
    let black = || chart_frame(screen, |_, _| 0);
    let _ = present(&mut d, &ctx, white(), true);
    let _ = present(&mut d, &ctx, black(), false);
    assert_eq!(d.previous[0], 20);
    // Turning Ghosting off clears residue everywhere, including untouched pixels.
    d.eink.ghost = 0;
    let _ = present(&mut d, &ctx, black(), false);
    assert_eq!(d.previous, vec![0; screen.width * screen.height]);
    assert_eq!(d.targets, vec![0; screen.width * screen.height]);
    // Re-enabling Ghosting starts from zero stored error.
    d.eink.ghost = 8;
    let _ = present(&mut d, &ctx, white(), false);
    assert_eq!(d.previous[0], 235);
    assert_eq!(d.previous[0], optics::displayed(16, 8, 0, 0, 255, 0));
    // At zero strength a driven pixel still shows its exact target.
    d.eink.ghost = 0;
    let _ = present(&mut d, &ctx, black(), false);
    assert_eq!(d.previous, vec![0; screen.width * screen.height]);
}

#[test]
fn full_clean_and_cache_invalidation_keep_residue_accounting_separate() {
    let ctx = Context::default();
    let screen = Screen::new(8, 8);
    let mut d = display(screen, 20);
    let white = |_: usize, _: usize| 255;
    let black = |_: usize, _: usize| 0;
    let _ = present(&mut d, &ctx, chart_frame(screen, white), true);
    let _ = present(&mut d, &ctx, chart_frame(screen, black), false);
    let residue = d.previous.clone();
    let targets = d.targets.clone();
    let peak = d.cleaning.peak_updates();
    assert!(residue[0] != 0 && peak > 0);
    // A dropped or cancelled pending result never advances optical history.
    d.invalidate_pending();
    assert_eq!(d.previous, residue);
    assert_eq!(d.targets, targets);
    // Cache invalidation forces a full texture upload but is not a clean.
    d.clear();
    let _ = present(&mut d, &ctx, chart_frame(screen, black), false);
    assert_eq!(d.previous, residue);
    assert_eq!(d.targets, targets);
    assert_eq!(d.cleaning.peak_updates(), peak);
    // A completed full refresh resets simulation and clears cleaning debt.
    let _ = present(&mut d, &ctx, chart_frame(screen, white), true);
    assert_eq!(d.previous, vec![255; screen.width * screen.height]);
    assert_eq!(d.targets, vec![255; screen.width * screen.height]);
    assert_eq!(d.cleaning.peak_updates(), 0);
}

#[test]
fn debug_redraws_and_overlapping_damage_match_a_plain_replay() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let mut plain = display(screen, 8);
    let mut highlighted = display(screen, 8);
    highlighted.highlight = true;
    let mut plain_board = Board::default();
    let mut highlighted_board = Board::default();
    let from = screen.tile(4, 6).center();
    let at = screen.tile(4, 4).center();
    for (i, gesture) in [Gesture::Tap(from), Gesture::Drop { from, at }]
        .into_iter()
        .enumerate()
    {
        plain_board.gesture(&screen, gesture);
        highlighted_board.gesture(&screen, gesture);
        let _ = present(&mut plain, &ctx, board_frame(&plain_board, screen), i == 0);
        let _ = present(
            &mut highlighted,
            &ctx,
            board_frame(&highlighted_board, screen),
            i == 0,
        );
        assert_eq!(plain.previous, highlighted.previous);
        assert_eq!(plain.targets, highlighted.targets);
        assert_eq!(
            plain.cleaning.peak_updates(),
            highlighted.cleaning.peak_updates()
        );
        // Highlight removal and overlapping debug damage must not advance
        // history or apply the model twice.
        let _ = present(&mut plain, &ctx, board_frame(&plain_board, screen), false);
        let _ = present(
            &mut highlighted,
            &ctx,
            board_frame(&highlighted_board, screen),
            false,
        );
        assert_eq!(plain.previous, highlighted.previous);
        assert_eq!(plain.targets, highlighted.targets);
        assert_eq!(
            plain.cleaning.peak_updates(),
            highlighted.cleaning.peak_updates()
        );
    }
    // A desktop redraw of unchanged pixels leaves residue and debt alone.
    plain.redraw = true;
    let residue = plain.previous.clone();
    let targets = plain.targets.clone();
    let peak = plain.cleaning.peak_updates();
    let _ = present(&mut plain, &ctx, board_frame(&plain_board, screen), false);
    assert_eq!(plain.previous, residue);
    assert_eq!(plain.targets, targets);
    assert_eq!(plain.cleaning.peak_updates(), peak);
}

#[test]
fn clock_tick_leaves_board_residue_and_cleaning_independent() {
    let ctx = Context::default();
    let base = Screen::new(320, 400);
    let screen = |minute: u8| {
        base.with_status(StatusLine {
            time: Some((9, minute)),
            ..Default::default()
        })
    };
    let mut d = display(screen(0), 8);
    let mut board = Board::default();
    let _ = present(&mut d, &ctx, board_frame(&board, screen(0)), true);
    let from = screen(0).tile(4, 6).center();
    board.gesture(&screen(0), Gesture::Tap(from));
    let _ = present(&mut d, &ctx, board_frame(&board, screen(0)), false);
    let residue = d.previous.clone();
    let targets = d.targets.clone();
    let peak = d.cleaning.peak_updates();
    let status = d.cleaning.status_updates();
    assert!(peak > 0);
    let _ = present(&mut d, &ctx, board_frame(&board, screen(1)), false);
    // Board pixels and their residue are untouched by a status-only update.
    let status_height = screen(1).status_height();
    assert_eq!(
        &d.previous[status_height * base.width..],
        &residue[status_height * base.width..]
    );
    assert_eq!(
        &d.targets[status_height * base.width..],
        &targets[status_height * base.width..]
    );
    assert_eq!(d.cleaning.peak_updates(), peak);
    assert_eq!(d.cleaning.status_updates(), status + 1);
}

#[test]
fn equal_area_reshape_and_quantizer_change_reset_optical_history() {
    let ctx = Context::default();
    let first = Screen::new(8, 4);
    let shaped = Screen::new(4, 8);
    let mut d = display(first, 20);
    let _ = present(&mut d, &ctx, chart_frame(first, |_, _| 255), true);
    let _ = present(&mut d, &ctx, chart_frame(first, |_, _| 0), false);
    assert_ne!(d.previous[0], 0);
    // Same pixel count, different dimensions: residue must not carry over.
    let _ = present(&mut d, &ctx, chart_frame(shaped, |_, _| 255), false);
    assert_eq!(d.previous, vec![255; 32]);
    assert_eq!(d.targets, vec![255; 32]);
    // Direct quantizer changes reset the previous quantized targets.
    let _ = present(&mut d, &ctx, chart_frame(shaped, |_, _| 0), false);
    assert_ne!(d.previous[0], 0);
    d.eink.levels = 256;
    let _ = present(&mut d, &ctx, chart_frame(shaped, |_, _| 0), false);
    assert_eq!(d.previous, vec![0; 32]);
}

#[test]
fn board_sequence_matches_reference_at_small_and_odd_sizes() {
    let ctx = Context::default();
    for status in [false, true] {
        for (width, height) in [
            (320, 400),
            (400, 320),
            (321, 401),
            (758, 1024),
            (1264, 1680),
            (1440, 1920),
        ] {
            let base = Screen::new(width, height);
            let screen = if status {
                base.with_status(StatusLine {
                    time: Some((9, 15)),
                    battery: Some(87),
                    ..Default::default()
                })
            } else {
                base
            };
            let mut d = display(screen, 8);
            let mut board = Board::default();
            let frame = |board: &Board, screen: Screen| board_frame(board, screen);
            let mut reference = None;
            let mut step = |d: &mut Display, board: &Board, screen: Screen, full: bool| {
                let frame = frame(board, screen);
                let pixels = frame.surface.pixels().to_vec();
                let _ = present(d, &ctx, frame, full);
                if full || reference.is_none() {
                    reference = Some(Reference::reset(
                        [screen.width, screen.height],
                        gray_lut_vec(d.eink.levels, &pixels),
                        d.eink.levels,
                    ));
                } else if let Some(reference) = reference.as_mut() {
                    reference.present(screen, &pixels, d.eink.ghost, false);
                }
                assert_matches(d, reference.as_ref().unwrap());
            };
            step(&mut d, &board, screen, true);
            let e2 = screen.tile(4, 6).center();
            let e4 = screen.tile(4, 4).center();
            let e7 = screen.tile(4, 1).center();
            let e5 = screen.tile(4, 3).center();
            board.gesture(&screen, Gesture::Tap(e2));
            step(&mut d, &board, screen, false);
            board.gesture(
                &screen,
                Gesture::Drag {
                    from: e2,
                    at: screen.tile(4, 5).center(),
                },
            );
            step(&mut d, &board, screen, false);
            board.gesture(&screen, Gesture::Drop { from: e2, at: e4 });
            step(&mut d, &board, screen, false);
            board.gesture(&screen, Gesture::Tap(e7));
            step(&mut d, &board, screen, false);
            board.gesture(&screen, Gesture::Drop { from: e7, at: e5 });
            step(&mut d, &board, screen, false);
            board.step(-1);
            step(&mut d, &board, screen, false);
            board.flipped = true;
            step(&mut d, &board, screen, false);
            // Cache invalidation redraws the full texture without new history.
            d.clear();
            step(&mut d, &board, screen, false);
            let ticked = if status {
                screen.with_status(StatusLine {
                    time: Some((9, 16)),
                    battery: Some(87),
                    ..Default::default()
                })
            } else {
                screen
            };
            step(&mut d, &board, ticked, false);
            step(&mut d, &board, ticked, true);
        }
    }
}

#[test]
fn board_sequence_matches_reference_for_binary_native_and_color_panels() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    for (levels, panel) in [
        (2, Panel::Monochrome),
        (256, Panel::Monochrome),
        (16, Panel::Color),
    ] {
        let mut d = display(screen, 8);
        d.eink.levels = levels;
        d.eink.panel = panel;
        let mut board = Board::default();
        let mut reference = None;
        let mut step = |d: &mut Display, board: &Board, full: bool| {
            let frame = board_frame(board, screen);
            let pixels = frame.surface.pixels().to_vec();
            let _ = present(d, &ctx, frame, full);
            if full || reference.is_none() {
                reference = Some(Reference::reset(
                    [screen.width, screen.height],
                    gray_lut_vec(levels, &pixels),
                    levels,
                ));
            } else if let Some(reference) = reference.as_mut() {
                reference.present(screen, &pixels, d.eink.ghost, false);
            }
            assert_matches(d, reference.as_ref().unwrap());
        };
        step(&mut d, &board, true);
        let e2 = screen.tile(4, 6).center();
        let e4 = screen.tile(4, 4).center();
        let e7 = screen.tile(4, 1).center();
        let e5 = screen.tile(4, 3).center();
        board.gesture(&screen, Gesture::Tap(e2));
        step(&mut d, &board, false);
        board.gesture(&screen, Gesture::Drop { from: e2, at: e4 });
        step(&mut d, &board, false);
        board.gesture(&screen, Gesture::Drop { from: e7, at: e5 });
        step(&mut d, &board, false);
        board.step(-1);
        step(&mut d, &board, false);
        step(&mut d, &board, true);
    }
}

#[test]
fn dialog_dismissal_dark_mode_and_navigation_match_reference() {
    let ctx = Context::default();
    let base = Screen::new(1264, 1680);
    let screen = base.with_status(StatusLine {
        time: Some((9, 15)),
        battery: Some(87),
        ..Default::default()
    });
    let mut d = display(screen, 8);
    let mut navigation = Navigation::default();
    let bar = lichess_ink::navigation::bounds(screen);
    let preferences = (screen.width - 183, bar.center().1);
    let mut reference = None;
    let mut step = |d: &mut Display, navigation: &Navigation, full: bool| {
        let frame = menu_frame(navigation, screen);
        let pixels = frame.surface.pixels().to_vec();
        let _ = present(d, &ctx, frame, full);
        if full || reference.is_none() {
            reference = Some(Reference::reset(
                [screen.width, screen.height],
                gray_lut_vec(d.eink.levels, &pixels),
                d.eink.levels,
            ));
        } else if let Some(reference) = reference.as_mut() {
            reference.present(screen, &pixels, d.eink.ghost, false);
        }
        assert_matches(d, reference.as_ref().unwrap());
    };
    step(&mut d, &navigation, true);
    navigation.gesture(&screen, Gesture::Tap(preferences));
    assert!(navigation.preferences_open());
    step(&mut d, &navigation, false);
    navigation.gesture(&screen, Gesture::Tap((1, 1)));
    assert!(!navigation.preferences_open());
    step(&mut d, &navigation, false);
    navigation.set_theme(Theme::Dark);
    step(&mut d, &navigation, false);
    navigation.set_theme(Theme::Light);
    step(&mut d, &navigation, false);
    navigation.gesture(&screen, Gesture::Tap((135, bar.center().1)));
    assert_eq!(navigation.page(), Page::Play);
    step(&mut d, &navigation, false);
    step(&mut d, &navigation, true);
}

#[test]
fn native_transition_clears_optical_history() {
    let ctx = Context::default();
    let screen = Screen::new(320, 400);
    let mut d = display(screen, 20);
    let _ = present(&mut d, &ctx, chart_frame(screen, |_, _| 255), true);
    let _ = present(&mut d, &ctx, chart_frame(screen, |_, _| 0), false);
    assert_ne!(d.previous[0], 0);
    let timed_eink = d.eink;
    let timed_performance = d.performance;
    let native = ink_protocol::Settings {
        eink: Preset::Native.eink(),
        performance: Preset::Native.performance(),
        ..Default::default()
    };
    assert!(d.configure(native, false));
    assert!(d.previous.is_empty() && d.targets.is_empty());
    let board = Board::default();
    d.patch_board(&ctx, &board, &screen, true);
    assert!(d.previous.is_empty() && d.targets.is_empty());
    let timed = ink_protocol::Settings {
        eink: timed_eink,
        performance: timed_performance,
        ..Default::default()
    };
    assert!(d.configure(timed, false));
    assert!(d.previous.is_empty() && d.targets.is_empty());
    let frame = board_frame(&board, screen);
    let pixels = frame.surface.pixels().to_vec();
    let _ = present(&mut d, &ctx, frame, false);
    let targets = gray_lut_vec(16, &pixels);
    assert_eq!(d.previous, targets);
    assert_eq!(d.targets, targets);
}

#[test]
fn simulated_residue_reaches_the_texture() {
    let ctx = Context::default();
    let screen = Screen::new(4, 4);
    let mut d = display(screen, 20);
    let white = chart_frame(screen, |_, _| 255);
    let _ = present(&mut d, &ctx, white, true);
    let black = chart_frame(screen, |_, _| 0);
    let out = present(&mut d, &ctx, black, false);
    let id = d.texture.as_ref().unwrap().id();
    let patch = out
        .textures_delta
        .set
        .iter()
        .find_map(|(key, patch)| (*key == id).then_some(patch))
        .unwrap();
    let ImageData::Color(image) = &patch.image;
    let expected = Color32::from_gray(optics::displayed(16, 20, 255, 255, 0, 0));
    assert!(image.pixels.iter().all(|&pixel| pixel == expected));
    assert_eq!(d.previous[0], expected.r());
}
