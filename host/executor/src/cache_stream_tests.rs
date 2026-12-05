use super::*;
use exact_runner::response_body::{BodyDelivery, BodyPull, PullMode, ResponseBody};
use std::sync::mpsc::Sender;

fn get(server: &Server, path: &str, ticket: u64, mode: CacheMode) -> RequestOut {
    let mut req = server.request(path);
    req.fetch = Some(ticket);
    req.cache = mode;
    job(ticket, req)
}

fn reader(core: &Core, woke: &Receiver<()>) -> ResponseBody {
    let (_, outcome, _) = collect(core, woke);
    let Outcome::FetchBody(BodyDelivery::Head(head, body)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(head.status, 200);
    body
}

fn chunk(body: &ResponseBody) -> Vec<u8> {
    let Outcome::FetchBody(BodyDelivery::Chunk(bytes)) = body.read(PullMode::Available) else {
        panic!("body read failed");
    };
    bytes
}

#[test]
fn a_streamed_get_caches_only_complete_current_bytes_and_revalidates_them() {
    for mode in [CacheMode::Default, CacheMode::Reload] {
        for delayed_headers in [false, true] {
            read_overlapping_replies(mode, delayed_headers);
        }
    }
}

fn read_overlapping_replies(mode: CacheMode, delayed_headers: bool) {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let request = |ticket, mode| get(&server, "/menu", ticket, mode);
    let receive = || reader(&core, &woke);
    let open = |ticket, mode| {
        core.run(request(ticket, mode), None).unwrap();
        receive()
    };
    let miss = |ticket| {
        core.run(request(ticket, CacheMode::OnlyIfCached), None)
            .unwrap();
        assert!(matches!(
            collect(&core, &woke).1,
            Outcome::Failed {
                kind: FailureKind::Network,
                ..
            }
        ));
    };

    server.plan("/menu", Plan::new(200, FRESH, b"cancelled"));
    let cancelled = open(1, CacheMode::Default);
    assert_eq!(chunk(&cancelled), b"cancelled");
    cancelled.cancel();
    drop(cancelled);
    miss(2);

    let (release_old, held) = channel();
    let mut plan = Plan::new(200, FRESH, b"old");
    plan.held = delayed_headers.then_some(held);
    server.plan("/menu", plan);
    core.run(request(3, CacheMode::Default), None).unwrap();
    server.seen(2);
    let old = (!delayed_headers).then(receive);
    miss(4);
    server.plan(
        "/menu",
        Plan::new(
            200,
            &[("Cache-Control", "max-age=60"), ("ETag", "\"new\"")],
            b"new",
        ),
    );
    let fresh = open(5, mode);
    assert_eq!(chunk(&fresh), b"new");
    assert!(chunk(&fresh).is_empty());
    let old = old.unwrap_or_else(|| {
        release_old.send(()).unwrap();
        receive()
    });
    assert_eq!(chunk(&old), b"old");
    assert!(chunk(&old).is_empty());
    let (hit, cached) = ask(&core, &woke, request(6, CacheMode::OnlyIfCached));
    assert!(cached);
    assert_eq!(hit.body, b"new");

    server.plan("/menu", Plan::new(304, FRESH, b""));
    let (validated, cached) = ask(&core, &woke, request(7, CacheMode::NoCache));
    assert!(cached);
    assert_eq!(validated.status, 200);
    assert_eq!(validated.body, b"new");
    assert_eq!(first(&server.headers(3), "if-none-match"), Some("\"new\""));
    assert_eq!(server.count(), 4);
}

#[test]
fn a_write_invalidates_a_stream_that_reaches_eof_after_the_write() {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    server.plan("/menu", Plan::new(200, FRESH, b"before"));
    let mut request = server.request("/menu");
    request.fetch = Some(1);
    core.run(job(1, request), None).unwrap();
    let Outcome::FetchBody(BodyDelivery::Head(_, body)) = collect(&core, &woke).1 else {
        panic!("expected a streaming GET");
    };
    server.plan("/menu", Plan::new(204, &[], b""));
    let mut write = server.request("/menu");
    write.method = "POST".into();
    assert_eq!(ask(&core, &woke, job(2, write)).0.status, 204);
    assert!(
        matches!(body.read(PullMode::Available), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b == b"before")
    );
    assert!(
        matches!(body.read(PullMode::Available), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b.is_empty())
    );
    let mut cached = server.request("/menu");
    cached.cache = CacheMode::OnlyIfCached;
    core.run(job(3, cached), None).unwrap();
    assert!(matches!(
        collect(&core, &woke).1,
        Outcome::Failed {
            kind: FailureKind::Network,
            ..
        }
    ));
    assert_eq!(server.count(), 2);
}

#[test]
fn a_full_cache_budget_still_delivers_streams_and_returns_space_after_cancel() {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let payload = vec![b'x'; 2 << 20];
    let mut readers = Vec::new();
    let mut ticket = 0;
    let mut download = |path: &str| {
        ticket += 1;
        server.plan(path, Plan::new(200, FRESH, &payload));
        let mut request = server.request(path);
        request.fetch = Some(ticket);
        core.run(job(ticket, request), None).unwrap();
        let Outcome::FetchBody(BodyDelivery::Head(_, reader)) = collect(&core, &woke).1 else {
            panic!("expected a streaming GET");
        };
        let mut offset = 0;
        while offset < payload.len() {
            let Outcome::FetchBody(BodyDelivery::Chunk(bytes)) = reader.read(PullMode::Collect)
            else {
                panic!("cache pressure interrupted a download");
            };
            assert!(!bytes.is_empty());
            assert_eq!(bytes, payload[offset..offset + bytes.len()]);
            offset += bytes.len();
        }
        reader
    };
    for i in 0..super::super::CAPACITY / payload.len() {
        readers.push(download(&format!("/held-{i}")));
    }
    let finish = |reader: exact_runner::response_body::ResponseBody| {
        assert!(
            matches!(reader.read(PullMode::Available), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b.is_empty())
        );
    };
    finish(download("/extra"));
    let mut cached = server.request("/extra");
    cached.cache = CacheMode::OnlyIfCached;
    core.run(job(100, cached.clone()), None).unwrap();
    assert!(
        matches!(
            collect(&core, &woke).1,
            Outcome::Failed {
                kind: FailureKind::Network,
                ..
            }
        ),
        "partial readers exhausted the cache budget"
    );
    for reader in readers {
        reader.cancel();
    }
    finish(download("/extra"));
    let (hit, cached) = ask(&core, &woke, job(101, cached));
    assert!(cached);
    assert_eq!(hit.body, payload);
}

#[test]
fn a_late_304_answers_its_caller_without_restoring_the_old_representation() {
    for streamed in [true, false] {
        revalidate_after_replacement(streamed);
    }
}

fn revalidate_after_replacement(streamed: bool) {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let request = |ticket, mode| get(&server, "/menu", ticket, mode);
    server.plan(
        "/menu",
        Plan::new(
            200,
            &[("Cache-Control", "max-age=0"), ("ETag", r#""old""#)],
            b"old",
        ),
    );
    core.run(request(1, CacheMode::Default), None).unwrap();
    let old = reader(&core, &woke);
    assert_eq!(chunk(&old), b"old");
    assert!(chunk(&old).is_empty());

    let (release, held) = channel();
    let mut validation = Plan::new(304, FRESH, b"");
    validation.held = Some(held);
    server.plan("/menu", validation);
    core.run(request(2, CacheMode::Default), None).unwrap();
    server.seen(2);
    assert_eq!(first(&server.headers(1), "if-none-match"), Some(r#""old""#));
    server.plan("/menu", Plan::new(200, FRESH, b"new"));
    if streamed {
        core.run(request(3, CacheMode::Default), None).unwrap();
        let newer = reader(&core, &woke);
        assert_eq!(chunk(&newer), b"new");
        assert!(chunk(&newer).is_empty());
    } else {
        assert_eq!(
            ask(&core, &woke, job(3, server.request("/menu"))).0.body,
            b"new"
        );
    }

    release.send(()).unwrap();
    let (ticket, outcome, _) = collect(&core, &woke);
    assert_eq!(ticket, 2);
    assert!(matches!(outcome, Outcome::Response(r) if r.status == 200 && r.body == b"old"));
    let (hit, cached) = ask(&core, &woke, request(4, CacheMode::OnlyIfCached));
    assert!(cached);
    assert_eq!(hit.body, b"new");
}

#[test]
fn both_executors_deliver_a_partial_get_without_waiting_for_eof() {
    for asynchronous in [false, true] {
        for mode in [CacheMode::Default, CacheMode::NoStore] {
            let server = Server::new();
            let (core, woke) = server.core(asynchronous, true);
            let (release, wait) = channel();
            let mut reply = Plan::new(201, &[("Content-Type", "application/octet-stream")], b"A");
            reply.declares = Some(4);
            reply.after = Some(wait);
            server.plan("/partial", reply);
            core.run(get(&server, "/partial", 1, mode), None).unwrap();
            let Outcome::FetchBody(BodyDelivery::Head(head, body)) = collect(&core, &woke).1 else {
                panic!("the executor must expose the head before EOF");
            };
            assert_eq!(head.status, 201);
            assert_eq!(chunk(&body), b"A");
            body.cancel();
            release.send(()).unwrap();
        }
    }
}

/// Takes every pull thread the cores on this test thread have left but one,
/// until dropped.
struct Crowd(Arc<AtomicUsize>, usize);
impl Crowd {
    fn leave_one(core: &Core) -> Self {
        let workers = core.shared.bodies.workers.clone();
        let taken = crate::response_body::BODY_WORKERS - workers.load(Ordering::Acquire) - 1;
        workers.fetch_add(taken, Ordering::AcqRel);
        Self(workers, taken)
    }
}
impl Drop for Crowd {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::AcqRel);
    }
}

fn refused_for_a_worker(core: &Core, woke: &Receiver<()>, server: &Server, ticket: u64) {
    core.run(get(server, "/second", ticket, CacheMode::NoStore), None)
        .unwrap();
    let refused = collect(core, woke).1;
    assert!(
        matches!(refused, Outcome::Failed { kind: FailureKind::Refused, message } if message.contains("native worker"))
    );
}

/// The host work a module's body pull is.
struct PullWork;
impl exact_runner::HostWork for PullWork {}

/// Read `body` as a module does: a handoff to the body's own thread.
fn pull(core: &Core, body: &ResponseBody, ticket: u64, mode: PullMode) -> Result<(), String> {
    let mut request = Request::continuation::<PullWork>(ticket).independent(mode.max_bytes());
    request.fetch_body_pull = Some(BodyPull {
        body: body.clone(),
        mode,
    });
    let body = body.clone();
    core.run_owned(
        job(ticket, request),
        Some(OwnedWork::Later(Box::new(move |reply| {
            body.pull(mode, reply)
        }))),
    )
}

fn pulled(core: &Core, woke: &Receiver<()>, ticket: u64) -> Outcome {
    let (got, outcome, _) = collect(core, woke);
    assert_eq!(got, ticket);
    outcome
}

fn aborted(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Failed {
            kind: FailureKind::Aborted,
            ..
        }
    )
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let end = Instant::now() + HANG;
    while !holds() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

const OCTET: &[(&str, &str)] = &[("Content-Type", "application/octet-stream")];

/// The next body `core` opens reads from a transport that reports each read
/// it blocks in, until the body is aborted.
fn blocked(core: &Core) -> Receiver<()> {
    use ibex2::{boundary::HostError, stdlib::fetch::BodySource};
    /// Keeps its registration so the abort can wake it.
    struct Blocked(
        Sender<()>,
        Receiver<()>,
        #[allow(dead_code)] ibex2::stdlib::abort::AbortRegistration,
    );
    impl BodySource for Blocked {
        fn read(&mut self, _: &mut [u8]) -> Result<usize, HostError> {
            let _ = self.0.send(());
            let _ = self.1.recv();
            Err(HostError::Failed("the transport was aborted".into()))
        }
    }
    let (inside, blocked) = channel();
    core.shared.bodies.hooks.lock().unwrap().transport = Some(Box::new(move |signal| {
        let (wake, woken) = channel();
        let registration = signal.register(move || {
            let _ = wake.send(());
        });
        Box::new(Blocked(inside, woken, registration))
    }));
    blocked
}

#[test]
fn an_open_body_reserves_its_pull_worker_before_connecting() {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let _crowd = Crowd::leave_one(&core);

    server.plan("/first", Plan::new(200, FRESH, b"first"));
    core.run(get(&server, "/first", 1, CacheMode::NoStore), None)
        .unwrap();
    let first = reader(&core, &woke);
    refused_for_a_worker(&core, &woke, &server, 2);
    assert_eq!(server.count(), 1);
    assert_eq!(chunk(&first), b"first");
    drop(first);

    server.plan("/second", Plan::new(200, FRESH, b"second"));
    core.run(get(&server, "/second", 3, CacheMode::NoStore), None)
        .unwrap();
    assert_eq!(chunk(&reader(&core, &woke)), b"second");
}

#[test]
fn open_bodies_neither_refuse_a_later_executor_nor_take_another_s_last_worker() {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let (other, _) = server.core(false, true);
    let crowd = Crowd::leave_one(&core);
    let open = &core.shared.bodies.open;
    open.fetch_add(crate::response_body::OPEN_BODIES, Ordering::AcqRel);
    // While this executor refuses for its own window, another takes the
    // process's last pull thread.
    let (checked, check) = channel();
    core.shared.bodies.hooks.lock().unwrap().refusing = Some(Box::new({
        let shared = other.shared.clone();
        let request = get(&server, "/other", 9, CacheMode::NoStore).request;
        move || {
            let admitted = crate::response_body::admit(&shared, &request);
            checked.send(matches!(admitted, Ok(Some(_)))).unwrap();
        }
    }));
    core.run(get(&server, "/second", 1, CacheMode::NoStore), None)
        .unwrap();
    let refused = collect(&core, &woke).1;
    assert!(
        matches!(refused, Outcome::Failed { kind: FailureKind::Refused, message } if message.contains("too many open"))
    );
    assert!(
        check.recv_timeout(HANG).unwrap(),
        "a full window took the last pull thread"
    );
    assert_eq!(
        crowd.0.load(Ordering::Acquire),
        crate::response_body::BODY_WORKERS - 1
    );
    open.fetch_sub(crate::response_body::OPEN_BODIES, Ordering::AcqRel);

    server.plan("/first", Plan::new(200, FRESH, b"first"));
    core.run(get(&server, "/first", 2, CacheMode::NoStore), None)
        .unwrap();
    let _first = reader(&core, &woke);
    let (later, later_woke) = server.core(false, true);
    server.plan("/plain", Plan::new(200, FRESH, b"plain"));
    let (plain, _) = ask(&later, &later_woke, job(3, server.request("/plain")));
    assert_eq!(plain.body, b"plain");
}

#[derive(Clone, Copy, Debug)]
enum Crowded {
    /// Every lane-1 worker waits for a server.
    Workers,
    /// Running requests leave less than a whole-body pull reserves.
    Bytes,
    /// Every lane-1 ticket is taken.
    Tickets,
}

#[test]
fn a_pull_needs_no_lane_worker_bytes_or_ticket() {
    for asynchronous in [false, true] {
        for crowded in [Crowded::Workers, Crowded::Bytes, Crowded::Tickets] {
            let server = Server::new();
            let (core, woke) = server.core(asynchronous, true);
            server.plan("/body", Plan::new(200, OCTET, b"A"));
            core.run(get(&server, "/body", 1, CacheMode::NoStore), None)
                .unwrap();
            let body = reader(&core, &woke);
            let ceilings = match crowded {
                Crowded::Workers => vec![1 << 10; INDEPENDENT],
                Crowded::Bytes => vec![MAX_BODY, 3840 << 10],
                Crowded::Tickets => vec![1 << 10; COUNTS[1]],
            };
            let mut release = Vec::new();
            for (n, ceiling) in ceilings.iter().enumerate() {
                let (go, held) = channel();
                let mut plan = Plan::new(200, OCTET, b"late");
                plan.held = Some(held);
                server.plan("/wait", plan);
                release.push(go);
                let mut request = server.request("/wait");
                request.http = HttpScheduling::Independent {
                    max_response_bytes: *ceiling as u32,
                };
                core.run(job(10 + n as u64, request), None).unwrap();
            }
            server.seen(1 + ceilings.len().min(INDEPENDENT));
            {
                let state = core.shared.state.lock().unwrap();
                let room = BYTES[1] - state.bytes[1];
                match crowded {
                    Crowded::Workers => {}
                    Crowded::Bytes => assert!(
                        room < PullMode::Collect.max_bytes() as usize,
                        "{room} bytes left"
                    ),
                    Crowded::Tickets => {
                        assert_eq!(state.counts[1] - state.streams.len(), COUNTS[1]);
                    }
                }
            }
            pull(&core, &body, 2, PullMode::Collect).unwrap();
            assert!(
                matches!(pulled(&core, &woke, 2), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b == b"A"),
                "{crowded:?}, asynchronous: {asynchronous}"
            );
            drop(release);
        }
    }
}

fn timed_out(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Failed {
            kind: FailureKind::Timeout,
            ..
        }
    )
}

/// A body of one byte, then a wait, with a deadline that passes only when
/// the test calls `response_body::tests::expire`.
fn timed_body(server: &Server, core: &Core, woke: &Receiver<()>) -> (ResponseBody, Sender<()>) {
    let (release, wait) = channel();
    let mut plan = Plan::new(200, OCTET, b"A");
    plan.declares = Some(2);
    plan.after = Some(wait);
    server.plan("/body", plan);
    let mut request = get(server, "/body", 1, CacheMode::NoStore);
    request.request.timeout_ms = Some(3_600_000);
    core.run(request, None).unwrap();
    (reader(core, woke), release)
}

#[test]
fn a_deadline_that_passes_between_reads_times_out_the_next_one() {
    for asynchronous in [false, true] {
        let server = Server::new();
        let (core, woke) = server.core(asynchronous, true);
        let (body, _release) = timed_body(&server, &core, &woke);
        pull(&core, &body, 2, PullMode::Available).unwrap();
        assert!(
            matches!(pulled(&core, &woke, 2), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b == b"A")
        );
        crate::response_body::tests::expire(&body);
        assert!(crate::response_body::tests::ended(&body));
        pull(&core, &body, 3, PullMode::Available).unwrap();
        let outcome = pulled(&core, &woke, 3);
        assert!(
            timed_out(&outcome),
            "{outcome:?}, asynchronous: {asynchronous}"
        );
    }
}

#[test]
fn a_deadline_times_out_a_pull_queued_behind_the_read_it_interrupts() {
    for asynchronous in [false, true] {
        let server = Server::new();
        let (core, woke) = server.core(asynchronous, true);
        let inside = blocked(&core);
        let (body, _release) = timed_body(&server, &core, &woke);
        pull(&core, &body, 2, PullMode::Available).unwrap();
        inside.recv_timeout(HANG).unwrap();
        pull(&core, &body, 3, PullMode::Available).unwrap();
        crate::response_body::tests::expire(&body);
        for ticket in [2, 3] {
            let outcome = pulled(&core, &woke, ticket);
            assert!(
                timed_out(&outcome),
                "pull {ticket}: {outcome:?}, asynchronous: {asynchronous}"
            );
        }
    }
}

#[test]
fn pulls_have_a_window_of_their_own_for_this_executor_s_bodies_only() {
    for asynchronous in [false, true] {
        let server = Server::new();
        let (core, woke) = server.core(asynchronous, true);
        let (other, _) = server.core(asynchronous, true);
        // Independent continuations fill their own window.
        let (handed, replies) = channel();
        let mut held = Vec::new();
        for ticket in 100..116 {
            let handed = handed.clone();
            core.run_owned(
                job(
                    ticket,
                    Request::continuation::<PullWork>(ticket).independent(4096),
                ),
                Some(OwnedWork::Later(Box::new(move |reply| {
                    handed.send(reply).unwrap()
                }))),
            )
            .unwrap();
            held.push(replies.recv_timeout(HANG).unwrap());
        }
        let inside = blocked(&core);
        server.plan("/body", Plan::new(200, OCTET, b"A"));
        core.run(get(&server, "/body", 1, CacheMode::NoStore), None)
            .unwrap();
        let body = reader(&core, &woke);
        let window = crate::response_body::OPEN_BODIES as u64;
        for ticket in 2..2 + window {
            pull(&core, &body, ticket, PullMode::Available).unwrap();
        }
        inside.recv_timeout(HANG).unwrap();
        let full = pull(&core, &body, 1000, PullMode::Available).unwrap_err();
        assert!(full.contains("fetch body pulls"), "{full}");
        let foreign = pull(&other, &body, 1001, PullMode::Available).unwrap_err();
        assert!(foreign.contains("another executor"), "{foreign}");
        // The read in the transport and those queued behind it settle aborted.
        body.cancel();
        for _ in 0..window {
            assert!(aborted(&collect(&core, &woke).1));
        }
        pull(&core, &body, 1002, PullMode::Available).unwrap();
        assert!(aborted(&pulled(&core, &woke, 1002)));
        drop(held);
    }
}

#[test]
fn a_pull_blocked_through_cancel_or_retirement_keeps_its_thread_s_slot_until_it_exits() {
    for asynchronous in [false, true] {
        for retire in [false, true] {
            let server = Server::new();
            let (core, woke) = server.core(asynchronous, true);
            let (rival, rival_woke) = server.core(asynchronous, true);
            let budget = core.shared.bodies.clone();
            let _crowd = Crowd::leave_one(&core);
            let inside = blocked(&core);
            server.plan("/held", Plan::new(200, OCTET, b"A"));
            core.run(get(&server, "/held", 1, CacheMode::NoStore), None)
                .unwrap();
            let body = reader(&core, &woke);
            pull(&core, &body, 2, PullMode::Available).unwrap();
            inside.recv_timeout(HANG).unwrap();

            // Hold the thread as it exits, before its slot goes.
            let (exiting, exited) = channel();
            let (finish, finished) = channel::<()>();
            budget.hooks.lock().unwrap().exiting = Some(Box::new(move || {
                exiting.send(()).unwrap();
                finished.recv().unwrap();
            }));
            if retire {
                drop(core);
            } else {
                body.cancel();
                assert!(aborted(&pulled(&core, &woke, 2)));
            }
            exited.recv_timeout(HANG).unwrap();
            assert_eq!(
                budget.open.load(Ordering::Acquire),
                0,
                "the window's place goes at the abort"
            );
            refused_for_a_worker(&rival, &rival_woke, &server, 3);

            finish.send(()).unwrap();
            until("the thread's slot was not let go", || {
                budget.workers.load(Ordering::Acquire) < crate::response_body::BODY_WORKERS
            });
            server.plan("/second", Plan::new(200, FRESH, b"second"));
            rival
                .run(get(&server, "/second", 4, CacheMode::NoStore), None)
                .unwrap();
            assert_eq!(chunk(&reader(&rival, &rival_woke)), b"second");
            drop(body);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Eof,
    Failure,
    Cancel,
    Retire,
}

#[test]
fn a_body_thread_exits_at_eof_a_failure_or_an_abort_while_its_reader_is_held() {
    use ibex2::{boundary::HostError, stdlib::fetch::BodySource};
    struct Reset;
    impl BodySource for Reset {
        fn read(&mut self, _: &mut [u8]) -> Result<usize, HostError> {
            Err(HostError::Failed("connection reset".into()))
        }
    }
    for asynchronous in [false, true] {
        for end in [End::Eof, End::Failure, End::Cancel, End::Retire] {
            let server = Server::new();
            let (core, woke) = server.core(asynchronous, true);
            let workers = core.shared.bodies.workers.clone();
            let before = workers.load(Ordering::Acquire);
            if end == End::Failure {
                core.shared.bodies.hooks.lock().unwrap().transport =
                    Some(Box::new(|_| Box::new(Reset)));
            }
            // Cancel and retirement come while the thread waits for a pull.
            let (_more, tail) = channel();
            let mut plan = Plan::new(200, OCTET, b"A");
            if matches!(end, End::Cancel | End::Retire) {
                plan.declares = Some(4);
                plan.after = Some(tail);
            }
            server.plan("/body", plan);
            core.run(get(&server, "/body", 1, CacheMode::NoStore), None)
                .unwrap();
            let body = reader(&core, &woke);
            assert_eq!(workers.load(Ordering::Acquire), before + 1);
            pull(&core, &body, 2, PullMode::Available).unwrap();
            let first = pulled(&core, &woke, 2);
            if end == End::Failure {
                assert!(matches!(first, Outcome::Failed { .. }), "{first:?}");
            } else {
                assert!(matches!(&first, Outcome::FetchBody(BodyDelivery::Chunk(b)) if b == b"A"));
            }
            match end {
                End::Eof => {
                    pull(&core, &body, 3, PullMode::Available).unwrap();
                    assert!(
                        matches!(pulled(&core, &woke, 3), Outcome::FetchBody(BodyDelivery::Chunk(b)) if b.is_empty())
                    );
                }
                End::Failure => {}
                End::Cancel => body.cancel(),
                End::Retire => drop(core),
            }
            until(&format!("{end:?}: the body thread kept its slot"), || {
                workers.load(Ordering::Acquire) == before
            });
            drop(body);
        }
    }
}

#[test]
fn a_full_reader_pool_refuses_another_body_and_preserves_newer_buffered_replies() {
    let server = Server::new();
    let (core, woke) = server.core(false, true);
    let mut readers = Vec::new();
    for index in 0..crate::response_body::OPEN_BODIES {
        let path = if index == 0 {
            "/menu".to_owned()
        } else {
            format!("/hold-{index}")
        };
        server.plan(&path, Plan::new(200, FRESH, b"old"));
        core.run(
            get(&server, &path, index as u64 + 1, CacheMode::Default),
            None,
        )
        .unwrap();
        readers.push(reader(&core, &woke));
    }
    let ticket = crate::response_body::OPEN_BODIES as u64 + 1;
    let admitted = server.count();
    core.run(get(&server, "/menu", ticket, CacheMode::Default), None)
        .unwrap();
    assert!(matches!(
        collect(&core, &woke).1,
        Outcome::Failed {
            kind: FailureKind::Refused,
            ..
        }
    ));
    assert_eq!(server.count(), admitted);
    server.plan("/menu", Plan::new(200, FRESH, b"new"));
    let (new, _) = ask(&core, &woke, job(ticket + 1, server.request("/menu")));
    assert_eq!(new.body, b"new");
    assert_eq!(chunk(&readers[0]), b"old");
    assert!(chunk(&readers[0]).is_empty());
    let (hit, cached) = ask(
        &core,
        &woke,
        get(&server, "/menu", ticket + 2, CacheMode::OnlyIfCached),
    );
    assert!(cached);
    assert_eq!(hit.body, b"new");
    readers.pop();
    server.plan("/available", Plan::new(200, FRESH, b"again"));
    core.run(
        get(&server, "/available", ticket + 3, CacheMode::Default),
        None,
    )
    .unwrap();
    assert_eq!(chunk(&reader(&core, &woke)), b"again");
}

#[test]
fn observing_an_uncacheable_response_invalidates_the_old_entry_before_a_pull() {
    for redirect in [false, true] {
        let server = Server::new();
        let (core, woke) = server.core(false, true);
        server.plan("/menu", Plan::new(200, FRESH, b"old"));
        assert_eq!(
            ask(&core, &woke, job(1, server.request("/menu"))).0.body,
            b"old"
        );
        if redirect {
            server.plan("/menu", Plan::new(302, &[("location", "/other")], b""));
            server.plan("/other", Plan::new(200, FRESH, b"new"));
        } else {
            server.plan(
                "/menu",
                Plan::new(500, &[("cache-control", "no-store")], b"error"),
            );
        }
        core.run(get(&server, "/menu", 2, CacheMode::Reload), None)
            .unwrap();
        let Outcome::FetchBody(BodyDelivery::Head(head, body)) = collect(&core, &woke).1 else {
            panic!("expected response headers");
        };
        assert_eq!(head.status, if redirect { 200 } else { 500 });
        core.run(get(&server, "/menu", 3, CacheMode::OnlyIfCached), None)
            .unwrap();
        assert!(matches!(
            collect(&core, &woke).1,
            Outcome::Failed {
                kind: FailureKind::Network,
                ..
            }
        ));
        body.cancel();
    }
}
