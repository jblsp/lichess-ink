use super::*;

struct Preview {
    input: Receiver<Request>,
    output: mpsc::SyncSender<std::io::Result<(Frame, Vec<ColorImage>)>>,
    exit: mpsc::Sender<std::io::Result<std::process::ExitStatus>>,
}

fn running() -> (Tools, Preview) {
    let (requests, input) = mpsc::sync_channel(1);
    let (output, frames) = mpsc::sync_channel(2);
    let (exit, done) = mpsc::channel();
    let tools = Tools {
        app: Some(session::Session::fixture(requests, frames, done)),
        ..Default::default()
    };
    (
        tools,
        Preview {
            input,
            output,
            exit,
        },
    )
}

fn finish_build(tools: &mut Tools, outcome: Result<(), String>) {
    let (send, result) = mpsc::channel();
    tools.build = Some(Build {
        generation: tools.generation,
        result,
    });
    send.send(outcome).unwrap();
}

#[test]
fn failed_build_preserves_session_and_success_waits_for_exit() {
    let ctx = Context::default();
    let (mut tools, preview) = running();
    tools.ui.settings.device = Device::Sage;
    tools.ui.settings.paused = true;
    tools.frame.images.push(ink_protocol::Image {
        id: 1,
        rect: [0.; 4],
        clip: [0.; 4],
    });
    assert!(tools.can_export());
    finish_build(&mut tools, Err("test failure".into()));
    assert!(!tools.can_export());
    tools.poll(&ctx);
    assert!(tools.can_export());
    assert!(tools.app.is_some() && tools.ui.settings.paused);
    assert_eq!(tools.log[0], "test failure");
    finish_build(&mut tools, Ok(()));
    tools.poll(&ctx);
    assert!(tools.app.is_none() && tools.restart && tools.stopping.is_some());
    assert!(matches!(
        preview.input.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert_eq!(tools.ui.settings.device, Device::Sage);
    assert!(!tools.ui.settings.paused);
    assert_eq!(tools.log[1], "test failure");
}

#[test]
fn crash_keeps_controls_available_and_discards_old_input() {
    let ctx = Context::default();
    let (mut tools, preview) = running();
    drop(preview.output);
    tools.frame.stats.push("last measurement".into());
    tools.ui.settings.device = Device::Sage;
    tools.ui.events.push(Input::Gone);
    tools.poll(&ctx);
    tools.poll(&ctx);
    assert!(tools.app.is_none() && tools.ui.events.is_empty());
    assert!(tools.reason.contains("unexpectedly"));
    assert_eq!(tools.frame.stats, ["last measurement"]);
    assert_eq!(tools.ui.settings.device, Device::Sage);
    let output = ctx.run(Default::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| tools.toolbar(ui));
        });
    });
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["Run", "Rebuild"]);
}

#[test]
fn quit_and_export_completion_take_precedence_over_rebuild() {
    let ctx = Context::default();
    let (mut tools, preview) = running();
    tools.export = Some(7);
    tools.revision = 8;
    tools.run(&ctx);
    tools.rebuild(ctx.clone());
    assert!(tools.app.is_some() && tools.build.is_none());
    finish_build(&mut tools, Ok(()));
    let send = |revision, quit, exporting, log| {
        let frame = Frame {
            revision,
            quit,
            exporting,
            log,
            ..Default::default()
        };
        preview.output.send(Ok((frame, vec![]))).unwrap();
    };
    send(6, false, false, vec![]);
    tools.poll(&ctx);
    assert!(tools.export.is_some() && tools.app.is_some() && tools.build.is_some());
    send(7, true, true, vec![]);
    tools.poll(&ctx);
    assert!(tools.export.is_some() && tools.app.is_some() && tools.build.is_some());
    send(7, true, false, vec!["saved.png".into()]);
    tools.poll(&ctx);
    assert!(tools.stopping.is_some() && !tools.restart);
    preview.exit.send(Ok(Default::default())).unwrap();
    tools.poll(&ctx);
    assert!(tools.app.is_none() && !tools.busy() && !tools.restart);
    assert!(tools.log.iter().any(|line| line == "saved.png"));
    assert!(!tools.log.iter().any(|line| line.contains("not confirmed")));
}

