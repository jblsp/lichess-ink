use super::*;
use crate::cloud::Score;

fn config() -> LocalConfig {
    crate::cloud::EngineSettings::default().local_config()
}

fn eval(fen: &str, line: &str) -> Option<CloudEval> {
    let info = parse_info(line)?;
    CloudEval::from_uci_lines(
        fen,
        info.depth,
        info.nodes,
        &[(info.cp, info.mate, info.pv)],
    )
}

#[test]
fn uci_info_converts_side_to_move_scores_to_white_pov() {
    let white = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    let black = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
    let result = eval(
        white,
        "info depth 12 seldepth 18 multipv 1 score cp 34 nodes 12345 nps 999 pv e2e4 e7e5",
    )
    .unwrap();
    assert_eq!(result.depth, 12);
    assert_eq!(result.score, Score::Cp(34));
    assert_eq!(result.pv, ["e4", "e5"]);

    let result = eval(
        black,
        "info depth 9 seldepth 12 score cp 34 nodes 900 pv e7e5 g1f3",
    )
    .unwrap();
    assert_eq!(result.score, Score::Cp(-34));

    let result = eval(black, "info depth 9 score mate 2 nodes 900 pv e7e5 g1f3").unwrap();
    assert_eq!(result.score, Score::Mate(-2));

    assert!(
        eval(
            white,
            "info depth 12 score cp 34 lowerbound nodes 100 pv e2e4"
        )
        .is_none()
    );
    assert_eq!(
        parse_info("info depth 12 multipv 2 score cp 20 nodes 100 pv e2e4")
            .unwrap()
            .multipv,
        2
    );
    assert!(parse_info("info string NNUE evaluation enabled").is_none());
}

struct EngineFixture {
    manager: Manager,
    results: Receiver<(u64, LocalUpdate)>,
    _wake: UnixStream,
}

impl EngineFixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ink-engine-{}-{}",
            std::process::id(),
            thread::current().name().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        // Ubuntu's cat rejects an engine alias. Drain stdin and let the test supply replies.
        use std::os::unix::fs::PermissionsExt;
        let engine = dir.join("stockfish-19-smallnet");
        std::fs::write(&engine, "#!/bin/sh\nexec /bin/cat >/dev/null\n").unwrap();
        std::fs::set_permissions(engine, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (wake, notify) = UnixStream::pair().unwrap();
        let (commands, work) = mpsc::sync_channel(CHANNEL_CAPACITY);
        let (responses, results) = mpsc::sync_channel(RESULT_CAPACITY);
        Self {
            manager: Manager {
                paths: EnginePaths::in_dir(dir),
                commands,
                responses,
                revision: 0,
                notify,
                wake_ui: Box::new(|| {}),
                work,
                process: None,
                desired: None,
                shutdown: Arc::new(AtomicBool::new(false)),
                generation: 0,
            },
            results,
            _wake: wake,
        }
    }

    fn break_pipe(&mut self) {
        // Force EPIPE even if a concurrent fork briefly holds a duplicate
        // read end. Leave the reader's Exited message queued.
        let (writer, _reader) = UnixStream::pair().unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        self.manager.process.as_mut().unwrap().stdin = std::os::fd::OwnedFd::from(writer).into();
    }

    fn break_search(&mut self) -> u64 {
        let old = LocalRequest {
            fen: "7k/8/8/8/8/8/8/K7 w - - 0 1".into(),
            ..request()
        };
        assert!(self.manager.analyze(old));
        let generation = self.manager.generation;
        self.manager.handle_line(generation, "uciok");
        self.manager.handle_line(generation, "readyok");
        assert!(self.manager.process.as_ref().unwrap().searching.is_some());
        self.break_pipe();
        generation
    }

    fn assert_failed_once(&self, request: &LocalRequest) {
        assert!(matches!(
            self.results.try_recv().map(|(_, update)| update),
            Ok(LocalUpdate::Failed { source, fen, config })
                if source == request.source && fen == request.fen && config == request.config
        ));
        assert!(self.results.try_recv().is_err());
        assert!(self.manager.desired.is_none());
        assert!(self.manager.process.is_none());
    }
}

