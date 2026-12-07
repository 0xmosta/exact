//! Per-name secret store invalidation (#3597): a store write asks again only
//! resources whose asks in this run read the written secret name; external
//! reads (files, SQLite, native calls, watched topics, device facts) are not
//! invalidated by secret writes.
use exact_kernel::Kernel;
use exact_plan::Value;
use exact_runner::{Answer, DataError, DataSource, Outcome, Request, Response, Runner, Store};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const DISJOINT: &str = r##"shape Row
  v: string
shape Done
  ok: bool
component App
  state pokes = 0
  resource a = read_a() as shape Row else empty()
  resource b = read_b() as shape Row else empty()
  resource ext = read_ext() as shape Row else empty()
  mutation wrote as shape Done
  action write_a
    send wrote = write_a()
  action write_b
    send wrote = write_b()
  action poke
    pokes = pokes + 1
  view
    text `${a.v} ${b.v} ${ext.v} ${pokes}`
"##;

#[derive(Default)]
struct DisjointState {
    asks: HashMap<String, usize>,
    seq: usize,
    async_reads: bool,
}

struct Disjoint(Arc<Mutex<DisjointState>>);

impl DataSource for Disjoint {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }

    fn answer(
        &mut self,
        store: &mut Store,
        source: &str,
        _: &[Value],
    ) -> Result<Answer, DataError> {
        let mut s = self.0.lock().unwrap();
        *s.asks.entry(source.into()).or_default() += 1;
        let async_reads = s.async_reads;
        let row = |v: &str| Answer::Now(Value::record(vec![Value::str(v)]));
        match source {
            "read_a" => {
                let v = store.get("a").unwrap_or("none").to_owned();
                if async_reads {
                    Ok(Answer::Later(Request::get(&format!(
                        "https://example.test/a/{v}"
                    ))))
                } else {
                    Ok(row(&v))
                }
            }
            "read_b" => {
                let v = store.get("b").unwrap_or("none").to_owned();
                if async_reads {
                    Ok(Answer::Later(Request::get(&format!(
                        "https://example.test/b/{v}"
                    ))))
                } else {
                    Ok(row(&v))
                }
            }
            "read_ext" => {
                store.observe_external_read();
                store.observe_native_call();
                store.observe_topic("sqlite:notes");
                Ok(row("ext"))
            }
            "write_a" => {
                s.seq += 1;
                let v = format!("a{}", s.seq);
                store
                    .set("a", &v)
                    .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                Ok(Answer::Now(Value::record(vec![Value::Bool(true)])))
            }
            "write_b" => {
                s.seq += 1;
                let v = format!("b{}", s.seq);
                store
                    .set("b", &v)
                    .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                Ok(Answer::Now(Value::record(vec![Value::Bool(true)])))
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }

    fn parse(
        &mut self,
        store: &mut Store,
        source: &str,
        _: &[Value],
        outcome: Outcome,
    ) -> Result<Answer, DataError> {
        let Outcome::Response(Response { body, .. }) = outcome else {
            return Err(DataError::Unavailable(format!("{outcome:?}")));
        };
        let text = String::from_utf8(body).unwrap();
        let key = match source {
            "read_a" => "a",
            "read_b" => "b",
            _ => return Err(DataError::UnknownSource(source.into())),
        };
        let mut s = self.0.lock().unwrap();
        s.seq += 1;
        let next = format!("{text}:{}", s.seq);
        store
            .set(key, &next)
            .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
        Ok(Answer::Now(Value::record(vec![Value::str(&next)])))
    }

    fn grants(&self) -> &str {
        "secret.keep a\nsecret.keep b"
    }
}

fn ok(body: &str) -> Outcome {
    Outcome::Response(Response {
        status: 200,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    })
}

#[test]
fn writing_a_reasks_only_a_not_disjoint_secret_or_external_readers() {
    let state = Arc::new(Mutex::new(DisjointState::default()));
    let plan = contract::compile(DISJOINT).unwrap();
    let mut r = Runner::boot(
        plan.clone(),
        super::boxed(Disjoint(state.clone())),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    assert!(
        r.resource_reads_store("ext"),
        "external read still marks device dependence"
    );
    let count = |name: &str| state.lock().unwrap().asks.get(name).copied().unwrap_or(0);
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (1, 1, 1)
    );

    r.act("write_a", vec![]).unwrap();
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (2, 1, 1),
        "writing `a` must re-ask only `read_a`, not `read_b` or `read_ext`"
    );

    r.act("write_b", vec![]).unwrap();
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (2, 2, 1),
        "writing `b` must re-ask only `read_b`, not `read_a` or `read_ext`"
    );

    // Reload carries per-name read sets across same-logic replacement.
    let mut reloaded = Runner::boot_carrying(
        plan,
        super::boxed(Disjoint(state.clone())),
        Kernel::with_monospace(),
        &r.carry(),
        Default::default(),
        "/",
    )
    .unwrap();
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (2, 2, 1)
    );
    reloaded.act("write_a", vec![]).unwrap();
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (3, 2, 1),
        "after reload, writing `a` still re-asks only `read_a`"
    );

    // Peer snapshot refresh (`store_changed`) re-asks only readers of the changed secret.
    reloaded
        .store_changed(
            vec![
                (
                    "a".into(),
                    reloaded.store().get("a").unwrap().as_bytes().to_vec(),
                ),
                ("b".into(), b"peer-b".to_vec()),
            ],
            exact_plan::PersistScope::App,
            None,
        )
        .unwrap();
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (3, 3, 1),
        "store_changed changing `b` must re-ask only `read_b`"
    );
}

