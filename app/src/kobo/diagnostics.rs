//! The supervisor owns the log. A nonblocking socket pair survives the UI
//! and recovery forks, so input never waits for storage, and a crashed UI's
//! already delivered messages are still available after Nickel resumes.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const LIMIT: usize = 64 * 1024;
const LINE: usize = 256;
const OMITTED: &[u8] = b"... events omitted ...\n";
static SESSION: OnceLock<Session> = OnceLock::new();

struct Session {
    start: Instant,
    sender: UnixDatagram,
    log: Mutex<Log>,
}

struct Log {
    receiver: UnixDatagram,
    file: File,
    offset: usize,
    bytes: Vec<u8>,
}

impl Session {
    fn open(dir: &Path) -> io::Result<Self> {
        let start = Instant::now();
        let (sender, receiver) = UnixDatagram::pair()?;
        sender.set_nonblocking(true)?;
        receiver.set_nonblocking(true)?;
        let path = dir.join("launch.log");
        let mut options = OpenOptions::new();
        options
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let file = match path.symlink_metadata() {
            Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidInput.into()),
            // Keep existing bytes on failed rotation, including after multiple relaunches.
            Ok(_) if fs::rename(&path, dir.join("previous.log")).is_err() => options.open(path)?,
            Ok(_) => options.create_new(true).open(path)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                options.create_new(true).open(path)?
            }
            Err(err) => return Err(err),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > (LIMIT - LINE * 2) as u64 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let offset = meta.len() as usize;
        Ok(Self {
            start,
            sender,
            log: Mutex::new(Log {
                receiver,
                file,
                offset,
                bytes: Vec::with_capacity(LIMIT - offset),
            }),
        })
    }

    fn send(&self, message: std::fmt::Arguments<'_>) {
        let mut line = [0; LINE];
        let mut buf = &mut line[..];
        if writeln!(buf, "+{}ms {message}", self.start.elapsed().as_millis()).is_ok() {
            let len = LINE - buf.len();
            let _ = self.sender.send(&line[..len]);
        }
    }
}

impl Log {
    fn collect(&mut self) {
        let mut line = [0; LINE];
        // Bound work per heartbeat even if a worker floods the socket.
        for _ in 0..256 {
            let Ok(n) = self.receiver.recv(&mut line) else {
                break;
            };
            let limit = LIMIT - self.offset;
            if self.bytes.len() + n > limit {
                // Keep startup plus recent events, always cutting at a line boundary.
                let keep = (limit / 2).min(limit - OMITTED.len() - n);
                let cut = self.bytes[..keep].iter().rposition(|&b| b == b'\n');
                self.bytes.truncate(cut.map_or(0, |i| i + 1));
                self.bytes.extend_from_slice(OMITTED);
            }
            self.bytes.extend_from_slice(&line[..n]);
        }
    }

    fn checkpoint(&mut self) {
        self.collect();
        // Fixed offsets also bound partial or repeated writes after a failed
        // poweroff. Never propagate a storage failure into handoff or recovery.
        if self
            .file
            .write_all_at(&self.bytes, self.offset as u64)
            .is_ok()
        {
            let _ = self.file.set_len((self.offset + self.bytes.len()) as u64);
        }
    }
}

pub(super) fn start() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else { return };
    let Ok(session) = Session::open(dir) else {
        return;
    };
    if SESSION.set(session).is_ok() {
        diagnostic!("Lichess Ink development version={}", env!("INK_VERSION"));
        checkpoint();
    }
}

pub(super) fn record(message: std::fmt::Arguments<'_>) {
    if let Some(session) = SESSION.get() {
        session.send(message);
    }
}

pub(super) fn collect() {
    if let Some(session) = SESSION.get()
        && let Ok(mut log) = session.log.try_lock()
    {
        log.collect();
    }
}

pub(super) fn checkpoint() {
    if let Some(session) = SESSION.get()
        && let Ok(mut log) = session.log.try_lock()
    {
        log.checkpoint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ink-log-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn a_full_queue_or_failed_write_cannot_block_or_abort_the_ui() {
        let dir = fixture("failed");
        let session = Session::open(&dir).unwrap();
        let path = dir.join("launch.log");
        let mut log = session.log.lock().unwrap();
        log.file = File::open(&path).unwrap(); // Read-only even when tested as root.
        for n in 0..4096 {
            session.send(format_args!("diagnostic {n}"));
        }
        log.checkpoint();
        assert!(!log.bytes.is_empty());
        assert!(fs::read(&path).unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn latest_events_and_shutdown_fit_after_overflow_and_repeated_checkpoints() {
        let dir = fixture("limit");
        let path = dir.join("launch.log");
        // An existing directory makes rotation fail on any host.
        fs::create_dir(dir.join("previous.log")).unwrap();
        let mut line = [b'x'; LINE];
        line[LINE - 1] = b'\n';
        for offset in [0, LIMIT - 2 * LINE] {
            fs::write(&path, vec![b'p'; offset]).unwrap();
            let session = Session::open(&dir).unwrap();
            let mut log = session.log.lock().unwrap();
            for _ in 0..(LIMIT - offset) / LINE {
                session.sender.send(&line).unwrap();
                log.collect();
            }
            log.checkpoint();
            assert_eq!(fs::metadata(&path).unwrap().len(), LIMIT as u64);
            session.sender.send(&line).unwrap();
            log.collect();
            assert!(log.bytes.len() <= LIMIT - offset);
            session.send(format_args!("Shutdown: done"));
            log.checkpoint();
            let bytes = fs::read(&path).unwrap();
            assert_eq!(&bytes[..offset], vec![b'p'; offset]);
            assert!(bytes.ends_with(b"Shutdown: done\n"));
            assert!(bytes.len() < LIMIT);
            assert!(bytes.windows(OMITTED.len()).any(|w| w == OMITTED));
        }
        fs::write(&path, vec![b'x'; LIMIT]).unwrap();
        assert!(Session::open(&dir).is_err());
        assert_eq!(fs::read(&path).unwrap(), vec![b'x'; LIMIT]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queued_events_survive_the_sender_exiting_without_a_flush() {
        let dir = fixture("crash");
        let session = Session::open(&dir).unwrap();
        session.send(format_args!("UI started"));
        // The reader uses _exit, so neither a destructor nor generic stdio
        // flushing can be relied upon to preserve a worker's messages.
        let Session { sender, log, .. } = session;
        drop(sender);
        log.into_inner().unwrap().checkpoint();
        assert!(
            fs::read(dir.join("launch.log"))
                .unwrap()
                .ends_with(b"UI started\n")
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
