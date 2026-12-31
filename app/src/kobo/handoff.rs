//! A single-threaded supervisor owns the return image, not the UI process.
//! Keep Sickel enabled. If a heartbeat fails, end the session and resume the
//! same Nickel instance; never restart the reader or change system settings.
use super::{panel::Panel, touch::Input};
use lichess_ink::Screen;
use std::fs;
use std::io::{self, Error, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HEARTBEAT: Duration = Duration::from_secs(2);
const SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGHUP, libc::SIGINT];
static CANCEL: AtomicBool = AtomicBool::new(false);

/// Only a live event loop reports progress. Cap an idle poll at the next
/// report without forcing a redraw or restarting an animation deadline.
pub(super) struct Progress(Instant);

impl Progress {
    pub(super) fn new() -> Self {
        Self(Instant::now())
    }

    pub(super) fn wait(&mut self, mut guard: &UnixStream, now: Instant) -> io::Result<Duration> {
        if now >= self.0 {
            guard.write_all(&[1])?;
            self.0 = now + HEARTBEAT;
        }
        Ok(self.0.saturating_duration_since(now))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Exit {
    Quit,
    Sleep,
    PowerOff,
}

extern "C" fn cancel(_: libc::c_int) {
    CANCEL.store(true, Ordering::Relaxed);
}

fn ping() -> io::Result<()> {
    let mut command = Command::new("/bin/dbus-send");
    command
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=800",
            "--dest=com.kobo.watchdog.Sickel",
            "/",
            "com.kobo.watchdog.Sickel.Ping",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // Bound connection setup too, not just the wait for the method reply.
    // SAFETY: alarm is async-signal-safe; this runs only in the helper.
    unsafe {
        command.pre_exec(|| {
            libc::alarm(2);
            Ok(())
        });
    }
    let result = command.status()?;
    if !result.success() {
        return Err(Error::other(format!("Sickel heartbeat failed: {result}")));
    }
    Ok(())
}

struct Nickel {
    pid: libc::pid_t,
    started: u64,
    paused: bool,
}

fn identity(pid: libc::pid_t) -> io::Result<(u64, char)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    process_state(&stat)
}

fn process_state(stat: &str) -> io::Result<(u64, char)> {
    let invalid = || Error::other("Nickel identity unavailable");
    let (name, fields) = stat.split_once(") ").ok_or_else(invalid)?;
    if !name.ends_with("(nickel") {
        return Err(invalid());
    }
    // State and start time are fields 3 and 22 in proc_pid_stat(5).
    let mut fields = fields.split_whitespace();
    let state = fields
        .next()
        .and_then(|s| s.chars().next())
        .ok_or_else(invalid)?;
    let started = fields
        .nth(18)
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    Ok((started, state))
}

fn signal(pid: libc::pid_t, sig: libc::c_int) -> io::Result<()> {
    assert!(pid > 1);
    // SAFETY: positive pid targets only the selected process, never a group.
    if unsafe { libc::kill(pid, sig) } == -1 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Nickel {
    fn find() -> io::Result<Self> {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none_or(|s| s.is_empty()) {
            return Err(Error::other("missing Nickel session bus"));
        }
        if fs::exists("/usr/local/Kobo/imageformats/libnm.so.failsafe")? {
            return Err(Error::other(
                "NickelMenu is still starting; try again after startup",
            ));
        }
        let result = Command::new("/bin/pidof").arg("nickel").output()?;
        let pid = std::str::from_utf8(&result.stdout)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .filter(|&pid| pid > 1 && result.status.success())
            .ok_or_else(|| Error::other("expected exactly one running Nickel"))?;
        let (started, _) = identity(pid)?;
        Ok(Self {
            pid,
            started,
            paused: false,
        })
    }

    fn state(&self) -> io::Result<char> {
        let (started, state) = identity(self.pid)?;
        if started != self.started {
            return Err(Error::other("Nickel instance changed"));
        }
        Ok(state)
    }

    fn pause(&mut self) -> io::Result<()> {
        if !matches!(self.state()?, 'S' | 'R' | 'D') || CANCEL.load(Ordering::Relaxed) {
            return Err(Error::other("Nickel is not ready for handoff"));
        }
        signal(self.pid, libc::SIGSTOP)?;
        self.paused = true;
        let deadline = Instant::now() + Duration::from_millis(300);
        while self.state()? != 'T' {
            if Instant::now() >= deadline {
                return Err(Error::other("Nickel did not stop"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        diagnostic!("Nickel paused; exclusive display");
        Ok(())
    }

    fn resume(&mut self) -> io::Result<()> {
        if self.paused {
            self.state()?;
            signal(self.pid, libc::SIGCONT)?;
            self.paused = false;
            diagnostic!("Nickel resumed");
        }
        Ok(())
    }
}

impl Drop for Nickel {
    fn drop(&mut self) {
        if let Err(_err) = self.resume() {
            diagnostic!("Nickel recovery failed: {:?}", _err.kind());
        }
    }
}

// EOF wakes the supervisor on normal return, panic or a fatal signal.
// Heartbeats keep the watchdog alive independently of any blocked driver call.
fn watch(
    mut life: &UnixStream,
    interval: Duration,
    mut heartbeat: impl FnMut() -> io::Result<()>,
    now: impl Fn() -> Instant,
) -> io::Result<()> {
    let mut last_progress = now();
    let mut next_ping = last_progress + interval;
    let mut fd = libc::pollfd {
        fd: life.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        if CANCEL.load(Ordering::Relaxed) {
            return Err(Error::other("termination signal"));
        }
        let current = now();
        // Conservative development limit. Keeping Sickel alive alone would
        // hide a wedged driver or shutdown path while Nickel stays suspended.
        let expires = last_progress + interval * 5;
        if current >= expires {
            return Err(Error::new(io::ErrorKind::TimedOut, "UI stalled"));
        }
        if current >= next_ping {
            heartbeat()?;
            next_ping = now() + interval;
        }
        let ms = next_ping
            .min(expires)
            .saturating_duration_since(now())
            .as_millis()
            .max(1) as i32;
        // SAFETY: the socket outlives this single poll descriptor.
        match unsafe { libc::poll(&mut fd, 1, ms) } {
            -1 => return Err(Error::last_os_error()),
            0 => {}
            _ => {
                let mut message = [0; 32];
                if life.read(&mut message)? == 0 {
                    return Ok(());
                }
                last_progress = now();
            }
        }
    }
}

// Before fork, capture is read-only. After supervisor loss the UI may already
// have worker threads, so its last-resort restore cannot safely fork a helper.
fn bounded_panel_io<T: Send + 'static>(
    timeout: Duration,
    operation: impl FnOnce(Instant) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    use std::sync::mpsc;
    let deadline = Instant::now() + timeout;
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = std::thread::Builder::new()
        .name("panel-io".into())
        .spawn(move || {
            let _ = tx.send(operation(deadline));
        })?;
    let result = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
        return Err(Error::new(io::ErrorKind::TimedOut, "panel I/O stalled"));
    }
    // The supervisor must be single-threaded at fork, including on fast reads.
    worker
        .join()
        .map_err(|_| Error::other("panel I/O panicked"))?;
    result.map_err(|_| Error::other("panel I/O unavailable"))?
}

pub(super) fn run(
    screen: Screen,
    saved: Vec<u8>,
    mut input: Input,
    ui: impl FnOnce(&mut Panel, &UnixStream, Input) -> io::Result<Exit>,
) -> io::Result<()> {
    diagnostic!("Checking Nickel identity and watchdog");
    let mut nickel = Nickel::find()?;
    let (guard, client) = UnixStream::pair()?;
    client.set_nonblocking(true)?;
    ping()?;
    diagnostic!("Sickel heartbeat confirmed");
    #[cfg(feature = "development")]
    super::diagnostics::checkpoint();
    for sig in SIGNALS {
        // SAFETY: handler performs only a lock-free atomic store. This is
        // installed once before starting any worker or pausing Nickel.
        if unsafe { libc::signal(sig, cancel as *const () as _) } == libc::SIG_ERR {
            return Err(Error::last_os_error());
        }
    }
    // The watchdog check itself can take time. Until this last check Nickel
    // must still receive any finger/key activity that cancels the takeover.
    if input.activity(Duration::ZERO)? {
        diagnostic!("Launch cancelled during handoff");
        return Ok(());
    }
    input.grab()?;
    nickel.pause()?;
    let mut panel = bounded_panel_io(HEARTBEAT, move |_| Panel::open(screen, saved))?;
    if CANCEL.load(Ordering::Relaxed) || nickel.state()? != 'T' {
        return Err(Error::other("handoff cancelled during snapshot"));
    }
    // SAFETY: this standalone ARM program is still single-threaded. Fork
    // before starting I/O; the original 8 MiB snapshot stays copy-on-write.
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(Error::last_os_error());
    }
    if child == 0 {
        drop(guard);
        // The supervisor owns recovery. Its signal flag is a private copy
        // after fork, so a UI-only termination must actually end the child.
        for sig in SIGNALS {
            // SAFETY: single-threaded fork child. Do not unwind inherited guards.
            unsafe {
                if libc::signal(sig, libc::SIG_DFL) == libc::SIG_ERR {
                    libc::_exit(1);
                }
            }
        }
        if CANCEL.load(Ordering::Relaxed) {
            // SAFETY: cancellation may have arrived before resetting the handlers.
            unsafe { libc::_exit(1) }
        }
        // Never unwind through the supervisor's copy of the recovery guard.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ui(&mut panel, &client, input)
        }));
        #[cfg(feature = "development")]
        panel.summary();
        let code = match result {
            Ok(Ok(Exit::Quit)) => 0,
            Ok(Ok(Exit::Sleep)) => 2,
            Ok(Ok(Exit::PowerOff)) => 3,
            Ok(Err(_err)) => {
                diagnostic!("Session failed: {:?}", _err.kind());
                1
            }
            Err(_) => {
                diagnostic!("Session panicked");
                1
            }
        };
        // If the supervisor disappeared, this process still has the image
        // and original Nickel identity. Normally only the supervisor restores.
        if supervisor_lost((&client).read(&mut [0])) && matches!(nickel.state(), Ok('T')) {
            let _restored = bounded_panel_io(HEARTBEAT, move |until| panel.restore(until));
            drop(nickel);
            diagnostic!(
                "Supervisor lost; emergency restore: {:?}",
                _restored.as_ref().map_err(Error::kind)
            );
            #[cfg(feature = "development")]
            if !_restored.is_err_and(|err| err.kind() == io::ErrorKind::TimedOut) {
                super::diagnostics::checkpoint();
            }
        }
        // SAFETY: skip inherited destructors; the OS closes the UI's fds.
        unsafe { libc::_exit(code) }
    }
    // Release the supervisor's inherited input fds immediately so the
    // touchscreen grab ends with the UI process, before Nickel resumes.
    drop(input);
    drop(ui);
    drop(client);
    let result = watch(
        &guard,
        HEARTBEAT,
        || {
            #[cfg(feature = "development")]
            super::diagnostics::collect();
            if nickel.state()? != 'T' {
                return Err(Error::other("Nickel resumed during session"));
            }
            ping()
        },
        Instant::now,
    );
    if let Err(_err) = &result {
        diagnostic!("Supervisor ending session: {:?}", _err.kind());
        // Still our unreaped child: the pid cannot have been reused.
        let _ = signal(child, libc::SIGKILL);
    }
    let exit = reap(child);
    #[cfg(feature = "development")]
    super::diagnostics::collect();
    let restored = if matches!(nickel.state(), Ok('T')) {
        let until = Instant::now() + HEARTBEAT;
        bounded_recovery(|| panel.restore(until))
    } else {
        Err(Error::other("lost display ownership"))
    };
    diagnostic!(
        "UI exit: {:?}; Nickel restore submission: {:?}; physical completion unverified",
        exit.as_ref().map_err(Error::kind),
        restored.as_ref().map_err(Error::kind)
    );
    if result.is_ok() && matches!(&exit, Ok(Exit::PowerOff)) {
        diagnostic!("Shutdown: poweroff requested");
        if let Err(err) = power_off(&mut nickel) {
            diagnostic!("Power off failed: {:?}", err.kind());
            nickel.resume()?;
            return Err(err);
        }
        return Ok(());
    }
    // A short power press queued KEY_POWER on Nickel's grabbed input fd while
    // it was stopped. Resuming it lets PowerKeyFilter put the reader to sleep
    // through Kobo's normal suspend path.
    nickel.resume()?;
    result?;
    restored?;
    match exit? {
        Exit::Quit | Exit::Sleep => Ok(()),
        Exit::PowerOff => unreachable!("power off handled before resume"),
    }
}