#[test]
fn concurrent_disjoint_writers_settle_without_cancelling_or_ping_ponging() {
    let state = Arc::new(Mutex::new(DisjointState {
        async_reads: true,
        ..Default::default()
    }));
    let plan = contract::compile(DISJOINT).unwrap();
    let mut r = Runner::boot(
        plan,
        super::boxed(Disjoint(state.clone())),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let reqs = r.take_requests();
    assert_eq!(reqs.len(), 2);
    let ticket_a = reqs.iter().find(|q| q.target == "a").unwrap().ticket;
    let ticket_b = reqs.iter().find(|q| q.target == "b").unwrap().ticket;

    // `a` lands and writes a fresh value to secret `a`: `b` must stay in flight.
    r.fulfill(ticket_a, ok("day")).unwrap();
    assert!(
        r.holds(ticket_b),
        "writing `a` must not let go of `b`'s in-flight request"
    );
    assert!(
        r.take_requests().is_empty(),
        "neither `a` nor `b` should re-ask"
    );

    // `b` lands and writes a fresh value to secret `b`: `a` must not re-ask.
    r.fulfill(ticket_b, ok("plan")).unwrap();
    assert!(
        r.take_requests().is_empty(),
        "writing `b` must not re-ask `a` or `b`"
    );
    let count = |name: &str| state.lock().unwrap().asks.get(name).copied().unwrap_or(0);
    assert_eq!(
        (count("read_a"), count("read_b"), count("read_ext")),
        (1, 1, 1)
    );
}

#[test]
fn synchronous_disjoint_writers_settle_in_one_pass_without_cycle() {
    const SYNC_WRITERS: &str = r##"shape Row
  v: string
component App
  resource a = sync_a() as shape Row
  resource b = sync_b() as shape Row
  view
    text `${a.v} ${b.v}`
"##;
    struct SyncWriters(usize);
    impl DataSource for SyncWriters {
        fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(s.into()))
        }
        fn answer(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
        ) -> Result<Answer, DataError> {
            self.0 += 1;
            let key = match source {
                "sync_a" => "a",
                "sync_b" => "b",
                _ => return Err(DataError::UnknownSource(source.into())),
            };
            let _ = store.get(key);
            let next = format!("{key}:{}", self.0);
            store
                .set(key, &next)
                .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
            Ok(Answer::Now(Value::record(vec![Value::str(&next)])))
        }
        fn grants(&self) -> &str {
            "secret.keep a\nsecret.keep b"
        }
    }
    let plan = contract::compile(SYNC_WRITERS).unwrap();
    let r = Runner::boot(
        plan,
        super::boxed(SyncWriters(0)),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .expect("disjoint read-modify-write resources must settle without cycling");
    assert_eq!(
        r.resource("a"),
        Some(&Value::record(vec![Value::str("a:1")]))
    );
    assert_eq!(
        r.resource("b"),
        Some(&Value::record(vec![Value::str("b:2")]))
    );
}

