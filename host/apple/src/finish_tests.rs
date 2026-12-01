//! A batch says whether the app must finish work an answer started when that
//! changes, so the session keeps the app running from a request with
//! effects' send until it lands and the storage its reply's turn started is
//! persisted (LLP 1146 D2, LLP 1097 D10).
use super::*;
use exact_kernel::MonospaceMeasurer;
use exact_plan::Value;
use exact_runner::{Answer, DataError, Event, Outcome, Request, Response, Store};

/// The host work these tests hand out (LLP 1047.001 D12).
struct TestWork;
impl exact_runner::HostWork for TestWork {}

const APP: &str = r##"shape Row
  n: number
component A
  state n = 0
  resource row = row(n) as shape Row
  action bump
    n = n + 1
  view
    button press=bump testId="bump"
      text `row ${row.n}`
"##;

/// `row` asks with a POST, one per argument.
#[derive(Clone, Default)]
struct Posts;
impl DataSource for Posts {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }
    fn answer(&mut self, _: &mut Store, _: &str, args: &[Value]) -> Result<Answer, DataError> {
        let url = format!("https://example.test/row/{:?}", args[0]);
        Ok(Answer::Later(Request::post_json(&url, "{}")))
    }
    fn parse(
        &mut self,
        _: &mut Store,
        _: &str,
        _: &[Value],
        _: Outcome,
    ) -> Result<Answer, DataError> {
        Ok(Answer::Now(Value::record(vec![Value::Number(1.0)])))
    }
}

/// `row` asks with a POST, and its reply's turn starts one storage
/// operation, which lands when the host answers it.
#[derive(Clone, Default)]
struct PostsThenStores {
    left: u64,
    out: bool,
}
impl DataSource for PostsThenStores {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }
    fn answer(&mut self, _: &mut Store, _: &str, args: &[Value]) -> Result<Answer, DataError> {
        Posts.answer(&mut Store::default(), "row", args)
    }
    fn parse(
        &mut self,
        _: &mut Store,
        _: &str,
        _: &[Value],
        _: Outcome,
    ) -> Result<Answer, DataError> {
        self.left += 1;
        Ok(Answer::Now(Value::record(vec![Value::Number(1.0)])))
    }
    fn background(&mut self, _: &Store) -> Option<Request> {
        if self.out || self.left == 0 {
            return None;
        }
        self.out = true;
        Some(Request::continuation::<TestWork>(exact_runner::BACKGROUND))
    }
    fn background_landed(&mut self, _: &Store, _: Outcome) -> Result<Option<Request>, DataError> {
        self.out = false;
        self.left -= 1;
        Ok(None)
    }
    fn background_state(&self) -> Option<exact_runner::BackgroundState> {
        Some(exact_runner::BackgroundState {
            queued: self.left - u64::from(self.out),
            in_flight: u64::from(self.out),
            ..Default::default()
        })
    }
}

fn said(batch: &str) -> Option<bool> {
    let v: serde_json::Value = serde_json::from_str(batch).unwrap();
    v.get("mustFinish").map(|must| must.as_bool().unwrap())
}

fn ok() -> Outcome {
    Outcome::Response(Response {
        status: 200,
        headers: Vec::new(),
        body: b"{}".to_vec(),
    })
}

#[test]
fn a_batch_says_the_app_must_finish_from_a_post_s_send_until_it_lands() {
    let plan = contract::compile(APP).unwrap().encode();
    let (mut host, boot) = Host::boot(
        &plan,
        Posts,
        Box::new(MonospaceMeasurer::default()),
        390.0,
        844.0,
    )
    .unwrap();
    assert_eq!(said(&boot), Some(true), "the first POST is out: {boot}");
    let _ = host.take_requests();
    let k = host.runner().kernel();
    let bump = k.node_by_key(k.find_by_test_id("bump")[0]).unwrap().id;
    let moved = host.dispatch_at(bump, Event::Press, 0.0);
    assert_eq!(
        said(&moved),
        None,
        "the newer POST is out, so nothing changed: {moved}"
    );
    let newer = host.take_requests().pop().expect("the newer POST").ticket;
    let landed = host.fulfill_all(vec![(newer, ok(), None)], 0.0);
    assert_eq!(said(&landed), Some(false), "{landed}");
}

