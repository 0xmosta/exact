//! Close and quit drain for queued writes: `must_finish` covers unfinished
//! queues (in-flight requests regardless of HTTP method or continuation kind,
//! waiting sends, unsent sends, stalled queues) and any background storage
//! they start; `land_due(DueMode::Queues)` lands due queue turns and only the
//! `then` actions required to unblock waiting sends, without moving a frozen
//! clock or running unrelated actions.
use exact_kernel::Kernel;
use exact_plan::Value;
use exact_runner::{
    Answer, BackgroundState, DataError, DataSource, DueMode, HostWork, Outcome, Request, Runner,
    Store, BACKGROUND,
};

struct TestWork;
impl HostWork for TestWork {}

const QUEUE_APP: &str = r#"
component App
  state flag = 0
  state qThen = 0
  state otherThen = 0
  state timerRan = 0
  state changeRan = 0
  mutation q as shape number queue then onQ
  mutation other as shape number then onOther
  task tick mount
    after(1, onTimer)
  task watch when flag > 0 key=flag
    change(onChange)
  action sendQ(n: number)
    send q = save(n)
  action sendOther
    send other = fast()
  action flipFlag
    flag = flag + 1
  action onQ
    qThen = qThen + 1
  action onOther
    otherThen = otherThen + 1
  action onTimer
    timerRan = timerRan + 1
  action onChange
    changeRan = changeRan + 1
  view
    text `${qThen}:${otherThen}:${timerRan}:${changeRan}`
"#;

#[derive(Default)]
struct QueueSource {
    ready: bool,
    sync_values: Vec<f64>,
    start_bg_on_value: Option<f64>,
    bg_left: u64,
    bg_out: bool,
    asked: Vec<f64>,
    next_token: u64,
}

impl QueueSource {
    fn new() -> Self {
        Self {
            ready: true,
            next_token: 1,
            ..Default::default()
        }
    }
}