impl Drop for EngineFixture {
    fn drop(&mut self) {
        self.manager.terminate_process();
        let _ = std::fs::remove_dir_all(&self.manager.paths.dir);
    }
}

fn request() -> LocalRequest {
    LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1".into(),
        config: config(),
        infinite: false,
    }
}

#[test]
fn cancellation_cannot_wait_for_another_wake_when_engine_output_fills_the_queue() {
    for target in [LocalSync::Idle, LocalSync::Inactive] {
        let (commands, _work) = mpsc::sync_channel(1);
        commands
            .send(Message::Line {
                generation: 1,
                line: "info string busy".into(),
            })
            .unwrap();
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut slot = Some(LocalWorker {
            wake: UnixStream::pair().unwrap().0,
            target: LocalSync::Analyze(LocalRequest {
                infinite: true,
                ..request()
            }),
            revision: 1,
            commands,
            results: mpsc::sync_channel(1).1,
            shutdown: shutdown.clone(),
        });
        assert!(LocalWorker::sync_or_start(&mut slot, &target, || panic!("idle startup")).unwrap());
        assert!(slot.is_none() && shutdown.load(Ordering::Acquire));
    }
}

#[test]
fn repeated_frames_only_enqueue_accepted_transitions() {
    let (send, receiver) = mpsc::sync_channel(1);
    let mut worker = LocalWorker {
        wake: UnixStream::pair().unwrap().0,
        target: LocalSync::Inactive,
        revision: 0,
        commands: send,
        results: mpsc::sync_channel(1).1,
        shutdown: Arc::new(AtomicBool::new(false)),
    };
    // Disconnect before worker drop even if an assertion fails with a full queue.
    let receive = receiver;
    let search = LocalSync::Analyze(request());
    assert!(worker.sync(&LocalSync::Idle));
    assert!(worker.sync(&search));
    for _ in 0..120 {
        assert!(worker.sync(&search));
    }
    assert!(!worker.sync(&LocalSync::Inactive));
    assert!(matches!(
        receive.try_recv(),
        Ok(Message::Command(_, LocalSync::Analyze(_)))
    ));
    assert!(worker.sync(&LocalSync::Inactive));
    assert!(matches!(
        receive.try_recv(),
        Ok(Message::Command(_, LocalSync::Inactive))
    ));
    assert!(worker.sync(&search));
    assert!(matches!(
        receive.try_recv(),
        Ok(Message::Command(_, LocalSync::Analyze(_)))
    ));
}

#[test]
fn exit_after_stop_keeps_the_latest_requested_search() {
    let mut fixture = EngineFixture::new();
    let manager = &mut fixture.manager;
    let old = LocalRequest {
        fen: "7k/8/8/8/8/8/8/K7 w - - 0 1".into(),
        ..request()
    };
    assert!(manager.analyze(old));
    let generation = manager.generation;
    manager.handle_line(generation, "uciok");
    manager.handle_line(generation, "readyok");
    assert!(manager.analyze(request()));
    assert!(manager.process.as_ref().unwrap().stop_requested);
    manager.process.as_mut().unwrap().child.kill().unwrap();
    manager.handle_exit(generation);
    assert_eq!(manager.desired, Some(request()));
    assert_ne!(manager.generation, generation);
    manager.handle_line(manager.generation, "uciok");
    manager.handle_line(manager.generation, "readyok");
    assert_eq!(manager.process.as_ref().unwrap().searching, Some(request()));
    assert!(fixture.results.try_recv().is_err());
}

#[test]
fn overdue_handshake_and_search_fail_even_with_queued_output() {
    for replies in [vec![], vec!["uciok"], vec!["uciok", "readyok"]] {
        let mut fixture = EngineFixture::new();
        let manager = &mut fixture.manager;
        assert!(manager.analyze(request()));
        let generation = manager.generation;
        for reply in replies {
            manager.handle_line(generation, reply);
        }
        let deadline = manager.process.as_mut().unwrap().deadline.as_mut().unwrap();
        assert!(*deadline > Instant::now());
        *deadline = Instant::now();
        manager
            .commands
            .send(Message::Line {
                generation,
                line: "info string still alive".into(),
            })
            .unwrap();
        manager.commands.send(Message::Shutdown).unwrap();
        manager.run();
        fixture.assert_failed_once(&request());
    }
}