// A stalled framebuffer driver can also stall restoration. Run recovery
// operations in short-lived helpers so the supervisor can always resume Nickel.
fn bounded_recovery(operation: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    // SAFETY: only called by the single-threaded supervisor after the UI exits.
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(Error::last_os_error());
    }
    if child == 0 {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation));
        let status = match result {
            Ok(Ok(())) => 0,
            Ok(Err(_err)) => {
                diagnostic!("Recovery operation failed: {:?}", _err.kind());
                1
            }
            Err(_) => 1,
        };
        // SAFETY: never run the inherited Nickel destructor.
        unsafe { libc::_exit(status) }
    }
    wait_for_helper(child, HEARTBEAT)
}

fn wait_for_helper(child: libc::pid_t, timeout: Duration) -> io::Result<()> {
    match wait_for_exit(child, timeout) {
        Ok(Exit::Quit) => Ok(()),
        Ok(_) => Err(Error::other("unexpected recovery exit status")),
        Err(err) => {
            if err.kind() == io::ErrorKind::TimedOut {
                // Only a timeout leaves an unreaped child with a known identity.
                let _ = signal(child, libc::SIGKILL);
                let _ = reap(child);
            }
            Err(err)
        }
    }
}

fn power_off(nickel: &mut Nickel) -> io::Result<()> {
    // exec keeps the helper pid under the supervisor's deadline, including
    // while sync is waiting for storage. Leave the resume guard armed on error.
    let _ = bounded_recovery(|| {
        Err(Command::new("/usr/local/Kobo/pickel")
            .arg("disable.rtc.alarm")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .exec())
    });
    ping()?;
    // Keep recovery details in the parent as well if the helper times out.
    #[cfg(feature = "development")]
    super::diagnostics::collect();
    bounded_recovery(|| {
        #[cfg(feature = "development")]
        super::diagnostics::checkpoint();
        // SAFETY: sync(2) flushes filesystems before the kernel is halted.
        unsafe { libc::sync() };
        Err(Command::new("/sbin/poweroff")
            .arg("-f")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .exec())
    })?;
    nickel.paused = false;
    Ok(())
}

