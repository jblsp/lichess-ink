use super::*;
#[cfg(feature = "development")]
use crate::cloud::SettingKind;
use crate::cloud::{BarView, DeeperAction, LocalConfig};
use shakmaty::Square::*;

fn play(a: &mut Analysis, s: Screen, from: shakmaty::Square, to: shakmaty::Square) {
    let prepared = s;
    let layout = prepared.for_analysis();
    let drop = Gesture::Drop {
        from: layout.square(from).center(),
        at: layout.square(to).center(),
    };
    assert!(matches!(a.gesture(&s, drop), Some(MoveEvent::Played(..))));
}

fn settle(a: &mut Analysis) {
    a.advance_bar(Instant::now() + Duration::from_secs(1));
}

fn chip(a: &Analysis, s: Screen, index: usize) -> Region {
    let prepared = s;
    let layout = Layout::new(prepared);
    render::notation(prepared, &layout, &a.history)
        .chips
        .into_iter()
        .find(|c| c.index == index)
        .map(|c| c.region)
        .expect("visible move chip")
}

#[cfg(feature = "color")]
#[test]
fn accent_regions_stay_on_switch_track_and_deeper_glyph() {
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h);
        let mut a = Analysis::default();
        let fen = a.board().fen();
        assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
        assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
        let config = a.settings().local_config();
        assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
        let eval =
            Arc::new(CloudEval::from_parts(&fen, 18, 20, Some(35), None, "e2e4 e7e5").unwrap());
        assert!(a.apply_local(LocalUpdate::Info {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            eval,
        }));
        a.apply_local(LocalUpdate::Finished {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
        });
        let view = a.view();
        let layout = Layout::new(s);
        let strip = layout.engine_strip(s, &view.engine);
        let [toggle, glyph] = render::engine_accent_regions(s, &view.engine);
        let toggle = toggle.expect("enabled switch has an accent region");
        let glyph = glyph.expect("go-deeper glyph has an accent region");
        let cell = layout.engine_toggle(s);
        assert!(toggle.x >= cell.x && toggle.right <= cell.right, "{w}x{h}");
        assert!(
            toggle.right <= strip.score.x,
            "switch tint must stop before the evaluation score at {w}x{h}"
        );
        let deeper = strip.deeper.expect("local analysis offers go deeper");
        assert!(glyph.x >= deeper.prefix.right, "{w}x{h}");
        assert!(glyph.right <= deeper.suffix.x, "{w}x{h}");
        assert!(glyph.right <= strip.pv.x, "{w}x{h}");
    }
}

#[cfg(feature = "development")]
#[test]
fn cloud_reply_during_press_updates_only_score_line_gauge_and_annotated_moves() {
    use crate::{Navigation, Page, StatusLine, Surface, cloud::CloudEval};
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h).with_status(StatusLine {
            time: Some((12, 0)),
            ..Default::default()
        });
        let layout = Layout::new(s);
        let nav = Navigation::from(Page::Analysis);
        let toggle = layout.engine_toggle(s);
        let at = (toggle.right - 1, toggle.bottom - 1);
        let mut a = Analysis::default();
        assert_eq!(a.settings().local_engine, EngineSource::Stockfish19Small);
        assert!(nav.analysis_input(s, Gesture::Tap(at)));
        assert!(!a.press(&s, at));
        a.gesture(&s, Gesture::Cancel);
        assert!(a.engine_enabled());
        assert!(!a.press(&s, layout.button(2).center()));
        play(&mut a, s, E2, E4);
        let fen = a.sync_cloud().unwrap();
        settle(&mut a);
        let mut shown = Surface::default();
        let mut retained = Surface::default();
        let previous = layout.button(3);
        assert!(a.press(&s, previous.center()));
        let loading = a.view();
        for surface in [&mut shown, &mut retained] {
            surface.analysis(nav.clone(), &loading, s, true, |_| {});
        }
        let gauge = layout.eval_bar();
        let gray = |surface: &Surface| {
            gauge
                .rows(w)
                .all(|row| surface.pixels()[row].iter().all(|&v| v == 128))
        };
        assert!(!gray(&shown), "loading the first evaluation is not gray");
        let eval = CloudEval::from_parts(&fen, 23, 401, Some(-41), None, "e7e5 g1f3 b8c6").unwrap();
        assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
        settle(&mut a);
        let annotated = a.view();
        assert_eq!(annotated.history.evals[0], Some(Score::Cp(-41)));
        assert_eq!(annotated.engine.pv(), ["e5", "Nf3", "Nc6"]);
        let info = layout.engine_info(s, annotated.engine.threat_available);
        let board = layout.board;
        retained.analysis(nav.clone(), &annotated, s, true, |r| {
            assert!(
                r == gauge
                    || r == chip(&a, s, 0)
                    || r == info
                    || (r.x >= board.x
                        && r.right <= board.right
                        && r.y >= board.y
                        && r.bottom <= board.bottom),
                "unexpected damage {r:?} for {w}x{h}"
            );
        });
        assert!(!gray(&retained));
        let ink_changed = |r: Region| {
            r.rows(w)
                .any(|row| shown.pixels()[row.clone()] != retained.pixels()[row])
        };
        assert!(ink_changed(chip(&a, s, 0)));
        let pv = layout.engine_strip(s, &annotated.engine).pv;
        assert!(ink_changed(pv));
        assert!(!ink_changed(previous));
        let mut damage = Vec::new();
        retained.damage_since(&shown, &mut damage);
        let mut patched = shown.pixels().to_vec();
        for r in damage {
            for row in r.rows(w) {
                patched[row.clone()].copy_from_slice(&retained.pixels()[row]);
            }
        }
        assert_eq!(patched, retained.pixels());

        a.gesture(&s, Gesture::Cancel);
        play(&mut a, s, E7, E5);
        let fen = a.sync_cloud().unwrap();
        assert!(a.apply_cloud(fen, 1, CloudResult::NotFound));
        // Cloud misses, so the configured local fallback takes over; the
        // gauge keeps the previous evaluation while it is busy.
        assert_eq!(a.source(), EngineSource::Stockfish19Small);
        assert_eq!(a.engine().state, EngineState::Loading);
        settle(&mut a);
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        assert!(!gray(&retained));
        assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(-41)), None]);

        let config = a.settings().local_config();
        let board_fen = a.board().fen();
        assert!(matches!(
            a.sync_local(),
            LocalSync::Analyze(LocalRequest { source: EngineSource::Stockfish19Small, ref fen, config: c, infinite: false })
                if fen == &board_fen && c == config
        ));
        assert!(a.apply_local(LocalUpdate::Failed {
            source: EngineSource::Stockfish19Small,
            fen: board_fen,
            config,
        }));
        settle(&mut a);
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        assert!(gray(&retained), "no analysis and nothing running is gray");

        a.gesture(&s, Gesture::Tap(at));
        settle(&mut a);
        assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(-41)), None]);
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut fresh = Surface::default();
        fresh.analysis(nav, &a.view(), s, true, |_| {});
        assert_eq!(retained.pixels(), fresh.pixels());
    }
}

#[test]
fn default_cloud_uses_configured_local_fallback() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    assert_eq!(a.settings().local_engine, EngineSource::Stockfish19Small);
    assert_eq!(a.source(), EngineSource::Cloud);
    assert!(a.engine_enabled());
    assert_eq!(a.engine().state, EngineState::Loading);
    assert_eq!(a.engine().bar.gray, 0.0);
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    assert_eq!(a.engine().state, EngineState::Loading);
    assert_eq!(a.source(), EngineSource::Cloud);
    assert_eq!(a.sync_local(), LocalSync::Inactive);
    settle(&mut a);
    assert_eq!(a.engine().bar.gray, 0.0);
    assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
    assert_eq!(a.source(), EngineSource::Stockfish19Small);
    assert_eq!(a.engine().state, EngineState::Loading);
    let config = a.settings().local_config();
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            infinite: false,
        })
    );
    let eval = Arc::new(CloudEval::from_parts(&fen, 18, 100, Some(35), None, "e7e5 g1f3").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
        eval: eval.clone(),
    }));
    assert_eq!(a.source(), EngineSource::Stockfish19Small);
    assert_eq!(a.engine().state, EngineState::Ready(eval.clone()));
    let stale_config = LocalConfig {
        movetime_ms: config.movetime_ms + 1000,
        ..config
    };
    let stale_eval =
        Arc::new(CloudEval::from_parts(&fen, 4, 1, Some(-900), None, "e7e5 g1f3").unwrap());
    assert!(!a.apply_local(LocalUpdate::Info {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config: stale_config,
        eval: stale_eval,
    }));
    assert_eq!(a.engine().state, EngineState::Ready(eval.clone()));
    a.apply_local(LocalUpdate::Finished {
        source: EngineSource::Stockfish19Small,
        fen,
        config,
    });
    assert_eq!(a.sync_local(), LocalSync::Idle);

    let mut settings = a.settings();
    settings.local_engine = EngineSource::Clockwork;
    assert!(a.set_settings(settings));
    assert_eq!(a.source(), EngineSource::Clockwork);
    assert_eq!(a.engine().state, EngineState::Loading);
    let clockwork = a.settings().local_config();
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Clockwork,
            fen: a.board().fen(),
            config: clockwork,
            infinite: false,
        })
    );
    play(&mut a, s, E7, E5);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
    assert_eq!(a.source(), EngineSource::Clockwork);
    assert_eq!(a.engine().state, EngineState::Loading);
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Clockwork,
            fen,
            config: clockwork,
            infinite: false,
        })
    );
}

#[test]
fn failed_partial_search_stays_idle_until_retry() {
    for (threat, deeper) in [(false, false), (false, true), (true, false)] {
        let mut a = Analysis::default();
        let previous = a.board().fen();
        let source = EngineSource::Stockfish19Small;
        let config = a.settings().local_config();
        let old = Arc::new(CloudEval::from_uci(&previous, 8, 100, Some(10), None, "e2e4").unwrap());
        a.engine
            .store_local(source, previous.clone(), old.clone(), true);
        play(&mut a, Screen::new(1264, 1680), E2, E4);
        let key = a.sync_cloud().unwrap();
        let cloud = if threat {
            CloudResult::Found(Arc::new(
                CloudEval::from_uci(&key, 20, 100, Some(33), None, "e7e5").unwrap(),
            ))
        } else {
            CloudResult::NotFound
        };
        a.apply_cloud(key, 1, cloud);
        if threat {
            a.toggle_threat();
        }
        let LocalSync::Analyze(LocalRequest { fen, .. }) = a.sync_local() else {
            panic!()
        };
        let info = LocalUpdate::Info {
            source,
            fen: fen.clone(),
            config,
            eval: Arc::new(
                CloudEval::from_uci(
                    &fen,
                    12,
                    100,
                    Some(17),
                    None,
                    if threat { "d2d4" } else { "e7e5" },
                )
                .unwrap(),
            ),
        };
        let finished = LocalUpdate::Finished {
            source,
            fen: fen.clone(),
            config,
        };
        assert!(a.apply_local(info.clone()));
        if deeper {
            assert!(a.apply_local(finished.clone()));
            a.engine.start_deeper();
            assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Stop));
            assert!(a.apply_local(info.clone()));
        }
        assert!(!a.apply_local(LocalUpdate::Failed {
            source,
            fen: fen.clone(),
            config: LocalConfig {
                threads: 3,
                ..config
            }
        }));
        assert!(a.apply_local(LocalUpdate::Failed {
            source,
            fen: fen.clone(),
            config
        }));
        assert!(!a.apply_local(info));
        assert!(!a.apply_local(finished));
        for _ in 0..3 {
            assert!(a.sync_cloud().is_none());
            assert_eq!(a.sync_local(), LocalSync::Idle);
            assert_eq!(a.engine().deeper_action(), None);
            if threat {
                assert_eq!(a.engine().threat, EngineState::Failed);
                assert_eq!(a.source(), EngineSource::Cloud);
                assert_eq!(a.engine().score(), Some(Score::Cp(-33)));
            } else {
                assert_eq!(a.engine().state, EngineState::Failed);
                assert_eq!(a.history.evals.as_ref(), &[None]);
            }
        }
        assert!(a.engine.local_cached(source, &fen).is_none());
        assert_eq!(a.engine.local_cached(source, &previous), Some(old));
        a.retry_cloud();
        assert_eq!(
            a.sync_local(),
            LocalSync::Analyze(LocalRequest {
                source,
                fen,
                config,
                infinite: false
            })
        );
    }
}