#[test]
fn infinite_search_has_no_search_timeout_but_stop_still_expires() {
    let mut fixture = EngineFixture::new();
    let manager = &mut fixture.manager;
    assert!(manager.analyze(LocalRequest {
        infinite: true,
        ..request()
    }));
    let generation = manager.generation;
    manager.handle_line(generation, "uciok");
    manager.handle_line(generation, "readyok");
    assert!(manager.process.as_ref().unwrap().deadline.is_none());
    assert!(manager.analyze(request()));
    *manager.process.as_mut().unwrap().deadline.as_mut().unwrap() = Instant::now();
    // Timeout must restart the pending request before reading these replies.
    let replacement = generation + 2;
    for line in [
        "uciok",
        "readyok",
        "info depth 6 score cp 100 pv e2e4",
        "bestmove e2e4",
    ] {
        manager
            .commands
            .send(Message::Line {
                generation: replacement,
                line: line.to_string(),
            })
            .unwrap();
    }
    manager.commands.send(Message::Shutdown).unwrap();
    manager.run();
    assert!(matches!(
        fixture.results.try_recv().map(|(_, update)| update),
        Ok(LocalUpdate::Info { .. })
    ));
    assert!(matches!(
        fixture.results.try_recv().map(|(_, update)| update),
        Ok(LocalUpdate::Finished { .. })
    ));
}

#[test]
fn eof_without_child_exit_and_malformed_output_fail_cleanly() {
    for input in [vec![0xff], vec![b'x'; MAX_LINE as usize + 1], vec![]] {
        let (tx, rx) = mpsc::sync_channel(2);
        read_lines(input.as_slice(), tx, 7);
        assert!(matches!(
            rx.try_recv(),
            Ok(Message::Exited { generation: 7 })
        ));
    }
    let mut fixture = EngineFixture::new();
    assert!(fixture.manager.analyze(request()));
    let generation = fixture.manager.generation;
    // The child remains alive with an open stdin, as after losing stdout.
    assert!(
        fixture
            .manager
            .process
            .as_mut()
            .unwrap()
            .child
            .try_wait()
            .unwrap()
            .is_none()
    );
    fixture.manager.handle_exit(generation);
    fixture.assert_failed_once(&request());
}

#[test]
fn full_ui_queue_cannot_block_live_search_or_its_cancellation() {
    let mut fixture = EngineFixture::new();
    let manager = &mut fixture.manager;
    assert!(manager.analyze(request()));
    let generation = manager.generation;
    manager.handle_line(generation, "uciok");
    manager.handle_line(generation, "readyok");
    // A failed handshake already queued a result and would block the last send.
    assert_eq!(fixture.results.try_recv(), Err(mpsc::TryRecvError::Empty));
    for _ in 0..RESULT_CAPACITY {
        assert!(manager.fail(request()));
    }
    manager.handle_line(generation, "info depth 1 score cp 12 pv e2e4");
    assert!(manager.process.as_ref().unwrap().pending_info);
    assert!(manager.handle_command(LocalSync::Idle));
    manager.handle_line(generation, "bestmove e2e4");
    assert!(manager.process.as_ref().unwrap().searching.is_none());
}

#[test]
fn shutdown_is_nonblocking_even_if_the_request_queue_is_full() {
    let (commands, work) = mpsc::sync_channel(1);
    commands
        .try_send(Message::Command(1, LocalSync::Idle))
        .unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker = LocalWorker {
        wake: UnixStream::pair().unwrap().0,
        target: LocalSync::Idle,
        revision: 0,
        commands,
        results: mpsc::sync_channel(1).1,
        shutdown: shutdown.clone(),
    };
    drop(worker);
    assert!(shutdown.load(Ordering::Acquire));
    assert!(matches!(
        work.try_recv(),
        Ok(Message::Command(_, LocalSync::Idle))
    ));
}

