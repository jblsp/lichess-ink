use super::*;
use ink_protocol::MAX_HEIGHT;
use std::{
    io::{self, Read, Write},
    process::{Child, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
pub type Exit = Receiver<io::Result<ExitStatus>>;
type Output = io::Result<(Frame, Vec<ColorImage>)>;
const EXIT_GRACE: Duration = Duration::from_secs(2);
const KILL_GRACE: Duration = Duration::from_secs(1);

pub struct Session {
    pub requests: SyncSender<Request>,
    pub frames: Receiver<Output>,
    done: Exit,
    stop: mpsc::Sender<()>,
    cancelled: Arc<AtomicBool>,
}
impl Session {
    #[cfg(test)]
    pub fn fixture(requests: SyncSender<Request>, frames: Receiver<Output>, done: Exit) -> Self {
        Self {
            requests,
            frames,
            done,
            stop: mpsc::channel().0,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn stop(self) -> Exit {
        self.cancelled.store(true, Ordering::Relaxed);
        drop(self.requests);
        drop(self.frames);
        // The supervisor is independent of both potentially blocked pipes.
        drop(self.stop);
        self.done
    }
}

fn receive(r: &mut impl Read) -> Output {
    let f: Frame = ink_protocol::read(r)?;
    let mut images = vec![];
    let mut budget = MAX_HEIGHT * MAX_HEIGHT * 2;
    for patch in &f.patches {
        let [w, h] = patch.size;
        if !(1..=MAX_HEIGHT).contains(&w) || !(1..=MAX_HEIGHT).contains(&h) || w * h > budget {
            return Err(io::Error::other("Invalid preview size"));
        }
        budget -= w * h;
        let mut image = ColorImage::filled([w, h], Color32::TRANSPARENT);
        r.read_exact(image.as_raw_mut())?;
        images.push(image);
    }
    Ok((f, images))
}
pub fn launch(ctx: Context) -> io::Result<Session> {
    let path = root()
        .join("target/release")
        .join(format!("ink-preview{}", std::env::consts::EXE_SUFFIX));
    start(Command::new(path).current_dir(root()), ctx, EXIT_GRACE)
}

fn wait_for_exit(child: &mut Child, grace: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + grace;
    loop {
        let status = child.try_wait()?;
        if status.is_some() || Instant::now() >= deadline {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn reap(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    if let Some(status) = wait_for_exit(child, grace)? {
        return Ok(status);
    }
    if let Err(error) = child.kill() {
        // The child may have exited since the last check.
        return child.try_wait()?.ok_or(error);
    }
    wait_for_exit(child, KILL_GRACE)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "preview did not exit after kill"))
}

fn start(command: &mut Command, ctx: Context, grace: Duration) -> io::Result<Session> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut writer = child.stdin.take().unwrap();
    let mut reader = io::BufReader::new(child.stdout.take().unwrap());
    let (requests, rx) = mpsc::sync_channel::<Request>(64);
    let (tx, frames) = mpsc::sync_channel(2);
    let (finished, done) = mpsc::channel();
    let (stop, stopped) = mpsc::channel::<()>();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel = cancelled.clone();
    let errors = tx.clone();
    let repaint = ctx.clone();
    let wake = ctx.clone();
    thread::spawn(move || {
        loop {
            let result = receive(&mut reader);
            let end = result.is_err();
            if tx.send(result).is_err() {
                // Drain any final output so a healthy child can observe EOF
                // on stdin instead of failing while flushing its last frame.
                let _ = io::copy(&mut reader, &mut io::sink());
                break;
            }
            wake.request_repaint();
            if end {
                break;
            }
        }
    });
    thread::spawn(move || {
        for request in rx {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Err(error) =
                ink_protocol::send(&mut writer, &request).and_then(|_| writer.flush())
            {
                let _ = errors.send(Err(error));
                repaint.request_repaint();
                break;
            }
        }
    });
    thread::spawn(move || {
        let _ = stopped.recv();
        let result = reap(&mut child, grace);
        let pending = result.is_err();
        let _ = finished.send(result);
        ctx.request_repaint();
        if pending {
            // Keep ownership until the OS releases the process. The UI has
            // already received the failure and will not auto-restart it.
            let _ = child.kill();
            let _ = child.wait();
        }
    });
    Ok(Session {
        requests,
        frames,
        done,
        stop,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_invalid_dimensions_before_reading_pixel_bytes() {
        for size in [[0, 1], [1, MAX_HEIGHT + 1], [usize::MAX, usize::MAX]] {
            let mut bytes = vec![];
            let frame = Frame {
                patches: vec![ink_protocol::Patch {
                    id: 1,
                    size,
                    pos: None,
                }],
                ..Default::default()
            };
            ink_protocol::send(&mut bytes, &frame).unwrap();
            let error = receive(&mut bytes.as_slice()).err().unwrap();
            assert_eq!(error.to_string(), "Invalid preview size");
        }
    }

    // Real pipes with an inexpensive child and a valid protocol frame. Neither
    // fixture starts the app, reads account data or needs an installed preview.
    fn child(body: &str, grace: Duration) -> Session {
        let mut bytes = vec![];
        ink_protocol::send(&mut bytes, &Frame::default()).unwrap();
        let script = format!("import sys, time\nframe = bytes({bytes:?})\n{body}");
        start(
            Command::new("python").args(["-I", "-B", "-c", &script]),
            Context::default(),
            grace,
        )
        .unwrap()
    }

    #[test]
    fn supervisor_reaps_child_while_writer_is_blocked() {
        let session = child(
            "sys.stdin.buffer.read(1)\nsys.stdout.buffer.write(frame)\nsys.stdout.flush()\ntime.sleep(30)",
            Duration::from_millis(150),
        );
        // A single request larger than the OS pipe. The acknowledgement means
        // the writer is already inside write_all and the child stopped reading.
        session
            .requests
            .send(Request {
                revision: 1,
                samples: None,
                settings: Settings::default(),
                focused: true,
                size: [360., 480.],
                events: (0..100_000).map(|_| Input::Gone).collect(),
            })
            .unwrap();
        session
            .frames
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        let done = session.stop();
        assert!(matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let status = done.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
        assert!(!status.success());
    }

    #[test]
    fn dropping_a_full_frame_queue_allows_graceful_eof_and_reap() {
        let session = child(
            "sys.stdout.buffer.write(frame * 8192)\nsys.stdout.flush()\nsys.stdin.buffer.read()",
            Duration::from_secs(2),
        );
        session
            .frames
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        let status = session
            .stop()
            .recv_timeout(Duration::from_secs(4))
            .unwrap()
            .unwrap();
        assert!(status.success(), "{status}");
    }

    #[test]
    fn already_exited_child_preserves_its_real_status() {
        let session = child("sys.exit(7)", EXIT_GRACE);
        assert!(
            session
                .frames
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .is_err()
        );
        let status = session
            .stop()
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(status.code(), Some(7));
    }
}