#[test]
fn threat_replaces_deeper_without_changing_normal_score_or_restarting_infinite_work() {
    for black in [false, true] {
        let mut a = Analysis::default();
        if black {
            play(&mut a, Screen::new(1264, 1680), E2, E4);
        }
        let fen = a.sync_cloud().unwrap();
        a.apply_cloud(fen.clone(), 1, CloudResult::NotFound);
        let source = EngineSource::Stockfish19Small;
        let config = a.settings().local_config();
        let eval = Arc::new(
            CloudEval::from_uci(
                &fen,
                12,
                100,
                Some(30),
                None,
                if black { "e7e5" } else { "e2e4" },
            )
            .unwrap(),
        );
        a.apply_local(LocalUpdate::Info {
            source,
            fen: fen.clone(),
            config,
            eval,
        });
        assert!(a.apply_local(LocalUpdate::Finished {
            source,
            fen,
            config
        }));
        settle(&mut a);
        let normal = a.engine();
        let annotations = a.history.evals.clone();
        a.engine.start_deeper();
        assert!(a.engine.deeper);
        a.toggle_threat();
        assert!(!a.engine.deeper);
        assert_eq!(a.engine().deeper_action(), None);
        assert_eq!(a.engine().strip_state(), &normal.state);
        a.engine.start_deeper();
        let LocalSync::Analyze(request) = a.sync_local() else {
            panic!()
        };
        assert!(!request.infinite);
        let eval = Arc::new(
            CloudEval::from_uci(
                &request.fen,
                8,
                100,
                Some(-90),
                None,
                if black { "d2d4" } else { "e7e5" },
            )
            .unwrap(),
        );
        a.apply_local(LocalUpdate::Info {
            source,
            fen: request.fen,
            config,
            eval: eval.clone(),
        });
        settle(&mut a);
        assert_eq!(a.engine().strip_state(), &EngineState::Ready(eval));
        assert_eq!(a.engine().bar, normal.bar);
        assert_eq!(a.history.evals, annotations);
        assert_eq!(a.view().board.arrows.iter().flatten().count(), 2);
        a.toggle_threat();
        assert_eq!(a.engine(), normal);
        assert_eq!(a.sync_local(), LocalSync::Idle);
    }
}

#[test]
fn go_deeper_searches_without_a_time_limit_until_stopped() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
    let config = a.settings().local_config();
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            infinite: false,
        })
    );
    let eval = Arc::new(CloudEval::from_parts(&fen, 18, 100, Some(35), None, "e7e5 g1f3").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
        eval,
    }));
    assert_eq!(a.engine().deeper_action(), None);
    a.apply_local(LocalUpdate::Finished {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
    });
    assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Go));

    let layout = Layout::new(s);
    let strip = layout.engine_strip(s, &a.engine());
    let deeper = strip.deeper.expect("local analysis offers go deeper");
    assert!(deeper.button.x >= deeper.prefix.x);
    assert!(deeper.suffix.x > deeper.button.right);
    assert_eq!(layout.engine_deeper(s, &a.engine()), Some(deeper.button));
    #[cfg(feature = "development")]
    let (mut shown, nav) = {
        use crate::{Navigation, Page, Surface};
        let nav = Navigation::from(Page::Analysis);
        let mut shown = Surface::default();
        shown.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut dark = false;
        let mut light = false;
        for row in deeper.button.rows(s.width) {
            for &shade in &shown.pixels()[row] {
                dark |= shade == 0;
                light |= shade == 255;
            }
        }
        assert!(dark && light, "the plus glyph must paint inside its button");
        (shown, nav)
    };

    assert!(a.press(&s, deeper.button.center()));
    assert!(a.engine().deeper_button_pressed);
    #[cfg(feature = "development")]
    {
        use crate::Surface;
        let mut pressed = Surface::default();
        pressed.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let side = unit(s, 34);
        let x = deeper.button.center().0.saturating_sub(side / 2);
        let y = deeper.button.center().1.saturating_sub(side / 2);
        let glyph = Region {
            x,
            y,
            right: x + side,
            bottom: y + side,
        };
        let mut changed = false;
        for (index, (before, after)) in shown.pixels().iter().zip(pressed.pixels()).enumerate() {
            if before == after {
                continue;
            }
            let px = index % s.width;
            let py = index / s.width;
            assert!(
                glyph.contains(px, py),
                "press feedback escaped the plus glyph at {px},{py}"
            );
            changed = true;
        }
        assert!(changed, "the pressed plus glyph must invert");
    }
    assert!(a.release());
    assert!(!a.engine().deeper_button_pressed);
    a.gesture(&s, Gesture::Tap(deeper.button.center()));
    assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Stop));
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            infinite: true,
        })
    );
    #[cfg(feature = "development")]
    {
        use crate::{Navigation, Page, Surface};
        let nav = Navigation::from(Page::Analysis);
        shown.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut fresh = Surface::default();
        fresh.analysis(nav, &a.view(), s, true, |_| {});
        assert_eq!(shown.pixels(), fresh.pixels());
    }

    let stop = layout
        .engine_deeper(s, &a.engine())
        .expect("stop replaces plus while searching");
    a.gesture(&s, Gesture::Tap(stop.center()));
    assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Go));
    assert_eq!(a.sync_local(), LocalSync::Idle);

    a.gesture(&s, Gesture::Tap(deeper.button.center()));
    assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Stop));
    play(&mut a, s, E7, E5);
    assert_eq!(a.engine().deeper_action(), None);
    let next = a.sync_cloud().unwrap();
    assert!(a.apply_cloud(next, 1, CloudResult::NotFound));
    assert!(matches!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            infinite: false,
            ..
        })
    ));
}

#[test]
fn stored_local_analysis_survives_toggle_and_local_engine_switches() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    assert!(a.engine_enabled());
    assert_eq!(a.settings().local_engine, EngineSource::Stockfish19Small);
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    assert!(a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
    assert_eq!(a.source(), EngineSource::Stockfish19Small);
    let config = a.settings().local_config();
    assert_eq!(
        a.sync_local(),
        LocalSync::Analyze(LocalRequest {
            source: EngineSource::Stockfish19Small,
            fen: fen.clone(),
            config,
            infinite: false,
        })
    );
    let eval = Arc::new(CloudEval::from_parts(&fen, 18, 100, Some(35), None, "e7e5 g1f3").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
        eval: eval.clone(),
    }));
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(35))]);
    a.apply_local(LocalUpdate::Finished {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
    });
    assert_eq!(a.sync_local(), LocalSync::Idle);

    a.toggle_engine();
    assert!(!a.engine_enabled());
    assert_eq!(a.source(), EngineSource::Stockfish19Small);
    assert_eq!(a.engine().state, EngineState::Ready(eval.clone()));
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(35))]);
    assert_eq!(a.sync_local(), LocalSync::Inactive);

    play(&mut a, s, E7, E5);
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(35)), None]);
    assert_eq!(a.engine().state, EngineState::Off);
    a.gesture(&s, Gesture::Tap(chip(&a, s, 0).center()));
    assert_eq!(a.board().progress().0, 1);
    assert_eq!(a.engine().state, EngineState::Ready(eval.clone()));
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(35)), None]);

    let mut settings = a.settings();
    settings.local_engine = EngineSource::Clockwork;
    assert!(a.set_settings(settings));
    assert_eq!(a.engine().state, EngineState::Off);
    assert!(a.history.evals.is_empty());
    settings.local_engine = EngineSource::Stockfish19Small;
    assert!(a.set_settings(settings));
    assert_eq!(a.engine().state, EngineState::Ready(eval));
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(35)), None]);

    a.toggle_engine();
    assert_eq!(a.sync_local(), LocalSync::Idle);
}

#[test]
fn results_arriving_after_toggle_off_are_stored_and_visible() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert!(a.sync_cloud().is_some());
    a.toggle_engine();
    let cloud_eval =
        Arc::new(CloudEval::from_parts(&fen, 28, 50, Some(-18), None, "c7c5 g1f3").unwrap());
    assert!(a.apply_cloud(fen.clone(), 1, CloudResult::Found(cloud_eval.clone())));
    assert_eq!(a.engine().state, EngineState::Ready(cloud_eval));
    assert_eq!(a.source(), EngineSource::Cloud);
    assert_eq!(a.history.evals.as_ref(), &[Some(Score::Cp(-18))]);

    let mut b = Analysis::default();
    play(&mut b, s, E2, E4);
    let fen = b.board().fen();
    assert!(b.sync_cloud().is_some());
    b.toggle_engine();
    let config = b.settings().local_config();
    let eval = Arc::new(CloudEval::from_parts(&fen, 16, 10, Some(22), None, "e7e5 g1f3").unwrap());
    assert!(b.apply_local(LocalUpdate::Info {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config,
        eval: eval.clone(),
    }));
    assert_eq!(b.source(), EngineSource::Stockfish19Small);
    assert_eq!(b.engine().state, EngineState::Ready(eval));
    assert_eq!(b.history.evals.as_ref(), &[Some(Score::Cp(22))]);
    b.apply_local(LocalUpdate::Finished {
        source: EngineSource::Stockfish19Small,
        fen,
        config,
    });
    assert_eq!(b.sync_local(), LocalSync::Inactive);
}

#[cfg(feature = "development")]
#[test]
fn standalone_menu_consumes_outside_taps_but_not_account_overlay_input() {
    use crate::{Navigation, Page, StatusLine};
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h).with_status(StatusLine {
            time: Some((12, 0)),
            ..Default::default()
        });
        let layout = Layout::new(s);
        let mut nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let menu = Gesture::Tap(layout.button(6).center());
        let board = s.for_analysis();
        a.gesture(&s, Gesture::Tap(board.square(E2).center()));
        for point in [
            (0, 0),
            (w - 1, s.content_bounds().y - 1),
            layout.eval_bar().center(),
            layout.board_bottom_rule().center(),
            board.square(E4).center(),
        ] {
            a.gesture(&s, menu);
            assert!(a.menu_open);
            assert!(nav.analysis_input(s, Gesture::Tap(point)));
            a.gesture(&s, Gesture::Tap(point));
            assert!(!a.menu_open);
            assert_eq!(a.board().progress(), (0, 0));
        }
        a.gesture(&s, Gesture::Tap(layout.eval_bar().center()));
        assert!(
            a.gesture(&s, Gesture::Tap(board.square(E4).center()))
                .is_some()
        );
        a.gesture(&s, menu);
        let exit = menu_layout(s).rows()[2].center();
        assert!(a.press(&s, exit));
        assert!(!a.step(1));
        assert!(a.menu_open && a.chrome().menu_pressed.is_some());
        assert!(a.step(-1));
        assert!(!a.menu_open && !a.release());
        nav.finishing();
        assert!(!nav.analysis_input(s, menu));
        assert!(!nav.analysis_input(s, Gesture::Cancel));
    }
}