#[test]
fn broken_stop_restarts_replacement_on_ready_without_another_command() {
    let mut fixture = EngineFixture::new();
    let next = request();
    let previous = fixture.break_search();
    let manager = &mut fixture.manager;
    assert!(manager.analyze(next.clone()));
    let generation = manager.generation;
    assert_ne!(previous, generation);
    manager.handle_exit(previous);
    manager.handle_line(generation, "uciok");
    manager.handle_line(generation, "readyok");
    manager.handle_line(generation, "info depth 4 score cp 25 nodes 120 pv e2e4");
    manager.handle_line(generation, "bestmove e2e4");
    assert!(matches!(
        fixture.results.try_recv().map(|(_, update)| update),
        Ok(LocalUpdate::Info { fen, .. }) if fen == next.fen
    ));
    assert!(matches!(
        fixture.results.try_recv().map(|(_, update)| update),
        Ok(LocalUpdate::Finished { fen, .. }) if fen == next.fen
    ));
    assert!(fixture.results.try_recv().is_err());
}

#[test]
fn broken_stop_reports_failed_replacement_once() {
    let mut fixture = EngineFixture::new();
    let next = request();
    let previous = fixture.break_search();
    std::fs::remove_file(fixture.manager.paths.dir.join("stockfish-19-smallnet")).unwrap();
    assert!(fixture.manager.analyze(next.clone()));
    fixture.manager.handle_exit(previous);
    fixture.assert_failed_once(&next);
}

#[test]
fn idle_during_restart_cancels_replacement_before_ready() {
    let mut fixture = EngineFixture::new();
    let previous = fixture.break_search();
    let manager = &mut fixture.manager;
    assert!(manager.analyze(request()));
    let generation = manager.generation;
    assert_ne!(previous, generation);
    manager.handle_line(generation, "uciok");
    assert!(manager.handle_command(LocalSync::Idle));
    manager.handle_line(generation, "readyok");
    assert!(manager.process.as_ref().unwrap().searching.is_none());
    assert!(manager.desired.is_none());
    assert!(fixture.results.try_recv().is_err());
}

#[test]
fn broken_setup_and_search_writes_fail_the_target_once() {
    for during_setup in [true, false] {
        let mut fixture = EngineFixture::new();
        let target = request();
        assert!(fixture.manager.analyze(target.clone()));
        let generation = fixture.manager.generation;
        if !during_setup {
            fixture.manager.handle_line(generation, "uciok");
        }
        fixture.break_pipe();
        let reply = if during_setup { "uciok" } else { "readyok" };
        fixture.manager.handle_line(generation, reply);
        fixture.manager.handle_exit(generation);
        fixture.assert_failed_once(&target);
    }
}

#[test]
fn failed_reader_launch_reaps_engine() {
    let child = ProcessCommand::new("/bin/cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id() as libc::pid_t;
    let result = connect_reader(child, |_| Err(io::Error::from_raw_os_error(libc::EAGAIN)));
    assert!(result.is_none());
    // SAFETY: query only our child, without requesting an exit status.
    let waited = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
    assert_eq!(waited, -1);
    assert_eq!(
        io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
}

#[test]
fn worker_handshakes_searches_restarts_and_releases() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "ink-fake-engine-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("stockfish-19-smallnet");
    std::fs::write(
        &script,
        r#"#!/bin/sh
fen=""
while IFS= read -r line; do
  case "$line" in
uci) echo "id name Fake"; echo "uciok";;
isready) echo "readyok";;
position*) fen="$line";;
go*)
  if echo "$fen" | grep -q "7k"; then pv="a1a2 h8h7"; else pv="e2e4 e7e5"; fi
  sleep 0.05
  echo "info depth 4 seldepth 6 multipv 1 score cp 25 nodes 120 nps 900 pv $pv"
  echo "bestmove ${pv%% *}"
  ;;
quit) exit 0;;
  esac
