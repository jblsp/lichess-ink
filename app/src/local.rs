//! Local UCI engine worker. One process is active at a time, searches are
//! bounded, and all blocking pipe I/O happens outside the event loop.

use crate::cloud::{CloudEval, EngineSource, LocalConfig, LocalRequest, LocalSync, LocalUpdate};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::AsRawFd,
    os::unix::{net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command as ProcessCommand, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const INFO_INTERVAL: Duration = Duration::from_millis(100);
// Generous startup budget for the single-core reader, including NNUE and hash init.
const INIT_TIMEOUT: Duration = Duration::from_secs(10);
const SEARCH_GRACE: Duration = Duration::from_secs(2);
const MAX_LINE: u64 = 8192;
const STOP_GRACE: Duration = Duration::from_millis(1200);
const CHANNEL_CAPACITY: usize = 64;
const RESULT_CAPACITY: usize = 16;
const ENGINE_NICE: i32 = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnginePaths {
    dir: PathBuf,
}

impl EnginePaths {
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

enum Message {
    Command(u64, LocalSync),
    Shutdown,
    Line { generation: u64, line: String },
    Exited { generation: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Init {
    Uci,
    Ready,
    Done,
}

#[derive(Clone)]
struct ParsedInfo {
    multipv: u8,
    depth: u32,
    nodes: u64,
    cp: Option<i32>,
    mate: Option<i32>,
    pv: String,
}

struct Process {
    source: EngineSource,
    config: LocalConfig,
    generation: u64,
    child: Child,
    stdin: ChildStdin,
    init: Init,
    searching: Option<LocalRequest>,
    stop_requested: bool,
    deadline: Option<Instant>,
    pending_info: bool,
    last_sent_at: Option<Instant>,
    info_lines: Vec<Option<ParsedInfo>>,
}

/// Asynchronous UCI worker for Clockwork and Stockfish 19 SmallNet.
pub struct LocalWorker {
    pub wake: UnixStream,
    target: LocalSync,
    // Search revision changes even when a new session returns to the same FEN.
    // Process generation is separate because a single child runs many searches.
    revision: u64,
    commands: SyncSender<Message>,
    results: Receiver<(u64, LocalUpdate)>,
    shutdown: Arc<AtomicBool>,
}

impl LocalWorker {
    /// An idle target needs no worker. The adapter supplies paths and its own
    /// wake mechanism only for the first search or after a worker is lost.
    pub fn sync_or_start(
        slot: &mut Option<Self>,
        target: &LocalSync,
        start: impl FnOnce() -> io::Result<Self>,
    ) -> io::Result<bool> {
        if Self::sync_existing(slot, target) {
            return Ok(true);
        }
        Ok(slot.insert(start()?).sync(target))
    }

    /// A full queue of engine output may drain without producing a UI wake.
    /// Dropping the worker signals shutdown independently of that queue.
    pub fn sync_existing(slot: &mut Option<Self>, target: &LocalSync) -> bool {
        if let Some(worker) = slot {
            if worker.sync(target) {
                return true;
            }
            *slot = None;
        }
        !matches!(target, LocalSync::Analyze(_))
    }

    pub fn start(paths: EnginePaths, wake_ui: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (wake, notify) = UnixStream::pair()?;
        notify.set_nonblocking(true)?;
        let (commands, work) = mpsc::sync_channel(CHANNEL_CAPACITY);
        let reader_commands = commands.clone();
        let (respond, results) = mpsc::sync_channel(RESULT_CAPACITY);
        let shutdown = Arc::new(AtomicBool::new(false));
        let cancelled = shutdown.clone();
        thread::Builder::new()
            .name("local-engine".into())
            .spawn(move || {
                Manager {
                    paths,
                    commands: reader_commands,
                    responses: respond,
                    revision: 0,
                    notify,
                    wake_ui: Box::new(wake_ui),
                    work,
                    process: None,
                    desired: None,
                    shutdown: cancelled,
                    generation: 0,
                }
                .run();
            })?;
        Ok(Self {
            wake,
            target: LocalSync::Inactive,
            revision: 0,
            commands,
            results,
            shutdown,
        })
    }

    /// Only accepted transitions count. Retry after a full queue, and resend
    /// even the same position after release.
    pub fn sync(&mut self, target: &LocalSync) -> bool {
        if self.target == *target
            || (self.target == LocalSync::Inactive && *target == LocalSync::Idle)
        {
            return true;
        }
        let next = self.revision.wrapping_add(1);
        if self
            .commands
            .try_send(Message::Command(next, target.clone()))
            .is_ok()
        {
            self.revision = next;
            self.target.clone_from(target);
            return true;
        }
        false
    }

    /// Blocking wake read plus one result, used by the Kobo event loop.
    pub fn take(&mut self) -> io::Result<Option<LocalUpdate>> {
        self.wake.read_exact(&mut [0])?;
        self.next_update(false)
    }

    /// Drain ready updates without touching the wake socket, used by the dev tools.
    pub fn try_take(&mut self) -> io::Result<Option<LocalUpdate>> {
        self.next_update(true)
    }

    fn next_update(&mut self, drain_stale: bool) -> io::Result<Option<LocalUpdate>> {
        loop {
            match self.results.try_recv() {
                Ok((revision, update)) if revision == self.revision => {
                    if !matches!(update, LocalUpdate::Info { .. }) {
                        // Retry can precede the next idle dispatch.
                        self.target = LocalSync::Idle;
                    }
                    return Ok(Some(update));
                }
                Ok(_) if drain_stale => continue,
                Ok(_) | Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "engine worker stopped",
                    ));
                }
            }
        }
    }
}

impl Drop for LocalWorker {
    fn drop(&mut self) {
        // A full command queue is already a wakeup. Dropping the result receiver
        // releases any pending terminal update. The manager owns child cleanup.
        self.shutdown.store(true, Ordering::Release);
        let _ = self.commands.try_send(Message::Shutdown);
    }
}

struct Manager {
    paths: EnginePaths,
    commands: SyncSender<Message>,
    responses: SyncSender<(u64, LocalUpdate)>,
    revision: u64,
    notify: UnixStream,
    wake_ui: Box<dyn Fn() + Send>,
    work: Receiver<Message>,
    process: Option<Process>,
    desired: Option<LocalRequest>,
    shutdown: Arc<AtomicBool>,
    generation: u64,
}

impl Manager {
    fn send_update(&mut self, update: LocalUpdate) -> bool {
        if self.responses.send((self.revision, update)).is_err() {
            return false;
        }
        self.notify_ui();
        true
    }

    fn notify_ui(&mut self) {
        let _ = self.notify.write(&[1]);
        (self.wake_ui)();
    }

    fn run(&mut self) {
        while !self.shutdown.load(Ordering::Acquire) {
            // Check the clock even with queued input. A noisy engine must not
            // postpone cancellation by keeping recv_timeout continuously ready.
            let message = if let Some(deadline) = self.process.as_ref().and_then(|p| p.deadline) {
                let now = Instant::now();
                if now >= deadline {
                    self.process_failed();
                    continue;
                }
                match self.work.recv_timeout(deadline - now) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                let Ok(message) = self.work.recv() else { break };
                message
            };
            match message {
                Message::Shutdown => break,
                Message::Command(revision, command) => {
                    self.revision = revision;
                    if !self.handle_command(command) {
                        break;
                    }
                }
                Message::Line { generation, line } => self.handle_line(generation, &line),
                Message::Exited { generation } => self.handle_exit(generation),
            }
        }
        self.terminate_process();
    }

    fn handle_command(&mut self, command: LocalSync) -> bool {
        match command {
            LocalSync::Analyze(request) => self.analyze(request),
            LocalSync::Idle => {
                self.desired = None;
                self.request_stop();
                true
            }
            LocalSync::Inactive => {
                self.desired = None;
                self.terminate_process();
                true
            }
        }
    }

    fn analyze(&mut self, request: LocalRequest) -> bool {
        if self
            .process
            .as_ref()
            .is_some_and(|p| p.source != request.source || p.config != request.config)
        {
            self.terminate_process();
        }
        self.desired = Some(request);
        self.resume_desired()
    }

    // desired is the newest queued search. Only the process owns the running one.
    fn resume_desired(&mut self) -> bool {
        let Some(next) = &self.desired else {
            return true;
        };
        let Some(process) = self.process.as_ref() else {
            if !self.spawn(next.source, next.config) {
                let target = self.desired.take().unwrap();
                return self.fail(target);
            }
            return true;
        };
        if process.init == Init::Done && !process.stop_requested {
            match &process.searching {
                Some(current) if current == next => self.desired = None,
                Some(_) => self.request_stop(),
                None => {
                    let target = self.desired.take().unwrap();
                    self.start_search(target);
                }
            }
        }
        true
    }

    fn request_stop(&mut self) {
        let should_stop = self
            .process
            .as_mut()
            .filter(|process| process.searching.is_some() && !process.stop_requested)
            .map(|process| {
                process.stop_requested = true;
                process.deadline = Some(Instant::now() + STOP_GRACE);
            })
            .is_some();
        if should_stop && !self.write_line("stop") {
            self.process_failed();
        }
    }

    fn spawn(&mut self, source: EngineSource, config: LocalConfig) -> bool {
        self.terminate_process();
        let Some(name) = source.binary_name() else {
            return false;
        };
        let Ok(dir) = std::fs::canonicalize(&self.paths.dir) else {
            return false;
        };
        let binary = dir.join(name);
        let mut command = ProcessCommand::new(binary);
        command
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: pre_exec only performs async-signal-safe libc calls.
        unsafe {
            command.pre_exec(|| {
                #[cfg(target_os = "linux")]
                {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                }
                libc::setpriority(libc::PRIO_PROCESS, 0, ENGINE_NICE);
                Ok(())
            });
        }
        let Ok(child) = command.spawn() else {
            return false;
        };
        let generation = self.generation.wrapping_add(1);
        let commands = self.commands.clone();
        let Some((child, stdin)) = connect_reader(child, |stdout| {
            thread::Builder::new()
                .name("engine-reader".into())
                .spawn(move || read_lines(stdout, commands, generation))
        }) else {
            return false;
        };
        self.generation = generation;
        self.process = Some(Process {
            source,
            config,
            generation,
            child,
            stdin,
            init: Init::Uci,
            searching: None,
            stop_requested: false,
            deadline: Some(Instant::now() + INIT_TIMEOUT),
            pending_info: false,
            last_sent_at: None,
            info_lines: Vec::new(),
        });
        if !self.write_line("uci") {
            self.terminate_process();
            return false;
        }
        true
    }

    fn terminate_process(&mut self) {
        if let Some(process) = self.process.take() {
            kill_and_reap(process.child);
            // The detached reader may still have messages in the work queue.
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn write_line(&mut self, line: &str) -> bool {
        let Some(process) = self.process.as_mut() else {
            return false;
        };
        writeln!(process.stdin, "{line}")
            .and_then(|()| process.stdin.flush())
            .is_ok()
    }

    fn fail(&mut self, target: LocalRequest) -> bool {
        self.send_update(LocalUpdate::Failed {
            source: target.source,
            fen: target.fen,
            config: target.config,
        })
    }

    fn process_failed(&mut self) {
        let Some(process) = self.process.as_mut() else {
            return;
        };
        let stopping = process.stop_requested;
        let running = process.searching.take();
        self.terminate_process();
        if stopping {
            // The stopped search was already cancelled. The latest queued
            // position still needs to run, even if it equals the original.
            self.resume_desired();
        } else if let Some(target) = running.or_else(|| self.desired.take()) {
            self.fail(target);
        }
    }

    fn handle_line(&mut self, generation: u64, line: &str) {
        let Some(process) = self
            .process
            .as_mut()
            .filter(|process| process.generation == generation)
        else {
            return;
        };
        match process.init {
            Init::Uci if line == "uciok" => {
                process.init = Init::Ready;
                process.deadline = Some(Instant::now() + INIT_TIMEOUT);
                let config = process.config;
                for option in [
                    format!("setoption name Threads value {}", config.threads),
                    format!("setoption name Hash value {}", config.hash_mb),
                    format!("setoption name MultiPV value {}", config.multipv),
                    "isready".to_owned(),
                ] {
                    if !self.write_line(&option) {
                        self.process_failed();
                        return;
                    }
                }
            }
            Init::Ready if line == "readyok" => {
                process.init = Init::Done;
                process.deadline = None;
                self.resume_desired();
            }
            Init::Done => {
                if line.starts_with("info ") {
                    self.handle_info(line);
                } else if line.starts_with("bestmove") {
                    self.handle_bestmove();
                }
            }
            _ => {}
        }
    }

    fn handle_info(&mut self, line: &str) {
        let Some(process) = self
            .process
            .as_mut()
            .filter(|p| p.searching.is_some() && !p.stop_requested)
        else {
            return;
        };
        let Some(parsed) = parse_info(line) else {
            return;
        };
        let Some(slot) = process.info_lines.get_mut(usize::from(parsed.multipv - 1)) else {
            return;
        };
        if slot.as_ref().is_some_and(|old| old.depth > parsed.depth) {
            return;
        }
        *slot = Some(parsed);
        process.pending_info = true;
        if process
            .last_sent_at
            .is_none_or(|at| at.elapsed() >= INFO_INTERVAL)
        {
            self.publish_info(false);
        }
    }

    fn publish_info(&mut self, final_update: bool) {
        let Some(process) = self.process.as_mut() else {
            return;
        };
        let Some(target) = process.searching.as_ref() else {
            return;
        };
        if !process.pending_info || process.stop_requested || process.info_lines[0].is_none() {
            return;
        }
        // Assemble and convert to SAN only for the first, throttled and last
        // updates. MultiPV lines between frames replace their raw slots.
        let mut nodes = 0;
        let mut depth = 0;
        let lines: Vec<_> = process
            .info_lines
            .iter()
            .flatten()
            .map(|info| {
                nodes = nodes.max(info.nodes);
                depth = depth.max(info.depth);
                (info.cp, info.mate, info.pv.clone())
            })
            .collect();
        let Some(eval) = CloudEval::from_uci_lines(&target.fen, depth, nodes, &lines) else {
            return;
        };
        let update = LocalUpdate::Info {
            source: target.source,
            fen: target.fen.clone(),
            config: target.config,
            eval: Arc::new(eval),
        };
        // Never wait on a full UI queue while the search deadline is active.
        // Once bestmove arrives, preserve the final update before Finished.
        if final_update {
            if self.responses.send((self.revision, update)).is_err() {
                return;
            }
        } else if self.responses.try_send((self.revision, update)).is_err() {
            return;
        }
        process.pending_info = false;
        process.last_sent_at = Some(Instant::now());
        self.notify_ui();
    }

    fn handle_bestmove(&mut self) {
        self.publish_info(true);
        let Some(process) = self.process.as_mut() else {
            return;
        };
        let Some(target) = process.searching.take() else {
            return;
        };
        process.deadline = None;
        if std::mem::take(&mut process.stop_requested) {
            self.resume_desired();
        } else if process.last_sent_at.is_some() {
            self.send_update(LocalUpdate::Finished {
                source: target.source,
                fen: target.fen,
                config: target.config,
            });
        } else {
            self.fail(target);
        }
    }

    fn start_search(&mut self, request: LocalRequest) {
        let Some(process) = self.process.as_mut() else {
            return;
        };
        debug_assert!(
            process.init == Init::Done
                && process.source == request.source
                && process.config == request.config
        );
        process.deadline = (!request.infinite).then(|| {
            Instant::now()
                + Duration::from_millis(u64::from(request.config.movetime_ms))
                + SEARCH_GRACE
        });
        process.pending_info = false;
        process.last_sent_at = None;
        process.info_lines = vec![None; usize::from(request.config.multipv.max(1))];
        let go = if request.infinite {
            "go infinite".to_owned()
        } else {
            format!("go movetime {}", request.config.movetime_ms)
        };
        let commands = [format!("position fen {}", request.fen), go];
        process.searching = Some(request);
        for command in commands {
            if !self.write_line(&command) {
                self.process_failed();
                return;
            }
        }
    }

    fn handle_exit(&mut self, generation: u64) {
        if self
            .process
            .as_ref()
            .is_some_and(|p| p.generation == generation)
        {
            // EOF is not proof of exit. Kill a live child before waiting.
            self.process_failed();
        }
    }
}

fn kill_and_reap(mut child: Child) {
    let _ = child.kill();
    let end = Instant::now() + Duration::from_millis(100);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= end {
            // A child stuck in kernel I/O can delay SIGKILL. Keep the manager
            // available while a reaper waits for that exceptional case.
            let _ = thread::Builder::new()
                .name("engine-reaper".into())
                .spawn(move || child.wait());
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn nonblocking(stdin: &ChildStdin) -> bool {
    // UCI commands are small. If the engine stops consuming them, treat
    // backpressure as a failed transport rather than wedging the manager.
    let fd = stdin.as_raw_fd();
    // SAFETY: stdin owns the live descriptor for both flag operations.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) >= 0
    }
}

fn connect_reader(
    mut child: Child,
    spawn: impl FnOnce(ChildStdout) -> io::Result<JoinHandle<()>>,
) -> Option<(Child, ChildStdin)> {
    // Detach on success: joining could deadlock if the reader is blocked
    // sending into the full work channel that only this manager drains.
    if let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take())
        && nonblocking(&stdin)
        && spawn(stdout).is_ok()
    {
        return Some((child, stdin));
    }
    kill_and_reap(child);
    None
}

fn read_lines(stdout: impl Read, commands: SyncSender<Message>, generation: u64) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.by_ref().take(MAX_LINE + 1).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(n) if n as u64 > MAX_LINE => break,
            Ok(_) => {
                let text = line.trim_end_matches(['\r', '\n']).to_owned();
                if commands
                    .send(Message::Line {
                        generation,
                        line: text,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
    let _ = commands.send(Message::Exited { generation });
}

fn parse_info(line: &str) -> Option<ParsedInfo> {
    if line.contains(" lowerbound") || line.contains(" upperbound") {
        return None;
    }
    let mut tokens = line.split_whitespace();
    if tokens.next()? != "info" {
        return None;
    }
    let mut multipv = 1;
    let mut depth = None;
    let mut cp = None;
    let mut mate = None;
    let mut nodes = 0;
    let mut pv = None;
    while let Some(token) = tokens.next() {
        match token {
            "depth" => depth = tokens.next()?.parse::<u32>().ok(),
            "multipv" => multipv = tokens.next()?.parse::<u8>().ok()?,
            "nodes" => nodes = tokens.next()?.parse::<u64>().unwrap_or(0),
            "score" => match tokens.next()? {
                "cp" => cp = Some(tokens.next()?.parse::<i32>().ok()?),
                "mate" => mate = Some(tokens.next()?.parse::<i32>().ok()?),
                _ => return None,
            },
            "pv" => {
                let rest: Vec<&str> = tokens.collect();
                if rest.is_empty() {
                    return None;
                }
                pv = Some(rest.join(" "));
                break;
            }
            _ => {}
        }
    }
    if multipv == 0 || cp == Some(i32::MIN) || mate == Some(i32::MIN) {
        return None;
    }
    Some(ParsedInfo {
        multipv,
        depth: depth?,
        nodes,
        cp,
        mate,
        pv: pv?,
    })
}

#[cfg(test)]
mod tests;
