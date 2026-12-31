//! Only this thread can issue requests or touch credentials. The next pairing
//! poll, session expiry and profile check are deadlines, not sleeping jobs.
use super::{
    Command, Scope, Update,
    client::{Client, Pairing},
    store::{Session, Store, timestamp},
};
use crate::account::AccountNotice;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

const ONLINE_INTERVAL: Duration = Duration::from_secs(30);

pub(super) fn run(
    work: Receiver<Command>,
    store_dir: PathBuf,
    mut client: Client<impl Fn() -> Instant>,
    mut send: impl FnMut(Scope, Update) -> bool,
) {
    let store = Store(store_dir);
    let mut saved = match store.load() {
        Ok(session) => session,
        Err(_) => {
            if !send(Scope::Store, Update::StoreError) {
                return;
            }
            None
        }
    };
    let mut invalid = saved.as_ref().is_some_and(|s| !s.valid());
    if !invalid
        && !send(
            Scope::Store,
            Update::Restored(saved.as_ref().map(|s| Arc::from(s.username.as_str()))),
        )
    {
        return;
    }
    let mut reported = None;
    let mut next_check = (client.now)();
    let mut pairing: Option<Pairing> = None;
    let mut pending: Option<(u64, Session)> = None;
    loop {
        if client.gate.closed.load(Ordering::Acquire) {
            return;
        }
        let route = client.gate.route();
        if client.route != route {
            client.route = route;
            reported = None;
            next_check = (client.now)();
        }
        if invalid || saved.as_ref().is_some_and(|s| !s.valid()) {
            // A revoked or expired credential is unusable even on read-only storage.
            invalid = false;
            saved = None;
            reported = None;
            if !send(Scope::Store, Update::Restored(None)) {
                return;
            }
            if store.remove().is_err() && !send(Scope::Store, Update::StoreError) {
                return;
            }
        }
        if let Some(stale) = pairing.take_if(|p| p.id != client.gate.account()) {
            client.abandon(&stale);
        }
        if let Some((_, stale)) = pending.take_if(|(id, _)| *id != client.gate.account()) {
            client.revoke(&stale.token);
        }

        let now = (client.now)();
        let mut wait = pairing
            .as_ref()
            .map(|p| p.next.saturating_duration_since(now));
        if let Some(session) = &saved {
            let remaining = session
                .expires
                .saturating_sub(timestamp().unwrap_or(u64::MAX));
            // Also recheck wall-clock expiry after clock adjustments, even offline.
            let mut check = ONLINE_INTERVAL.min(Duration::from_secs(remaining));
            if client.connected() {
                check = check.min(client.probe_wait(next_check));
            }
            wait = Some(wait.map_or(check, |d| d.min(check)));
        }
        let command = match wait {
            None => match work.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
            Some(wait) => match work.recv_timeout(wait) {
                Ok(c) => c,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let now = (client.now)();
                    if let Some(active) = pairing.as_mut().filter(|p| p.next <= now) {
                        let id = active.id;
                        if client.gate.account() != id {
                            continue;
                        }
                        // A disconnected poll is terminal. Never leave a past
                        // deadline armed while waiting for the UI to cancel.
                        let update = match client.poll(active) {
                            Ok(None) => continue,
                            Ok(Some(session)) => {
                                pending = Some((id, session));
                                Update::Verified
                            }
                            Err(err) => Update::Failed(err),
                        };
                        pairing = None;
                        if !send(Scope::Account(id), update) {
                            return;
                        }
                    } else if let Some(session) = saved.as_ref().filter(|s| s.valid())
                        && client.connected()
                        && client.probe_wait(next_check).is_zero()
                    {
                        let result = client.profile(&session.token);
                        next_check = (client.now)() + ONLINE_INTERVAL;
                        if !client.connected() {
                            continue;
                        }
                        let online = match result {
                            Ok(reply) if reply.status().as_u16() == 401 => {
                                invalid = true;
                                continue;
                            }
                            Ok(reply) if reply.status().as_u16() == 429 => continue,
                            Ok(reply) => reply.status().is_success(),
                            Err(_) => false,
                        };
                        if reported != Some(online) {
                            reported = Some(online);
                            if !send(Scope::Route(route), Update::Online(online)) {
                                return;
                            }
                        }
                    }
                    continue;
                }
            },
        };
        if client.gate.closed.load(Ordering::Acquire) {
            return;
        }
        let (scope, update) = match command {
            Command::Changed => continue,
            Command::CloudEval { id, fen, multi_pv } => {
                let scope = Scope::Cloud(id);
                if !scope.current(&client.gate) {
                    continue;
                }
                let result = client.cloud_eval(&fen, multi_pv);
                (
                    scope,
                    Update::CloudEval {
                        fen,
                        multi_pv,
                        result,
                    },
                )
            }
            Command::Start(id) if id == client.gate.account() => {
                let update = if let Some(session) = &saved {
                    reported = None;
                    next_check = (client.now)();
                    Update::SignedIn(Arc::from(session.username.as_str()))
                } else {
                    match client.begin(id) {
                        Ok((attempt, card)) => {
                            pairing = Some(attempt);
                            Update::Pairing(card)
                        }
                        Err(err) => Update::Failed(err),
                    }
                };
                (Scope::Account(id), update)
            }
            Command::Save(id) if id == client.gate.account() => {
                let update = match pending.take().filter(|(attempt, _)| *attempt == id) {
                    Some((_, session)) if session.valid() && store.save(&session).is_ok() => {
                        let username = Arc::from(session.username.as_str());
                        saved = Some(session);
                        next_check = (client.now)() + ONLINE_INTERVAL;
                        if !send(Scope::Account(id), Update::SignedIn(username)) {
                            return;
                        }
                        if client.connected() {
                            reported = Some(true);
                            if !send(Scope::Route(client.route), Update::Online(true)) {
                                return;
                            }
                        }
                        continue;
                    }
                    Some((_, session)) => {
                        client.revoke(&session.token);
                        Update::Failed(AccountNotice::Storage)
                    }
                    None => Update::Failed(AccountNotice::Expired),
                };
                (Scope::Account(id), update)
            }
            Command::SignOut { id, route } if id == client.gate.account() => {
                let removal = store.remove();
                // A directory sync can fail after unlink. Forget the missing
                // credentials in memory but still report the storage failure.
                let update = if removal.is_ok() || matches!(store.load(), Ok(None)) {
                    reported = None;
                    let notice = match saved.take() {
                        Some(_) if !client.connected() || route != client.route => {
                            Some(AccountNotice::RevocationSkipped)
                        }
                        Some(session) if !client.revoke(&session.token) => {
                            Some(AccountNotice::Revocation)
                        }
                        _ => None,
                    };
                    if removal.is_err() {
                        if !send(Scope::Store, Update::Restored(None)) {
                            return;
                        }
                        Update::Failed(AccountNotice::SignOutStorage)
                    } else {
                        Update::SignedOut { notice }
                    }
                } else {
                    Update::Failed(AccountNotice::SignOutStorage)
                };
                (Scope::Account(id), update)
            }
            _ => continue,
        };
        if !send(scope, update) {
            return;
        }
    }
}