#[test]
fn multi_step_parse_writing_its_own_secret_does_not_self_cancel() {
    const MULTI: &str = r##"shape Row
  v: string
component App
  state pokes = 0
  resource sync = sync() as shape Row else empty()
  resource watch_cursor = watch_cursor() as shape Row
  resource other = other() as shape Row
  action poke
    pokes = pokes + 1
  view
    text `${sync.v} ${watch_cursor.v} ${other.v} ${pokes}`
"##;
    #[derive(Default)]
    struct MultiState {
        asks: HashMap<String, usize>,
    }
    struct Multi(Arc<Mutex<MultiState>>);
    impl DataSource for Multi {
        fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(s.into()))
        }
        fn answer(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
        ) -> Result<Answer, DataError> {
            *self
                .0
                .lock()
                .unwrap()
                .asks
                .entry(source.into())
                .or_default() += 1;
            match source {
                "sync" => {
                    let cur = store.get("cursor").unwrap_or("p1");
                    Ok(Answer::Later(Request::get(&format!(
                        "https://example.test/page/{cur}"
                    ))))
                }
                "watch_cursor" => Ok(Answer::Now(Value::record(vec![Value::str(
                    store.get("cursor").unwrap_or("none"),
                )]))),
                "other" => Ok(Answer::Now(Value::record(vec![Value::str(
                    store.get("other").unwrap_or("none"),
                )]))),
                _ => Err(DataError::UnknownSource(source.into())),
            }
        }
        fn parse(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
            outcome: Outcome,
        ) -> Result<Answer, DataError> {
            let Outcome::Response(Response { body, .. }) = outcome else {
                return Err(DataError::Unavailable(format!("{outcome:?}")));
            };
            let text = String::from_utf8(body).unwrap();
            if source == "sync" && text == "more" {
                store
                    .set("cursor", "p2")
                    .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                return Ok(Answer::Later(Request::get("https://example.test/page/p2")));
            }
            Ok(Answer::Now(Value::record(vec![Value::str(&text)])))
        }
        fn grants(&self) -> &str {
            "secret.keep cursor\nsecret.keep other"
        }
    }

    let state = Arc::new(Mutex::new(MultiState::default()));
    let mut r = Runner::boot(
        contract::compile(MULTI).unwrap(),
        super::boxed(Multi(state.clone())),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let req1 = r.take_requests();
    assert_eq!(req1.len(), 1);
    let count = |name: &str| state.lock().unwrap().asks.get(name).copied().unwrap_or(0);
    assert_eq!(
        (count("sync"), count("watch_cursor"), count("other")),
        (1, 1, 1)
    );

    // Step 1's `parse` writes `cursor` and returns `Answer::Later(req2)`.
    r.fulfill(req1[0].ticket, ok("more")).unwrap();
    let req2 = r.take_requests();
    assert_eq!(req2.len(), 1);
    assert_eq!(req2[0].request.url, "https://example.test/page/p2");

    // A subsequent unrelated commit settles the pending `cursor` write: `watch_cursor`
    // re-asks, `other` does not, and `sync` must NOT self-cancel its follow-up request.
    r.act("poke", vec![]).unwrap();
    assert!(
        r.holds(req2[0].ticket),
        "`sync` must not self-cancel on next commit"
    );
    assert!(r.take_requests().is_empty());
    assert_eq!(
        (count("sync"), count("watch_cursor"), count("other")),
        (1, 2, 1),
        "`watch_cursor` re-asked on `cursor` write, `sync` and `other` untouched"
    );

    r.fulfill(req2[0].ticket, ok("done")).unwrap();
    assert_eq!(
        r.resource("sync"),
        Some(&Value::record(vec![Value::str("done")]))
    );
    assert_eq!(
        (count("sync"), count("watch_cursor"), count("other")),
        (1, 2, 1)
    );
}