#[test]
fn step_moves_forward_and_backward_through_visible_history() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    play(&mut a, s, E7, E5);
    assert_eq!(a.board().progress(), (2, 2));
    assert!(a.step(-1));
    assert_eq!(a.board().progress(), (1, 2));
    assert_eq!(a.board().fen(), a.board().fen_at(1).unwrap());
    assert!(a.step(1));
    assert_eq!(a.board().progress(), (2, 2));
    assert!(!a.step(1));
    assert!(a.step(-5));
    assert_eq!(a.board().progress(), (0, 2));
}

#[test]
fn engine_strip_controls_are_right_anchored_with_even_gaps() {
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h);
        let layout = Layout::new(s);
        let gap = unit(s, 8);
        let margin = s.status_margin();
        let icon_inset = layout.engine_icon_width(s) * 5 / 32;
        let cog = layout.settings_toggle(s);
        let toggle = layout.engine_toggle(s);
        let threat = layout.engine_threat(s, true).expect("threat toggle cell");
        let hidden = layout.engine_strip(s, &EngineView::default());
        let shown = layout.engine_strip(
            s,
            &EngineView {
                threat_available: true,
                ..Default::default()
            },
        );
        assert_eq!(
            toggle.x,
            layout.engine.x + margin.saturating_sub(layout.engine_icon_width(s) * 3 / 8)
        );
        assert_eq!(
            hidden.score.x,
            toggle.right - layout.engine_icon_width(s) * 3 / 8 + gap
        );
        assert_eq!(
            hidden.score.width(),
            crate::ui::measure_numeric_bold(s, "+9.9", 44, layout.engine_info(s, false).width())
        );
        assert_eq!(hidden.name.x, hidden.score.right + gap);
        assert_eq!(hidden.pv.x, hidden.name.right + unit(s, 12));
        assert_eq!(hidden.pv.right, layout.engine_info(s, false).right);
        assert_eq!(layout.engine_info(s, false).right + gap, cog.x);
        assert_eq!(shown.name, hidden.name);
        assert_eq!(shown.score, hidden.score);
        assert_eq!(shown.pv.x, hidden.pv.x);
        assert_eq!(shown.pv.right, layout.engine_info(s, true).right);
        assert_eq!(layout.engine_info(s, true).right + gap, threat.x);
        assert!(hidden.pv.right > shown.pv.right);
        let cloud = EngineView {
            source: EngineSource::Cloud,
            state: EngineState::Loading,
            ..Default::default()
        };
        let stockfish = EngineView {
            source: EngineSource::Stockfish19Small,
            state: EngineState::Loading,
            ..Default::default()
        };
        let cloud_strip = layout.engine_strip(s, &cloud);
        let stockfish_strip = layout.engine_strip(s, &stockfish);
        assert_eq!(engine_name_label(&cloud), "Cloud / Depth …");
        assert_eq!(engine_name_label(&stockfish), "SF 19 SmallNet / Depth …");
        let off = EngineView {
            source: EngineSource::Cloud,
            state: EngineState::Off,
            ..Default::default()
        };
        assert_eq!(engine_name_label(&off), "Engine off");
        assert!(stockfish_strip.name.width() > cloud_strip.name.width());
        assert!(stockfish_strip.pv.x > cloud_strip.pv.x);
        assert_eq!(stockfish_strip.pv.right, cloud_strip.pv.right);
        assert_eq!(cog.right, s.width - margin.saturating_sub(icon_inset));
        assert_eq!(threat.right + gap, cog.x);
        assert_eq!(toggle.y, layout.engine.y);
        assert_eq!(layout.board.y, layout.engine.bottom);
        assert_eq!(layout.board.y, toggle.y + unit(s, 58));
        let separator = unit(s, 2).max(1);
        assert_eq!(layout.engine_bottom_rule(s).bottom, layout.board.y);
        assert_eq!(layout.board_bottom_rule().y, layout.board.bottom);
        assert_eq!(layout.board_bottom_rule().height(), separator);
        assert_eq!(layout.list.y, layout.board_bottom_rule().bottom);
    }
}

#[test]
fn engine_off_strip_does_not_show_last_source_name() {
    let s = Screen::new(1264, 1680);
    let render = |source| {
        let view = EngineView {
            source,
            state: EngineState::Off,
            ..Default::default()
        };
        let mut pixels = vec![255u8; s.width * s.height];
        view.update(None, s, Some(&mut pixels), |_| {});
        pixels
    };
    assert_eq!(
        render(EngineSource::Cloud),
        render(EngineSource::Stockfish19Small)
    );
}

#[test]
fn eval_bar_sits_right_of_board_and_aligns_to_bottom() {
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        for _rows in 1..=5 {
            let s = Screen::new(w, h);
            let layout = Layout::new(s);
            let bar = layout.eval_bar();
            assert_eq!(bar.x, layout.board.right);
            assert_eq!(bar.y, layout.board.y);
            assert_eq!(bar.bottom, layout.board.bottom);
            assert!(bar.right <= s.width);
        }
    }
}

#[test]
fn eval_bar_moves_smoothly_and_fades_quickly_to_gray() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    settle(&mut a);
    assert_eq!(
        a.engine().bar,
        BarView {
            share: 0.5,
            gray: 0.0
        }
    );
    let fen = a.sync_cloud().unwrap();
    let eval = CloudEval::from_parts(&fen, 20, 1, Some(100), None, "e7e5 g1f3").unwrap();
    let target = Score::Cp(100).white_share();
    assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
    let start = a.engine().bar;
    a.advance_bar(Instant::now() + Duration::from_millis(90));
    let mid = a.engine().bar;
    assert!(mid.share > start.share && mid.share < target);
    settle(&mut a);
    assert_eq!(
        a.engine().bar,
        BarView {
            share: target,
            gray: 0.0
        }
    );
    play(&mut a, s, E7, E5);
    assert_eq!(a.engine().state, EngineState::Loading);
    settle(&mut a);
    assert_eq!(
        a.engine().bar,
        BarView {
            share: target,
            gray: 0.0
        },
        "loading the next position keeps the previous evaluation"
    );
    a.toggle_engine();
    let share = a.engine().bar.share;
    a.advance_bar(Instant::now() + Duration::from_millis(70));
    let mid = a.engine().bar;
    assert!(mid.gray > 0.0 && mid.gray < 1.0);
    assert_eq!(mid.share, share);
    settle(&mut a);
    assert_eq!(a.engine().bar, BarView { share, gray: 1.0 });
}

#[cfg(feature = "development")]
#[test]
fn settings_dialog_configures_all_engine_options_and_restores_page() {
    use crate::{Navigation, Page, Surface};
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h);
        let layout = Layout::new(s);
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        play(&mut a, s, E2, E4);
        let base = a.view();
        let mut base_surface = Surface::default();
        base_surface.analysis(nav.clone(), &base, s, true, |_| {});
        let cog = layout.settings_toggle(s).center();
        a.gesture(&s, Gesture::Tap(cog));
        assert!(a.engine().settings_open);
        let open = a.view();
        let mut retained = Surface::default();
        let mut fresh = Surface::default();
        retained.analysis(nav.clone(), &open, s, true, |_| {});
        fresh.analysis(nav.clone(), &open, s, true, |_| {});
        assert_eq!(retained.pixels(), fresh.pixels());
        let dialog = SettingsLayout::new(s);
        let bounds = dialog.frame.bounds;
        for y in layout.board.y..layout.board.bottom {
            for x in layout.board.x..layout.board.right {
                if bounds.contains(x, y) {
                    continue;
                }
                assert_eq!(
                    retained.pixels()[y * w + x],
                    base_surface.pixels()[y * w + x],
                    "the page outside the dialog must remain visible at {w}x{h} ({x},{y})"
                );
            }
        }

        // Tapping outside the dialog dismisses it without touching the board.
        let before = a.board().progress();
        let outside = s.for_analysis().square(E7).center();
        a.gesture(&s, Gesture::Tap(outside));
        assert!(!a.engine().settings_open);
        assert_eq!(a.board().progress(), before);

        a.gesture(&s, Gesture::Tap(cog));
        let dialog = SettingsLayout::new(s);
        let field = dialog.engine_field();
        assert_eq!(a.settings().local_engine, EngineSource::Stockfish19Small);
        a.gesture(&s, Gesture::Tap(field.center()));
        assert!(a.engine().settings_dropdown_open);
        // Tapping another control while the dropdown is open only closes it.
        a.gesture(
            &s,
            Gesture::Tap(dialog.slider_track(SettingKind::SearchTime).center()),
        );
        assert!(!a.engine().settings_dropdown_open);
        assert_eq!(a.settings().search_secs, 1);
        assert!(a.engine().settings_open);
        a.gesture(&s, Gesture::Tap(field.center()));
        assert!(a.engine().settings_dropdown_open);
        let row = dialog.select().row(1);
        assert_eq!(EngineSource::LOCAL[1], EngineSource::Clockwork);
        assert!(a.press(&s, row.center()));
        assert_eq!(
            a.engine().settings_pressed,
            Some(SettingsHit::Engine(EngineSource::Clockwork))
        );
        let pressed_view = a.view();
        let mut pressed_surface = Surface::default();
        pressed_surface.analysis(nav.clone(), &pressed_view, s, true, |_| {});
        assert_eq!(
            pressed_surface.pixels()[row.y * w + row.x],
            0,
            "square selection rows invert their full rectangular press target"
        );
        assert!(a.release());
        a.gesture(&s, Gesture::Tap(row.center()));
        assert_eq!(a.settings().local_engine, EngineSource::Clockwork);
        assert!(!a.engine().settings_dropdown_open);
        assert!(a.engine().settings_open);

        for (kind, index) in [
            (SettingKind::SearchTime, 4),
            (SettingKind::MultiPv, 2),
            (SettingKind::Threads, 1),
            (SettingKind::Memory, 2),
        ] {
            let track = dialog.slider_track(kind);
            let thumb = dialog.slider(kind).thumb(index);
            a.gesture(
                &s,
                Gesture::Tap(((thumb.x + thumb.right) / 2, track.center().1)),
            );
            assert_eq!(a.settings().slider_index(kind), index);
        }
        assert_eq!(a.settings().search_secs, 8);
        assert_eq!(a.settings().multipv, 3);
        assert_eq!(a.settings().threads, 2);
        assert_eq!(a.settings().hash_mb, 16);

        let updated = a.view();
        retained.analysis(nav.clone(), &updated, s, true, |_| {});
        let mut fresh_updated = Surface::default();
        fresh_updated.analysis(nav.clone(), &updated, s, true, |_| {});
        assert_eq!(retained.pixels(), fresh_updated.pixels());

        let close = dialog.frame.close.target;
        a.gesture(&s, Gesture::Tap(close.center()));
        assert!(!a.engine().settings_open);
        let closed = a.view();
        retained.analysis(nav.clone(), &closed, s, true, |_| {});
        fresh.analysis(nav, &closed, s, true, |_| {});
        assert_eq!(retained.pixels(), fresh.pixels());
    }
}

