use super::super::*;
use exact_plan::Value;
use exact_runner::{Answer, DataError, Store};
use std::sync::{Arc, Mutex};

/// The host work these tests hand out (LLP 1047.001 D12).
struct TestWork;
impl exact_runner::HostWork for TestWork {}

/// Answers through a continuation, as Markdown Stress's document does, and
/// keeps the outcome it is handed back.
#[derive(Clone, Default)]
struct Continuing(Arc<Mutex<Option<exact_runner::Outcome>>>);

impl DataSource for Continuing {
    fn query(&mut self, name: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(name.into()))
    }
    fn answer(&mut self, _: &mut Store, _: &str, _: &[Value]) -> Result<Answer, DataError> {
        Ok(Answer::Later(
            exact_runner::Request::continuation::<TestWork>(1),
        ))
    }
    fn parse(
        &mut self,
        _: &mut Store,
        _: &str,
        _: &[Value],
        outcome: exact_runner::Outcome,
    ) -> Result<Answer, DataError> {
        *self.0.lock().unwrap() = Some(outcome);
        Ok(Answer::Now(Value::Number(0.0)))
    }
}

/// Production's composition without `io` has no executor: a source's
/// continuation is refused by name and settled at the next pump, which the
/// session's wake asks for, where it once waited for ever.
#[test]
fn a_request_without_io_is_refused_by_name_not_left_pending() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WOKEN: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn wake(_: *mut c_void) {
        WOKEN.fetch_add(1, Ordering::SeqCst);
    }
    let plan = contract::compile(
        "component App\n  resource doc = doc(0) as shape number\n  view\n    text `${doc}`\n",
    )
    .unwrap()
    .encode();
    let source = Continuing::default();
    let mut bridge = Bridge::with_links(crate::link::Links::of(crate::link::Uses::NONE));
    let mut hooks = Hooks::none();
    hooks.wake = Some(wake);
    bridge.boot(&plan, source.clone(), hooks, 390.0, 844.0);
    bridge.data_ready();
    assert!(bridge.executor.is_none());
    assert!(
        WOKEN.load(Ordering::SeqCst) > 0,
        "the session is woken to settle it"
    );
    bridge.pump(0.0);
    let outcome = source.0.lock().unwrap().take();
    let message = format!("{outcome:?}");
    assert!(message.contains("Unlinked(\\\"io\\\")"), "{message}");
    let host = bridge.host.as_ref().unwrap();
    assert!(host.runner().pending().is_empty(), "nothing waits");
    let refused = host
        .runner()
        .journal()
        .filter(|line| line.contains("refused: Unlinked(\"io\")"))
        .count();
    assert_eq!(refused, 1, "the journal says it with the request");
}

#[test]
fn rust_changes_wake_and_pump_without_io_and_retire_on_drop() {
    use exact_runner::Changed;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct LiveFeed {
        value: Arc<AtomicUsize>,
        changed: Arc<Mutex<Option<Changed>>>,
    }
    impl DataSource for LiveFeed {
        fn query(&mut self, name: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(name.into()))
        }
        fn answer(&mut self, store: &mut Store, _: &str, _: &[Value]) -> Result<Answer, DataError> {
            store.observe_topic("tick");
            Ok(Answer::Now(Value::Number(
                self.value.load(Ordering::SeqCst) as f64,
            )))
        }
        fn changes(&mut self, changed: Changed) {
            *self.changed.lock().unwrap() = Some(changed);
        }
    }

    static WOKEN: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn wake(_: *mut c_void) {
        WOKEN.fetch_add(1, Ordering::SeqCst);
    }

    let plan = contract::compile(
        "component App\n  resource n = n() as shape number\n  view\n    text `${n}`\n",
    )
    .unwrap()
    .encode();
    let value = Arc::new(AtomicUsize::new(1));
    let changed = Arc::new(Mutex::new(None));
    let mut bridge = Bridge::with_links(crate::link::Links::of(crate::link::Uses::NONE));
    let mut hooks = Hooks::none();
    hooks.wake = Some(wake);
    bridge.boot(
        &plan,
        LiveFeed {
            value: value.clone(),
            changed: changed.clone(),
        },
        hooks,
        390.0,
        844.0,
    );
    assert!(bridge.executor.is_none());
    assert!(
        !bridge.evaluates_from_draw(),
        "Rust DataSource::changes must not trigger TypeScript draw-callback activation"
    );

    let handle = changed
        .lock()
        .unwrap()
        .clone()
        .expect("no-IO Apple bridge installs Changed on boot");
    let before_wake = WOKEN.load(Ordering::SeqCst);
    value.store(42, Ordering::SeqCst);
    // Burst coalesces to a single wake before pump.
    let bg = handle.clone();
    std::thread::spawn(move || {
        bg.topic("tick");
        bg.topic("tick");
        bg.topic("tick");
    })
    .join()
    .unwrap();
    assert_eq!(
        WOKEN.load(Ordering::SeqCst),
        before_wake + 1,
        "coalesced to one wake"
    );

    let len = bridge.pump(0.0) as usize;
    let batch = std::str::from_utf8(bridge.output_bytes(len)).unwrap();
    assert!(batch.contains("42"), "pump refreshed resource: {batch}");

    // A second announcement after pump wakes again (begin_pump cleared notified).
    value.store(99, Ordering::SeqCst);
    handle.topic("tick");
    assert_eq!(WOKEN.load(Ordering::SeqCst), before_wake + 2);
    let len = bridge.pump(1.0) as usize;
    let batch = std::str::from_utf8(bridge.output_bytes(len)).unwrap();
    assert!(batch.contains("99"), "second pump refreshed: {batch}");

    // Dropping the bridge retires both Runner::listener and NoIoWaker.
    drop(bridge);
    handle.topic("tick");
    assert_eq!(WOKEN.load(Ordering::SeqCst), before_wake + 2);
}