#[test]
fn quit_before_export_acknowledgement_reports_the_unsaved_export() {
    let (mut tools, preview) = running();
    tools.export = Some(3);
    tools.revision = 3;
    let quit = Frame {
        revision: 2,
        quit: true,
        ..Default::default()
    };
    preview.output.send(Ok((quit, vec![]))).unwrap();
    tools.poll(&Context::default());
    assert!(tools.app.is_none());
    assert!(tools.log.iter().any(|line| line.contains("not confirmed")));
}

#[test]
fn stale_revision_supplies_patch_base_without_restoring_old_settings() {
    let (mut tools, preview) = running();
    tools.revision = 5;
    for (revision, pos, side) in [(4, None, 2), (5, Some([1, 1]), 1)] {
        let size = [side; 2];
        let frame = Frame {
            revision,
            resolution: (revision == 4).then_some((Device::Clara, (320, 400))),
            calibration: (revision == 4).then(|| "obsolete".into()),
            patches: vec![ink_protocol::Patch { id: 1, size, pos }],
            ..Default::default()
        };
        let image = ColorImage::filled(size, Color32::BLACK);
        preview.output.send(Ok((frame, vec![image]))).unwrap();
    }
    tools.poll(&Context::default());
    assert_eq!(tools.frame.revision, 5);
    assert_eq!(tools.textures[&1].size(), [2; 2]);
    assert_eq!(tools.ui.settings.device, Device::Custom);
    assert_ne!(tools.ui.calibration, "obsolete");
}

#[test]
fn stop_cancels_queued_restart_without_losing_the_pending_exit() {
    let ctx = Context::default();
    let (mut tools, preview) = running();
    tools.run(&ctx);
    assert!(tools.restart);
    tools.stop("Stopped");
    assert!(tools.stopping.is_some() && !tools.restart);
    assert!(preview.output.send(Ok((Frame::default(), vec![]))).is_err());
    tools.poll(&ctx);
    assert!(tools.stopping.is_some());
    preview.exit.send(Ok(Default::default())).unwrap();
    tools.poll(&ctx);
    assert!(tools.app.is_none() && !tools.busy());
}

#[test]
fn reap_timeout_releases_controls_without_starting_another_child() {
    let ctx = Context::default();
    let (mut tools, preview) = running();
    tools.run(&ctx);
    preview
        .exit
        .send(Err(std::io::ErrorKind::TimedOut.into()))
        .unwrap();
    tools.poll(&ctx);
    assert!(tools.app.is_none() && !tools.busy() && !tools.restart);
    assert!(tools.reason.contains("Could not reap"));
}

#[test]
fn window_close_defers_for_export_then_the_outstanding_child() {
    for timeout in [false, true] {
        let ctx = Context::default();
        let (mut tools, preview) = running();
        tools.export = Some(1);
        tools.revision = 1;
        let update = |tools: &mut Tools, requested: bool| {
            let mut raw = RawInput::default();
            if requested {
                raw.viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(ViewportEvent::Close);
            }
            let output = ctx.run(raw, |ctx| assert!(tools.closing_window(ctx)));
            output.viewport_output[&ViewportId::ROOT].commands.clone()
        };
        assert!(update(&mut tools, true).contains(&ViewportCommand::CancelClose));
        assert!(tools.app.is_some());
        if timeout {
            tools.closing = Some(Instant::now());
        } else {
            let frame = Frame {
                revision: 1,
                ..Default::default()
            };
            preview.output.send(Ok((frame, vec![]))).unwrap();
        }
        assert!(!update(&mut tools, false).contains(&ViewportCommand::Close));
        assert!(tools.app.is_none() && tools.stopping.is_some());
        assert_eq!(
            tools.log.iter().any(|line| line.contains("not confirmed")),
            timeout
        );
        preview.exit.send(Ok(Default::default())).unwrap();
        assert!(update(&mut tools, false).contains(&ViewportCommand::Close));
        assert!(tools.stopping.is_none() && !tools.restart);
    }
}
