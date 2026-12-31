use super::*;
use crate::NavigationAction;
use client::{CLIENT, POLL, RELAY, RawEval, cloud_result_from_raw, retry_after, secret};
use std::{
    cell::Cell,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    time::{Duration, Instant},
};
use store::{Session, Store, timestamp};
use ureq::{
    Body, SendBody,
    http::{Request, Response},
    middleware::MiddlewareNext,
};

#[cfg(feature = "kobo")]
#[test]
fn reader_pairing_matches_worker_configuration() {
    let worker = include_str!("../../../auth/wrangler.toml")
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    let vars = &worker["vars"];
    assert_eq!(vars["CLIENT_ID"].as_str(), Some(CLIENT));
    assert_eq!(
        crate::account::SIGN_IN_URL,
        format!("{}/auth/", vars["PAGE_ORIGIN"].as_str().unwrap())
    );
}

fn scripted_agent(requests: &'static [(&str, &str, u16)]) -> Agent {
    let index = std::sync::atomic::AtomicUsize::new(0);
    Agent::config_builder()
        .http_status_as_error(false)
        .middleware(move |req: Request<SendBody>, _: MiddlewareNext| {
            let (method, path, status) = requests[index.fetch_add(1, Ordering::Relaxed)];
            assert_eq!(req.uri().host(), Some("lichess.org"));
            assert_eq!(req.method().as_str(), method);
            assert_eq!(req.uri().path(), path);
            Ok(Response::builder()
                .status(status)
                .body(Body::builder().data(""))
                .unwrap())
        })
        .build()
        .into()
}

#[test]
fn cloud_rate_limit_blocks_other_positions_and_account_requests_for_one_minute() {
    let start = Instant::now();
    let now = Cell::new(start);
    let client = Client::new(
        scripted_agent(&[
            ("GET", "/api/cloud-eval", 429),
            ("GET", "/api/cloud-eval", 404),
            ("DELETE", "/api/token", 204),
        ]),
        Arc::new(Gate::new(true)),
        || now.get(),
    );
    assert_eq!(client.cloud_eval("first", 1), CloudResult::Failed);
    now.set(start + Duration::from_secs(59));
    assert_eq!(client.cloud_eval("second", 2), CloudResult::Failed);
    assert!(matches!(
        client.profile("fixture"),
        Err(AccountNotice::Unavailable)
    ));
    assert!(!client.revoke("fixture"));
    assert!(matches!(
        client.exchange("redirect", "code", "verifier"),
        Err(AccountNotice::Unavailable)
    ));
    assert!(matches!(client.begin(1), Err(AccountNotice::Unavailable)));
    now.set(start + Duration::from_secs(60));
    assert_eq!(client.cloud_eval("second", 2), CloudResult::NotFound);
    assert!(client.revoke("fixture"));
}

#[test]
fn rate_limited_exchange_defers_probes_without_reporting_offline() {
    let start = Instant::now();
    let now = Cell::new(start);
    let client = Client::new(
        scripted_agent(&[("POST", "/api/token", 429), ("GET", "/api/account", 429)]),
        Arc::new(Gate::new(true)),
        || now.get(),
    );
    assert!(matches!(
        client.exchange("redirect", "code", "verifier"),
        Err(AccountNotice::Unavailable)
    ));
    let periodic = start + Duration::from_secs(30);
    now.set(start + Duration::from_secs(59));
    assert_eq!(client.probe_wait(periodic), Duration::from_secs(1));
    assert_eq!(client.probe_wait(now.get()), Duration::from_secs(1));
    assert_eq!(
        client.probe_wait(now.get() + Duration::from_secs(30)),
        Duration::from_secs(30)
    );
    assert!(client.profile("fixture").is_err());
    now.set(start + Duration::from_secs(60));
    assert_eq!(client.probe_wait(periodic), Duration::ZERO);
    assert_eq!(client.profile("fixture").unwrap().status(), 429);
    assert_eq!(client.probe_wait(now.get()), Duration::from_secs(60));
    assert_eq!(client.cloud_eval("position", 1), CloudResult::Failed);
}

