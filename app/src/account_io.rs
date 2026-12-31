//! One bounded worker serializes all HTTP and owns the private credential store.
//! The UI advances generations synchronously, even when the command queue is full.
mod client;
mod store;
#[cfg(test)]
mod tests;
mod worker;

use crate::account::{AccountNotice, PairingCard};
use crate::cloud::CloudResult;
use crate::navigation::Navigation;
use client::{Client, account_agent};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};
use ureq::Agent;

#[derive(Debug)]
pub enum Update {
    Restored(Option<Arc<str>>),
    Online(bool),
    Pairing(Arc<PairingCard>),
    Verified,
    SignedIn(Arc<str>),
    SignedOut {
        notice: Option<AccountNotice>,
    },
    // Startup and cleanup errors do not complete an interactive request.
    StoreError,
    Failed(AccountNotice),
    CloudEval {
        fen: String,
        multi_pv: u8,
        result: CloudResult,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountEvent {
    SignedIn,
    SignedOut,
    Failed(AccountNotice),
    Storage,
}

enum Command {
    Start(u64),
    Save(u64),
    SignOut { id: u64, route: u64 },
    Changed,
    CloudEval { id: u64, fen: String, multi_pv: u8 },
}

#[derive(Default)]
struct Gate {
    account: AtomicU64,
    // Odd generations are routed. Disconnect and reconnect cannot resurrect
    // an older request, even if both transitions happen during one HTTP call.
    route: AtomicU64,
    cloud: AtomicU64,
    closed: AtomicBool,
}

impl Gate {
    fn new(routed: bool) -> Self {
        Self {
            route: AtomicU64::new(u64::from(routed)),
            ..Self::default()
        }
    }

    fn route(&self) -> u64 {
        self.route.load(Ordering::Acquire)
    }
    fn account(&self) -> u64 {
        self.account.load(Ordering::Acquire)
    }
    fn next_account(&self) -> u64 {
        self.account.fetch_add(1, Ordering::AcqRel) + 1
    }
    fn next_cloud(&self) -> u64 {
        self.cloud.fetch_add(1, Ordering::AcqRel) + 1
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Store,
    Account(u64),
    Route(u64),
    Cloud(u64),
}

impl Scope {
    fn current(self, gate: &Gate) -> bool {
        match self {
            Self::Store => true,
            Self::Account(id) => id == gate.account(),
            Self::Route(id) => id == gate.route(),
            Self::Cloud(id) => id == gate.cloud.load(Ordering::Acquire),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Pairing,
    Saving,
    SigningOut,
}

pub struct Worker {
    pub wake: UnixStream,
    commands: SyncSender<Command>,
    results: Receiver<(Scope, Update)>,
    gate: Arc<Gate>,
    activity: Option<Activity>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.gate.closed.store(true, Ordering::Release);
    }
}

// An unexpected exit must wake a callback-driven preview even if no reply was sent.
struct OnExit<F: Fn()>(F);

impl<F: Fn()> Drop for OnExit<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

impl Worker {
    pub fn start(
        store: PathBuf,
        routed: bool,
        wake_ui: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_with(store, routed, account_agent, wake_ui)
    }

    fn start_with(
        store: PathBuf,
        routed: bool,
        agent: impl FnOnce() -> Agent + Send + 'static,
        wake_ui: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (wake, mut notify) = UnixStream::pair()?;
        notify.set_nonblocking(true)?;
        let (commands, work) = mpsc::sync_channel(4);
        let (respond, results) = mpsc::sync_channel(4);
        let gate = Arc::new(Gate::new(routed));
        let shared = gate.clone();
        thread::Builder::new()
            .name("account-io".into())
            .spawn(move || {
                let wake_ui = OnExit(wake_ui);
                // Close the result channel before the final wake, including on unwind.
                let replies = respond;
                let client = Client::new(agent(), shared, std::time::Instant::now);
                worker::run(work, store, client, |scope, update| {
                    if replies.send((scope, update)).is_err() {
                        return false;
                    }
                    // A full wake buffer is already readable.
                    let _ = notify.write(&[1]);
                    (wake_ui.0)();
                    true
                });
            })?;
        Ok(Self {
            wake,
            commands,
            results,
            gate,
            activity: None,
        })
    }

    pub fn set_routed(&mut self, routed: bool, nav: &mut Navigation) {
        if routed == (self.gate.route() % 2 == 1) {
            return;
        }
        self.gate.route.fetch_add(1, Ordering::AcqRel);
        self.gate.next_cloud();
        if !routed {
            nav.set_online(false);
            if self.activity == Some(Activity::Pairing) {
                self.cancel();
                nav.notice(AccountNotice::Unavailable);
            }
        }
        // A full queue already wakes the worker. It checks the gate before
        // processing queued work, so route changes never need a free slot.
        let _ = self.commands.try_send(Command::Changed);
    }

    pub fn disconnected(&mut self, nav: &mut Navigation) {
        nav.set_online(false);
        match self.activity.take() {
            Some(Activity::SigningOut) => nav.notice(AccountNotice::SignOutStorage),
            Some(Activity::Saving) => nav.notice(AccountNotice::Storage),
            Some(Activity::Pairing) => nav.notice(AccountNotice::Unavailable),
            None => {}
        }
    }

    pub fn handle_action(&mut self, nav: &mut Navigation, action: crate::NavigationAction) {
        use crate::NavigationAction::*;
        match action {
            SignIn => {
                let id = self.gate.next_account();
                if self.gate.route() % 2 == 1 && self.commands.try_send(Command::Start(id)).is_ok()
                {
                    self.activity = Some(Activity::Pairing);
                } else {
                    self.activity = None;
                    nav.notice(AccountNotice::Unavailable);
                }
            }
            CancelSignIn => self.cancel(),
            SignOut => {
                let id = self.gate.next_account();
                let route = self.gate.route();
                if self
                    .commands
                    .try_send(Command::SignOut { id, route })
                    .is_ok()
                {
                    self.activity = Some(Activity::SigningOut);
                } else {
                    self.activity = None;
                    nav.notice(AccountNotice::SignOutStorage);
                }
            }
            _ => {}
        }
    }

    fn cancel(&mut self) {
        self.activity = None;
        self.gate.next_account();
        let _ = self.commands.try_send(Command::Changed);
    }

    pub fn cloud_eval(&self, fen: String, multi_pv: u8) -> bool {
        let id = self.gate.next_cloud();
        self.gate.route() % 2 == 1
            && self
                .commands
                .try_send(Command::CloudEval { id, fen, multi_pv })
                .is_ok()
    }

    pub fn take(&mut self) -> io::Result<Option<Update>> {
        self.wake.read_exact(&mut [0])?;
        let (scope, update) = self.results.try_recv().map_err(io::Error::other)?;
        Ok(scope.current(&self.gate).then_some(update))
    }

    /// The preview uses the UI callback instead of polling the wake descriptor.
    pub fn try_take(&mut self) -> io::Result<Option<Update>> {
        loop {
            match self.results.try_recv() {
                Ok((scope, update)) if scope.current(&self.gate) => return Ok(Some(update)),
                Ok(_) => continue,
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "account worker stopped",
                    ));
                }
            }
        }
    }

    pub fn apply(&mut self, app: &mut crate::Application, update: Update) -> Option<AccountEvent> {
        let signed_in = app.navigation.username().is_some();
        let event = self.apply_account(&mut app.navigation, update);
        if signed_in != app.navigation.username().is_some() {
            // The next session may immediately request the very same position.
            self.gate.next_cloud();
            app.analysis.release_local();
            app.analysis.cancel_cloud();
            app.analysis.retry_cloud();
        }
        event
    }

    fn apply_account(&mut self, nav: &mut Navigation, update: Update) -> Option<AccountEvent> {
        match update {
            Update::Restored(Some(name)) => nav.signed_in(name),
            Update::Restored(None) => {
                if nav.username().is_some() {
                    nav.signed_out();
                }
            }
            Update::Online(online) => nav.set_online(online),
            Update::Pairing(card) => nav.pairing(card),
            Update::Verified => {
                nav.finishing();
                if self
                    .commands
                    .try_send(Command::Save(self.gate.account()))
                    .is_err()
                {
                    self.cancel();
                    nav.notice(AccountNotice::Storage);
                    return Some(AccountEvent::Storage);
                }
                self.activity = Some(Activity::Saving);
            }
            Update::SignedIn(name) => {
                self.activity = None;
                nav.signed_in(name);
                return Some(AccountEvent::SignedIn);
            }
            Update::SignedOut { notice } => {
                self.activity = None;
                nav.signed_out();
                if let Some(notice) = notice {
                    nav.notice(notice);
                }
                return Some(AccountEvent::SignedOut);
            }
            Update::StoreError => {
                if self.activity.is_none() {
                    nav.notice(AccountNotice::Storage);
                }
                return Some(AccountEvent::Storage);
            }
            Update::Failed(notice) => {
                self.activity = None;
                nav.notice(notice);
                return Some(AccountEvent::Failed(notice));
            }
            Update::CloudEval { .. } => {}
        }
        None
    }
}