done
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).unwrap();
    let mut worker = LocalWorker::start(EnginePaths::in_dir(&dir), || {}).unwrap();
    let start = LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1".into(),
        config: config(),
        infinite: false,
    };
    let kings = LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: "7k/8/8/8/8/8/8/K7 w - - 0 1".into(),
        config: config(),
        infinite: false,
    };
    assert!(worker.sync(&LocalSync::Analyze(start.clone())));
    // A newer position before the first search finishes stops and replaces it.
    assert!(worker.sync(&LocalSync::Analyze(kings.clone())));
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut finished_kings = false;
    let mut start_scores = Vec::new();
    while Instant::now() < deadline && !finished_kings {
        match worker.try_take().unwrap() {
            Some(LocalUpdate::Info { fen, eval, .. }) if fen == start.fen => {
                start_scores.push(eval.score);
            }
            Some(LocalUpdate::Info { fen, .. }) if fen == kings.fen => {}
            Some(LocalUpdate::Finished { fen, .. }) if fen == start.fen => {
                panic!("a stopped search must not complete the old position")
            }
            Some(LocalUpdate::Finished { fen, .. }) if fen == kings.fen => {
                finished_kings = true;
            }
            Some(other) => panic!("unexpected update: {other:?}"),
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(finished_kings);
    assert!(worker.sync(&LocalSync::Inactive));
    assert!(worker.sync(&LocalSync::Analyze(start.clone())));
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut finished_start = false;
    while Instant::now() < deadline && !finished_start {
        if let Some(LocalUpdate::Finished { fen, .. }) = worker.try_take().unwrap()
            && fen == start.fen
        {
            finished_start = true;
        } else {
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert!(finished_start);
    drop(worker);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_runs_infinite_search_until_stopped() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "ink-infinite-engine-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("stockfish-19-smallnet");
    std::fs::write(
        &script,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
uci) echo "id name Fake"; echo "uciok";;
isready) echo "readyok";;
position*) :;;
"go infinite")
  echo "info depth 6 multipv 1 score cp 10 nodes 100 pv e2e4 e7e5"
  while IFS= read -r stop; do
    case "$stop" in
      stop) echo "bestmove e2e4"; break;;
      quit) exit 0;;
    esac
  done
  ;;
  esac
done
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).unwrap();
    let mut worker = LocalWorker::start(EnginePaths::in_dir(&dir), || {}).unwrap();
    let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1".to_owned();
    assert!(worker.sync(&LocalSync::Analyze(LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config: config(),
        infinite: true,
    })));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut info = false;
    while Instant::now() < deadline && !info {
        match worker.try_take().unwrap() {
            Some(LocalUpdate::Info {
                fen: update_fen, ..
            }) if update_fen == fen => {
                info = true;
            }
            Some(LocalUpdate::Finished { .. }) => panic!("infinite search completed early"),
            Some(LocalUpdate::Failed { .. }) => panic!("infinite search failed"),
            Some(_) => {}
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(info);
    thread::sleep(Duration::from_millis(50));
    assert!(worker.try_take().unwrap().is_none());
    assert!(worker.sync(&LocalSync::Idle));
    thread::sleep(Duration::from_millis(50));
    assert!(!matches!(
        worker.try_take().unwrap(),
        Some(LocalUpdate::Finished { .. })
    ));
    drop(worker);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_collects_multipv_lines_and_applies_new_search_config() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "ink-multipv-engine-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("stockfish-19-smallnet");
    std::fs::write(
        &script,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
uci) echo "id name Fake"; echo "uciok";;
isready) echo "readyok";;
position*) :;;
go*)
  echo "info depth 5 multipv 1 score cp 30 nodes 100 pv e2e4 e7e5"
  echo "info depth 5 multipv 2 score cp 20 nodes 100 pv d2d4 d7d5"
  echo "bestmove e2e4"
  ;;
  esac