#[test]
#[cfg(feature = "development")]
fn split_footer_flips_board_and_gauge_without_changing_history() {
    use crate::{Navigation, Page, StatusLine, Surface};
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let mut s = Screen::new(w, h);
        if w == 1264 {
            s = s.with_status(StatusLine {
                time: Some((12, 0)),
                ..Default::default()
            });
        }
        let layout = Layout::new(s);
        let flip = layout.button(0);
        let annotation = layout.button(1);
        assert_eq!(flip.right, annotation.x);
        assert_eq!(annotation.right, w / 6);
        assert!(flip.width().abs_diff(annotation.width()) <= 1);
        let mut a = Analysis::default();
        play(&mut a, s, E2, E4);
        assert!(!a.press(&s, layout.button(4).center()));
        play(&mut a, s, E7, E5);
        a.gesture(&s, Gesture::Tap(layout.button(3).center()));
        let fen = a.board.fen();
        let nav = Navigation::from(Page::Analysis);
        let mut retained = Surface::default();
        a.bar = BarView {
            share: 0.75,
            gray: 0.0,
        };
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        for i in 0..=6 {
            let cell = layout.button(i);
            let (x, y) = cell.center();
            assert!(
                (y - 10..y + 10)
                    .any(|row| retained.pixels()[row * w + x - 20..row * w + x + 20].contains(&0))
            );
            let corner = (cell.bottom - 1) * w + cell.right - 1;
            assert_eq!(retained.pixels()[corner], 255);
            assert!(a.press(&s, cell.center()));
            let mut damage = Vec::new();
            retained.analysis(nav.clone(), &a.view(), s, true, |r| damage.push(r));
            assert_eq!(damage, [cell]);
            assert_eq!(retained.pixels()[corner], 0);
            a.gesture(&s, Gesture::Cancel);
            retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
            assert_eq!(retained.pixels()[corner], 255);
            assert!(!a.board.flipped);
        }
        a.gesture(&s, Gesture::Tap(s.for_analysis().square(E7).center()));
        assert_eq!(a.board.view().selected(), Some(E7));
        a.gesture(&s, Gesture::Tap((annotation.x, annotation.y)));
        assert!(!a.board.flipped);
        assert_eq!(a.board.view().selected(), None);
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        assert_eq!(
            retained.pixels()[(annotation.bottom - 1) * w + annotation.right - 1],
            0
        );
        a.gesture(&s, Gesture::Tap(annotation.center()));
        a.gesture(&s, Gesture::Tap((flip.right - 1, flip.bottom - 1)));
        assert!(a.board.flipped);
        assert_eq!(a.board.view().selected(), None);
        assert_eq!(a.board.fen(), fen);
        assert_eq!(a.board.progress(), (1, 2));
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut fresh = Surface::default();
        fresh.analysis(nav, &a.view(), s, true, |_| {});
        assert!(retained.pixels() == fresh.pixels());
        let bar = layout.eval_bar();
        assert_eq!(retained.pixels()[(bar.y + 1) * w + bar.center().0], 255);
        play(&mut a, s, E7.rotate_180(), E5.rotate_180());
        assert_eq!(a.history.moves[1].to_string(), "e5");
        a.gesture(&s, Gesture::Tap((flip.x, flip.y)));
        assert!(!a.board.flipped);
    }
}

#[test]
fn paging_and_branching_keep_notation_in_sync_with_the_position() {
    let mut a = Analysis::default();
    let s = Screen::new(1264, 1680);
    let layout = Layout::new(s);
    for _ in 0..10 {
        for (from, to) in [(G1, F3), (G8, F6), (F3, G1), (F6, G8)] {
            play(&mut a, s, from, to);
        }
    }
    let old = a.view();
    assert_eq!(old.history.start, 30);
    assert_eq!(old.history.moves[1].to_string(), "Ng8");
    a.gesture(&s, Gesture::Tap(chip(&a, s, 0).center()));
    assert_eq!(a.board.progress(), (31, 40));
    let previous = layout.button(3);
    a.gesture(&s, Gesture::Tap((previous.x, previous.y)));
    assert_eq!(a.board.progress(), (30, 40));
    assert_eq!(a.history.start, 0);
    assert_eq!(a.history.moves[29].to_string(), "Nf6");
    a.gesture(&s, Gesture::Tap(layout.button(2).center()));
    play(&mut a, s, E2, E4);
    assert_eq!(a.board.progress(), (1, 1));
    assert_eq!(a.history.moves.len(), 1);
    assert_eq!(a.history.moves[0].to_string(), "e4");
    assert_eq!(old.history.moves[0].to_string(), "Ng1");
    a.gesture(&s, Gesture::Tap(layout.button(5).center()));
    assert_eq!(a.board.progress(), (1, 1));
}

#[test]
fn notation_reports_checkmate_and_changes_after_equal_length_branch() {
    let mut a = Analysis::default();
    let s = Screen::new(1072, 1448);
    for (from, to) in [(F2, F3), (E7, E5), (G2, G4), (D8, H4)] {
        play(&mut a, s, from, to);
    }
    let old = a.view();
    assert_eq!(old.history.moves[3].to_string(), "Qh4#");
    let layout = Layout::new(s);
    a.gesture(&s, Gesture::Tap(chip(&a, s, 2).center()));
    play(&mut a, s, B8, C6);
    assert_eq!(a.history.moves[3].to_string(), "Nc6");
    let mut damage = vec![];
    a.history
        .update(Some(&old.history), s, None, |r| damage.push(r));
    let old_chip = render::notation(s, &layout, &old.history).chips[3].region;
    let new_chip = render::notation(s, &layout, &a.history).chips[3].region;
    assert_eq!(damage, [old_chip, new_chip]);
}

fn pv_click(a: &Analysis, s: Screen, row: usize, index: usize) -> (usize, usize) {
    let prepared = s;
    let layout = Layout::new(prepared);
    let view = a.engine();
    let (area, size) = layout.engine_pv_line(prepared, &view, row);
    let moves: &[String] = if row == 0 {
        view.pv()
    } else {
        view.lines().get(row).map_or(&[], |line| line.pv.as_slice())
    };
    let placements = render::pv_layout(prepared, area, moves, view.move_number, size);
    render::pv_token_region(prepared, area, &placements[index]).center()
}

#[test]
fn continuation_moves_are_numbered_and_clickable_like_lichess() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_parts(&fen, 20, 1, Some(35), None, "e2e4 e7e5 g1f3 b8c6").unwrap();
    assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
    let view = a.engine();
    assert_eq!(
        view.move_number,
        MoveNumber {
            fullmove: 1,
            black_to_move: false
        }
    );
    let prepared = s;
    let layout = Layout::new(prepared);
    let (area, size) = layout.engine_pv_line(prepared, &view, 0);
    let placements = render::pv_layout(prepared, area, view.pv(), view.move_number, size);
    assert_eq!(
        placements
            .iter()
            .map(|p| p.number.as_deref())
            .collect::<Vec<_>>(),
        [Some("1."), None, Some("2."), None]
    );
    let point = render::pv_token_region(prepared, area, &placements[3]).center();
    assert!(a.press(&s, point));
    assert_eq!(a.engine().pv_pressed, Some((0, 3)));
    assert!(a.release());
    assert_eq!(a.engine().pv_pressed, None);
    a.gesture(&s, Gesture::Tap(point));
    assert_eq!(a.board().progress(), (4, 4));
    assert_eq!(
        a.history
            .moves
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["e4", "e5", "Nf3", "Nc6"]
    );
    assert_eq!(
        a.engine().move_number,
        MoveNumber {
            fullmove: 3,
            black_to_move: false
        }
    );
}

#[test]
fn continuation_numbering_follows_black_to_move_on_the_primary_line() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    let mut settings = a.settings();
    settings.multipv = 2;
    assert!(a.set_settings(settings));
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_lines(
        &fen,
        18,
        100,
        &[
            (Some(20), None, "e7e5 g1f3".to_owned()),
            (Some(-10), None, "c7c5 d2d4".to_owned()),
        ],
    )
    .unwrap();
    assert!(a.apply_cloud(fen, 2, CloudResult::Found(Arc::new(eval))));
    let view = a.engine();
    assert_eq!(view.lines().len(), 2);
    assert_eq!(
        view.move_number,
        MoveNumber {
            fullmove: 1,
            black_to_move: true
        }
    );
    let (area, size) = Layout::new(s).engine_pv_line(s, &view, 0);
    let first = render::pv_layout(s, area, view.pv(), view.move_number, size);
    assert_eq!(
        first
            .iter()
            .map(|p| p.number.as_deref())
            .collect::<Vec<_>>(),
        [Some("1..."), Some("2.")]
    );
    let point = render::pv_token_region(s, area, &first[1]).center();
    assert!(a.press(&s, point));
    assert_eq!(a.engine().pv_pressed, Some((0, 1)));
    assert!(a.release());
    a.gesture(&s, Gesture::Tap(point));
    assert_eq!(
        a.history
            .moves
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["e4", "e5", "Nf3"]
    );
}

#[cfg(feature = "development")]
#[test]
fn pressing_a_continuation_move_repaints_only_its_pv_region() {
    use crate::{Navigation, Page, Surface};
    let s = Screen::new(1264, 1680);
    let nav = Navigation::from(Page::Analysis);
    let mut a = Analysis::default();
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_parts(&fen, 20, 1, Some(30), None, "e2e4 e7e5 g1f3").unwrap();
    assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
    let mut shown = Surface::default();
    shown.analysis(nav.clone(), &a.view(), s, true, |_| {});
    let layout = Layout::new(s);
    let view = a.engine();
    let pv = layout.engine_strip(s, &view).pv;
    let point = pv_click(&a, s, 0, 1);
    assert!(a.press(&s, point));
    let mut damage = Vec::new();
    shown.analysis(nav.clone(), &a.view(), s, true, |r| damage.push(r));
    assert!(!damage.is_empty());
    assert!(
        damage
            .iter()
            .all(|r| r.x >= pv.x && r.right <= pv.right && r.y >= pv.y && r.bottom <= pv.bottom),
        "unexpected damage {damage:?} outside {pv:?}"
    );
    let mut fresh = Surface::default();
    fresh.analysis(nav, &a.view(), s, true, |_| {});
    assert_eq!(shown.pixels(), fresh.pixels());
    assert!(a.release());
}

#[test]
fn clicking_a_continuation_from_review_replaces_the_continuation() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    play(&mut a, s, E7, E5);
    play(&mut a, s, G1, F3);
    a.gesture(&s, Gesture::Tap(chip(&a, s, 0).center()));
    assert_eq!(a.board().progress(), (1, 3));
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_parts(&fen, 18, 100, Some(20), None, "c7c5 g1f3 d7d5").unwrap();
    assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
    let point = pv_click(&a, s, 0, 2);
    a.gesture(&s, Gesture::Tap(point));
    assert_eq!(a.board().progress(), (4, 4));
    assert_eq!(
        a.history
            .moves
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["e4", "c5", "Nf3", "d5"]
    );
}

