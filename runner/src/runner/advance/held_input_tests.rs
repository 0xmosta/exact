//! The held input queue has one owner: the loop that services an input runs
//! the work due by its arrival, a wake's expiry included, and then the input,
//! once; an input at NaN, which no cutoff passes, is refused, not held.
use crate::{BackgroundState, DataError, DataSource, Event, InputCommit, Runner, Value, WakeHow};
use exact_kernel::{Kernel, NodeType};
use exact_plan::{asm::Asm, builder::PlanBuilder, EventKind, Opcode};
use std::sync::{Arc, Mutex};

/// Storage that never drains, so a wake whose invocations have ended stays
/// current until its deadline
struct Undrained;

impl DataSource for Undrained {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }

    fn background_state(&self) -> Option<BackgroundState> {
        Some(BackgroundState {
            queued: 1,
            ..Default::default()
        })
    }
}

/// A root view whose press runs an empty action, and a wake event with a
/// 100 ms budget whose action is empty too
fn boot() -> Runner<Undrained> {
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
    let mut nothing = Asm::new();
    nothing.simple(Opcode::Unit).simple(Opcode::Return);
    let nothing = b.code(nothing);
    let pressed = b.action("pressed", &[], &[], nothing);
    let woke = b.action("woke", &[], &[], nothing);
    b.module_event(
        ("geofencing", "@fixture/geofencing"),
        "geofenceenter",
        woke,
        "wake",
        16,
        100,
    );
    b.node(
        NodeType::View as u8,
        None,
        None,
        0,
        &[],
        &[(EventKind::Press, pressed, &[])],
        None,
    );
    Runner::boot(
        b.finish().unwrap(),
        Undrained,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

type Told = Arc<Mutex<Vec<InputCommit>>>;

fn press(r: &mut Runner<Undrained>, at: f64, told: &Told) -> crate::Advanced {
    let root = r.roots()[0];
    let told = told.clone();
    r.dispatch_at_with_receipt(root, Event::Press, at, move |committed| {
        told.lock().unwrap().push(committed)
    })
}

#[test]
fn a_press_past_a_wakes_deadline_runs_once_after_the_expiry() {
    let mut r = boot();
    r.raise_wake(
        "geofencing",
        "geofenceenter",
        "[]",
        WakeHow {
            id: 1,
            cold: false,
            hidden: false,
        },
    )
    .unwrap();
    assert!(r.step_invocations().1.is_none());
    let deadline = r.wake_deadline().expect("the wake runs until its deadline");
    let told = Told::default();
    let at = deadline + 1.;
    let a = press(&mut r, at, &told);
    assert!(a.error.is_none(), "{:?}", a.error);
    let committed = InputCommit::Committed { opened: None };
    assert_eq!(*told.lock().unwrap(), [committed], "told once");
    assert_eq!(r.wake_deadline(), None, "the wake expired");
    let press_commit = a.receipts.last().expect("the press's commit");
    assert_eq!(press_commit.at_ms, at);
}

#[test]
fn a_press_at_nan_is_refused_not_held() {
    let mut r = boot();
    let told = Told::default();
    let a = press(&mut r, f64::NAN, &told);
    assert!(
        matches!(a.error, Some(crate::RunnerError::NonFiniteClock)),
        "{:?}",
        a.error
    );
    assert!(a.receipts.is_empty());
    assert_eq!(
        std::mem::take(&mut *told.lock().unwrap()),
        [InputCommit::Refused]
    );
    // Nothing waits behind it
    let at = r.now_ms() + 1.;
    let a = press(&mut r, at, &told);
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(
        *told.lock().unwrap(),
        [InputCommit::Committed { opened: None }]
    );
    assert_eq!(a.receipts.len(), 1);
}

#[test]
fn dispatch_at_yields_when_due_timer_removes_watched_role_member() {
    // Round 5 A4: a due timer that removes the watched focused role member must yield
    // `needs_apply` before independent later timers or the waiting input run.
    let source = r#"component App
  state tabs = ["a", "b", "c", "d"]
  state disableC = false
  state pressed = false
  task dropB mount
    after(10, doDrop)
  task disable mount
    after(20, doDisable)
  action doDrop
    tabs = tabs.filter(t => t != "b")
  action doDisable
    disableC = true
  action onPress
    pressed = true
  view
    column
      row role="tablist" aria-label="Views"
        for t in tabs key=t
          button t id=t role="tab" testId=t disabled=(disableC && t == "c")
      button "Go" testId="go" press=onPress
"#;
    let plan = contract::compile(source).unwrap();
    let mut r = Runner::boot(plan, (), Kernel::with_monospace(), Default::default(), "/").unwrap();
    let view = |r: &Runner<()>, name: &str| {
        let k = r.kernel();
        k.node_by_key(k.find_by_test_id(name)[0]).unwrap().id
    };
    let b = view(&r, "b");
    let go = view(&r, "go");
    r.kernel_mut().watch_focus(Some(b), false, None);
    let first = r.dispatch_at(go, Event::Press, 20.);
    assert!(first.error.is_none(), "{:?}", first.error);
    assert!(first.needs_apply, "must yield on watched-focus removal");
    assert_eq!(first.now_ms, 10.);
    assert!(r.kernel().has_removed_focus());
    assert_eq!(r.slot("disableC"), Some(&Value::Bool(false)));
    assert_eq!(r.slot("pressed"), Some(&Value::Bool(false)));
    assert!(r.kernel_mut().take_removed_focus().is_some());
    let rest = r.advance_timed(20.);
    assert!(rest.error.is_none(), "{:?}", rest.error);
    assert!(!rest.needs_apply);
    assert_eq!(r.slot("disableC"), Some(&Value::Bool(true)));
    assert_eq!(r.slot("pressed"), Some(&Value::Bool(true)));
}

#[test]
fn held_input_removal_yields_before_later_held_input_and_later_timer() {
    // Round 6 B5: a held Press removing the watched focused role member must yield `needs_apply`
    // before a second held input or a later timer runs.
    let source = r#"component App
  state tabs = ["a", "b", "c", "d"]
  state seed = 0
  state seen = 0
  state disableC = false
  state second = false
  task bump mount
    after(5, doBump)
  task onSeed key=seed
    change(doSeed)
  task disable mount
    after(20, doDisable)
  action doBump
    seed = 1
  action doSeed
    seen = seed
  action doDrop
    tabs = tabs.filter(t => t != "b")
  action doDisable
    disableC = true
  action doSecond
    second = true
  view
    column
      row role="tablist" aria-label="Views"
        for t in tabs key=t
          button t id=t role="tab" testId=t disabled=(disableC && t == "c")
      button "Drop" testId="drop" press=doDrop
      button "Second" testId="second" press=doSecond
"#;
    let plan = contract::compile(source).unwrap();
    let mut r = Runner::boot(plan, (), Kernel::with_monospace(), Default::default(), "/").unwrap();
    let view = |r: &Runner<()>, name: &str| {
        let k = r.kernel();
        k.node_by_key(k.find_by_test_id(name)[0]).unwrap().id
    };
    let (b, drop, second_btn) = (view(&r, "b"), view(&r, "drop"), view(&r, "second"));
    r.kernel_mut().watch_focus(Some(b), false, None);
    // Drain the initial mount firing of `onSeed` at 0 ms so `doBump` at 5 ms triggers `change`.
    let boot_change = r.advance_timed(0.);
    assert!(boot_change.error.is_none());
    // 10 ms Press is held behind the 5 ms bump/change yield; 15 ms Press queues behind it.
    let a1 = r.dispatch_at(drop, Event::Press, 10.);
    assert!(a1.needs_apply && a1.error.is_none());
    let a2 = r.dispatch_at(second_btn, Event::Press, 15.);
    assert!(a2.needs_apply && a2.error.is_none());
    assert_eq!(r.slot("seen"), Some(&Value::Number(1.)));
    assert_eq!(r.slot("disableC"), Some(&Value::Bool(false)));
    assert_eq!(r.slot("second"), Some(&Value::Bool(false)));
    // Advancing to 20 ms runs the 10 ms held Press (removing B) and must yield before the 15 ms
    // held Press and before the 20 ms doDisable timer.
    let a3 = r.advance_timed(20.);
    assert!(a3.error.is_none(), "{:?}", a3.error);
    assert!(
        a3.needs_apply,
        "held Press removal must yield before next held input"
    );
    assert!(r.kernel().has_removed_focus());
    assert_eq!(r.slot("second"), Some(&Value::Bool(false)));
    assert_eq!(r.slot("disableC"), Some(&Value::Bool(false)));
    assert!(r.kernel_mut().take_removed_focus().is_some());
    let a4 = r.advance_timed(20.);
    assert!(a4.error.is_none(), "{:?}", a4.error);
    assert!(!a4.needs_apply);
    assert_eq!(r.slot("second"), Some(&Value::Bool(true)));
    assert_eq!(r.slot("disableC"), Some(&Value::Bool(true)));
}

#[test]
fn two_announced_sources_yield_after_first_removes_watched_focus() {
    struct BoolSources;
    impl DataSource for BoolSources {
        fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, crate::DataError> {
            Ok(Value::Bool(false))
        }
    }
    let source = r#"component App
  resource dropB = s1() as shape bool
  resource disableC = s2() as shape bool
  view
    column
      row role="tablist" aria-label="Views"
        button "a" id="a" role="tab" testId="a"
        if not dropB
          button "b" id="b" role="tab" testId="b"
        button "c" id="c" role="tab" testId="c" disabled=disableC
        button "d" id="d" role="tab" testId="d"
"#;
    let plan = contract::compile(source).unwrap();
    let mut r = Runner::boot(
        plan,
        BoolSources,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let b = {
        let k = r.kernel();
        k.node_by_key(k.find_by_test_id("b")[0]).unwrap().id
    };
    r.kernel_mut().watch_focus(Some(b), false, None);
    r.faults()
        .answer_source("s1", serde_json::json!(true))
        .unwrap();
    r.faults()
        .answer_source("s2", serde_json::json!(true))
        .unwrap();
    r.announce_source("s1");
    r.announce_source("s2");
    let first = r.land_then();
    assert!(first.error.is_none(), "{:?}", first.error);
    assert!(first.needs_apply, "must yield after first source removes B");
    assert!(r.kernel().has_removed_focus());
    assert!(r.has_announced(), "second source must remain queued");
    let c = {
        let k = r.kernel();
        k.node_by_key(k.find_by_test_id("c")[0]).unwrap().id
    };
    assert_ne!(
        r.kernel()
            .node(c)
            .unwrap()
            .props
            .bool(exact_kernel::PropId::Disabled),
        Some(true),
        "second source must not disable C before recovery"
    );
    assert!(r.kernel_mut().take_removed_focus().is_some());
    let rest = r.land_then();
    assert!(rest.error.is_none(), "{:?}", rest.error);
    assert!(!rest.needs_apply);
    assert_eq!(
        r.kernel()
            .node(c)
            .unwrap()
            .props
            .bool(exact_kernel::PropId::Disabled),
        Some(true)
    );
}
