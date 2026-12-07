//! LLP 1133.006 stage 1, through the repository's `@exact/clipboard`
//! installed beside an app, its implementation played as the host's native
//! slot: a keyed shape (`ClipboardItem`) in a declaration, a send that
//! answers nothing reaching an implementation that is its own substitute
//! under the agent, and each item's `app:/` path admitted against the
//! app's `fs.read` lines.

use crate::source::{boxed, Source};
use exact_runner::{Dispatch, Outcome, Reply, Response, Runner, Work};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const APP: &str = r#"use ClipboardItem from "@exact/clipboard"

component App
  view
    text "copy"
"#;

struct App(PathBuf);
impl App {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("exact-clipboard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let package = path.join("node_modules/@exact/clipboard");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/clipboard");
        for file in [
            "package.json",
            "exact.json",
            "android/exact.json",
            "apple/exact.json",
            "web/exact.json",
            "windows/exact.json",
        ] {
            std::fs::create_dir_all(package.join(file).parent().unwrap()).unwrap();
            std::fs::copy(source.join(file), package.join(file)).unwrap();
        }
        std::fs::write(path.join("app.contract"), APP).unwrap();
        Self(path.canonicalize().unwrap())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Granted(&'static str);
impl exact_runner::DataSource for Granted {
    fn query(
        &mut self,
        source: &str,
        _: &[exact_runner::Value],
    ) -> Result<exact_runner::Value, exact_runner::DataError> {
        Err(exact_runner::DataError::UnknownSource(source.into()))
    }
    fn grants(&self) -> &str {
        self.0
    }
}

type Calls = Arc<Mutex<Vec<Json>>>;

/// A runner whose native slot records every call to the implementation.
fn boot(name: &str, grants: &'static str) -> (App, Runner<Source>, Calls) {
    let app = App::new(name);
    let (plan, _) = contract::compile_path_all(&app.0.join("app.contract"), false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let mut r = Runner::boot(
        plan,
        boxed(Granted(grants)),
        exact_kernel::Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    r.set_module_target("macos");
    let calls: Calls = Arc::default();
    let seen = calls.clone();
    r.native_slot()
        .host(Some(Arc::new(move |body: Vec<u8>, reply: Reply| {
            let v: Json = serde_json::from_slice(&body).unwrap();
            // The agent's preferred values and permissions, told at the binding, answer nothing.
            if v["send"].is_null() {
                return reply.send(Outcome::Response(Response {
                    status: 200,
                    headers: Vec::new(),
                    body: b"{}".to_vec(),
                }));
            }
            seen.lock().unwrap().push(v.clone());
            reply.send(Outcome::Response(Response {
                status: 200,
                headers: Vec::new(),
                body: b"{}".to_vec(),
            }));
        })));
    r.bind_extensions(&[], &["clipboard"]);
    (app, r, calls)
}

/// A data-code call with the app's authority and no mutation ticket carrying input.
fn data_call(r: &mut Runner<Source>, body: Json) -> Json {
    let request = exact_runner::Request::native(body.to_string().into_bytes());
    let Dispatch::Run(work) = r.as_person(|r| r.native_work(&request)) else {
        panic!("a module call is work");
    };
    let outcome = match work {
        Work::HttpResponse(_) => panic!("HTTP fixtures require the HTTP executor"),
        Work::Now(work) => work(),
        Work::Later(work) => {
            let (tx, rx) = std::sync::mpsc::channel();
            work(Reply::new(move |o| tx.send(o).unwrap()));
            rx.recv().unwrap()
        }
    };
    let Outcome::Response(Response { body, .. }) = outcome else {
        panic!("an answer");
    };
    serde_json::from_slice(&body).unwrap_or(Json::Null)
}

fn write(items: Json) -> Json {
    json!({ "extension": "clipboard", "send": "write", "args": { "data": items } })
}

/// D8 items 1 and 4: a keyed shape compiles as Contract's optional fields,
/// and under the agent the implementation takes the write: it is its own
/// substitute.
#[test]
fn a_write_reaches_the_implementation_under_the_agent() {
    let (_app, mut r, calls) = boot("agent", "fs.read app:/tmp/copy");
    let _ = data_call(&mut r, write(json!([{ "text/plain": "hello" }])));
    let sent = calls.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["args"]["data"][0]["text/plain"], "hello");
    let _ = data_call(
        &mut r,
        json!({ "extension": "clipboard", "send": "writeText", "args": { "data": "again" } }),
    );
    assert_eq!(calls.lock().unwrap().len(), 2);
}

/// D8 item 3: each item's `app:/` path at a key the shape declares a path
/// is admitted against the calling source's `fs.read` lines before the
/// implementation hears of it; text is not a path.
#[test]
fn an_item_s_path_is_admitted_against_the_app_s_fs_read_lines() {
    let (_app, mut r, calls) = boot("paths", "fs.read app:/tmp/copy");
    let ok = data_call(
        &mut r,
        write(json!([{ "image/png": "app:/tmp/copy/a.png", "text/plain": "app:/elsewhere" }])),
    );
    assert!(ok["error"].is_null(), "{ok}");
    assert_eq!(calls.lock().unwrap().len(), 1);
    for outside in ["app:/data/a.png", "app:/tmp/copy/../a.png", "/tmp/a.png"] {
        let refused = data_call(&mut r, write(json!([{ "image/png": outside }])));
        assert_eq!(refused["error"], "NotAllowedError", "{outside}: {refused}");
    }
    assert_eq!(calls.lock().unwrap().len(), 1, "no refused path reaches it");
}

#[test]
fn probes_use_their_own_foreground_grant_without_input() {
    let (_app, mut r, calls) = boot("probe", "clipboard.probe");
    let has = json!({ "extension": "clipboard", "send": "has", "args": { "type": "image/png" } });
    let count = json!({ "extension": "clipboard", "send": "changeCount", "args": {} });
    let read = json!({ "extension": "clipboard", "send": "read", "args": {} });
    for target in ["macos", "ios", "web", "android", "windows", "linux", "tvos"] {
        r.set_module_target(target);
        for probe in [&has, &count] {
            let answer = data_call(&mut r, probe.clone());
            if matches!(target, "macos" | "ios" | "android" | "windows") {
                assert!(answer["error"].is_null(), "{target}: {answer}");
            } else {
                assert_eq!(answer["error"], "NotSupportedError", "{target}: {answer}");
            }
        }
    }
    r.set_page(exact_runner::Page {
        hidden: true,
        ..Default::default()
    })
    .unwrap();
    for target in ["macos", "android", "windows"] {
        r.set_module_target(target);
        assert_eq!(
            data_call(&mut r, has.clone())["error"],
            "NotAllowedError",
            "{target}"
        );
    }
    assert_eq!(
        calls.lock().unwrap().len(),
        8,
        "only the supported, foreground probes reach the host"
    );

    let (_app, mut r, calls) = boot("read", "clipboard.read");
    assert_eq!(data_call(&mut r, read)["message"], "person-required");
    assert_eq!(data_call(&mut r, has)["error"], "NotAllowedError");
    assert!(calls.lock().unwrap().is_empty());
}

struct OnVisible;
impl exact_runner::DataSource for OnVisible {
    fn query(
        &mut self,
        source: &str,
        _: &[exact_runner::Value],
    ) -> Result<exact_runner::Value, exact_runner::DataError> {
        Err(exact_runner::DataError::UnknownSource(source.into()))
    }
    fn answer(
        &mut self,
        _: &mut exact_runner::Store,
        source: &str,
        args: &[exact_runner::Value],
    ) -> Result<exact_runner::Answer, exact_runner::DataError> {
        if source != "probeOnVisible" {
            return Err(exact_runner::DataError::UnknownSource(source.into()));
        }
        if args.first().and_then(|v| v.as_str()) == Some("visible") {
            let body = json!({
                "extension": "clipboard",
                "send": "has",
                "args": { "type": "image/png" }
            })
            .to_string()
            .into_bytes();
            return Ok(exact_runner::Answer::Later(exact_runner::Request::native(
                body,
            )));
        }
        Ok(exact_runner::Answer::Now(exact_runner::Value::Bool(false)))
    }
    fn grants(&self) -> &str {
        "clipboard.probe"
    }
}

fn boot_visibility_app(name: &str, source: &str) -> (App, Runner<Source>, Calls) {
    let app = App::new(name);
    std::fs::write(app.0.join("app.contract"), source).unwrap();
    let (plan, _) = contract::compile_path_all(&app.0.join("app.contract"), false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let mut r = Runner::boot(
        plan,
        boxed(OnVisible),
        exact_kernel::Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    r.set_module_target("android");
    let seen: Calls = Arc::default();
    let log = seen.clone();
    r.native_slot()
        .host(Some(Arc::new(move |body: Vec<u8>, reply: Reply| {
            let v: Json = serde_json::from_slice(&body).unwrap();
            log.lock().unwrap().push(v);
            reply.send(Outcome::Response(Response {
                status: 200,
                headers: Vec::new(),
                body: b"{\"exact:answer\":true}".to_vec(),
            }));
        })));
    r.bind_extensions(&[], &["clipboard"]);
    (app, r, seen)
}

#[test]
fn a_probe_queued_on_returning_to_the_foreground_runs_after_extensions_hear_it() {
    let (_app, mut r, seen) = boot_visibility_app(
        "fg-order",
        r#"use ClipboardItem from "@exact/clipboard"

shape Page
  visibilityState: string

component App
  resource page = exactPage() as shape Page
  resource seen = probeOnVisible(page.visibilityState) as shape bool
  view
    text seen ? "yes" : "no"
"#,
    );
    let _ = r.take_requests();

    // Leave foreground, clear log, then return to foreground.
    r.set_page(exact_runner::Page {
        hidden: true,
        ..r.page()
    })
    .unwrap();
    let _ = r.take_requests();
    seen.lock().unwrap().clear();

    r.set_page(exact_runner::Page {
        hidden: false,
        ..r.page()
    })
    .unwrap();
    // The host dispatches what the commit queued after `set_page` returns, so after
    // the runner told the extension the app is in the foreground.
    let pending = r.take_requests();
    assert_eq!(pending.len(), 1, "recommit must queue the visibility probe");
    for out in pending {
        let Dispatch::Run(work) = r.native_work(&out.request) else {
            panic!("queued clipboard probe must dispatch");
        };
        let outcome = match work {
            Work::HttpResponse(_) => panic!("unexpected HTTP work"),
            Work::Now(work) => work(),
            Work::Later(work) => {
                let (tx, rx) = std::sync::mpsc::channel();
                work(Reply::new(move |o| tx.send(o).unwrap()));
                rx.recv().unwrap()
            }
        };
        let Outcome::Response(Response { body, .. }) = outcome else {
            panic!("expected module response");
        };
        let answer: Json = serde_json::from_slice(&body).unwrap();
        assert_eq!(answer["exact:answer"], true, "{answer}");
    }
    let events = seen.lock().unwrap().clone();
    let fg_pos = events
        .iter()
        .position(|v| v["extension"] == "clipboard" && v["foreground"] == true)
        .unwrap_or_else(|| panic!("expected foreground:true event in {events:?}"));
    let has_pos = events
        .iter()
        .position(|v| v["extension"] == "clipboard" && v["send"] == "has")
        .unwrap_or_else(|| panic!("expected has probe in {events:?}"));
    assert!(
        fg_pos < has_pos,
        "foreground:true must precede the probe: {events:?}"
    );
}

#[test]
fn rejected_foreground_transition_delivers_no_extension_lifecycle_callbacks() {
    let (_app, mut r, seen) = boot_visibility_app(
        "fg-rejected",
        r#"use ClipboardItem from "@exact/clipboard"

shape Page
  visibilityState: string

component App
  state armed = false
  resource page = exactPage() as shape Page
  resource seen = probeOnVisible(page.visibilityState) as shape bool
  action arm
    armed = true
  action noop
    armed = armed
  task broken when armed and page.visibilityState == "visible" key=0 / 0
    after(1000, noop)
  view
    column
      button "Arm" press=arm testId="arm"
      text seen ? "yes" : "no"
"#,
    );
    let _ = r.take_requests();

    // Hide first, then arm the invalid visibility-dependent task while hidden so the
    // return-to-foreground commit is rejected during update().
    r.set_page(exact_runner::Page {
        hidden: true,
        ..r.page()
    })
    .unwrap();
    let key = r.kernel().find_by_test_id("arm")[0];
    let id = r.kernel().node_by_key(key).unwrap().id;
    r.dispatch(id, exact_runner::Event::Press).unwrap();
    let _ = r.take_requests();
    seen.lock().unwrap().clear();

    r.set_page(exact_runner::Page {
        hidden: false,
        ..r.page()
    })
    .expect_err("invalid visibility-dependent task key must reject the foreground transition");
    assert!(
        r.page().hidden,
        "rejected transition must leave page hidden"
    );
    assert!(
        r.take_requests().is_empty(),
        "rejected transition must roll back queued probe requests"
    );
    let events = seen.lock().unwrap().clone();
    assert!(
        events.is_empty(),
        "rejected foreground transition must deliver no extension lifecycle callbacks: {events:?}"
    );
}
