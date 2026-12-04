//! A restart's runner (a dev reload, an activated update: `commit_plan`) is
//! bound the extensions the app's module bound, which the module, made once
//! a session, does not bind again.
use super::super::{Bridge, Hooks};
use exact_plan::Value;
use exact_runner::{DataError, DataSource};
use std::cell::Cell;
use std::ffi::c_void;

/// Compiled beside an app in this checkout, where `@exact/geolocation` resolves.
fn plan() -> Vec<u8> {
    let source = "use geolocationStatus, GeolocationStatus from \"@exact/geolocation\"\ncomponent App\n  resource status = geolocationStatus() as shape GeolocationStatus else empty()\n  view\n    text \"Hi\"\n";
    compile(source)
}

fn compile(source: &str) -> Vec<u8> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/module-fixture/app.contract"
    );
    (contract::compile_path_source(std::path::Path::new(path), source))
        .unwrap()
        .encode()
}

fn bound(bridge: &Bridge<ReviewSource>) -> bool {
    let runner = bridge.host.as_ref().unwrap().runner();
    let state = runner.extensions_json().expect("the plan names a module");
    serde_json::from_str::<serde_json::Value>(&state).unwrap()["geolocation"]["bound"] == true
}

#[test]
fn a_restarts_runner_is_bound_what_the_last_was() {
    let plan = plan();
    let mut bridge = Bridge::new();
    bridge.boot(&plan, ReviewSource::Ready, Hooks::none(), 390.0, 844.0);
    let len = bridge.input_write(b"geolocation\n");
    bridge.bind_extensions(len);
    assert!(bound(&bridge));
    bridge.input_write(&plan);
    bridge.prepare_plan(plan.len(), ReviewSource::Ready, Hooks::none(), 390.0, 844.0);
    assert!(bridge.prepared.is_some());
    bridge.commit_plan();
    assert!(bound(&bridge), "the restart's runner answers by the module");
}

#[test]
fn the_binding_observer_is_opted_in_and_follows_the_installed_runner() {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static REPORTS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn call(_: *mut c_void, bytes: *const u8, len: usize, slot: *mut c_void) {
        if slot.is_null() && !bytes.is_null() && len > 0 {
            REPORTS.fetch_add(1, Ordering::Relaxed);
        }
    }
    let plan = plan();
    let mut bridge = Bridge::new();
    bridge.boot(&plan, ReviewSource::Ready, Hooks::none(), 390.0, 844.0);
    bridge.set_app_module(None, Some(call), std::ptr::null_mut());
    let len = bridge.input_write(b"geolocation");
    bridge.bind_extensions(len);
    assert_eq!(REPORTS.load(Ordering::Relaxed), 0);
    let len = bridge.input_write(b"view-bindings camera.track\ngeolocation");
    bridge.bind_extensions(len);
    assert_eq!(REPORTS.load(Ordering::Relaxed), 1);
    bridge.set_app_module(None, Some(call), std::ptr::null_mut());
    assert_eq!(
        REPORTS.load(Ordering::Relaxed),
        1,
        "reinstalling the same receiver must not publish a gap"
    );
    bridge.input_write(&plan);
    bridge.prepare_plan(plan.len(), ReviewSource::Ready, Hooks::none(), 390.0, 844.0);
    bridge.commit_plan();
    assert!(bound(&bridge));
    assert_eq!(REPORTS.load(Ordering::Relaxed), 3);
}

const ATTENTION: &str = r#"use requestAttention from "@exact/dock"

component App
  action ask
    requestAttention(critical=true)
  view
    button "Ask" press=ask testId="ask"
"#;

#[derive(Clone, Copy)]
enum ReviewSource {
    Ready,
    Loading,
    Refused,
}

impl DataSource for ReviewSource {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(source.into()))
    }

    fn preload(&self) -> Result<bool, DataError> {
        Ok(!matches!(self, Self::Loading))
    }

    fn activate(&mut self) -> Result<(), DataError> {
        match self {
            Self::Refused => Err(DataError::Unavailable("refused".into())),
            _ => Ok(()),
        }
    }
}

thread_local! {
    static ATTENTIONS: Cell<usize> = const { Cell::new(0) };
}

extern "C" fn attention(_: *mut c_void, bytes: *const u8, len: usize, reply: *mut c_void) {
    let body = crate::app_module::text(bytes, len);
    if body.contains("\"send\":\"requestAttention\"") {
        ATTENTIONS.with(|calls| calls.set(calls.get() + 1));
    }
    crate::app_module::reply(reply, 200, std::ptr::null(), 0);
}

fn press_attention(bridge: &mut Bridge<ReviewSource>) {
    let runner = bridge.host.as_mut().unwrap().runner_mut();
    // `@exact/dock` exists on macOS, so there an unbound call runs its
    // substitute (`state.attention` and the journal line) and a bound call
    // reaches the module.
    runner.set_module_target("macos");
    let k = runner.kernel();
    let view = k.node_by_key(k.find_by_test_id("ask")[0]).unwrap().id;
    bridge.dispatch(view, 0, 0, 0.);
}