#[test]
fn a_batch_says_the_app_must_finish_until_the_storage_a_reply_started_lands() {
    let plan = contract::compile(APP).unwrap().encode();
    let (mut host, boot) = Host::boot(
        &plan,
        PostsThenStores::default(),
        Box::new(MonospaceMeasurer::default()),
        390.0,
        844.0,
    )
    .unwrap();
    assert_eq!(said(&boot), Some(true), "the POST is out: {boot}");
    assert_eq!(
        host.agent(r#"{"op":"clockCounts"}"#),
        r#"{"inflight":1,"background":0}"#
    );
    let post = host.take_requests().pop().expect("the POST").ticket;
    let landed = host.fulfill_all(vec![(post, ok(), None)], 0.0);
    assert_eq!(
        said(&landed),
        None,
        "its reply's storage follows it, so nothing changed: {landed}"
    );
    assert_eq!(
        host.agent(r#"{"op":"clockCounts"}"#),
        r#"{"inflight":0,"background":1}"#
    );
    let storage = host.take_requests().pop().expect("the storage").ticket;
    assert_eq!(
        host.agent(r#"{"op":"clockCounts"}"#),
        r#"{"inflight":1,"background":1}"#
    );
    let stored = host.fulfill_all(vec![(storage, Outcome::Storage(Vec::new()), None)], 0.0);
    assert_eq!(
        host.agent(r#"{"op":"clockCounts"}"#),
        r#"{"inflight":0,"background":0}"#
    );
    assert_eq!(said(&stored), Some(false), "{stored}");
}

#[test]
fn quit_drain_lands_queued_writes_and_background_storage_without_canvas_draws_or_unrelated_actions()
{
    use exact_runner::exact_canvas::{Context2d, DrawError, Frame};
    use std::cell::Cell;
    use std::rc::Rc;

    const DRAIN_APP: &str = r##"
component A
  state qThen = 0
  state otherThen = 0
  state timerRan = 0
  mutation q as shape number queue then onQ
  mutation other as shape number then onOther
  task tick mount
    after(1, onTimer)
  action queueTwo
    send other = fast()
    send q = save(1)
    send q = save(2)
  action onQ
    qThen = qThen + 1
    setScheme("dark")
  action onOther
    otherThen = otherThen + 1
  action onTimer
    timerRan = timerRan + 1
  view
    column
      button press=queueTwo testId="go"
        text `${qThen}:${otherThen}:${timerRan}`
      canvas surface=spark(qThen) width=100 height=50
"##;

    #[derive(Default)]
    struct DrainData {
        draws: Rc<Cell<u32>>,
        asked: Vec<f64>,
        bg_left: u64,
        bg_out: bool,
        next_token: u64,
    }
    impl DataSource for DrainData {
        fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(source.into()))
        }
        fn answer(
            &mut self,
            _: &mut Store,
            source: &str,
            args: &[Value],
        ) -> Result<Answer, DataError> {
            match source {
                "save" => {
                    let Value::Number(n) = args[0] else {
                        return Err(DataError::BadArguments("number".into()));
                    };
                    self.asked.push(n);
                    self.next_token += 1;
                    Ok(Answer::Later(Request::continuation::<TestWork>(
                        self.next_token,
                    )))
                }
                "fast" => Ok(Answer::Now(Value::Number(1.0))),
                other => Err(DataError::UnknownSource(other.into())),
            }
        }
        fn parse(
            &mut self,
            _: &mut Store,
            source: &str,
            args: &[Value],
            _: Outcome,
        ) -> Result<Answer, DataError> {
            if source == "save" && matches!(args.first(), Some(Value::Number(n)) if *n == 2.0) {
                self.bg_left += 1;
            }
            Ok(Answer::Now(Value::Number(0.0)))
        }
        fn background(&mut self, _: &Store) -> Option<Request> {
            if self.bg_out || self.bg_left == 0 {
                return None;
            }
            self.bg_out = true;
            Some(Request::continuation::<TestWork>(exact_runner::BACKGROUND))
        }
        fn background_landed(
            &mut self,
            _: &Store,
            _: Outcome,
        ) -> Result<Option<Request>, DataError> {
            self.bg_out = false;
            self.bg_left -= 1;
            Ok(None)
        }
        fn background_state(&self) -> Option<exact_runner::BackgroundState> {
            Some(exact_runner::BackgroundState {
                queued: self.bg_left - u64::from(self.bg_out),
                in_flight: u64::from(self.bg_out),
                ..Default::default()
            })
        }
        fn canvas_surfaces(&self) -> Vec<(String, usize)> {
            vec![("spark".into(), 1)]
        }
        fn draw_2d(
            &mut self,
            _: &str,
            args: &[Value],
            ctx: &Context2d,
            _: &Frame,
        ) -> Result<bool, DrawError> {
            self.draws.set(self.draws.get() + 1);
            let n = match args[0] {
                Value::Number(n) => n,
                _ => 0.0,
            };
            ctx.fill_rect(0.0, 0.0, n + 1.0, 10.0);
            Ok(true)
        }
    }

    let draws = Rc::new(Cell::new(0));
    let data = DrainData {
        draws: draws.clone(),
        ..Default::default()
    };
    let plan = contract::compile(DRAIN_APP).unwrap().encode();
    let (mut host, _boot) = Host::boot(
        &plan,
        data,
        Box::new(MonospaceMeasurer::default()),
        390.0,
        844.0,
    )
    .unwrap();
    let draws_before_drain = draws.get();
    assert!(draws_before_drain >= 1, "boot drew the 2D canvas");

    let k = host.runner().kernel();
    let go = k.node_by_key(k.find_by_test_id("go")[0]).unwrap().id;
    let queued = host.dispatch_at(go, Event::Press, 0.0);
    assert_eq!(
        said(&queued),
        Some(true),
        "queued continuation sets mustFinish"
    );
    let first = host
        .take_requests()
        .pop()
        .expect("first queued continuation")
        .ticket;

    // Enter close/quit drain mode (`land_then(4)`) on a frozen clock (now = 0).
    let entered = host.land_then(4);
    let draws_at_drain_start = draws.get();
    assert_no_canvas_or_commands(&entered);

    // First send lands at t = 5 (making `after(1, onTimer)` overdue too) ->
    // still mustFinish (second waits), zero canvas draws.
    let first_landed = host.fulfill_all(vec![(first, Outcome::Storage(Vec::new()), None)], 5.0);
    assert_eq!(said(&first_landed), None, "mustFinish stays true");
    assert!(host.runner().must_finish());
    assert_no_canvas_or_commands(&first_landed);
    assert_eq!(draws.get(), draws_at_drain_start);

    // Drain due queue turns -> required `onQ` runs and dispatches send 2,
    // suppressing `onQ`'s `setScheme` command, canvas draws, and unrelated work.
    let step = host.land_then(4);
    assert_no_canvas_or_commands(&step);
    assert_eq!(draws.get(), draws_at_drain_start);
    let second = host
        .take_requests()
        .pop()
        .expect("second queued send")
        .ticket;

    // Second send lands -> starts background storage write; mustFinish stays true.
    let second_landed = host.fulfill_all(vec![(second, Outcome::Storage(Vec::new()), None)], 5.0);
    assert_eq!(
        said(&second_landed),
        None,
        "background write keeps mustFinish true"
    );
    assert!(host.runner().must_finish());
    assert_no_canvas_or_commands(&second_landed);
    let bg = host
        .take_requests()
        .pop()
        .expect("background storage")
        .ticket;

    // Terminal `onQ` (nothing waiting) must not run.
    let terminal = host.land_then(4);
    assert_no_canvas_or_commands(&terminal);

    // Background storage lands -> mustFinish turns false, still zero canvas draws.
    let done = host.fulfill_all(vec![(bg, Outcome::Storage(Vec::new()), None)], 5.0);
    assert_eq!(said(&done), Some(false), "{done}");
    assert!(!host.runner().must_finish());
    assert_eq!(draws.get(), draws_at_drain_start);
    assert_eq!(host.runner().data_ref().asked, vec![1.0, 2.0]);
    let state: serde_json::Value = serde_json::from_str(&host.agent(r#"{"op":"state"}"#)).unwrap();
    assert_eq!(state["slots"]["qThen"].as_f64(), Some(1.0));
    assert_eq!(state["slots"]["otherThen"].as_f64(), Some(0.0));
    assert_eq!(state["slots"]["timerRan"].as_f64(), Some(0.0));
}

fn assert_no_canvas_or_commands(batch: &str) {
    let v: serde_json::Value = serde_json::from_str(batch).unwrap();
    assert_ne!(
        v.get("canvas").and_then(|x| x.as_bool()),
        Some(true),
        "{batch}"
    );
    assert_ne!(
        v.get("canvasOwed").and_then(|x| x.as_bool()),
        Some(true),
        "{batch}"
    );
    let ops = v["ops"].as_array().unwrap();
    assert!(
        !ops.iter().any(|op| matches!(
            op.get("op").and_then(|x| x.as_str()),
            Some("canvas2d" | "surface" | "command")
        )),
        "drain batch emitted forbidden canvas/surface/command op: {batch}"
    );
}
