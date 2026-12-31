//! One asynchronous export at a time. Developer Tools serializes it with rebuilds.
use egui::Context;
use std::{path::PathBuf, sync::mpsc};

type Outcome = Result<PathBuf, String>;

#[derive(Default)]
pub(super) struct Background {
    pending: Option<mpsc::Receiver<Outcome>>,
}

impl Background {
    pub fn active(&self) -> bool {
        self.pending.is_some()
    }

    pub fn start(
        &mut self,
        ctx: Context,

        job: impl FnOnce() -> Outcome + Send + 'static,
    ) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Another preview job is running".into());
        }
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("preview-export".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                    .unwrap_or_else(|_| Err("Export worker stopped".into()));
                let _ = send.send(result);
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some(receive);
        Ok(())
    }

    pub fn poll(&mut self) -> Option<Outcome> {
        let receive = self.pending.as_ref()?;
        let result = match receive.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Export worker disconnected".into()),
            Ok(result) => result,
        };

        self.pending = None;
        Some(result)
    }
}

#[test]
fn only_one_job_can_run_and_failures_release_the_slot() {
    let mut jobs = Background::default();
    let ctx = Context::default();
    let (send, receive) = mpsc::channel();
    let ui_thread = std::thread::current().id();
    jobs.start(ctx.clone(), move || {
        assert_ne!(ui_thread, std::thread::current().id());
        receive
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        Err("write failed".into())
    })
    .unwrap();
    assert!(jobs.poll().is_none());
    assert!(jobs.start(ctx, || unreachable!()).is_err());
    send.send(()).unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(result) = jobs.poll() {
            assert_eq!(result, Err("write failed".into()));
            break;
        }
        assert!(start.elapsed().as_secs() < 3);
        std::thread::yield_now();
    }
    assert!(!jobs.active());
}