#[cfg(feature = "development")]
#[test]
fn history_damage_covers_skipped_moves_without_redrawing_engine() {
    use crate::{Navigation, Page, StatusLine, Surface};
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        for time in [None, Some((10, 15))] {
            let s = Screen::new(w, h).with_status(StatusLine {
                time,
                ..Default::default()
            });
            let layout = Layout::new(s);
            let nav = Navigation::from(Page::Analysis);
            let mut a = Analysis::default();
            let mut shown = Surface::default();
            shown.analysis(nav.clone(), &a.view(), s, true, |_| {});
            play(&mut a, s, E2, E4);
            play(&mut a, s, E7, E5);
            let mut next = Surface::default();
            next.analysis(nav.clone(), &a.view(), s, true, |_| {});
            let mut damage = Vec::new();
            next.damage_since(&shown, &mut damage);
            assert!(damage.iter().all(|r| r.y >= layout.board.y
                && (r.bottom <= layout.board.bottom || r.y >= layout.list.y)));
            let mut patched = shown.pixels().to_vec();
            for r in damage {
                for row in r.rows(w) {
                    patched[row.clone()].copy_from_slice(&next.pixels()[row]);
                }
            }
            assert_eq!(patched, next.pixels());
            let p = layout.board;
            a.gesture(
                &s,
                Gesture::Drag {
                    from: s.for_analysis().square(A2).center(),
                    at: (p.right, p.bottom),
                },
            );
            next.analysis(nav, &a.view(), s, true, |r| {
                assert!(r.right <= p.right && r.bottom <= p.bottom && r.y >= p.y);
            });
        }
    }
}

#[test]
fn threat_mode_queries_the_opponent_position_and_draws_its_best_move() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    let board_fen = a.board().fen();
    let layout = Layout::new(s);
    let button = layout
        .engine_threat(s, true)
        .expect("threat toggle cell")
        .center();
    assert!(a.engine().threat_available);
    a.gesture(&s, Gesture::Tap(button));
    assert!(a.engine().threat_active);
    assert_eq!(a.board().fen(), board_fen);
    assert_eq!(a.source(), EngineSource::Cloud);

    let LocalSync::Analyze(request) = a.sync_local() else {
        panic!("threat mode must search with the local engine");
    };
    assert_eq!(request.source, EngineSource::Stockfish19Small);
    assert_eq!(
        request.fen,
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 1"
    );
    let config = a.settings().local_config();
    let eval =
        Arc::new(CloudEval::from_uci(&request.fen, 12, 100, Some(25), None, "d2d4 d7d5").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source: request.source,
        fen: request.fen,
        config,
        eval,
    }));
    let arrows = a.view().board.arrows;
    assert_eq!(arrows[0], Some(BoardArrow::new(D2, D4, ArrowBrush::Red)));
    assert!(arrows[1..].iter().all(Option::is_none));

    a.gesture(&s, Gesture::Tap(button));
    assert!(!a.engine().threat_active);
    assert!(a.view().board.arrows.iter().all(Option::is_none));
    assert_eq!(a.sync_local(), LocalSync::Inactive);
}

#[test]
fn threat_mode_clears_en_passant_and_rejects_check_or_engine_off() {
    let s = Screen::new(1264, 1680);
    let layout = Layout::new(s);
    let button = layout
        .engine_threat(s, true)
        .expect("threat toggle cell")
        .center();
    let mut a = Analysis::default();
    for (from, to) in [(E2, E4), (A7, A6), (E4, E5), (D7, D5)] {
        play(&mut a, s, from, to);
    }
    assert!(a.board().fen().contains(" d6 "));
    a.gesture(&s, Gesture::Tap(button));
    let LocalSync::Analyze(request) = a.sync_local() else {
        panic!("expected a threat search");
    };
    let fields = request.fen.split(' ').collect::<Vec<_>>();
    let current = a.board().fen();
    let current = current.split(' ').collect::<Vec<_>>();
    assert_eq!(fields[0], current[0]);
    assert_eq!(fields[1], "b");
    assert_eq!(fields[3], "-");

    // A played move ends threat mode instead of showing an old arrow.
    play(&mut a, s, A2, A3);
    assert!(!a.engine().threat_active);
    assert!(a.view().board.arrows.iter().all(Option::is_none));

    // Checks and a disabled engine hide the threat control.
    let mut checked = Analysis::default();
    for (from, to) in [(E2, E4), (D7, D5), (F1, B5)] {
        play(&mut checked, s, from, to);
    }
    assert!(checked.board().position().is_check());
    assert!(!checked.engine().threat_available);
    checked.gesture(&s, Gesture::Tap(button));
    assert!(!checked.engine().threat_active);

    let mut off = Analysis::default();
    play(&mut off, s, E2, E4);
    off.gesture(&s, Gesture::Tap(button));
    assert!(off.engine().threat_active);
    off.toggle_engine();
    assert!(!off.engine().threat_available);
    assert!(!off.engine().threat_active);
    assert!(off.view().board.arrows.iter().all(Option::is_none));
}

#[cfg(feature = "development")]
#[test]
fn threat_button_and_arrow_keep_retained_damage_consistent() {
    use crate::{Navigation, Page, Surface};
    let s = Screen::new(1264, 1680);
    let layout = Layout::new(s);
    let nav = Navigation::from(Page::Analysis);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    let mut before = Surface::default();
    before.analysis(nav.clone(), &a.view(), s, true, |_| {});

    let button = layout
        .engine_threat(s, true)
        .expect("threat toggle cell")
        .center();
    assert!(a.press(&s, button));
    assert!(a.engine().threat_button_pressed);
    let pressed = a.view();
    let mut pressed_surface = Surface::default();
    pressed_surface.analysis(nav.clone(), &pressed, s, true, |_| {});
    assert_ne!(pressed_surface.pixels(), before.pixels());
    assert!(a.release());

    a.gesture(&s, Gesture::Tap(button));
    assert!(a.engine().threat_active);
    let active = a.view();
    let mut retained = pressed_surface;
    retained.analysis(nav.clone(), &active, s, true, |_| {});
    let mut fresh = Surface::default();
    fresh.analysis(nav.clone(), &active, s, true, |_| {});
    assert_eq!(retained.pixels(), fresh.pixels());

    let LocalSync::Analyze(request) = a.sync_local() else {
        panic!("expected a threat search");
    };
    let config = a.settings().local_config();
    let eval =
        Arc::new(CloudEval::from_uci(&request.fen, 12, 100, Some(25), None, "d2d4 d7d5").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source: request.source,
        fen: request.fen,
        config,
        eval,
    }));
    let arrowed = a.view();
    assert_eq!(
        arrowed.board.arrows[0],
        Some(BoardArrow::new(D2, D4, ArrowBrush::Red))
    );
    assert!(arrowed.board.arrows[1..].iter().all(Option::is_none));
    let mut damage = Vec::new();
    retained.analysis(nav.clone(), &arrowed, s, true, |region| damage.push(region));
    assert!(damage.contains(&layout.engine_info(s, true)));
    assert!(damage.iter().any(|r| r.y >= layout.board.y));
    for region in damage {
        assert!(
            region == layout.engine_info(s, true)
                || (region.x >= layout.board.x
                    && region.right <= layout.board.right
                    && region.y >= layout.board.y
                    && region.bottom <= layout.board.bottom),
            "unexpected damage {region:?}"
        );
    }
    for area in [layout.eval_bar(), layout.list] {
        assert!(
            area.rows(s.width)
                .all(|row| retained.pixels()[row.clone()] == fresh.pixels()[row])
        );
    }
    let mut fresh = Surface::default();
    fresh.analysis(nav, &arrowed, s, true, |_| {});
    assert_eq!(retained.pixels(), fresh.pixels());
}
#[cfg(feature = "development")]
fn surface_matches_fresh(
    a: &Analysis,
    s: Screen,
    nav: &crate::Navigation,
    retained: &mut crate::Surface,
) {
    retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
    let mut fresh = crate::Surface::default();
    fresh.analysis(nav.clone(), &a.view(), s, true, |_| {});
    assert_eq!(retained.pixels(), fresh.pixels());
}

#[cfg(feature = "development")]
#[test]
fn analysis_menu_opens_the_settings_dialog_and_toggles_every_checkbox() {
    use crate::{Navigation, Page, Surface};
    use options::AnalysisOption;
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h);
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let mut retained = Surface::default();
        surface_matches_fresh(&a, s, &nav, &mut retained);
        let menu_cell = Layout::new(s).button(6);
        let probe = (
            menu_cell.x + menu_cell.width() / 4,
            menu_cell.y + menu_cell.height() / 4,
        );
        assert_eq!(retained.pixels()[probe.1 * w + probe.0], 255);
        assert!(a.press(&s, menu_cell.center()));
        assert!(a.view().history.pressed == Some(Control::Button(6)));
        surface_matches_fresh(&a, s, &nav, &mut retained);
        assert_eq!(retained.pixels()[probe.1 * w + probe.0], 0);
        assert!(a.release());
        surface_matches_fresh(&a, s, &nav, &mut retained);
        assert_eq!(retained.pixels()[probe.1 * w + probe.0], 255);
        a.gesture(&s, Gesture::Tap(menu_cell.center()));
        assert!(a.view().chrome.menu_open);
        assert_eq!(retained.pixels()[probe.1 * w + probe.0], 255);
        surface_matches_fresh(&a, s, &nav, &mut retained);
        assert_eq!(retained.pixels()[probe.1 * w + probe.0], 255);

        let menu = menu_layout(s);
        let row = menu.rows()[0].center();
        assert!(a.press(&s, row));
        assert_eq!(a.view().chrome.menu_pressed, Some(MenuHit::Settings));
        surface_matches_fresh(&a, s, &nav, &mut retained);
        assert!(a.release());
        a.gesture(&s, Gesture::Tap(row));
        assert!(a.view().chrome.options_open);
        assert!(!a.view().chrome.menu_open);
        surface_matches_fresh(&a, s, &nav, &mut retained);

        let dialog = OptionsLayout::new(s);
        assert_eq!(
            AnalysisOption::ALL
                .iter()
                .map(|option| option.label())
                .collect::<Vec<_>>(),
            [
                "Show best move arrows",
                "Show checkable king",
                "Show trapped pieces",
                "Show pinned pieces",
                "Show undefended pieces",
                "Show mainline analysis",
                "Show evaluation gauge",
            ]
        );
        for option in AnalysisOption::ALL {
            let before = option.get(&a.options());
            let row = dialog.row(option).center();
            assert!(a.press(&s, row));
            assert_eq!(
                a.view().chrome.options_pressed,
                Some(OptionsHit::Toggle(option))
            );
            surface_matches_fresh(&a, s, &nav, &mut retained);
            assert!(a.release());
            a.gesture(&s, Gesture::Tap(row));
            assert_eq!(option.get(&a.options()), !before);
            assert_eq!(a.view().chrome.options_pressed, None);
            assert!(a.view().chrome.options_open);
            surface_matches_fresh(&a, s, &nav, &mut retained);
        }
        let close = dialog.frame.close.target.center();
        a.gesture(&s, Gesture::Tap(close));
        assert!(!a.view().chrome.options_open);
        surface_matches_fresh(&a, s, &nav, &mut retained);

        a.gesture(&s, Gesture::Tap(menu_cell.center()));
        assert!(a.view().chrome.menu_open);
        let exit = menu_layout(s).rows()[2].center();
        assert!(a.press(&s, exit));
        assert_eq!(a.view().chrome.menu_pressed, Some(MenuHit::ExitAnalysis));
        surface_matches_fresh(&a, s, &nav, &mut retained);
        assert!(a.release());
        a.gesture(&s, Gesture::Tap(exit));
        assert!(!a.view().chrome.menu_open);
        assert_eq!(a.take_menu_request(), Some(BoardAction::Exit));
        assert_eq!(a.take_menu_request(), None);
        surface_matches_fresh(&a, s, &nav, &mut retained);

        // Tapping outside dismisses both the dropdown and the dialog.
        let menu_button = menu_cell.center();
        a.gesture(&s, Gesture::Tap(menu_button));
        assert!(a.view().chrome.menu_open);
        a.gesture(&s, Gesture::Tap((s.width - 2, 2)));
        assert!(!a.view().chrome.menu_open);
        surface_matches_fresh(&a, s, &nav, &mut retained);
        a.gesture(&s, Gesture::Tap(menu_button));
        a.gesture(&s, Gesture::Tap(menu_layout(s).rows()[0].center()));
        assert!(a.view().chrome.options_open);
        a.gesture(&s, Gesture::Tap((s.width - 2, 2)));
        assert!(!a.view().chrome.options_open);
        surface_matches_fresh(&a, s, &nav, &mut retained);
    }
}

