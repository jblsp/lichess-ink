#![cfg(feature = "preview")]
use ink_protocol::{Frame, Input, Panel, Preset, Request, Settings};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Preview {
    child: Child,
    home: PathBuf,
    frames: mpsc::Receiver<(Frame, Vec<u8>)>,
    revision: u64,
}

impl Preview {
    fn start(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("ink-preview-{name}-{}", std::process::id()));
        std::fs::create_dir(&home).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ink-preview"))
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("LICHESS_INK_ENGINE_DIR", home.join("no-engines"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = child.stdout.take().unwrap();
        let (send, frames) = mpsc::sync_channel(2);
        thread::spawn(move || {
            while let Ok(frame) = ink_protocol::read::<Frame>(&mut output) {
                let mut data = Vec::new();
                for patch in &frame.patches {
                    let [w, h] = patch.size;
                    data.resize(4 * w * h, 0);
                    output.read_exact(&mut data).unwrap();
                    assert!(data.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
                }
                if send.send((frame, data)).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            home,
            frames,
            revision: 0,
        }
    }

    fn send(&mut self, settings: Settings, events: Vec<Input>, focused: bool) {
        self.revision += 1;
        let input = self.child.stdin.as_mut().unwrap();
        ink_protocol::send(
            input,
            &Request {
                samples: None,
                revision: self.revision,
                settings,
                events,
                size: [690., 735.],
                focused,
            },
        )
        .unwrap();
        input.flush().unwrap();
    }

    // A timed request may be acknowledged before its render completes.
    fn request(
        &mut self,
        settings: Settings,
        events: Vec<Input>,
        wait_for_pixels: bool,
    ) -> (Frame, Vec<u8>) {
        self.send(settings, events, true);
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let (frame, pixels) = self
                .frames
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("preview response");
            if frame.revision == self.revision && (!wait_for_pixels || !pixels.is_empty()) {
                return (frame, pixels);
            }
        }
    }

    fn expect_exit(&mut self) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            assert!(Instant::now() < until, "preview did not exit");
            // Keep draining any final output while the process shuts down.
            let _ = self.frames.try_recv();
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        std::fs::remove_dir_all(&self.home).unwrap();
    }
}

#[test]
fn embedded_preview_patches_pauses_and_quits() {
    let mut preview = Preview::start("controls");
    let mut request = |settings, events| preview.request(settings, events, false).0;
    let mut settings = Settings {
        clock: false,
        offline: true,
        ..Default::default()
    };
    let first = request(settings, vec![]);
    let image = &first.images[0];
    assert_eq!(image.id, first.patches[0].id);
    assert_eq!(first.patches[0].size, [1264, 1680]);
    settings.paused = true;
    assert!(request(settings, vec![]).patches.is_empty());
    settings.paused = false;
    let [x, y, right, bottom] = request(settings, vec![]).images[0].rect;
    let mut tap = |col: f32| {
        let pos = [
            x + (right - x) * col / 1264.,
            y + (bottom - y) * 1632. / 1680.,
        ];
        request(settings, vec![Input::Button(pos, true)]);
        request(settings, vec![Input::Button(pos, false)])
    };
    let play = tap(135.);
    assert!(!play.patches.is_empty() && play.patches.iter().all(|p| p.pos.is_some()));
    assert!(tap(1208.).quit);
    preview.expect_exit();
}

#[test]
fn static_chart_requantizes_without_cleaning() {
    let mut preview = Preview::start("chart");
    let mut settings = Settings {
        custom: (320, 400),
        chart: true,
        status: false,
        clock: false,
        offline: true,
        ..Default::default()
    };
    settings.eink.partial = 5;
    settings.eink.full = 5;
    settings.eink.panel = Panel::Monochrome;
    for levels in [16, 2, 16] {
        settings.eink.levels = levels;
        let (frame, pixels) = preview.request(settings, vec![], true);
        assert_eq!(frame.patches.len(), 1);
        assert_eq!(frame.patches[0].size, [320, 400]);
        let mut ramp = pixels[..4 * 320]
            .iter()
            .step_by(4)
            .copied()
            .collect::<Vec<_>>();
        ramp.dedup();
        assert_eq!(ramp.len(), usize::from(levels), "displayed ramp {ramp:?}");
    }
}

#[test]
fn portrait_presets_present_the_same_home_as_a_fresh_render() {
    use lichess_ink::{Page, Screen, StatusLine, Surface};
    let mut preview = Preview::start("portraits");
    for custom in [
        (758, 1024),
        (1072, 1448),
        (1264, 1680),
        (1440, 1920),
        (1860, 2480),
        (1265, 1681),
    ] {
        for status in [true, false] {
            let mut settings = Settings {
                custom,
                status,
                clock: false,
                offline: true,
                ..Default::default()
            };
            let [cellular, wifi, battery] = settings.levels;
            let mut screen = Screen::new(custom.0, custom.1);
            if status {
                screen = screen.with_status(StatusLine {
                    cellular,
                    wifi,
                    battery,
                    time: None,
                });
            }
            let mut fresh = Surface::default();
            fresh.menu(Page::Home, screen, |_| {});
            for preset in [Preset::Native, Preset::Libra2, Preset::Colour] {
                settings.performance = preset.performance();
                settings.eink = preset.eink();
                // Isolate conversion and geometry from simulated residue.
                settings.eink.ghost = 0;
                settings.eink.full = settings.eink.full.min(5);
                settings.eink.partial = settings.eink.partial.min(5);
                let (frame, pixels) = preview.request(settings, vec![], true);
                assert_eq!(frame.patches.last().unwrap().size, [custom.0, custom.1]);
                let steps = u32::from(settings.eink.levels - 1);
                for (i, (&gray, rgba)) in fresh
                    .pixels()
                    .iter()
                    .zip(pixels.as_chunks::<4>().0)
                    .enumerate()
                {
                    let q = (((u32::from(gray) * steps + 127) / 255) * 255 / steps) as u8;
                    if *rgba != [q, q, q, 255] {
                        panic!(
                            "{custom:?} status {status}, {steps} steps, pixel {i}: expected {q}, got {rgba:?}"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(any(unix, feature = "development"))]
impl Preview {
    fn wait_for(&self, mut frame: Frame, ready: impl Fn(&Frame) -> bool) -> Frame {
        let until = Instant::now() + Duration::from_secs(5);
        while !ready(&frame) {
            frame = self
                .frames
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("preview update")
                .0;
        }
        frame
    }
}

#[cfg(feature = "development")]
#[test]
fn delayed_analysis_drop_is_cancelled_on_focus_loss_and_history_survives_a_mode_change() {
    use lichess_ink::{Board, Gesture, Screen, navigation};
    use shakmaty::Square::{D5, D7, E2, E4, E5, E7};

    let mut preview = Preview::start("analysis");
    let mut native = Settings {
        custom: (632, 840),
        clock: false,
        status: false,
        offline: true,
        ..Default::default()
    };
    native.eink.panel = Panel::Monochrome;
    let (home, _) = preview.request(native, vec![Input::Mock(false)], true);
    let [x, y, right, bottom] = home.images[0].rect;
    let screen = Screen::new(native.custom.0, native.custom.1);
    let board = screen.for_analysis();
    let pos = |(col, row): (usize, usize)| {
        [
            x + (right - x) * col as f32 / screen.width as f32,
            y + (bottom - y) * row as f32 / screen.height as f32,
        ]
    };
    let tap = |at| vec![Input::Button(pos(at), true), Input::Button(pos(at), false)];
    let play = |from, to| {
        vec![
            Input::Button(pos(board.square(from).center()), true),
            Input::Button(pos(board.square(to).center()), false),
        ]
    };
    let tools = (
        766 * screen.width / 1264,
        navigation::bounds(screen).center().1,
    );
    preview.request(native, tap(tools), false);
    preview.request(
        native,
        tap(navigation::content_bounds(screen).center()),
        false,
    );
    let (played, _) = preview.request(native, play(E2, E4), false);
    assert!(played.log.iter().any(|s| s.contains("e2e4")));

    let mut timed = native;
    timed.performance.input = 250;
    timed.eink.partial = 30;
    timed.eink.full = 30;
    preview.request(timed, vec![], true);
    preview.send(timed, play(D7, D5), true);
    preview.send(timed, vec![], false);
    // Leave the delay unchanged. If the first drop survives, Black cannot
    // legally play the next one. Wait on an actual move instead of a sleep.
    let (ack, _) = preview.request(timed, play(E7, E5), false);
    preview.wait_for(ack, |frame| frame.log.iter().any(|s| s.contains("e7e5")));

    // Pausing invalidates in-flight renders. The key sent while paused must
    // not rewind history. A single step on resume should leave White's move.
    timed.paused = true;
    let (paused, _) = preview.request(timed, vec![Input::Mock(true), Input::Arrow(false)], false);
    assert!(paused.signed_in && paused.patches.is_empty());
    let (frame, pixels) = preview.request(native, vec![Input::Arrow(false)], true);
    assert!(frame.signed_in);
    assert_eq!(frame.patches.len(), 1);
    assert_eq!(frame.patches[0].size, [screen.width, screen.height]);
    let mut expected = Board::default();
    expected
        .gesture(
            &board,
            Gesture::Drop {
                from: board.square(E2).center(),
                at: board.square(E4).center(),
            },
        )
        .unwrap();
    let reference = expected.render(&board);
    for i in board.board_bounds().rows(screen.width).flatten() {
        let gray = reference[i];
        assert_eq!(
            &pixels[4 * i..4 * i + 4],
            &[gray, gray, gray, 255],
            "pixel {i}"
        );
    }
    // End the private pipe with another timed render in flight, like host Stop.
    timed.paused = false;
    preview.request(timed, vec![Input::Arrow(true)], false);
    drop(preview.child.stdin.take());
    preview.expect_exit();
}

#[cfg(unix)]
impl Preview {
    fn save_account(&self, expires: u64) -> PathBuf {
        use std::fs;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

        let dir = if cfg!(target_os = "macos") {
            self.home.join("Library/Application Support/lichess-ink")
        } else {
            self.home.join("lichess-ink")
        };
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .unwrap();
        let record = dir.join("session.json");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&record)
            .unwrap();
        serde_json::to_writer(
            file,
            &serde_json::json!({"username":"TestReader","token":"fixture","expires":expires}),
        )
        .unwrap();
        record
    }
}

#[cfg(unix)]
#[test]
fn paused_preview_reports_session_expiry_without_redrawing() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut preview = Preview::start("expiry");
    let mut settings = Settings {
        custom: (320, 400),
        clock: false,
        offline: true,
        ..Default::default()
    };
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3;
    preview.save_account(expires);
    let (home, _) = preview.request(settings, vec![], true);
    preview.wait_for(home, |f| f.signed_in);
    settings.paused = true;
    let (paused, _) = preview.request(settings, vec![], false);
    assert!(paused.signed_in && paused.patches.is_empty());
    let expired = preview.wait_for(paused, |f| !f.signed_in);
    assert_eq!(expired.revision, preview.revision);
    assert!(expired.patches.is_empty());
}

#[cfg(unix)]
#[test]
fn offline_preview_keeps_mocks_separate_and_commits_sign_out_before_reporting_it() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let settings = Settings {
        clock: false,
        offline: true,
        ..Default::default()
    };
    for action in ["mock", "remove", "failure"] {
        let mut preview = Preview::start(action);
        let record = preview.save_account(4_102_444_800);
        let saved = fs::read(&record).unwrap();
        let frame = preview.request(settings, vec![], true).0;
        let frame = preview.wait_for(frame, |f| f.signed_in);
        let mut request = |events| preview.request(settings, events, false).0;
        if action == "mock" {
            assert!(request(vec![Input::Mock(true)]).signed_in);
            assert!(!request(vec![Input::Mock(false)]).signed_in);
            assert_eq!(fs::read(&record).unwrap(), saved);
            continue;
        }
        let [x, y, right, bottom] = frame.images[0].rect;
        let mut tap = |col, row| {
            let pos = [
                x + (right - x) * col / 1264.,
                y + (bottom - y) * row / 1680.,
            ];
            request(vec![Input::Button(pos, true)]);
            request(vec![Input::Button(pos, false)])
        };
        tap(1208., 1632.);
        if action == "failure" {
            // The private store rejects a directory with group permissions.
            fs::set_permissions(record.parent().unwrap(), fs::Permissions::from_mode(0o750))
                .unwrap();
        }
        let result = tap(1068., 1456.);
        let result = preview.wait_for(result, |f| {
            !f.signed_in || f.log.iter().any(|s| s.contains("SignOutStorage"))
        });
        if action == "remove" {
            assert!(!result.signed_in);
            assert!(!record.try_exists().unwrap());
        } else {
            assert!(result.signed_in);
            assert_eq!(fs::read(&record).unwrap(), saved);
        }
    }
}