#[test]
fn worker_reports_startup_and_polls_without_a_wake_stream() {
    let dir = std::env::temp_dir().join(format!("ink-worker-{}", secret().unwrap()));
    let woken = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = woken.clone();
    let mut worker = Worker::start(dir.clone(), false, move || {
        signal.store(true, Ordering::Release)
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut restored = None;
    while Instant::now() < deadline && restored.is_none() {
        match worker.try_take().unwrap() {
            Some(Update::Restored(name)) => restored = Some(name),
            Some(other) => panic!("unexpected startup update: {other:?}"),
            None => thread::sleep(Duration::from_millis(1)),
        }
    }
    assert_eq!(restored, Some(None));
    assert!(woken.load(Ordering::Acquire));
    drop(worker);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn restored_sessions_require_a_finite_future_expiry() {
    let mut session = Session {
        username: "Reader".into(),
        token: "test_fixture".into(),
        expires: u64::MAX,
    };
    assert!(!session.valid());
    session.expires = timestamp().unwrap();
    assert!(!session.valid());
    session.expires += 3600;
    assert!(session.valid());
}
#[test]
fn cloud_eval_replies_map_to_eval_missing_and_failure() {
    let fen = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
    let raw: RawEval = serde_json::from_str(
            r#"{"fen":"rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1","knodes":119133,"depth":60,"pvs":[{"moves":"e7e5 g1f3 b8c6 f1b5 g8f6 e1h1","cp":22}]}"#,
        )
        .unwrap();
    let CloudResult::Found(eval) = cloud_result_from_raw(fen, raw) else {
        panic!("expected evaluation");
    };
    assert_eq!(eval.depth, 60);
    assert_eq!(eval.score, crate::cloud::Score::Cp(22));
    assert_eq!(eval.pv.last().map(String::as_str), Some("O-O"));

    let raw: RawEval = serde_json::from_str(
        r#"{"fen":"x","knodes":93,"depth":245,"pvs":[{"moves":"a1a8","mate":1}]}"#,
    )
    .unwrap();
    let CloudResult::Found(eval) =
        cloud_result_from_raw("6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1", raw)
    else {
        panic!("expected mate");
    };
    assert_eq!(eval.score, crate::cloud::Score::Mate(1));

    let raw: RawEval = serde_json::from_str(r#"{"depth":1,"pvs":[]}"#).unwrap();
    assert_eq!(cloud_result_from_raw(fen, raw), CloudResult::NotFound);
    let raw: RawEval =
        serde_json::from_str(r#"{"depth":1,"pvs":[{"moves":"bad","cp":1}]}"#).unwrap();
    assert_eq!(cloud_result_from_raw(fen, raw), CloudResult::Failed);
}

#[test]
fn session_is_private_atomic_and_removable() {
    let dir = std::env::temp_dir().join(format!("ink-account-{}", secret().unwrap()));
    let store = Store(dir);
    let session = Session {
        username: "Reader".to_owned(),
        token: "test_fixture".to_owned(),
        expires: timestamp().unwrap() + 3600,
    };
    assert!(store.load().unwrap().is_none());
    store.save(&session).unwrap();
    assert_eq!(store.load().unwrap().unwrap().username, "Reader");
    assert_eq!(
        fs::metadata(store.0.join("session.json")).unwrap().mode() & 0o777,
        0o600
    );
    assert!(!store.0.join("session.new").exists());
    store.remove().unwrap();
    assert!(store.load().unwrap().is_none());
    fs::remove_dir(store.0).unwrap();
}
fn saved_store() -> Store {
    let store = Store(std::env::temp_dir().join(format!("ink-test-{}", secret().unwrap())));
    store
        .save(&Session {
            username: "Reader".into(),
            token: "fixture".into(),
            expires: timestamp().unwrap() + 3600,
        })
        .unwrap();
    store
}

#[test]
fn account_store_checks_the_directory_before_replacing_or_removing_a_session() {
    let store = saved_store();
    let mut session = store.load().unwrap().unwrap();
    session.username = "Replacement".into();
    // A known filename can still be replaced or unlinked without directory read access.
    fs::set_permissions(&store.0, fs::Permissions::from_mode(0o300)).unwrap();
    if fs::File::open(&store.0).is_err() {
        assert!(store.save(&session).is_err());
        assert!(store.remove().is_err());
    }
    fs::set_permissions(&store.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(store.load().unwrap().unwrap().username, "Reader");
    fs::remove_dir_all(store.0).unwrap();
}

fn fixture(
    store: &Store,
    routed: bool,
    requests: &'static [(&str, &str, u16)],
) -> (Worker, Navigation) {
    let mut worker = Worker::start_with(
        store.0.clone(),
        routed,
        move || scripted_agent(requests),
        || {},
    )
    .unwrap();
    worker
        .wake
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut nav = Navigation::default();
    let restored = worker.take().unwrap().unwrap();
    worker.apply_account(&mut nav, restored);
    assert_eq!(nav.username(), Some("Reader"));
    assert!(!nav.online());
    (worker, nav)
}

#[test]
fn offline_restoration_and_sign_out_do_not_use_the_transport_or_report_early_success() {
    for fail in [false, true] {
        let store = saved_store();
        let (mut worker, mut nav) = fixture(&store, false, &[]);
        if fail {
            fs::set_permissions(&store.0, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(!worker.cloud_eval("offline".into(), 1));
        worker.handle_action(&mut nav, NavigationAction::SignOut);
        assert_eq!(nav.username(), Some("Reader"));
        let result = worker.take().unwrap().unwrap();
        worker.apply_account(&mut nav, result);
        fs::set_permissions(&store.0, fs::Permissions::from_mode(0o700)).unwrap();
        let mut expected = Navigation::default();
        if fail {
            expected.signed_in("Reader".into());
            expected.notice(AccountNotice::SignOutStorage);
        } else {
            expected.notice(AccountNotice::RevocationSkipped);
        }
        assert_eq!(nav, expected);
        assert_eq!(store.load().unwrap().is_some(), fail);
        fs::remove_dir_all(store.0).unwrap();
    }
}

#[test]
fn route_changes_revalidate_and_revocation_clears_memory_even_if_removal_fails() {
    let store = saved_store();
    let (mut worker, mut nav) = fixture(
        &store,
        false,
        &[
            ("GET", "/api/account", 503),
            ("GET", "/api/account", 200),
            ("GET", "/api/account", 401),
        ],
    );
    for online in [false, true] {
        worker.set_routed(true, &mut nav);
        worker.set_routed(true, &mut nav); // no second request
        let reply = worker.take().unwrap().unwrap();
        assert!(matches!(reply, Update::Online(value) if value == online));
        worker.apply_account(&mut nav, reply);
        assert_eq!(nav.online(), online);
        assert!(nav.username().is_some());
        worker.set_routed(false, &mut nav);
        assert!(!nav.online());
    }
    fs::set_permissions(&store.0, fs::Permissions::from_mode(0o755)).unwrap();
    worker.set_routed(true, &mut nav);
    let reply = worker.take().unwrap().unwrap();
    assert!(matches!(reply, Update::Restored(None)));
    worker.apply_account(&mut nav, reply);
    assert!(nav.username().is_none());
    assert!(matches!(worker.take().unwrap(), Some(Update::StoreError)));
    fs::remove_dir_all(store.0).unwrap();
}

#[test]
fn retry_after_honors_delta_seconds_and_http_date_with_a_one_minute_floor() {
    for (header, seconds) in [
        ("3", 60),
        ("not a date", 60),
        ("121", 121),
        ("Sun, 06 Nov 1994 08:49:37 GMT", 137),
    ] {
        let reply = Response::builder()
            .status(429)
            .header("Retry-After", header)
            .body(Body::builder().data(""))
            .unwrap();
        assert_eq!(
            retry_after(&reply, 784111640),
            Duration::from_secs(seconds),
            "{header}"
        );
    }
}

#[test]
fn rate_limited_sign_out_removes_local_session_without_remote_cleanup() {
    let store = saved_store();
    let gate = Arc::new(Gate::new(true));
    let client = Client::new(
        scripted_agent(&[("GET", "/api/account", 429)]),
        gate.clone(),
        Instant::now,
    );
    assert_eq!(client.profile("fixture").unwrap().status(), 429);
    let (commands, work) = mpsc::channel();
    commands
        .send(Command::SignOut {
            id: gate.next_account(),
            route: gate.route(),
        })
        .unwrap();
    drop(commands);
    let mut updates = vec![];
    worker::run(work, store.0.clone(), client, |_, u| {
        updates.push(u);
        true
    });
    assert!(matches!(
        updates.as_slice(),
        [
            Update::Restored(Some(_)),
            Update::SignedOut {
                notice: Some(AccountNotice::Revocation)
            }
        ]
    ));
    assert!(store.load().unwrap().is_none());
    fs::remove_dir(store.0).unwrap();
}

#[test]
fn pairing_deadlines_allow_cloud_requests_between_polls() {
    let (tx, work) = mpsc::channel();
    let gate = Arc::new(Gate::new(true));
    tx.send(Command::Start(gate.next_account())).unwrap();
    let ticks = Cell::new(Instant::now());
    let step = std::sync::atomic::AtomicUsize::new(0);
    let agent = Agent::config_builder().http_status_as_error(false)
        .middleware(move |req: Request<SendBody>, _: MiddlewareNext| {
            let (status, json) = match step.fetch_add(1, Ordering::Relaxed) {
                0 => {
                    assert_eq!(req.uri().to_string(), format!("{RELAY}/pairings"));
                    let body: serde_json::Value = serde_json::from_reader(req.into_body().into_reader()).unwrap();
                    let hash = body["claim_hash"].as_str().unwrap();
                    assert_eq!(hash.len(), 64);
                    assert!(hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
                    (200,format!(r#"{{"pairing":"K0B0123ABC","redirect_uri":"{RELAY}/oauth/callback","client_id":"{CLIENT}","expires_in":300}}"#))
                }
                1 => { assert_eq!(req.uri().path(),"/api/cloud-eval"); (404,String::new()) }
                2 => { assert_eq!(req.uri().path(),"/pairings/K0B0123ABC"); (200,r#"{"status":"denied"}"#.into()) }
                _ => panic!("unexpected request")
            };
            Ok(Response::builder().status(status).body(Body::builder().data(json)).unwrap())
        }).build().into();
    let path = std::env::temp_dir().join(format!("ink-pair-{}", secret().unwrap()));
    let client = Client::new(agent, gate.clone(), || ticks.get());
    let mut denied = false;
    worker::run(work, path, client, |_, update| {
        match update {
            Update::Restored(None) => {}
            Update::Pairing(_) => tx
                .send(Command::CloudEval {
                    id: gate.next_cloud(),
                    fen: "fixture".into(),
                    multi_pv: 1,
                })
                .unwrap(),
            Update::CloudEval {
                result: CloudResult::NotFound,
                ..
            } => ticks.set(ticks.get() + POLL),
            Update::Failed(AccountNotice::Denied) => {
                denied = true;
                return false;
            }
            other => panic!("unexpected reply {other:?}"),
        }
        true
    });
    assert!(denied);
}

#[test]
fn queued_replies_cannot_survive_reconnection_or_a_new_request_for_the_same_position() {
    let path = std::env::temp_dir().join(format!("ink-cloud-{}", secret().unwrap()));
    let (ready, rx) = mpsc::channel();
    let mut worker = Worker::start_with(
        path,
        true,
        || {
            scripted_agent(&[
                ("GET", "/api/cloud-eval", 404),
                ("GET", "/api/cloud-eval", 503),
            ])
        },
        move || {
            let _ = ready.send(());
        },
    )
    .unwrap();
    let wait = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
    wait();
    assert!(matches!(
        worker.take().unwrap(),
        Some(Update::Restored(None))
    ));
    let mut nav = Navigation::default();
    assert!(worker.cloud_eval("position".into(), 1));
    wait();
    worker.set_routed(false, &mut nav);
    worker.set_routed(true, &mut nav);
    assert!(worker.cloud_eval("position".into(), 1));
    wait();
    assert!(worker.take().unwrap().is_none());
    assert!(matches!(
        worker.take().unwrap(),
        Some(Update::CloudEval {
            result: CloudResult::Failed,
            ..
        })
    ));
    assert!(worker.try_take().unwrap().is_none());
}

#[test]
fn worker_loss_resolves_each_accepted_account_operation() {
    let path = std::env::temp_dir().join(format!("ink-disconnect-{}", secret().unwrap()));
    let mut worker = Worker::start_with(path, false, || scripted_agent(&[]), || {}).unwrap();
    for (activity, notice) in [
        (Activity::Pairing, AccountNotice::Unavailable),
        (Activity::Saving, AccountNotice::Storage),
        (Activity::SigningOut, AccountNotice::SignOutStorage),
    ] {
        worker.activity = Some(activity);
        let mut nav = Navigation::default();
        let mut expected = nav.clone();
        expected.notice(notice);
        worker.disconnected(&mut nav);
        assert_eq!(nav, expected);
    }
}

#[test]
fn startup_updates_survive_pairing_generations() {
    let gate = Gate::new(false);
    let previous = gate.next_account();
    let current = gate.next_account();
    assert!(Scope::Store.current(&gate));
    assert!(Scope::Account(current).current(&gate));
    assert!(!Scope::Account(previous).current(&gate));
}

#[test]
fn a_late_unauthorized_response_cannot_clear_the_reconnected_session() {
    use std::sync::Mutex;
    let store = saved_store();
    let (started, waiting) = mpsc::sync_channel(1);
    let (complete, resume) = mpsc::sync_channel(1);
    let resume = Mutex::new(resume);
    let first = AtomicBool::new(true);
    let agent = Agent::config_builder()
        .http_status_as_error(false)
        .middleware(move |req: Request<SendBody>, _: MiddlewareNext| {
            assert_eq!(req.uri().path(), "/api/account");
            assert_eq!(req.headers()["Authorization"], "Bearer fixture");
            let status = if first.swap(false, Ordering::Relaxed) {
                started.send(()).unwrap();
                resume
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                401
            } else {
                200
            };
            Ok(Response::builder()
                .status(status)
                .body(Body::builder().data(r#"{"username":"Reader"}"#))
                .unwrap())
        })
        .build()
        .into();
    let mut worker = Worker::start_with(store.0.clone(), true, move || agent, || {}).unwrap();
    worker
        .wake
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut app = crate::Application::default();
    let update = worker.take().unwrap().unwrap();
    worker.apply(&mut app, update);
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.set_routed(false, &mut app.navigation);
    worker.set_routed(true, &mut app.navigation);
    complete.send(()).unwrap();
    let update = worker.take().unwrap().unwrap();
    assert!(matches!(update, Update::Online(true)));
    assert!(store.load().unwrap().is_some());
    fs::remove_dir_all(store.0).unwrap();
}

#[test]
fn expired_saved_session_is_cleared_offline_without_a_probe() {
    let store = saved_store();
    let mut session = store.load().unwrap().unwrap();
    session.expires = timestamp().unwrap();
    store.save(&session).unwrap();
    let client = Client::new(
        scripted_agent(&[]),
        Arc::new(Gate::new(false)),
        Instant::now,
    );
    let (tx, work) = mpsc::channel();
    drop(tx);
    let mut updates = Vec::new();
    worker::run(work, store.0.clone(), client, |_, update| {
        updates.push(update);
        true
    });
    assert!(matches!(updates.as_slice(), [Update::Restored(None)]));
    assert!(store.load().unwrap().is_none());
    fs::remove_dir(store.0).unwrap();
}

#[test]
fn changing_to_offline_overrides_a_full_queue_before_it_can_dispatch() {
    let dir = std::env::temp_dir().join(format!("ink-full-{}", secret().unwrap()));
    let (busy, waiting) = mpsc::sync_channel(1);
    let (release, hold) = mpsc::sync_channel(1);
    let first = AtomicBool::new(true);
    let mut worker = Worker::start_with(
        dir,
        false,
        || scripted_agent(&[]),
        move || {
            if first.swap(false, Ordering::Relaxed) {
                busy.send(()).unwrap();
                hold.recv_timeout(Duration::from_secs(2)).unwrap();
            }
        },
    )
    .unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let mut nav = Navigation::default();
    worker.set_routed(true, &mut nav);
    worker.handle_action(&mut nav, NavigationAction::SignIn);
    // A late startup error cannot dismiss pairing or disable its cancellation.
    assert_eq!(
        worker.apply_account(&mut nav, Update::StoreError),
        Some(AccountEvent::Storage)
    );
    assert!(worker.activity == Some(Activity::Pairing));
    assert_eq!(nav, Navigation::default());
    assert!(worker.cloud_eval("first".into(), 1));
    assert!(worker.cloud_eval("second".into(), 1));
    assert!(worker.commands.try_send(Command::Changed).is_err());
    worker.set_routed(false, &mut nav);
    let mut expected = Navigation::default();
    expected.notice(AccountNotice::Unavailable);
    assert_eq!(nav, expected);
    release.send(()).unwrap();
    assert!(matches!(
        worker.take().unwrap(),
        Some(Update::Restored(None))
    ));
    // A queue barrier proves earlier commands drained without using HTTP.
    worker
        .commands
        .send(Command::SignOut {
            id: worker.gate.next_account(),
            route: worker.gate.route(),
        })
        .unwrap();
    assert!(matches!(
        worker.take().unwrap(),
        Some(Update::SignedOut { .. })
    ));
}