impl DataSource for QueueSource {
    fn ready(&self) -> bool {
        self.ready
    }

    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        unreachable!("answers through answer")
    }

    fn answer(&mut self, _: &mut Store, source: &str, args: &[Value]) -> Result<Answer, DataError> {
        match source {
            "save" => {
                let Value::Number(n) = args[0] else {
                    return Err(DataError::BadArguments("expected number".into()));
                };
                self.asked.push(n);
                if self.sync_values.contains(&n) {
                    if self.start_bg_on_value == Some(n) {
                        self.bg_left += 1;
                    }
                    return Ok(Answer::Now(Value::Number(n)));
                }
                let token = self.next_token;
                self.next_token += 1;
                // A non-HTTP continuation (like a secret lease, worker turn,
                // or released continuation): `effects == false`.
                Ok(Answer::Later(Request::continuation::<TestWork>(token)))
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
        if source == "save" {
            if let Some(Value::Number(n)) = args.first() {
                if self.start_bg_on_value == Some(*n) {
                    self.bg_left += 1;
                }
                return Ok(Answer::Now(Value::Number(*n)));
            }
        }
        Ok(Answer::Now(Value::Number(0.0)))
    }

    fn background(&mut self, _: &Store) -> Option<Request> {
        if self.bg_out || self.bg_left == 0 {
            return None;
        }
        self.bg_out = true;
        Some(Request::continuation::<TestWork>(BACKGROUND))
    }

    fn background_landed(&mut self, _: &Store, _: Outcome) -> Result<Option<Request>, DataError> {
        self.bg_out = false;
        self.bg_left -= 1;
        Ok(None)
    }

    fn background_state(&self) -> Option<BackgroundState> {
        Some(BackgroundState {
            queued: self.bg_left - u64::from(self.bg_out),
            in_flight: u64::from(self.bg_out),
            ..Default::default()
        })
    }
}

fn boot(src: &str, data: QueueSource) -> Runner<QueueSource> {
    let plan = contract::compile(src).unwrap_or_else(|e| panic!("{e:?}"));
    Runner::boot(
        plan,
        data,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

fn slot_num(r: &Runner<QueueSource>, name: &str) -> f64 {
    let state: serde_json::Value =
        serde_json::from_str(&exact_runner::agent::handle(r, r#"{"op":"state"}"#)).unwrap();
    state["slots"][name].as_f64().unwrap()
}

#[test]
fn unfinished_queue_continuation_waiting_sends_and_background_writes_keep_must_finish_true() {
    let mut data = QueueSource::new();
    data.start_bg_on_value = Some(2.0);
    let mut r = boot(QUEUE_APP, data);
    assert!(!r.must_finish(), "idle runner need finish nothing");

    // Non-queue continuation without effects does not hold quit.
    r.act("sendOther", vec![]).unwrap();
    assert!(
        !r.must_finish(),
        "non-queue settled send need not hold quit"
    );

    // Queued continuation (no HTTP effects, no background ops yet) MUST hold quit.
    r.act("sendQ", vec![Value::Number(1.0)]).unwrap();
    assert!(
        r.must_finish(),
        "in-flight queue continuation must keep must_finish true"
    );
    let first = r.take_requests().pop().expect("first queued request");
    r.act("sendQ", vec![Value::Number(2.0)]).unwrap();
    assert!(r.must_finish());

    // First send lands; second still waits behind required `then`.
    r.fulfill(first.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    assert!(
        r.must_finish(),
        "waiting queue send must keep must_finish true before its turn runs"
    );

    // On a frozen clock (now == 0), landing due queues runs the required `then`
    // and dispatches send 2 without moving the clock.
    let advanced = r.land_due(DueMode::Queues);
    assert!(advanced.error.is_none(), "{:?}", advanced.error);
    assert_eq!(r.now_ms(), 0.0);
    assert!(r.must_finish(), "second queued send is now in flight");
    let second = r.take_requests().pop().expect("second queued request");

    // Second send lands and starts a background storage write: `must_finish`
    // stays true seamlessly across the handoff until storage finishes.
    r.fulfill(second.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    assert!(
        r.must_finish(),
        "background write started by queued send keeps must_finish true"
    );
    let bg = r.take_requests().pop().expect("background storage request");
    r.fulfill(bg.ticket, Outcome::Storage(Vec::new())).unwrap();
    assert!(
        !r.must_finish(),
        "once queue and its background write land, must_finish clears"
    );
    assert_eq!(r.data_ref().asked, vec![1.0, 2.0]);
}

#[test]
fn land_due_queues_runs_required_then_without_unrelated_actions_on_frozen_clock() {
    let mut data = QueueSource::new();
    // Send 3 answers synchronously when popped from the queue.
    data.sync_values = vec![3.0];
    let mut r = boot(QUEUE_APP, data);

    // Arm unrelated due work at t = 0: a `latest` mutation's `then`, a `change`
    // task, and the `after 0ms` timer already armed at boot.
    r.act("sendOther", vec![]).unwrap();
    r.act("flipFlag", vec![]).unwrap();

    // Queue three writes: 1 in flight, 2 and 3 waiting.
    r.act("sendQ", vec![Value::Number(1.0)]).unwrap();
    let first = r.take_requests().pop().expect("send 1");
    r.act("sendQ", vec![Value::Number(2.0)]).unwrap();
    r.act("sendQ", vec![Value::Number(3.0)]).unwrap();

    // Move runner clock to 5 ms without firing timers so `after(1, onTimer)`
    // is overdue alongside `other`'s `then` and `change(onChange)`, then freeze.
    r.set_live_clock(Some(Box::new(|| 5.0)));
    r.fulfill(first.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    r.set_live_clock(None);
    let a = r.land_due(DueMode::Queues);
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(r.now_ms(), 5.0, "clock stays frozen");
    assert_eq!(slot_num(&r, "qThen"), 1.0, "required then ran");
    assert_eq!(
        slot_num(&r, "otherThen"),
        0.0,
        "unrelated then must not run"
    );
    assert_eq!(
        slot_num(&r, "timerRan"),
        0.0,
        "overdue unrelated timer must not run"
    );
    assert_eq!(
        slot_num(&r, "changeRan"),
        0.0,
        "unrelated change task must not run"
    );
    let second = r.take_requests().pop().expect("send 2 dispatched");

    // Fulfill send 2 -> `onQ` is required to unblock send 3; send 3 answers Now
    // in the same turn, emptying the queue. Send 3's terminal `then` has no
    // waiting send behind it, so it must NOT run.
    r.fulfill(second.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    let a = r.land_due(DueMode::Queues);
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(r.now_ms(), 5.0, "clock stays frozen");
    assert_eq!(r.data_ref().asked, vec![1.0, 2.0, 3.0]);
    assert_eq!(
        slot_num(&r, "qThen"),
        2.0,
        "only the two `then` actions required to unblock waiting sends ran"
    );
    assert_eq!(slot_num(&r, "otherThen"), 0.0);
    assert_eq!(slot_num(&r, "timerRan"), 0.0);
    assert_eq!(slot_num(&r, "changeRan"), 0.0);
    assert!(!r.must_finish());
}

#[test]
fn unready_and_stalled_queues_stay_must_finish_for_bounded_hold() {
    // 1. Unready source: queued writes wait in `unsent` and `queues.waiting`.
    let mut data = QueueSource::new();
    data.ready = false;
    let mut r = boot(QUEUE_APP, data);
    r.act("sendQ", vec![Value::Number(1.0)]).unwrap();
    assert!(
        r.must_finish(),
        "unsent queue write before data_ready keeps must_finish true"
    );
    r.act("sendQ", vec![Value::Number(2.0)]).unwrap();
    assert!(r.must_finish());

    // Source becomes ready: `data_ready` arms the queued head and
    // `land_due(DueMode::Queues)` dispatches it cleanly on the frozen clock.
    r.data().ready = true;
    r.data_ready().unwrap();
    assert!(r.land_due(DueMode::Queues).error.is_none());
    let first = r.take_requests().pop().expect("first sent on data_ready");
    r.fulfill(first.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    assert!(r.land_due(DueMode::Queues).error.is_none());
    let second = r.take_requests().pop().expect("second sent after then");
    r.fulfill(second.ticket, Outcome::Storage(Vec::new()))
        .unwrap();
    assert!(!r.must_finish());

    // 2. Stalled queue: a `next` refused during settlement (`NextRefusal::Other`)
    // keeps `must_finish` true without inferring liveness, and repeated
    // `land_due(DueMode::Queues)` returns empty without spinning.
    const STALL_APP: &str = r#"
component App
  state bad = false
  mutation q as shape number queue
  derive hit = match q { case some(n) => n == 2, case none => false }
  task t when hit key=(1 / 0)
    after(10, noop)
  action sendQ(n: number)
    send q = save(n)
  action noop
    bad = !bad
  view
    text "stall"
"#;
    let mut stall_data = QueueSource::new();
    stall_data.sync_values = vec![2.0];
    let mut r = boot(STALL_APP, stall_data);
    r.act("sendQ", vec![Value::Number(1.0)]).unwrap();
    let first = r.take_requests().pop().expect("first");
    r.act("sendQ", vec![Value::Number(2.0)]).unwrap();
    r.fulfill(first.ticket, Outcome::Storage(Vec::new()))
        .unwrap();

    // `save(2)` answers `Now(2)`, whose gate traps with division by zero ->
    // `run_next` restores head and stalls `q`.
    let stalled = r.land_due(DueMode::Queues);
    assert!(stalled.error.is_some(), "expected gate trap stalling queue");
    assert!(
        r.must_finish(),
        "stalled queue stays must_finish so the host's bounded hold handles it"
    );
    let again = r.land_due(DueMode::Queues);
    assert!(again.receipts.is_empty() && again.error.is_none());
}