fn supervisor_lost(result: io::Result<usize>) -> bool {
    match result {
        Ok(0) => true,
        Err(err) => matches!(
            err.kind(),
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
        ),
        _ => false,
    }
}

fn reap(child: libc::pid_t) -> io::Result<Exit> {
    wait_for_exit(child, Duration::from_millis(250))
}

fn wait_for_exit(child: libc::pid_t, timeout: Duration) -> io::Result<Exit> {
    let deadline = Instant::now() + timeout;
    let mut status = 0;
    loop {
        // SAFETY: wait only for our child. Never hold Nickel stopped waiting
        // for a wedged driver to release a killed process.
        match unsafe { libc::waitpid(child, &mut status, libc::WNOHANG) } {
            -1 => {
                let err = Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(err);
                }
            }
            0 => {}
            _ => return exit_status(status),
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                io::ErrorKind::TimedOut,
                "child did not exit in time",
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn exit_status(status: libc::c_int) -> io::Result<Exit> {
    if status & 0x7f != 0 {
        return Err(Error::other(format!("abnormal UI wait status {status}")));
    }
    match (status >> 8) & 0xff {
        0 => Ok(Exit::Quit),
        2 => Ok(Exit::Sleep),
        3 => Ok(Exit::PowerOff),
        code => Err(Error::other(format!("UI exited with status {code}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_reset_or_aborted_supervisor_counts_as_lost() {
        assert!(supervisor_lost(Ok(0)));
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::BrokenPipe,
        ] {
            assert!(supervisor_lost(Err(Error::from(kind))), "{kind:?}");
        }
        assert!(!supervisor_lost(Ok(1)));
        assert!(!supervisor_lost(Err(Error::from(
            io::ErrorKind::WouldBlock
        ))));
    }

    #[test]
    fn distinguishes_stopped_nickel_from_a_reused_pid() {
        let stat = "345 (nickel) T 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 9 0 54231 123 0";
        assert_eq!(process_state(stat).unwrap(), (54231, 'T'));
        assert!(process_state(&stat.replace("nickel", "other")).is_err());
        assert!(process_state("345 (nickel) S 1").is_err());
    }

    #[test]
    fn lost_ui_and_heartbeat_failure_wake_the_supervisor() {
        let (guard, ui) = UnixStream::pair().unwrap();
        let start = std::cell::Cell::new(Instant::now());
        let error = watch(
            &guard,
            HEARTBEAT,
            || Err(Error::from(io::ErrorKind::ConnectionRefused)),
            || start.replace(start.get() + HEARTBEAT),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
        drop(ui);
        watch(&guard, HEARTBEAT, || panic!("UI has exited"), Instant::now).unwrap();
    }

    #[test]
    fn open_socket_without_progress_expires_but_idle_ui_keeps_running() {
        let (guard, ui) = UnixStream::pair().unwrap();
        // Advance a full tick before each poll. No wall-clock interleaving
        // between socket reports and timeout handling affects the outcome.
        let clock = std::cell::Cell::new(Instant::now());
        let now = || {
            let time = clock.get();
            clock.set(time + HEARTBEAT);
            time
        };
        let err = watch(&guard, HEARTBEAT, || Ok(()), now).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);

        let mut ui = Some(ui);
        let mut progress = Progress::new();
        let mut beats = 0;
        watch(
            &guard,
            HEARTBEAT,
            || {
                beats += 1;
                if beats == 8 {
                    ui.take();
                } else {
                    assert_eq!(progress.wait(ui.as_ref().unwrap(), clock.get())?, HEARTBEAT);
                }
                Ok(())
            },
            now,
        )
        .unwrap();
        assert_eq!(beats, 8);
    }

    #[test]
    fn panel_timeout_returns_while_the_driver_is_still_blocked() {
        let (release, blocked) = std::sync::mpsc::channel();
        let (done, finished) = std::sync::mpsc::channel();
        let result = bounded_panel_io(Duration::from_millis(10), move |until| {
            blocked.recv_timeout(Duration::from_secs(2)).unwrap();
            done.send(Instant::now() >= until).unwrap();
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        release.send(()).unwrap();
        assert!(finished.recv_timeout(Duration::from_secs(2)).unwrap());
        assert_eq!(bounded_panel_io(HEARTBEAT, |_| Ok(42)).unwrap(), 42);
        let error = bounded_panel_io(HEARTBEAT, |_| Err::<(), _>(Error::other("bad mode")));
        assert_eq!(error.unwrap_err().to_string(), "bad mode");
    }

    #[test]
    fn stalled_restore_helper_is_killed_and_reaped() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let err = wait_for_helper(child.id() as _, Duration::from_millis(10)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(child.wait().unwrap_err().raw_os_error(), Some(libc::ECHILD));
    }

    #[test]
    fn exit_status_distinguishes_power_actions_from_failures() {
        assert_eq!(exit_status(0).unwrap(), Exit::Quit);
        assert_eq!(exit_status(2 << 8).unwrap(), Exit::Sleep);
        assert_eq!(exit_status(3 << 8).unwrap(), Exit::PowerOff);
        assert!(exit_status(1 << 8).is_err());
        assert!(exit_status(libc::SIGKILL).is_err());
    }

    #[test]
    fn stopped_child_resumes_and_crash_is_distinguishable_from_success() {
        use std::io::Write;
        let mut child = Command::new("/bin/sh")
            .args(["-c", r#"read line && test "$line" = resumed"#])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        signal(pid, libc::SIGSTOP).unwrap();
        let mut status = 0;
        // SAFETY: wait for this test's child to enter the stopped state.
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) },
            pid
        );
        assert!(libc::WIFSTOPPED(status));
        writeln!(child.stdin.take().unwrap(), "resumed").unwrap();
        signal(pid, libc::SIGCONT).unwrap();
        assert!(child.wait().unwrap().success());

        let mut crashed = Command::new("/bin/sh")
            .args(["-c", "read line"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        crashed.kill().unwrap();
        assert!(reap(crashed.id() as libc::pid_t).is_err());
        assert_eq!(
            crashed.wait().unwrap_err().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
}