#[test]
fn failed_readers_and_module_work_only_involve_readers_of_written_secret() {
    const MODWORK: &str = r##"shape Row
  v: string
shape Done
  ok: bool
component App
  state round = 0
  resource a = read_a(round) as shape Row else empty()
  resource b = read_b(round) as shape Row else empty()
  mutation kick as shape Done
  mutation write_a as shape Done
  mutation write_b as shape Done
  action bump
    round = round + 1
  action send_post
    send kick = post_a()
  action write_a_now
    send write_a = set_a()
  action write_b_now
    send write_b = set_b()
  view
    text `${a.v} ${b.v}`
"##;
    #[derive(Default)]
    struct MwState {
        asks: HashMap<String, usize>,
        fail_reads: bool,
        seq: usize,
    }
    struct Mw(Arc<Mutex<MwState>>);
    impl DataSource for Mw {
        fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(s.into()))
        }
        fn answer(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
        ) -> Result<Answer, DataError> {
            let mut s = self.0.lock().unwrap();
            *s.asks.entry(source.into()).or_default() += 1;
            let fail = s.fail_reads;
            match source {
                "read_a" => {
                    let v = store.get("a").unwrap_or("");
                    if fail && v.is_empty() {
                        return Err(DataError::Unavailable("missing a".into()));
                    }
                    Ok(Answer::Later(Request::get("https://example.test/a")))
                }
                "read_b" => {
                    let v = store.get("b").unwrap_or("");
                    if fail && v.is_empty() {
                        return Err(DataError::Unavailable("missing b".into()));
                    }
                    Ok(Answer::Later(Request::get("https://example.test/b")))
                }
                "post_a" => Ok(Answer::Later(Request::post_json(
                    "https://example.test/post",
                    "{}",
                ))),
                "set_a" => {
                    s.seq += 1;
                    store
                        .set("a", &format!("sa{}", s.seq))
                        .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                    Ok(Answer::Now(Value::record(vec![Value::Bool(true)])))
                }
                "set_b" => {
                    s.seq += 1;
                    store
                        .set("b", &format!("sb{}", s.seq))
                        .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                    Ok(Answer::Now(Value::record(vec![Value::Bool(true)])))
                }
                _ => Err(DataError::UnknownSource(source.into())),
            }
        }
        fn parse(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
            _: Outcome,
        ) -> Result<Answer, DataError> {
            match source {
                "read_a" => {
                    let v = store
                        .get("a")
                        .ok_or_else(|| DataError::Unavailable("no a".into()))?;
                    Ok(Answer::Now(Value::record(vec![Value::str(v)])))
                }
                "read_b" => {
                    let v = store
                        .get("b")
                        .ok_or_else(|| DataError::Unavailable("no b".into()))?;
                    Ok(Answer::Now(Value::record(vec![Value::str(v)])))
                }
                "post_a" => {
                    store
                        .set("a", "from_reply")
                        .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
                    Ok(Answer::Now(Value::record(vec![Value::Bool(true)])))
                }
                _ => Err(DataError::UnknownSource(source.into())),
            }
        }
        fn keep_sent(
            &mut self,
            _: &Store,
            letting: &[exact_runner::InFlight<'_>],
            _: bool,
        ) -> Vec<Option<u64>> {
            letting
                .iter()
                .map(|f| (f.source == "post_a").then_some(77))
                .collect()
        }
        fn module_delivery(
            &mut self,
            store: &mut Store,
            token: u64,
            _: Outcome,
        ) -> Result<Option<Request>, DataError> {
            assert_eq!(token, 77);
            store
                .set("a", "from_module_work")
                .map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
            Ok(None)
        }
        fn grants(&self) -> &str {
            "secret.keep a\nsecret.keep b"
        }
    }

    // Part A: failed readers — a reply writing `a` re-asks only failed reader `a`, not `b`.
    let state = Arc::new(Mutex::new(MwState::default()));
    let mut r = Runner::boot(
        contract::compile(MODWORK).unwrap(),
        super::boxed(Mw(state.clone())),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    for q in r.take_requests() {
        let _ = r.fulfill(q.ticket, ok(""));
    }
    assert_eq!(
        r.failed_resources().len(),
        2,
        "both fail while `a` and `b` are absent"
    );
    r.act("send_post", vec![]).unwrap();
    let post = r.take_requests();
    assert_eq!(post.len(), 1);
    r.fulfill(post[0].ticket, ok("")).unwrap();
    let reasked = r.take_requests();
    assert_eq!(
        reasked
            .iter()
            .map(|q| q.target.as_str())
            .collect::<Vec<_>>(),
        ["a"],
        "reply writing `a` must re-ask only failed reader `a`, not `b`"
    );

    // Part B: module work writing `a` marks `a` to re-ask after reply, leaves `b` alone,
    // and an unrelated ordinary write to `b` does NOT lapse `a`'s module-work wait.
    let state2 = Arc::new(Mutex::new(MwState::default()));
    let mut r = Runner::boot_stored(
        contract::compile(MODWORK).unwrap(),
        super::boxed(Mw(state2.clone())),
        Kernel::with_monospace(),
        vec![("a".into(), b"1".to_vec()), ("b".into(), b"1".to_vec())],
        Default::default(),
        "/",
    )
    .unwrap();
    let initial = r.take_requests();
    let ticket_a = initial.iter().find(|q| q.target == "a").unwrap().ticket;
    let ticket_b = initial.iter().find(|q| q.target == "b").unwrap().ticket;
    // Start a POST mutation and then replace it so the first POST becomes module work.
    r.act("send_post", vec![]).unwrap();
    let post1 = r.take_requests()[0].ticket;
    r.act("send_post", vec![]).unwrap();
    let _post2 = r.take_requests()[0].ticket;
    // Module work lands and writes `a`: `a` waits for reply; `b` is completely untouched.
    r.fulfill(post1, ok("")).unwrap();
    assert!(r.holds(ticket_a) && r.holds(ticket_b));
    assert!(r.take_requests().is_empty());
    // An ordinary write to `b` replaces `b` immediately, and must NOT lapse `a`'s wait!
    r.act("write_b_now", vec![]).unwrap();
    assert!(
        r.holds(ticket_a),
        "writing `b` must not lapse `a`'s module-work wait"
    );
    assert!(!r.holds(ticket_b), "writing `b` replaces `b` immediately");
    let after_b = r.take_requests();
    assert_eq!(
        after_b
            .iter()
            .map(|q| q.target.as_str())
            .collect::<Vec<_>>(),
        ["b"]
    );
    // An ordinary write to `a` DOES lapse `a`'s module-work wait.
    r.act("write_a_now", vec![]).unwrap();
    assert!(
        !r.holds(ticket_a),
        "writing `a` lapses `a`'s wait immediately"
    );
    let after_a = r.take_requests();
    assert_eq!(
        after_a
            .iter()
            .map(|q| q.target.as_str())
            .collect::<Vec<_>>(),
        ["a"]
    );
}

