use super::super::*;
use crate::failure::FailureCode;
use crate::{Answer, Completion, DataError, FailureKind, Outcome, Request, Response, Store};
use exact_kernel::{Kernel, NodeType};
use exact_plan::{asm::Asm, builder::PlanBuilder, Opcode, RegionKind, TypeKind, Value};
use std::sync::{Arc, Mutex};

/// Each source answers later with a GET of `/<source>/<first argument>` and
/// parses a body as a string, or as an option (`NONE`, `SOME:<s>`), or
/// `OVERRUN` as a turn over its budget; `feed` answers at once while `now` or
/// `fail_now` is set. `cache` and `peek` read `token` when asked, and `cache`
/// writes it when answered, as does a body ending in `!`. `open` answers at
/// once whether `token` is unwritten; once it is written, it refuses its
/// commit while `refuse` is set. `in_flight` counts what it last heard is in flight.
#[derive(Default)]
struct Fixture {
    now: bool,
    fail_now: bool,
    refuse: bool,
    wake_ms: Option<u64>,
    in_flight: Option<usize>,
}

fn failed(code: FailureCode, message: String) -> DataError {
    DataError::Failed(code, message, String::new())
}

impl DataSource for Fixture {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        unreachable!("the fixture implements answer")
    }

    fn answer(
        &mut self,
        store: &mut Store,
        source: &str,
        args: &[Value],
    ) -> Result<Answer, DataError> {
        match source {
            "cache" | "peek" => _ = store.get("token"),
            "open" if self.refuse && store.get("token").is_some() => {
                return Err(DataError::BadArguments("written".into()))
            }
            "open" => return Ok(Answer::Now(Value::Bool(store.get("token").is_none()))),
            "feed" if self.now => return Ok(Answer::Now(Value::str("now"))),
            "feed" if self.fail_now => return Err(failed(FailureCode::Error, "down".into())),
            _ => {}
        }
        let arg = args.first().and_then(Value::as_str).unwrap_or("");
        let mut request = Request::get(&format!("https://example.test/{source}/{arg}"));
        request.wake_ms = self.wake_ms;
        Ok(Answer::Later(request))
    }

    fn grants(&self) -> &str {
        "secret.keep token\n"
    }

    fn parse(
        &mut self,
        store: &mut Store,
        source: &str,
        _: &[Value],
        o: Outcome,
    ) -> Result<Answer, DataError> {
        let body = match o {
            Outcome::Response(r) if r.body == b"OVERRUN" => {
                return Err(DataError::Overrun("over its budget".into()))
            }
            Outcome::Response(r) => String::from_utf8(r.body).unwrap(),
            Outcome::Failed { kind, message } => {
                return Err(failed(FailureCode::of_kind(kind), message))
            }
            other => panic!("unexpected outcome {other:?}"),
        };
        if source == "cache" || body.ends_with('!') {
            store.set("token", "written")?;
        }
        Ok(Answer::Now(
            match (body.as_str(), body.strip_prefix("SOME:")) {
                ("NONE", _) => Value::NONE,
                (_, Some(s)) => Value::some(Value::str(s)),
                _ => Value::str(&body),
            },
        ))
    }

    fn forgotten(&mut self, _: &Store, in_flight: &[crate::InFlight<'_>]) {
        self.in_flight = Some(in_flight.len());
    }
}

fn reply(body: &str) -> Outcome {
    Outcome::Response(Response {
        status: 200,
        headers: vec![],
        body: body.into(),
    })
}