fn substitute_attentions(bridge: &Bridge<ReviewSource>) -> usize {
    let runner = bridge.host.as_ref().unwrap().runner();
    let count = runner
        .journal()
        .filter(|line| line.contains("requestAttention: attention true"))
        .count();
    let state: serde_json::Value =
        serde_json::from_str(&exact_runner::agent::handle(runner, r#"{"op":"state"}"#)).unwrap();
    assert_eq!(
        state["attention"],
        if count > 0 {
            serde_json::json!(true)
        } else {
            serde_json::Value::Null
        }
    );
    count
}

#[test]
fn a_statement_reaches_the_module_once_after_binding() {
    ATTENTIONS.set(0);
    let plain = compile("component App\n  view\n    text \"Hi\"\n");
    let plan = compile(ATTENTION);
    let mut bridge = Bridge::new();
    bridge.set_app_module(Some(attention), None, std::ptr::null_mut());
    bridge.boot(&plain, ReviewSource::Ready, Hooks::none(), 390., 844.);
    bridge.prepare_data();
    bridge.input_write(&plan);
    bridge.prepare_plan(plan.len(), ReviewSource::Ready, Hooks::none(), 390., 844.);
    assert!(bridge.prepared.is_some());
    bridge.commit_plan();
    press_attention(&mut bridge);
    assert_eq!(ATTENTIONS.get(), 0);
    assert_eq!(substitute_attentions(&bridge), 0);

    let len = bridge.input_write(b"dock");
    bridge.bind_extensions(len);
    assert_eq!(ATTENTIONS.get(), 1);
    bridge.data_ready();
    assert_eq!(ATTENTIONS.get(), 1);
    assert_eq!(substitute_attentions(&bridge), 0);
}

#[test]
fn a_replacement_releases_its_module_hold_after_data_ready() {
    ATTENTIONS.set(0);
    let plain = compile("component App\n  view\n    text \"Hi\"\n");
    let plan = compile(ATTENTION);
    let mut bridge = Bridge::new();
    bridge.set_app_module(Some(attention), None, std::ptr::null_mut());
    bridge.boot(&plain, ReviewSource::Ready, Hooks::none(), 390., 844.);
    bridge.prepare_data();
    bridge.input_write(&plan);
    bridge.prepare_plan(plan.len(), ReviewSource::Ready, Hooks::none(), 390., 844.);
    let candidate = bridge.prepared.as_mut().unwrap();
    candidate.host.runner_mut().hold_modules();

    bridge.data_ready();
    bridge.commit_plan();
    assert!(!bridge.host.as_ref().unwrap().runner().modules_held());
    press_attention(&mut bridge);
    assert_eq!(substitute_attentions(&bridge), 1);
    assert_eq!(ATTENTIONS.get(), 0);
}

#[test]
fn a_plan_replacement_journals_the_statement_it_drops() {
    ATTENTIONS.set(0);
    let plan = compile(ATTENTION);
    let mut bridge = Bridge::new();
    bridge.set_app_module(Some(attention), None, std::ptr::null_mut());
    bridge.boot(&plan, ReviewSource::Ready, Hooks::none(), 390., 844.);
    press_attention(&mut bridge);
    assert!(bridge.host.as_ref().unwrap().runner().holds_replacement());

    bridge.input_write(&plan);
    bridge.prepare_plan(plan.len(), ReviewSource::Ready, Hooks::none(), 390., 844.);
    assert!(bridge.prepared.is_some());
    bridge.commit_plan();
    let runner = bridge.host.as_ref().unwrap().runner();
    assert_eq!(runner.generation(), 2);
    assert!(runner
        .journal()
        .any(|line| line.ends_with(" forgot 1 waiting send (requestAttention)")));

    let len = bridge.input_write(b"dock");
    bridge.bind_extensions(len);
    assert_eq!(ATTENTIONS.get(), 0);
}

#[test]
fn data_ready_releases_statements_when_the_app_module_binds_nothing() {
    ATTENTIONS.set(0);
    let plan = compile(ATTENTION);
    for (app_module, source) in [
        (false, ReviewSource::Ready),
        (true, ReviewSource::Ready),
        (true, ReviewSource::Loading),
        (true, ReviewSource::Refused),
    ] {
        let mut bridge = Bridge::new();
        if app_module {
            bridge.set_app_module(Some(attention), None, std::ptr::null_mut());
        }
        bridge.boot(&plan, source, Hooks::none(), 390., 844.);
        press_attention(&mut bridge);
        assert_eq!(substitute_attentions(&bridge), usize::from(!app_module));
        bridge.prepare_data();
        assert_eq!(substitute_attentions(&bridge), usize::from(!app_module));
        let len = bridge.data_ready();
        let output = String::from_utf8_lossy(bridge.output_bytes(len as usize));
        match source {
            ReviewSource::Loading => assert!(output.contains("\"pending\":true"), "{output}"),
            ReviewSource::Refused => assert!(output.contains("activate data"), "{output}"),
            ReviewSource::Ready => {}
        }
        assert_eq!(substitute_attentions(&bridge), 1);
        bridge.data_ready();
        assert_eq!(substitute_attentions(&bridge), 1);
    }
    assert_eq!(ATTENTIONS.get(), 0);
}