#[test]
fn best_move_arrows_follow_lichess_multipv_brushes_and_widths() {
    let mut a = Analysis::default();
    let mut settings = a.settings();
    settings.multipv = 2;
    assert!(a.set_settings(settings));
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_lines(
        &fen,
        18,
        100,
        &[
            (Some(30), None, "e2e4 e7e5".to_owned()),
            (Some(20), None, "d2d4 d7d5".to_owned()),
            (Some(-800), None, "g1f3 g8f6".to_owned()),
        ],
    )
    .unwrap();
    assert!(a.apply_cloud(fen.clone(), 2, CloudResult::Found(Arc::new(eval))));
    let arrows = a.view().board.arrows;
    assert_eq!(
        arrows[0],
        Some(BoardArrow::new(E2, E4, ArrowBrush::PaleBlue))
    );
    let second = arrows[1].expect("second pv arrow");
    assert_eq!((second.from, second.to), (D2, D4));
    assert_eq!(second.brush, ArrowBrush::PaleGrey);
    assert!(second.line_width >= 2 && second.line_width <= 12);
    assert!(arrows[2..].iter().all(Option::is_none));

    let mut options = a.options();
    options.show_best_move_arrows = false;
    assert!(a.set_options(options));
    assert!(a.view().board.arrows.iter().all(Option::is_none));
}

#[test]
fn threat_arrows_use_lichess_red_styles_and_score_filtering() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    let mut settings = a.settings();
    settings.multipv = 2;
    assert!(a.set_settings(settings));
    play(&mut a, s, E2, E4);
    let layout = Layout::new(s);
    let button = layout
        .engine_threat(s, true)
        .expect("threat toggle cell")
        .center();
    a.gesture(&s, Gesture::Tap(button));
    assert!(a.engine().threat_active);
    let LocalSync::Analyze(request) = a.sync_local() else {
        panic!("expected a threat search");
    };
    let config = a.settings().local_config();
    let eval = Arc::new(
        CloudEval::from_uci_lines(
            &request.fen,
            12,
            100,
            &[
                (Some(25), None, "d2d4 d7d5".to_owned()),
                (Some(20), None, "g1f3 g8f6".to_owned()),
                (Some(-500), None, "c2c4 c7c5".to_owned()),
            ],
        )
        .unwrap(),
    );
    assert!(a.apply_local(LocalUpdate::Info {
        source: request.source,
        fen: request.fen,
        config,
        eval,
    }));
    let arrows = a.view().board.arrows;
    let first = arrows[0].expect("main threat arrow");
    assert_eq!((first.from, first.to), (D2, D4));
    assert_eq!(first.brush, ArrowBrush::PaleRed);
    assert_eq!(first.line_width, 15);
    let second = arrows[1].expect("secondary threat arrow");
    assert_eq!((second.from, second.to), (G1, F3));
    assert_eq!(second.brush, ArrowBrush::PaleRed);
    assert!(second.line_width >= 2 && second.line_width <= 11);
    assert!(arrows[2..].iter().all(Option::is_none));
}

#[test]
fn gauge_turns_gray_and_mainline_analysis_toggles_move_scores() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, s, E2, E4);
    let fen = a.board().fen();
    assert_eq!(a.sync_cloud().as_deref(), Some(fen.as_str()));
    let eval = CloudEval::from_parts(&fen, 20, 1, Some(100), None, "e7e5 g1f3").unwrap();
    assert!(a.apply_cloud(fen, 1, CloudResult::Found(Arc::new(eval))));
    settle(&mut a);
    let share = a.engine().bar.share;
    assert_eq!(a.engine().bar.gray, 0.0);
    assert_eq!(a.history.evals[0], Some(Score::Cp(100)));

    let mut options = a.options();
    options.show_gauge = false;
    assert!(a.set_options(options));
    settle(&mut a);
    assert_eq!(a.engine().bar.gray, 1.0);
    assert_eq!(a.engine().bar.share, share);
    options.show_gauge = true;
    assert!(a.set_options(options));
    settle(&mut a);
    assert_eq!(a.engine().bar.gray, 0.0);

    options.show_mainline_analysis = false;
    assert!(a.set_options(options));
    assert!(a.history.evals.is_empty());
    options.show_mainline_analysis = true;
    assert!(a.set_options(options));
    assert_eq!(a.history.evals[0], Some(Score::Cp(100)));
}

#[cfg(feature = "development")]
#[test]
fn motif_options_show_lichess_glyphs_and_redraw_the_board() {
    use crate::{Navigation, Page, Surface};
    let s = Screen::new(1264, 1680);
    let nav = Navigation::from(Page::Analysis);
    let mut a = Analysis {
        board: Board::from_fen("4k3/4n3/8/8/8/4R3/8/K7 w - - 0 1").unwrap(),
        ..Analysis::default()
    };
    a.sync_history(true);
    assert!(a.view().board.glyph_masks.iter().all(|&mask| mask == 0));
    let mut retained = Surface::default();
    surface_matches_fresh(&a, s, &nav, &mut retained);
    let base = retained.pixels().to_vec();

    let mut options = a.options();
    options.show_pinned_pieces = true;
    options.show_checkable_king = true;
    assert!(a.set_options(options));
    let masks = a.view().board.glyph_masks;
    assert!(masks[E7.to_usize()] & crate::session::Motif::Pin.bit() != 0);
    assert!(masks[E8.to_usize()] & crate::session::Motif::Checkable.bit() != 0);
    surface_matches_fresh(&a, s, &nav, &mut retained);
    assert_ne!(retained.pixels(), base);
    options.show_pinned_pieces = false;
    options.show_checkable_king = false;
    assert!(a.set_options(options));
    surface_matches_fresh(&a, s, &nav, &mut retained);
    assert_eq!(retained.pixels(), base);
}

#[cfg(feature = "development")]
#[test]
fn dismiss_engine_dropdown_before_its_dialog() {
    let s = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    a.gesture(&s, Gesture::Tap(Layout::new(s).settings_toggle(s).center()));
    a.gesture(
        &s,
        Gesture::Tap(SettingsLayout::new(s).engine_field().center()),
    );
    assert!(a.settings_dropdown_open);
    assert!(a.dismiss_overlay());
    assert!(!a.settings_dropdown_open);
    assert!(a.modal_open() && a.dialog_background.is_some());
    assert!(a.dismiss_overlay());
    assert!(!a.modal_open() && a.dialog_background.is_none());
    assert!(!a.dismiss_overlay());
}

#[cfg(feature = "development")]
#[test]
fn open_dialog_keeps_live_status_and_tracks_unpressed_dropdown_changes() {
    use crate::{Navigation, Page, StatusLine, Surface};
    let bare = Screen::new(1264, 1680);
    let status = |n| {
        bare.with_status(StatusLine {
            time: Some((11, n)),
            wifi: Some(n * 10),
            battery: Some(100 - n),
            ..Default::default()
        })
    };
    let s = status(1);
    let nav = Navigation::from(Page::Analysis);
    for engine in [true, false] {
        let mut a = Analysis::default();
        let layout = Layout::new(s);
        let dialog = SettingsLayout::new(s);
        let field = dialog.engine_field().center();
        let button = if engine {
            a.gesture(&s, Gesture::Tap(layout.settings_toggle(s).center()));
            field
        } else {
            a.gesture(&s, Gesture::Tap(layout.button(6).center()));
            a.gesture(&s, Gesture::Tap(menu_layout(s).rows()[0].center()));
            OptionsLayout::new(s).frame.close.target.center()
        };
        let mut shown = Surface::default();
        let mut retained = Surface::default();
        let mut verify = |a: &Analysis, screen: Screen| {
            let mut changed = Vec::new();
            let view = a.view();
            retained.analysis(nav.clone(), &view, screen, true, |r| changed.push(r));
            let mut fresh = Surface::default();
            fresh.analysis(nav.clone(), &view, screen, true, |_| {});
            assert!(retained.pixels() == fresh.pixels());
            let mut damage = Vec::new();
            retained.damage_since(&shown, &mut damage);
            if !shown.pixels().is_empty() {
                for regions in [&changed, &damage] {
                    let mut patched = shown.pixels().to_vec();
                    for region in regions {
                        for row in region.rows(screen.width) {
                            patched[row.clone()].copy_from_slice(&retained.pixels()[row]);
                        }
                    }
                    assert!(patched == fresh.pixels());
                }
            }
            shown = fresh;
            changed
        };
        verify(&a, s);
        if engine {
            for open in [true, false] {
                a.gesture(&s, Gesture::Tap(field));
                assert_eq!(a.engine().settings_dropdown_open, open);
                let list = dialog.select().list;
                let shadow = unit(s, crate::ui::SHADOW);
                assert_eq!(
                    verify(&a, s),
                    [
                        dialog.engine_field(),
                        Region {
                            right: list.right + shadow,
                            bottom: list.bottom + shadow,
                            ..list
                        },
                    ]
                );
            }
        }
        for n in [2, 3] {
            if n == 3 {
                assert!(a.press(&s, button));
                verify(&a, status(2));
            }
            let changed = verify(&a, status(n));
            assert_eq!(changed.len(), 2);
            assert!(changed.iter().all(|r| r.bottom <= s.status_height()));
            assert!(verify(&a, status(n)).is_empty());
        }
        a.release();
        verify(&a, bare);
        verify(&a, s);
        a.gesture(&s, Gesture::Tap((0, 0)));
        assert!(!a.modal_open());
        verify(&a, s);
    }
}

#[cfg(feature = "development")]
#[test]
fn menu_and_dialog_damage_since_patches_the_previous_surface() {
    use crate::{Navigation, Page, Surface};
    use options::AnalysisOption;
    for (w, h) in [(1072, 1448), (1264, 1680), (1440, 1920)] {
        let s = Screen::new(w, h);
        let nav = Navigation::from(Page::Analysis);
        let mut a = Analysis::default();
        let mut shown = Surface::default();
        shown.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut retained = Surface::default();
        retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
        let mut verify = |a: &Analysis, shown: &mut Surface| {
            let mut target = Surface::default();
            target.analysis(nav.clone(), &a.view(), s, true, |_| {});
            retained.analysis(nav.clone(), &a.view(), s, true, |_| {});
            assert!(retained.pixels() == target.pixels(), "{w}x{h}");
            let mut damage = Vec::new();
            target.damage_since(shown, &mut damage);
            let mut patched = shown.pixels().to_vec();
            for region in damage {
                for row in region.rows(w) {
                    patched[row.clone()].copy_from_slice(&target.pixels()[row]);
                }
            }
            assert_eq!(patched, target.pixels(), "{w}x{h}");
            *shown = target;
        };
        let menu_button = Layout::new(s).button(6).center();
        assert!(a.press(&s, menu_button));
        verify(&a, &mut shown);
        assert!(a.release());
        verify(&a, &mut shown);
        a.gesture(&s, Gesture::Tap(menu_button));
        verify(&a, &mut shown);
        let row = menu_layout(s).rows()[0].center();
        assert!(a.press(&s, row));
        verify(&a, &mut shown);
        assert!(a.release());
        a.gesture(&s, Gesture::Tap(row));
        verify(&a, &mut shown);
        let dialog = OptionsLayout::new(s);
        let option_row = dialog.row(AnalysisOption::Gauge).center();
        assert!(a.press(&s, option_row));
        verify(&a, &mut shown);
        assert!(a.release());
        a.gesture(&s, Gesture::Tap(option_row));
        verify(&a, &mut shown);
        a.gesture(&s, Gesture::Tap(dialog.frame.close.target.center()));
        verify(&a, &mut shown);
    }
}