fn boot(plan: Plan, fixture: Fixture) -> Runner<Fixture> {
    Runner::boot(
        plan,
        fixture,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

fn compiled(resources: &str) -> Plan {
    let source = format!(
        "component App\n{resources}  action redo\n    refresh a\n  view\n    text \"held\"\n"
    );
    contract::compile(&source).unwrap()
}

fn ticket(sent: &[crate::RequestOut], target: &str) -> u64 {
    sent.iter().find(|q| q.target == target).unwrap().ticket
}

#[test]
fn a_reply_brings_a_kept_result_on_either_entry_and_no_clock_waits_on_it() {
    let mut r = boot(
        compiled("  resource a = feed(\"a\") as shape string\n  resource b = feed(\"b\") as shape string\n  resource o = other(\"o\") as shape string\n"),
        Fixture::default(),
    );
    let sent = r.take_requests();
    r.faults().hold_source("feed").unwrap();
    // Requests still in transport are waited on, held or not.
    assert_eq!(r.in_flight().len(), 3);
    r.fulfill(ticket(&sent, "a"), reply("A")).unwrap();
    let b = sent.iter().find(|q| q.target == "b").unwrap();
    let completion = Completion::Reply {
        outcome: reply("B"),
        timing: None,
    };
    r.deliver(b.completion.as_ref().unwrap().take().unwrap(), completion)
        .unwrap();
    // Another source's reply commits around the kept results and asks nothing again.
    r.fulfill(ticket(&sent, "o"), reply("O")).unwrap();
    assert!(r.take_requests().is_empty());
    assert_eq!(r.resource("o"), Some(&Value::str("O")));
    for (i, name) in ["a", "b"].into_iter().enumerate() {
        assert_eq!(r.resource(name), Some(&Value::str("")));
        assert!(r.resources[i].pending && !r.resources[i].current);
    }
    assert!(!r.has_pending() && r.in_flight().is_empty() && r.held_requests().is_empty());
    let kept = r.kept_requests();
    let state = crate::agent::handle(&r, r#"{"op":"state"}"#);
    for (name, ticket) in &kept {
        assert!(state.contains(&format!(
            r#"{{"name":"{name}","ticket":{ticket},"hold":"source"}}"#
        )));
    }
    assert!(!state.contains(r#""held":true"#), "{state}");
    // Neither the sent ticket nor the kept one takes a reply.
    assert!(r
        .fulfill(ticket(&sent, "a"), reply("late"))
        .unwrap()
        .is_none());
    assert!(r.fulfill(kept[0].1, reply("forged")).unwrap().is_none());
    let released = r.release_source("feed").unwrap();
    assert!(released.error.is_none() && released.receipts.len() == 2);
    assert_eq!(
        (r.resource("a"), r.resource("b")),
        (Some(&Value::str("A")), Some(&Value::str("B")))
    );
    assert!(!r.resources[0].pending && r.resources[0].current && r.kept_requests().is_empty());
    let again = r.release_source("feed").unwrap_err();
    assert_eq!(again, "release source feed: no hold is armed for feed");

    // A failure is kept the same way, and fails its resource at release.
    r.faults().hold_source("feed").unwrap();
    r.act("redo", vec![]).unwrap();
    let failed = Outcome::Failed {
        kind: FailureKind::Network,
        message: "offline".into(),
    };
    let asked = r.take_requests()[0].ticket;
    r.fulfill(asked, failed.clone()).unwrap();
    assert!(r.resources[0].pending && r.failed_resources().is_empty());
    // The source hears that the request has ended.
    assert_eq!(r.data().in_flight, Some(0));
    assert!(r.release_source("feed").unwrap().error.is_none());
    assert!(!r.resources[0].pending && r.failed_resources() == [("a", "offline")]);

    // So is the failure that ends an overrun's re-ask wait, and no re-ask is due.
    r.faults().hold_source("feed").unwrap();
    r.act("redo", vec![]).unwrap();
    let asked = r.take_requests()[0].ticket;
    r.fulfill(asked, reply("OVERRUN")).unwrap();
    assert!(r.reask_due_ms().is_some());
    r.fulfill(r.pending()[0].1, failed).unwrap();
    assert!(r.reask_due_ms().is_none() && r.kept_requests().len() == 1);
    assert!(r.release_source("feed").unwrap().error.is_none());
    assert!(!r.resources[0].pending && r.failed_resources() == [("a", "offline")]);

    // A kept result is no longer work of the invocation that asked it, as a
    // wake's or a tool call's: its request has ended.
    r.faults().hold_source("feed").unwrap();
    r.as_cause(provenance::Cause::call(false, 7), |r| {
        r.act_named("redo", vec![])
    })
    .unwrap();
    let asked = r.take_requests()[0].ticket;
    assert!(r.invocation_owns(7));
    r.fulfill(asked, reply("A")).unwrap();
    assert!(!r.invocation_owns(7) && r.kept_requests().len() == 1);
    r.release_source("feed").unwrap();

    // This runner keeps no result given at once: such an ask is refused by name.
    r.faults().hold_source("feed").unwrap();
    for (now, fail_now) in [(true, false), (false, true)] {
        (r.data().now, r.data().fail_now) = (now, fail_now);
        let refused = format!("{:?}", r.act("redo", vec![]).unwrap_err());
        let why = "hold source feed: a was answered at once, which this runner does not keep yet";
        assert!(refused.contains(why), "{refused}");
    }
}

#[test]
fn release_publishes_in_the_order_results_became_ready_and_one_source_at_a_time() {
    // `second` reads `a`, so publishing `a` first would retire `second` unpublished.
    let mut r = boot(
        compiled("  resource a = feed(\"1\") as shape string\n  resource second = feed(a) as shape string\n  resource o = other(\"o\") as shape string\n"),
        Fixture { wake_ms: Some(500), ..Default::default() },
    );
    let sent = r.take_requests();
    r.faults().hold_source("feed").unwrap();
    r.faults().hold_source("other").unwrap();
    assert_eq!(r.data_timer_due_ms(), Some(500.0));
    for (target, body) in [("o", "O"), ("second", "S"), ("a", "F")] {
        r.fulfill(ticket(&sent, target), reply(body)).unwrap();
    }
    // A kept result's request has ended, and its race timer with it.
    assert_eq!(r.data_timer_due_ms(), None);
    let released = r.release_source("feed").unwrap();
    assert!(released.error.is_none() && released.receipts.len() == 2);
    assert_eq!(
        (r.resource("a"), r.resource("second")),
        (Some(&Value::str("F")), Some(&Value::str("S")))
    );
    // `a`'s value changed `second`'s arguments: it is asked again, unheld.
    let asked = r.take_requests();
    assert!(asked.len() == 1 && asked[0].request.url.ends_with("/feed/F"));
    assert_eq!(r.resource("o"), Some(&Value::str("")));
    assert!(r.release_source("other").unwrap().receipts.len() == 1);
    assert_eq!(r.resource("o"), Some(&Value::str("O")));
}

#[test]
fn a_kept_results_turn_settles_what_it_wrote_and_the_result_stands_until_release() {
    let mut r = boot(
        compiled("  resource a = cache(\"a\") as shape string\n  resource p = peek(\"p\") as shape string\n  resource o = other(\"o\") as shape string\n"),
        Fixture::default(),
    );
    let sent = r.take_requests();
    r.fulfill(ticket(&sent, "p"), reply("P")).unwrap();
    r.faults().hold_source("cache").unwrap();
    // `a`'s turn wrote the store it and `p` read: `p` is asked again in that commit.
    r.fulfill(ticket(&sent, "a"), reply("A")).unwrap();
    let asked = r.take_requests();
    assert!(asked.len() == 1 && asked[0].target == "p");
    // `o`'s commit settles `a` against what its own turn wrote.
    r.fulfill(ticket(&sent, "o"), reply("O")).unwrap();
    assert!(r.take_requests().is_empty() && r.kept_requests().len() == 1);
    assert_eq!(r.release_source("cache").unwrap().receipts.len(), 1);
    assert_eq!(r.resource("a"), Some(&Value::str("A")));
    assert!(r.take_requests().is_empty());
}

/// Resources `a` and `b` of `feed`, `some("init")` until answered, and an
/// action `go` that refreshes both; `a` while `open`. `unwrap(a)` is read by a
/// derive, whose trap refuses a commit, or by a `when` region, whose trap
/// poisons the runner; with the region, `b` is asked only while `a != none`.
/// A module row links the modules, so a reply's handles are watched.
fn trapping(poisons: bool) -> Plan {
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
    let string = b.primitive(TypeKind::String);
    let boolean = b.primitive(TypeKind::Bool);
    let open = b.resource("open", "open", &[], boolean, None);
    let tracks = b.source("tracks", &[], string);
    b.module(
        tracks,
        ("tracks", "tracks"),
        "tracks",
        false,
        false,
        "never",
        "",
        "{}",
    );
    let option = b.option(string);
    let init = Value::some(Value::str("init"));
    let first = b.resource("a", "feed", &[], option, Some(&init));
    let second = b.resource("b", "feed", &[], option, Some(&init));
    let mut gate = Asm::new();
    gate.load_resource(open);
    let gate = b.code(gate);
    b.set_resource_gate(first, gate);
    let mut read = Asm::new();
    read.load_resource(first).simple(Opcode::Unwrap);
    let root = b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
    if poisons {
        let ok = b.str("ok");
        read.str(ok).simple(Opcode::Eq);
        let (cond, unit) = (b.code(read), b.constant(&Value::Unit));
        b.region(RegionKind::When, Some(root), None, 0, cond, unit, 2);
        let mut some = Asm::new();
        some.load_resource(first)
            .simple(Opcode::None)
            .simple(Opcode::Ne);
        let some = b.code(some);
        b.set_resource_gate(second, some);
    } else {
        let read = b.code(read);
        b.derive("shown", string, read);
    }
    let mut go = Asm::new();
    go.refresh(first).refresh(second);
    let go = b.code(go);
    b.action("go", &[], &[], go);
    b.finish().unwrap()
}

/// The handle ids the implementation is told to dispose of.
fn disposals(r: &Runner<Fixture>) -> Arc<Mutex<Vec<String>>> {
    let disposed: Arc<Mutex<Vec<String>>> = Default::default();
    let seen = disposed.clone();
    r.native_slot().host(Some(Arc::new(move |body: Vec<u8>, _| {
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let ids = body["dispose"].as_array().unwrap().iter();
        seen.lock()
            .unwrap()
            .extend(ids.map(|id| id.as_str().unwrap().to_owned()));
    })));
    disposed
}

/// `go`, then the replies to `a` and `b`, each carrying handle `<target><n>`.
fn answer_both(r: &mut Runner<Fixture>, (a, b): (&str, &str), n: usize) {
    r.act("go", vec![]).unwrap();
    let sent = r.take_requests();
    for (target, body) in [("a", a), ("b", b)] {
        let asked = ticket(&sent, target);
        r.arrive(asked, "tracks".into(), vec![format!("{target}{n}")]);
        r.fulfill(asked, reply(body)).unwrap();
    }
}

#[test]
fn a_kept_replys_handles_are_disposed_of_when_it_is_let_go_and_delivered_when_published() {
    let mut r = boot(trapping(false), Fixture::default());
    let disposed = disposals(&r);
    r.faults().hold_source("feed").unwrap();
    answer_both(&mut r, ("SOME:a", "SOME:b"), 0);
    assert!(disposed.lock().unwrap().is_empty());
    // Refreshed, the kept results are let go unpublished, and their handles
    // with them once that commit stands.
    r.act("go", vec![]).unwrap();
    assert_eq!(*disposed.lock().unwrap(), ["a0", "b0"]);
    assert_eq!(r.take_requests().len(), 2);
    answer_both(&mut r, ("SOME:a", "SOME:b"), 1);
    assert_eq!(r.release_source("feed").unwrap().receipts.len(), 2);
    assert_eq!(*disposed.lock().unwrap(), ["a0", "b0"]);
    assert_eq!(r.resource("a"), Some(&Value::some(Value::str("a"))));
    // A turn that closes its own resource's gate lets its result go in the
    // commit that keeps it, and the reply's handles with it.
    r.faults().hold_source("feed").unwrap();
    answer_both(&mut r, ("SOME:a!", "SOME:b"), 2);
    assert_eq!(*disposed.lock().unwrap(), ["a0", "b0", "a2"]);
    assert_eq!(r.kept_requests().len(), 1);
}

#[test]
fn a_turn_whose_write_refuses_its_commit_is_kept_and_counted_once_as_a_failure() {
    let fixture = Fixture {
        refuse: true,
        ..Default::default()
    };
    let mut r = boot(trapping(false), fixture);
    let disposed = disposals(&r);
    r.faults().hold_source("feed").unwrap();
    answer_both(&mut r, ("SOME:a!", "SOME:b"), 0);
    assert_eq!(*disposed.lock().unwrap(), ["a0"]);
    let faults = r.faults().json();
    assert!(faults.contains(r#""hits":2"#), "{faults}");
    assert!(r.release_source("feed").unwrap().error.is_none());
    assert!(r.failed_resources().len() == 1 && r.failed_resources()[0].0 == "a");
    assert_eq!(r.resource("b"), Some(&Value::some(Value::str("b"))));
}

#[test]
fn a_refused_first_publication_fails_its_resource_and_a_poisoning_one_ends_the_release() {
    for poisons in [false, true] {
        let mut r = boot(trapping(poisons), Fixture::default());
        let disposed = disposals(&r);
        r.faults().hold_source("feed").unwrap();
        answer_both(&mut r, ("NONE", "SOME:ok"), 0);
        let released = r.release_source("feed").unwrap();
        assert!(r.pending().is_empty() && r.kept_requests().is_empty());
        if poisons {
            // Poison disposes of the handles kept with `b`, which the
            // poisoning commit let go first, then the refused publication's.
            assert_eq!(*disposed.lock().unwrap(), ["b0", "a0"]);
            assert!(r.is_poisoned() && released.error.is_some());
            assert_eq!(r.resource("b"), Some(&Value::some(Value::str("init"))));
        } else {
            // The refused publication's handles.
            assert_eq!(*disposed.lock().unwrap(), ["a0"]);
            assert!(!r.is_poisoned() && released.error.is_none() && released.receipts.len() == 2);
            assert_eq!(
                r.failed_resources().iter().map(|f| f.0).collect::<Vec<_>>(),
                ["a"]
            );
            assert_eq!(r.resource("b"), Some(&Value::some(Value::str("ok"))));
        }
    }
}

#[test]
fn a_replaced_runner_disposes_of_its_kept_handles_and_its_replacement_holds() {
    let mut r = boot(trapping(false), Fixture::default());
    let disposed = disposals(&r);
    r.faults().hold_source("feed").unwrap();
    answer_both(&mut r, ("SOME:a", "SOME:b"), 0);
    let carried = r.carry();
    let next = Runner::boot_carrying(
        trapping(false),
        Fixture::default(),
        Kernel::with_monospace(),
        &carried,
        Default::default(),
        "/",
    )
    .unwrap();
    assert!(disposed.lock().unwrap().is_empty() && next.faults().source_held("feed"));
    drop(r);
    assert_eq!(*disposed.lock().unwrap(), ["a0", "b0"]);
}

#[test]
fn a_kept_result_is_no_invocations_work_and_publishes_unowned_under_its_origin() {
    let source = "component App\n  resource a = feed(\"a\") as shape string\n  resource o = other(\"o\") as shape string\n  resource s = other(a) as shape string\n  tool both writes \"Refresh a and o.\" = both\n  tool one writes \"Refresh a.\" = redo\n  action both\n    refresh a\n    refresh o\n  action redo\n    refresh a\n  view\n    text \"held\"\n";
    let mut r = boot(contract::compile(source).unwrap(), Fixture::default());
    for _ in 0..2 {
        for q in r.take_requests() {
            r.fulfill(q.ticket, reply(&q.target)).unwrap();
        }
    }
    assert!(r.take_requests().is_empty());
    r.faults().hold_source("feed").unwrap();
    let call = |r: &mut Runner<Fixture>, tool| {
        let how = crate::CallHow {
            door: "agent".into(),
            ..Default::default()
        };
        let id = r.call_tool(tool, "{}", how).unwrap();
        r.advance(r.now_ms()).unwrap();
        (id, r.take_requests())
    };
    // The app's refresh lets `a`'s kept result go while the call still waits
    // on `o`: the call is not superseded, and ends when `o` lands.
    let (both, sent) = call(&mut r, "both");
    r.fulfill(ticket(&sent, "a"), reply("A")).unwrap();
    assert!(r.invocation_owns(both));
    r.act("redo", vec![]).unwrap();
    let redone = r.take_requests();
    r.fulfill(ticket(&sent, "o"), reply("O")).unwrap();
    r.advance(r.now_ms()).unwrap();
    assert!(!r.journal().any(|l| l.contains("superseded")));
    assert!(r.journal().any(|l| l.contains("tool both ok applied")));
    // A call whose only request is kept ends; at release, what its result's
    // publication asks keeps the call's origin and is no invocation's.
    r.fulfill(ticket(&redone, "a"), reply("A")).unwrap();
    let (one, sent) = call(&mut r, "one");
    r.fulfill(ticket(&sent, "a"), reply("B")).unwrap();
    assert!(!r.invocation_owns(one) && r.kept_requests().len() == 1);
    r.advance(r.now_ms()).unwrap();
    assert!(r.journal().any(|l| l.contains("tool one ok applied")));
    r.release_source("feed").unwrap();
    let asked = r.take_requests();
    assert!(asked.len() == 1 && asked[0].request.url.ends_with("/other/B"));
    assert_eq!(asked[0].request.reach.origin, crate::CallOrigin::Tool);
    assert!(!r.invocation_owns(one));
}