#[test]
fn adopt_store_reasks_only_readers_of_changed_secret_at_activation() {
    const ACTIVATE: &str = r##"shape Row
  v: string
component App
  resource a = read_a() as shape Row
  resource b = read_b() as shape Row
  view
    text `${a.v} ${b.v}`
"##;
    struct ReadyLater {
        ready: bool,
        asks: Arc<Mutex<(usize, usize)>>,
    }
    impl DataSource for ReadyLater {
        fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(s.into()))
        }
        fn answer(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
        ) -> Result<Answer, DataError> {
            let mut n = self.asks.lock().unwrap();
            match source {
                "read_a" => {
                    n.0 += 1;
                    Ok(Answer::Now(Value::record(vec![Value::str(
                        store.get("a").unwrap_or("none"),
                    )])))
                }
                "read_b" => {
                    n.1 += 1;
                    Ok(Answer::Now(Value::record(vec![Value::str(
                        store.get("b").unwrap_or("none"),
                    )])))
                }
                _ => Err(DataError::UnknownSource(source.into())),
            }
        }
        fn ready(&self) -> bool {
            self.ready
        }
        fn grants(&self) -> &str {
            "secret.keep a\nsecret.keep b"
        }
    }
    let asks = Arc::new(Mutex::new((0, 0)));
    let mut r = Runner::boot_stored(
        contract::compile(ACTIVATE).unwrap(),
        super::boxed(ReadyLater {
            ready: true,
            asks: asks.clone(),
        }),
        Kernel::with_monospace(),
        vec![("a".into(), b"1".to_vec()), ("b".into(), b"1".to_vec())],
        Default::default(),
        "/",
    )
    .unwrap();
    assert_eq!(*asks.lock().unwrap(), (1, 1));
    let change = r
        .adopt_store(vec![
            ("a".into(), b"2".to_vec()),
            ("b".into(), b"1".to_vec()),
        ])
        .unwrap();
    assert!(change.any && change.read);
    r.data_ready_after_store(change).unwrap();
    assert_eq!(
        *asks.lock().unwrap(),
        (2, 1),
        "data_ready_after_store must re-ask only `read_a`, not `read_b`"
    );
}