#[test]
fn abandoned_cloud_lookup_falls_back_on_latest_position_and_rejects_late_replies() {
    let mut a = Analysis::default();
    let old = a.sync_cloud().unwrap();
    play(&mut a, Screen::new(1264, 1680), E2, E4);
    let current = a.board().fen();
    assert!(a.sync_cloud().is_none());
    a.cancel_cloud();
    a.cancel_cloud();
    assert!(matches!(a.sync_local(), LocalSync::Analyze(req) if req.fen == current));
    assert!(a.sync_cloud().is_none());
    assert!(!a.apply_cloud(old.clone(), 1, CloudResult::NotFound));
    a.retry_cloud();
    assert_eq!(a.sync_local(), LocalSync::Inactive);
    assert_eq!(a.sync_cloud().as_deref(), Some(current.as_str()));
    assert!(!a.apply_cloud(old, 1, CloudResult::NotFound));
    assert!(!a.apply_cloud(current.clone(), 2, CloudResult::NotFound));
    assert!(a.sync_cloud().is_none());
    assert!(a.apply_cloud(current, 1, CloudResult::NotFound));
    assert!(matches!(a.sync_local(), LocalSync::Analyze(_)));
}

#[test]
fn changing_multipv_back_before_reply_still_discards_the_old_result() {
    let mut a = Analysis::default();
    let original = a.settings();
    let fen = a.sync_cloud().unwrap();
    assert!(a.set_settings(EngineSettings {
        multipv: 2,
        ..original
    }));
    assert!(a.set_settings(original));
    assert!(a.sync_cloud().is_none(), "one request at a time");
    assert!(!a.apply_cloud(fen.clone(), 1, CloudResult::NotFound));
    assert_eq!(a.sync_cloud(), Some(fen));
}

fn analyzing_deeper() -> Analysis {
    let mut a = Analysis::default();
    let fen = a.sync_cloud().unwrap();
    a.apply_cloud(fen.clone(), 1, CloudResult::NotFound);
    let source = a.source();
    let config = a.settings().local_config();
    let eval = Arc::new(CloudEval::from_uci(&fen, 8, 100, Some(30), None, "e2e4").unwrap());
    assert!(a.apply_local(LocalUpdate::Info {
        source,
        fen: fen.clone(),
        config,
        eval
    }));
    assert!(a.apply_local(LocalUpdate::Finished {
        source,
        fen,
        config
    }));
    a.engine.start_deeper();
    assert!(matches!(a.sync_local(), LocalSync::Analyze(req) if req.infinite));
    a
}

#[cfg(all(unix, feature = "network"))]
#[test]
fn losing_a_restored_account_stops_go_deeper_even_on_a_cached_cloud_miss() {
    use crate::account_io::{Update, Worker};
    let path = std::env::temp_dir().join(format!("ink-expiry-{}", getrandom::u64().unwrap()));
    let mut worker = Worker::start(path, false, || {}).unwrap();
    let mut app = crate::Application {
        analysis: analyzing_deeper(),
        ..Default::default()
    };
    app.navigation.signed_in("Reader".into());
    app.analysis.dispatch_local(|_| true);
    worker.apply(&mut app, Update::Restored(None));
    assert_eq!(app.analysis.sync_local(), LocalSync::Idle);
    let mut stopped = false;
    app.analysis.dispatch_local(|target| {
        stopped = *target == LocalSync::Idle;
        true
    });
    assert!(stopped);
}

#[test]
fn switching_engine_settings_or_session_cannot_restart_go_deeper() {
    let original = EngineSettings::default();
    for changed in [
        EngineSettings {
            local_engine: EngineSource::Clockwork,
            ..original
        },
        EngineSettings {
            threads: 2,
            ..original
        },
        EngineSettings {
            search_secs: 4,
            ..original
        },
        EngineSettings {
            hash_mb: 16,
            ..original
        },
        EngineSettings {
            multipv: 2,
            ..original
        },
    ] {
        let mut a = analyzing_deeper();
        assert!(a.set_settings(changed));
        if let Some(fen) = a.sync_cloud() {
            assert!(a.apply_cloud(fen, changed.multipv, CloudResult::NotFound));
        }
        let LocalSync::Analyze(target) = a.sync_local() else {
            panic!()
        };
        assert!(!target.infinite);
        assert_eq!(target.source, changed.local_engine);
        assert_eq!(target.config, changed.local_config());
        assert!(!a.apply_local(LocalUpdate::Failed {
            source: original.local_engine,
            fen: target.fen,
            config: original.local_config()
        }));
        assert_eq!(a.engine().state, EngineState::Loading);
    }

    for cancel in [
        Analysis::reset_input,
        Analysis::release_local,
        Analysis::toggle_engine,
    ] {
        let mut a = analyzing_deeper();
        cancel(&mut a);
        if !a.engine_enabled() {
            a.toggle_engine();
        }
        assert_eq!(a.sync_local(), LocalSync::Idle);
        assert_eq!(a.engine().deeper_action(), Some(DeeperAction::Go));
    }
}

#[test]
fn only_changed_search_settings_redispatch_the_same_position() {
    let screen = Screen::new(1264, 1680);
    let mut a = Analysis::default();
    play(&mut a, screen, E2, E4);
    let position = a.board().fen();
    let mut cloud = 0;
    for _ in 0..4 {
        a.dispatch_cloud(true, |fen, _| {
            cloud += 1;
            assert_eq!(fen, position);
            true
        });
    }
    assert_eq!(cloud, 1);
    a.cancel_cloud();
    let mut searches = 0;
    let annotations = a.history.evals.clone();
    for seconds in [1, 1, 4, 4, 1] {
        a.set_settings(EngineSettings {
            search_secs: seconds,
            ..a.settings()
        });
        a.dispatch_cloud(true, |_, _| panic!("already using the local engine"));
        a.dispatch_local(|target| {
            let LocalSync::Analyze(request) = target else {
                panic!()
            };
            assert_eq!(request.fen, position);
            assert_eq!(request.config.movetime_ms, seconds * 1000);
            searches += 1;
            true
        });
        assert!(Arc::ptr_eq(&annotations, &a.history.evals));
    }
    assert_eq!(searches, 3);
}

#[test]
fn dispatch_retries_rejected_cancellation_and_skips_unchanged_targets() {
    let mut a = Analysis::default();
    a.dispatch_cloud(false, |_, _| unreachable!());
    let mut sent = 0;
    for _ in 0..120 {
        a.dispatch_cloud(false, |_, _| unreachable!());
        a.dispatch_local(|target| {
            sent += 1;
            assert!(matches!(target, LocalSync::Analyze(_)));
            true
        });
    }
    assert_eq!(sent, 1);
    a.release_local();
    a.release_local();
    a.dispatch_local(|_| {
        sent += 1;
        true
    });
    assert_eq!(sent, 2);
    a.toggle_engine();
    for accept in [false, true] {
        a.dispatch_local(|target| {
            sent += 1;
            assert_eq!(*target, LocalSync::Inactive);
            accept
        });
    }
    assert_eq!(sent, 4);
    a.dispatch_local(|_| panic!("release already accepted"));

    let mut a = analyzing_deeper();
    a.dispatch_local(|_| true);
    a.engine.stop_deeper();
    for accept in [false, true] {
        a.dispatch_local(|target| {
            sent += 1;
            assert_eq!(*target, LocalSync::Idle);
            accept
        });
    }
    assert_eq!(sent, 6);
    a.dispatch_local(|_| panic!("stop already accepted"));
}

#[test]
fn local_cache_keeps_newest_evaluations_and_invalidates_changed_search_settings() {
    let mut a = Analysis::default();
    let fen = a.board().fen();
    let source = a.settings().local_engine;
    let eval = Arc::new(CloudEval::from_uci(&fen, 8, 100, Some(30), None, "e2e4").unwrap());
    for i in 0..=engine::LOCAL_CACHE_CAPACITY {
        a.engine
            .store_local(source, format!("position-{i}"), eval.clone(), true);
    }
    assert!(a.engine.local_cached(source, "position-0").is_none());
    assert_eq!(a.engine.local_cached(source, "position-1"), Some(eval));
    a.set_settings(EngineSettings {
        hash_mb: 16,
        ..a.settings()
    });
    assert!(a.engine.local_cached(source, "position-1").is_none());
}

#[cfg(feature = "development")]
#[test]
fn queued_variation_follows_the_original_moves_but_not_the_score_or_depth() {
    use crate::{Application, Interaction, Page};
    let screen = Screen::new(1264, 1680);
    for (replacement, valid) in [
        ("e2e4 e7e5 f1c4", true),
        ("d2d4 e7e5 g1f3", false),
        ("e2e4 c7c5 g1f3", false),
    ] {
        let mut app = Application {
            navigation: Page::Analysis.into(),
            ..Default::default()
        };
        let fen = app.analysis.sync_cloud().unwrap();
        app.analysis
            .apply_cloud(fen.clone(), 1, CloudResult::NotFound);
        let info = |depth, score, line: &str| LocalUpdate::Info {
            source: EngineSettings::default().local_engine,
            fen: fen.clone(),
            config: EngineSettings::default().local_config(),
            eval: Arc::new(CloudEval::from_uci(&fen, depth, 100, Some(score), None, line).unwrap()),
        };
        assert!(app.analysis.apply_local(info(9, 35, "e2e4 e7e5 g1f3")));
        let point = pv_click(&app.analysis, screen, 0, 1);
        let press = app.begin_press(screen, point);
        assert!(press.button.is_some());
        assert!(app.release_pressed());
        assert!(app.analysis.apply_local(info(23, -50, replacement)));
        assert_eq!(app.press_valid(screen, &press.token), valid);
        let outcome = app.deliver(&screen, press.token, Gesture::Tap(point));
        assert_eq!(outcome.position_changed, valid);
        assert_eq!(outcome.interaction == Interaction::Ignored, !valid);
        assert_eq!(
            app.analysis.board().progress(),
            if valid { (2, 2) } else { (0, 0) }
        );
    }
}