done
"#,
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).unwrap();
    let mut worker = LocalWorker::start(EnginePaths::in_dir(&dir), || {}).unwrap();
    let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1".to_owned();
    let multi = LocalConfig {
        movetime_ms: 500,
        multipv: 2,
        threads: 2,
        hash_mb: 16,
    };
    assert!(worker.sync(&LocalSync::Analyze(LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: fen.clone(),
        config: multi,
        infinite: false,
    })));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut lines = 0;
    let mut finished = false;
    while Instant::now() < deadline && !finished {
        match worker.try_take().unwrap() {
            Some(LocalUpdate::Info { eval, config, .. }) => {
                assert_eq!(config, multi);
                lines = eval.lines.len();
            }
            Some(LocalUpdate::Finished { .. }) => finished = true,
            Some(LocalUpdate::Failed { .. }) => panic!("multi-pv search failed"),
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(finished);
    assert_eq!(lines, 2);

    let single = LocalConfig {
        multipv: 1,
        threads: 1,
        hash_mb: 8,
        ..multi
    };
    assert!(worker.sync(&LocalSync::Analyze(LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen,
        config: single,
        infinite: false,
    })));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut lines = 0;
    let mut finished = false;
    while Instant::now() < deadline && !finished {
        match worker.try_take().unwrap() {
            Some(LocalUpdate::Info { eval, config, .. }) => {
                assert_eq!(config, single);
                lines = eval.lines.len();
            }
            Some(LocalUpdate::Finished { .. }) => finished = true,
            Some(LocalUpdate::Failed { .. }) => panic!("single-pv search failed"),
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(finished);
    assert_eq!(lines, 1);
    drop(worker);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn missing_engine_reports_failure() {
    let dir = std::env::temp_dir().join(format!("ink-missing-engine-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut worker = LocalWorker::start(EnginePaths::in_dir(&dir), || {}).unwrap();
    let request = LocalRequest {
        source: EngineSource::Stockfish19Small,
        fen: "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1".into(),
        config: config(),
        infinite: false,
    };
    assert!(worker.sync(&LocalSync::Analyze(request)));
    let start = Instant::now();
    let mut failed = false;
    while start.elapsed() < Duration::from_secs(2) && !failed {
        match worker.try_take().unwrap() {
            Some(LocalUpdate::Failed { .. }) => failed = true,
            Some(_) => {}
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(failed);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn queued_updates_are_matched_to_the_accepted_search_even_after_returning_to_the_same_fen() {
    let (commands, work) = mpsc::sync_channel(4);
    let (responses, results) = mpsc::sync_channel(4);
    let (wake, mut notify) = UnixStream::pair().unwrap();
    let mut worker = LocalWorker {
        wake,
        target: LocalSync::Inactive,
        revision: 0,
        commands,
        results,
        shutdown: Arc::new(AtomicBool::new(false)),
    };
    let timed = request();
    let result = LocalUpdate::Finished {
        source: timed.source,
        fen: timed.fen.clone(),
        config: timed.config,
    };
    let search = LocalSync::Analyze(timed.clone());
    assert!(worker.sync(&search));
    let first = worker.revision;
    assert!(worker.sync(&LocalSync::Analyze(LocalRequest {
        infinite: true,
        ..timed
    })));
    let unlimited = worker.revision;
    assert!(worker.sync(&search));
    let current = worker.revision;
    assert_ne!(first, current);
    responses.send((first, result.clone())).unwrap();
    responses.send((unlimited, result.clone())).unwrap();
    responses.send((current, result.clone())).unwrap();
    notify.write_all(&[1, 1, 1]).unwrap();
    assert_eq!(worker.take().unwrap(), None, "reader consumes one wake");
    assert_eq!(
        worker.try_take().unwrap(),
        Some(result),
        "preview skips stale results"
    );
    assert!(
        worker.sync(&search),
        "terminal result permits an immediate retry"
    );
    assert_eq!(work.try_iter().count(), 4);
}

#[test]
fn idle_sync_skips_startup_and_a_failed_start_does_not_prevent_a_retry() {
    let mut slot = None;
    for target in [LocalSync::Idle, LocalSync::Inactive] {
        assert!(LocalWorker::sync_or_start(&mut slot, &target, || panic!("idle startup")).unwrap());
    }
    let search = LocalSync::Analyze(request());
    assert!(
        LocalWorker::sync_or_start(&mut slot, &search, || Err(io::Error::other("fixture")))
            .is_err()
    );
    assert!(slot.is_none());
    assert!(
        LocalWorker::sync_or_start(&mut slot, &search, || {
            LocalWorker::start(
                EnginePaths::in_dir(std::env::current_exe()?.join("missing")),
                || {},
            )
        })
        .unwrap()
    );
    assert!(
        LocalWorker::sync_or_start(&mut slot, &search, || panic!("duplicate startup")).unwrap()
    );
}