#[test]
fn continuing_parse_respects_lapsed_and_active_module_again_waits() {
    const PROG: &str = r##"shape Row
  v: string
component App
  state tick = 0
  resource a = res_a() as shape Row else empty()
  resource b = res_b() as shape Row else empty()
  mutation post as shape Row
  action send_post
    send post = post_m()
  action noop
    tick = tick + 1
  view
    text `${a.v} ${b.v} ${tick}`
"##;
    #[derive(Clone, Copy)]
    enum Mode {
        LapsedRevive,
        ActiveReadB,
    }
    struct Source {
        mode: Mode,
        a_step: usize,
        b_step: usize,
        kept: Option<u64>,
    }
    impl DataSource for Source {
        fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(s.into()))
        }
        fn answer(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
        ) -> Result<Answer, DataError> {
            match source {
                "res_a" => Ok(Answer::Later(Request::get("https://a.test/1"))),
                "res_b" => {
                    let _ = store.get("a");
                    Ok(Answer::Later(Request::get("https://b.test/1")))
                }
                "post_m" => {
                    let mut req = Request::get("https://post.test/go");
                    req.method = "POST".into();
                    Ok(Answer::Later(req))
                }
                _ => Err(DataError::UnknownSource(source.into())),
            }
        }
        fn parse(
            &mut self,
            store: &mut Store,
            source: &str,
            _: &[Value],
            _: Outcome,
        ) -> Result<Answer, DataError> {
            match source {
                "res_a" => {
                    self.a_step += 1;
                    if self.a_step == 1 {
                        match self.mode {
                            Mode::LapsedRevive => store.set("a", "2").unwrap(),
                            Mode::ActiveReadB => store.set("b", "1").unwrap(),
                        }
                        return Ok(Answer::Later(Request::get("https://a.test/2")));
                    }
                    Ok(Answer::Now(Value::record(vec![Value::str("a-done")])))
                }
                "res_b" => {
                    self.b_step += 1;
                    if self.b_step == 1 {
                        match self.mode {
                            Mode::LapsedRevive => store.set("c", "1").unwrap(),
                            Mode::ActiveReadB => {
                                let _ = store.get("b");
                            }
                        }
                        return Ok(Answer::Later(Request::get("https://b.test/2")));
                    }
                    Ok(Answer::Now(Value::record(vec![Value::str("b-done")])))
                }
                _ => Ok(Answer::Now(Value::record(vec![Value::str("post-done")]))),
            }
        }
        fn keep_sent(
            &mut self,
            _: &Store,
            in_flight: &[exact_runner::InFlight<'_>],
            _: bool,
        ) -> Vec<Option<u64>> {
            in_flight
                .iter()
                .map(|f| {
                    (f.source == "post_m").then(|| {
                        let tok = self.kept.unwrap_or(0) + 1;
                        self.kept = Some(tok);
                        tok
                    })
                })
                .collect()
        }
        fn module_delivery(
            &mut self,
            store: &mut Store,
            _: u64,
            _: Outcome,
        ) -> Result<Option<Request>, DataError> {
            store.set("a", "1").unwrap();
            Ok(None)
        }
        fn grants(&self) -> &str {
            "secret.keep a\nsecret.keep b\nsecret.keep c"
        }
    }

    let boot = |mode| {
        Runner::boot_stored(
            contract::compile(PROG).unwrap(),
            super::boxed(Source {
                mode,
                a_step: 0,
                b_step: 0,
                kept: None,
            }),
            Kernel::with_monospace(),
            vec![
                ("a".into(), b"0".to_vec()),
                ("b".into(), b"0".to_vec()),
                ("c".into(), b"0".to_vec()),
            ],
            Default::default(),
            "/",
        )
        .unwrap()
    };

    // Case 1: another continuing parse wrote `a`, lapsing `b`'s module_again wait.
    // `b`'s continuing parse writing `c` must NOT revive the lapsed wait.
    let mut r = boot(Mode::LapsedRevive);
    let init = r.take_requests();
    let a1 = init.iter().find(|q| q.target == "a").unwrap().ticket;
    let b1 = init.iter().find(|q| q.target == "b").unwrap().ticket;
    r.act("send_post", vec![]).unwrap();
    let post1 = r.take_requests()[0].ticket;
    r.act("send_post", vec![]).unwrap();
    let _post2 = r.take_requests()[0].ticket;
    r.fulfill(post1, ok("")).unwrap();
    assert!(r.holds(b1));
    assert!(r.take_requests().is_empty());
    // `a` writes `a` in a continuing parse (no settle yet), lapsing `b`'s module_again wait.
    r.fulfill(a1, ok("")).unwrap();
    let _a2 = r.take_requests();
    // `b`'s continuing parse writes `c` and asks `b2`.
    r.fulfill(b1, ok("")).unwrap();
    let b2 = r.take_requests()[0].ticket;
    // Next settling commit must cancel `b2` immediately rather than reviving the lapsed wait.
    r.act("noop", vec![]).unwrap();
    assert!(
        !r.holds(b2),
        "lapsed module_again wait must not be revived by a continuing parse write"
    );
    let reasked = r.take_requests();
    assert_eq!(
        reasked
            .iter()
            .map(|q| q.target.as_str())
            .collect::<Vec<_>>(),
        ["b"]
    );

    // Case 2: another continuing parse wrote `b` (disjoint from `b`'s read of `a`),
    // so `b`'s module_again wait is still active. `b`'s continuing parse reading `b`
    // without writing must NOT drop its active wait on the next commit.
    let mut r = boot(Mode::ActiveReadB);
    let init = r.take_requests();
    let a1 = init.iter().find(|q| q.target == "a").unwrap().ticket;
    let b1 = init.iter().find(|q| q.target == "b").unwrap().ticket;
    r.act("send_post", vec![]).unwrap();
    let post1 = r.take_requests()[0].ticket;
    r.act("send_post", vec![]).unwrap();
    let _post2 = r.take_requests()[0].ticket;
    r.fulfill(post1, ok("")).unwrap();
    assert!(r.holds(b1));
    assert!(r.take_requests().is_empty());
    // `a` writes `b` in a continuing parse (disjoint from `b`'s read of `a`).
    r.fulfill(a1, ok("")).unwrap();
    let _a2 = r.take_requests();
    // `b`'s continuing parse reads `b` without writing and asks `b2`.
    r.fulfill(b1, ok("")).unwrap();
    let b2 = r.take_requests()[0].ticket;
    // Next settling commit must keep `b2` in flight while its module_again wait stands.
    r.act("noop", vec![]).unwrap();
    assert!(
        r.holds(b2),
        "active module_again wait must not be dropped when continuing parse reads a newer secret"
    );
    assert!(r.take_requests().is_empty());
    // Once `b2` lands, `b` is asked again from its deferred module-work refresh.
    r.fulfill(b2, ok("")).unwrap();
    let after = r.take_requests();
    assert_eq!(
        after.iter().map(|q| q.target.as_str()).collect::<Vec<_>>(),
        ["b"]
    );
}