#[cfg(feature = "development")]
#[test]
fn captured_board_history_and_menus_share_routing_and_cancellation() {
    use crate::{Application, Interaction, Page, account::AccountNotice};
    let mut app = Application {
        navigation: Page::Analysis.into(),
        ..Default::default()
    };
    let screen = Screen::new(1264, 1680);
    let layout = Layout::new(screen);
    let from = screen.for_analysis().square(E2).center();
    let at = screen.for_analysis().square(E4).center();
    let press = app.begin_press(screen, from);
    assert!(press.token.is_board());
    assert!(!app.step_history(-1));
    assert!(app.press_valid(screen, &press.token));
    let event = app.deliver(&screen, press.token, Gesture::Drop { from, at });
    assert!(matches!(
        event.interaction,
        Interaction::Analysis(Some(MoveEvent::Played(..)))
    ));
    assert!(event.position_changed);
    let menu = layout.button(6).center();
    let press = app.begin_press(screen, menu);
    assert!(!app.step_history(1));
    assert!(app.press_valid(screen, &press.token));
    assert!(app.step_history(-1));
    assert!(!app.press_valid(screen, &press.token));
    assert!(app.step_history(1));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(menu))
            .interaction,
        Interaction::Ignored
    );
    assert!(!app.analysis.chrome().menu_open);
    app.gesture(&screen, Gesture::Tap(menu));
    let exit = menu_layout(screen).rows()[2].center();
    let press = app.begin_press(screen, exit);
    app.release_pressed();
    app.gesture(&screen, Gesture::Tap((0, 0)));
    app.gesture(&screen, Gesture::Tap(menu));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(exit))
            .interaction,
        Interaction::Ignored
    );
    assert_eq!(app.navigation.page(), Page::Analysis);
    app.gesture(&screen, Gesture::Tap((0, 0)));
    let flip = layout.button(0).center();
    let press = app.begin_press(screen, flip);
    assert!(
        app.deliver(&screen, press.token, Gesture::Tap(flip))
            .mapping_changed
    );

    let settings = layout.settings_toggle(screen).center();
    app.gesture(&screen, Gesture::Tap(settings));
    assert!(!app.history_enabled());
    let close = SettingsLayout::new(screen).frame.close.target.center();
    let press = app.begin_press(screen, close);
    app.navigation.notice(AccountNotice::Unavailable);
    assert!(!app.step_history(-1));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(close))
            .interaction,
        Interaction::Ignored
    );
    assert!(app.analysis.modal_open());
    assert_eq!(app.analysis.board().progress(), (1, 1));
}

#[cfg(feature = "development")]
#[test]
fn a_queued_go_deeper_cannot_stop_a_new_unlimited_search() {
    use crate::{Application, Interaction, Page};
    let screen = Screen::new(1264, 1680);
    let mut app = Application {
        navigation: Page::Analysis.into(),
        analysis: analyzing_deeper(),
        ..Default::default()
    };
    app.analysis.engine.stop_deeper();
    let point = Layout::new(screen)
        .engine_deeper(screen, &app.analysis.engine())
        .unwrap()
        .center();
    let press = app.begin_press(screen, point);
    app.release_pressed();
    app.analysis.engine.start_deeper();
    assert!(!app.press_valid(screen, &press.token));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(point))
            .interaction,
        Interaction::Ignored
    );
    assert!(app.analysis.engine.deeper);
}

#[cfg(feature = "development")]
#[test]
fn queued_board_taps_preserve_the_order_of_an_intentional_chess_sequence() {
    use crate::{Application, Page};
    let screen = Screen::new(1264, 1680);
    let mut app = Application {
        navigation: Page::Analysis.into(),
        ..Default::default()
    };
    let queued = [E2, E4, E7, E5].map(|square| {
        let point = screen.for_analysis().square(square).center();
        let press = app.begin_press(screen, point);
        app.release_pressed();
        (press.token, point)
    });
    for ((token, point), changed) in queued.into_iter().zip([false, true, false, true]) {
        let outcome = app.deliver(&screen, token, Gesture::Tap(point));
        assert_eq!(outcome.position_changed, changed);
        assert!(!outcome.session_changed);
    }
    assert_eq!(app.analysis.board().progress(), (2, 2));
}

#[cfg(feature = "development")]
#[test]
fn a_changed_suggestion_cancels_a_held_press_even_if_the_line_returns() {
    use crate::{Application, Interaction, Page};
    let screen = Screen::new(1264, 1680);
    let mut app = Application {
        navigation: Page::Analysis.into(),
        ..Default::default()
    };
    let fen = app.analysis.sync_cloud().unwrap();
    app.analysis
        .apply_cloud(fen.clone(), 1, CloudResult::NotFound);
    let info = |line: &str| LocalUpdate::Info {
        source: EngineSettings::default().local_engine,
        fen: fen.clone(),
        config: EngineSettings::default().local_config(),
        eval: Arc::new(CloudEval::from_uci(&fen, 15, 100, Some(35), None, line).unwrap()),
    };
    let original = info("e2e4 e7e5");
    app.analysis.apply_local(original.clone());
    let point = pv_click(&app.analysis, screen, 0, 0);
    let mut press = app.begin_press(screen, point);
    assert!(app.analysis.engine().pv_pressed.is_some());
    app.analysis.apply_local(info("d2d4 d7d5"));
    assert!(!app.update_press(screen, &mut press, Some(point)));
    assert!(app.analysis.engine().pv_pressed.is_none());
    app.analysis.apply_local(original);
    assert!(!app.update_press(screen, &mut press, Some(point)));
    assert_eq!(
        app.deliver(&screen, press.token, Gesture::Tap(point))
            .interaction,
        Interaction::Ignored
    );
    assert_eq!(app.analysis.board().progress(), (0, 0));
}

#[cfg(feature = "development")]
#[derive(Default)]
struct DialogFrames {
    retained: crate::Surface,
    presented: crate::Surface,
}

#[cfg(feature = "development")]
impl DialogFrames {
    // The retained renderer and the presentation queue can skip different
    // frames. Patch both baselines and compare with a worker seeing its first job.
    fn draw(&mut self, a: &Analysis, screen: Screen, present: bool) -> Vec<Region> {
        use crate::{Navigation, Page, Surface};
        let nav = Navigation::from(Page::Analysis);
        let view = a.view();
        let before = self.retained.pixels().to_vec();
        let mut changed = Vec::new();
        self.retained
            .analysis(nav.clone(), &view, screen, true, |r| changed.push(r));
        let mut fresh = Surface::default();
        fresh.analysis(nav, &view, screen, true, |_| {});
        let compare = |pixels: &[u8], source: &str| {
            if let Some(i) = pixels.iter().zip(fresh.pixels()).position(|(a, b)| a != b) {
                panic!(
                    "{source} mismatch at ({}, {}) on {screen:?}",
                    i % screen.width,
                    i / screen.width
                );
            }
        };
        compare(self.retained.pixels(), "retained");
        let patch = |mut base: Vec<u8>, regions: &[Region], source: &str| {
            if base.is_empty() {
                return;
            }
            for region in regions {
                for row in region.rows(screen.width) {
                    base[row.clone()].copy_from_slice(&self.retained.pixels()[row]);
                }
            }
            compare(&base, source);
        };
        patch(before, &changed, "paint damage");
        let mut damage = Vec::new();
        self.retained.damage_since(&self.presented, &mut damage);
        patch(
            self.presented.pixels().to_vec(),
            &damage,
            "presentation damage",
        );
        if present {
            self.presented = fresh;
        }
        changed
    }
}

#[cfg(feature = "development")]
#[test]
fn dialog_damage_tracks_skipped_rows_and_status_while_the_background_stays_frozen() {
    use crate::StatusLine;
    use options::AnalysisOption;
    for (width, height) in [(758, 1024), (1264, 1680), (1265, 1681), (1440, 1920)] {
        let status = |minute| {
            Screen::new(width, height).with_status(StatusLine {
                time: Some((12, minute)),
                ..StatusLine::EMPTY
            })
        };
        let screen = status(0);
        for engine in [true, false] {
            let mut a = Analysis::default();
            let mut frames = DialogFrames::default();
            let layout = Layout::new(screen);
            play(&mut a, screen, E2, E4);
            let fen = a.sync_cloud().unwrap();
            a.apply_cloud(fen.clone(), 1, CloudResult::NotFound);
            let source = a.source();
            let config = a.settings().local_config();
            let info = |score, line: &str| LocalUpdate::Info {
                source,
                config,
                fen: fen.clone(),
                eval: Arc::new(
                    CloudEval::from_uci(&fen, 15, 100, Some(score), None, line).unwrap(),
                ),
            };
            a.apply_local(info(40, "e7e5 g1f3"));
            settle(&mut a);
            frames.draw(&a, screen, true);
            let open = |a: &mut Analysis| {
                if engine {
                    a.gesture(
                        &screen,
                        Gesture::Tap(layout.settings_toggle(screen).center()),
                    );
                } else {
                    a.gesture(&screen, Gesture::Tap(layout.button(6).center()));
                    a.gesture(
                        &screen,
                        Gesture::Tap(menu_layout(screen).rows()[0].center()),
                    );
                }
            };
            open(&mut a);
            frames.draw(&a, screen, true);
            let frozen = a.view();
            assert!(a.apply_local(info(-200, "c7c5 g1f3")));
            settle(&mut a);
            assert_ne!(a.engine().state, frozen.engine.state);
            assert!(frames.draw(&a, screen, false).is_empty());
            let close = if engine {
                let dialog = SettingsLayout::new(screen);
                let field = dialog.engine_field();
                assert!(a.press(&screen, field.center()));
                assert_eq!(frames.draw(&a, screen, false), [field]);
                a.gesture(&screen, Gesture::Tap(field.center()));
                frames.draw(&a, screen, true);
                let row = dialog.select().row(1);
                assert!(a.press(&screen, row.center()));
                assert_eq!(frames.draw(&a, screen, false), [row]);
                a.gesture(&screen, Gesture::Tap(row.center()));
                frames.draw(&a, screen, false);
                for kind in SettingKind::ALL {
                    let point = dialog.slider(kind).thumb(1).center();
                    assert!(a.press(&screen, point));
                    assert_eq!(frames.draw(&a, screen, false), [dialog.slider_track(kind)]);
                    a.gesture(&screen, Gesture::Tap(point));
                    let changed = frames.draw(&a, screen, false);
                    assert_eq!(changed.len(), 1);
                    assert!(changed[0].width() <= dialog.setting_row(kind).width());
                    assert_eq!(changed[0].height(), dialog.setting_row(kind).height());
                }
                dialog.frame.close.target
            } else {
                let dialog = OptionsLayout::new(screen);
                for option in AnalysisOption::ALL {
                    let row = dialog.row(option);
                    assert!(a.press(&screen, row.center()));
                    assert_eq!(frames.draw(&a, screen, false), [row]);
                    a.gesture(&screen, Gesture::Tap(row.center()));
                    settle(&mut a);
                    assert_eq!(frames.draw(&a, screen, false), [row]);
                }
                dialog.frame.close.target
            };
            assert_eq!(a.view().engine.state, frozen.engine.state);
            assert_eq!(a.view().engine.bar, frozen.engine.bar);
            assert!(a.view().history == frozen.history);
            assert_eq!(a.view().board.arrows, frozen.board.arrows);
            assert!(a.press(&screen, close.center()));
            assert_eq!(frames.draw(&a, screen, false), [close]);
            let changed = frames.draw(&a, status(1), true);
            assert!(
                !changed.is_empty() && changed.iter().all(|r| r.bottom <= screen.status_height())
            );
            a.gesture(&screen, Gesture::Tap(close.center()));
            // Skip both dismissal and the next move on the retained renderer.
            play(&mut a, screen, E7, E5);
            open(&mut a);
            frames.draw(&a, status(2), true);
            a.gesture(&screen, Gesture::Tap(close.center()));
            assert!(!a.modal_open());
            let changed = frames.draw(&a, status(2), true);
            assert!(!changed.contains(&screen.bounds()));
            assert!(frames.draw(&a, status(2), true).is_empty());
        }
    }
}
