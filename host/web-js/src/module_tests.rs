//! Declared substitutes on the runner and JS target, from the same compiled
//! third-party interface (LLP 1133.030 D12).
use exact_runner::{agent, Dispatch, Outcome, Reply, Request, Runner, Value, Work};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const EPOCH: u64 = 1_800_000_000_000;
const EXTRA: &str = r#"  state heard = 0
  action heardChime(tag: string)
    heard = heard + 1
  state timerOn = false
  action arm
    timerOn = true
  task pauseOnSeek when timerOn
    after(500, hold)
  view
"#;

struct Granted;
impl exact_runner::DataSource for Granted {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, exact_runner::DataError> {
        Err(exact_runner::DataError::UnknownSource(source.into()))
    }
    fn grants(&self) -> &str {
        "device.alarms timer"
    }
}

fn fixture_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/module-substitute-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn plan() -> exact_plan::Plan {
    let dir = fixture_dir();
    let package = dir.join("node_modules/@fixture/chime");
    std::fs::create_dir_all(&package).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/cli/tests/chime");
    let mut interface: Json =
        serde_json::from_slice(&std::fs::read(fixture.join("exact.json")).unwrap()).unwrap();
    interface["permission"][0]["requires"] = json!({"web": ["ping"]});
    for name in interface["names"].as_array_mut().unwrap() {
        name["substitute"]
            .as_object_mut()
            .unwrap()
            .remove("unsupported");
        if name["source"] == "chimeStatus" {
            name["substitute"]["targets"]["web"] =
                json!({"android": {"exact": false, "ping": "prompt"}});
        }
        if name["send"] == "setChime" {
            name["substitute"]["list"]["tap"]["choices"]["ack"] =
                json!({"event": "chimeclick", "args": ["tag"]});
        }
    }
    interface["names"].as_array_mut().unwrap().push(
        json!({"event": "chimeclick", "on": "root", "raised": "activation", "args": ["string"], "hold": 4}),
    );
    std::fs::write(package.join("exact.json"), interface.to_string()).unwrap();
    std::fs::copy(fixture.join("package.json"), package.join("package.json")).unwrap();
    let source = std::fs::read_to_string(fixture.join("app/app.contract")).unwrap();
    let source = source
        .replace("use chimeStatus,", "use chimeclick, chimeStatus,")
        .replace("  view\n", EXTRA)
        .replace("    column\n", "    column chimeclick=heardChime\n");
    std::fs::write(dir.join("app.contract"), source).unwrap();
    let plan = contract::compile_path_all(&dir.join("app.contract"), false)
        .unwrap_or_else(|e| panic!("{e:?}"))
        .0;
    std::fs::remove_dir_all(dir).unwrap();
    plan
}

fn call(send: &str, args: Json) -> Json {
    json!({"call": {"extension": "chime", "send": send, "args": args}})
}

fn schedule(args: Json) -> Json {
    let mut fields =
        json!({"tag": "t", "title": "Tea", "at": null, "duration": null, "snooze": 30000});
    fields
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    call("setChime", fields)
}

fn prefer(name: &str, state: &str) -> Json {
    json!({"prefer": {"permission": {name: state}}})
}

type Replies = Arc<Mutex<Vec<Json>>>;

/// Data code's call of a module name, in the person's cause unless `uncaused` (LLP 1133.023 D7a).
fn data_call(r: &mut Runner<Granted>, body: &Json, replies: &Replies, uncaused: bool) {
    let request = Request::native(body.to_string().into_bytes());
    let Dispatch::Run(work) = (if uncaused {
        r.native_work(&request)
    } else {
        r.as_person(|r| r.native_work(&request))
    }) else {
        panic!("a module call is work");
    };
    let replies = replies.clone();
    let done = move |outcome| {
        let Outcome::Response(response) = outcome else {
            panic!("an answer")
        };
        let mut answer: Json = serde_json::from_slice(&response.body).unwrap();
        if answer == json!({}) {
            answer = Json::Null;
        }
        replies.lock().unwrap().push(answer);
    };
    match work {
        Work::HttpResponse(_) => panic!("HTTP fixtures require the HTTP executor"),
        Work::Now(work) => done(work()),
        Work::Later(work) => work(Reply::new(done)),
    }
}

fn snapshot(r: &mut Runner<Granted>, replies: &Replies) -> Json {
    let mut entries = r
        .declared_state()
        .into_iter()
        .find(|(s, _)| s == "chimes")
        .unwrap()
        .1;
    for entry in entries.as_array_mut().unwrap() {
        entry.as_object_mut().unwrap().remove("ref");
    }
    let ext: Json = serde_json::from_str(&r.extensions_json().unwrap()).unwrap();
    let held: Vec<Json> = r
        .device_holds()
        .iter()
        .map(|h| serde_json::from_str::<Json>(&h.args).unwrap()["capability"].clone())
        .collect();
    let status = Arc::new(Mutex::new(Vec::new()));
    data_call(
        r,
        &json!({"extension": "chime", "source": "chimeStatus"}),
        &status,
        false,
    );
    let listed = Arc::new(Mutex::new(Vec::new()));
    data_call(
        r,
        &json!({"extension": "chime", "source": "chimes"}),
        &listed,
        false,
    );
    json!({"entries": entries, "permissions": ext["chime"]["permissions"], "held": held,
        "listed": listed.lock().unwrap().last(),
        "status": status.lock().unwrap().last(), "replies": replies.lock().unwrap().clone(),
        "heard": r.slot("heard").and_then(Value::as_number).map(|n| n as u64)})
}

fn boot(plan: &exact_plan::Plan) -> Runner<Granted> {
    let mut r = exact_runner::time::launching(
        Some(exact_runner::time::WallTime {
            epoch_at_zero: EPOCH as f64,
            utc_offset: 0.0,
        }),
        || {
            Runner::boot(
                plan.clone(),
                Granted,
                exact_kernel::Kernel::with_monospace(),
                Default::default(),
                "/",
            )
            .unwrap()
        },
    );
    r.set_module_target("web");
    r
}

fn runner(plan: &exact_plan::Plan, steps: &[Json]) -> Vec<Json> {
    let mut r = boot(plan);
    let replies = Replies::default();
    let mut out = Vec::new();
    for step in steps {
        if step["arm"] == true {
            r.act("arm", Vec::new()).unwrap();
        }
        if let Some(body) = step.get("call") {
            data_call(&mut r, body, &replies, step["uncaused"] == true);
        }
        if let Some(body) = step.get("prefer") {
            let mut body = body.clone();
            body["op"] = json!("prefer");
            r.extension_agent(&body.to_string()).unwrap().1.unwrap();
        }
        if let Some(ms) = step["clock"].as_f64() {
            r.advance(ms).unwrap();
        }
        if let Some(choice) = step["answer"].as_str() {
            let ticket = r.device_holds()[0].ticket;
            agent::answer(
                &mut r,
                &json!({"op": "tap", "ticket": ticket, "choice": choice}).to_string(),
            )
            .unwrap();
        }
        if let Some(choice) = step["choice"].as_str() {
            let entries = r
                .declared_state()
                .into_iter()
                .find(|(s, _)| s == "chimes")
                .unwrap()
                .1;
            let ticket = entries[0]["ref"].clone();
            let answer = agent::answer(
                &mut r,
                &json!({"op": "tap", "ticket": ticket, "choice": choice}).to_string(),
            )
            .unwrap()
            .0;
            let answer: Json = serde_json::from_str(&answer).unwrap();
            assert!(answer.get("error").is_none(), "{answer}");
        }
        assert!(r.apply_announced().1.is_none());
        out.push(snapshot(&mut r, &replies));
    }
    out
}

fn js(plan: &exact_plan::Plan, steps: &[Json]) -> Json {
    run_js(plan, &format!("const steps={};\n{DRIVE}", json!(steps)))
}

fn run_js(plan: &exact_plan::Plan, drive: &str) -> Json {
    let rows = crate::facts::module_rows(plan);
    let script = format!("const rows={rows}; const epoch={EPOCH};\n{MODULE_PRELUDE}\n{drive}");
    let out = std::process::Command::new(std::env::var_os("BUN").unwrap_or_else(|| "bun".into()))
        .args(["-e", &script])
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

const MODULE_PRELUDE: &str = r#"
import {mock} from 'bun:test';
mock.module('./host/web-js/navigation.js', () => import('./host/web/navigation.js'));
for (const n of ['prompt-glue', 'alert-message', 'menu-rows']) mock.module(`./host/web-js/${n}.js`, () => ({}));
mock.module('./host/web-js/wakelock-glue.js', () => ({displayed: () => true}));
mock.module('./host/web-js/names.js', () => ({sourceTypes: {}}));
globalThis.location = new URL(`http://fixture.invalid/?agent&epoch=${epoch}`);
const {modules} = await import('./host/web-js/modules.js');
const rt = await import('./host/web-js/rt.js');
rt.clock.agent = true;
"#;

const DRIVE: &str = r#"
rt.data.grants = 'device.alarms timer';
let heard = 0;
modules(rows, {}, {}, {'chime.chimeclick': [() => () => { heard++; }, 'activation', 4, ['s'], 'heardChime']});
const ext = exact.extensions, replies = [], out = [];
for (const step of steps) {
  if (step.arm) rt.every(500, () => { rt.Hosts.holdChime('app', ['t']); return true; }, true, 'pauseOnSeek');
  if (step.call) (step.uncaused ? ext.call(step.call) : rt.Origin.run('app', () => ext.call(step.call))).then(v => replies.push(v));
  if (step.prefer) { const v = ext.prefer(step.prefer); if (v.error) throw Error(v.error); }
  if (step.clock != null) rt.advance(step.clock);
  if (step.answer) { const v = ext.answer({op:'tap', ticket:ext.holds()[0].ticket, choice:step.answer}); if (v.error) throw Error(v.error); }
  if (step.choice) { const v = ext.answer({op:'tap', ticket:ext.declared().chimes[0].ref, choice:step.choice}); if (v.error) throw Error(v.error); }
  await Promise.resolve();
  const entries = ext.declared().chimes.map(({ref, ...e}) => e);
  out.push({entries, permissions:ext.state().chime.permissions, held:ext.holds().map(h=>h.device.args.capability),
    status:await rt.Origin.run('app', () => ext.call({extension:'chime',source:'chimeStatus'})),
    listed:await rt.Origin.run('app', () => ext.call({extension:'chime',source:'chimes'})), replies:[...replies], heard});
}
console.log(JSON.stringify(out));
"#;

/// An app with three readers of `placedWidgets` (LLP 1126.005 D4): `library` in
/// the root, `progress` in a child component, and `perItem`, asked once for each
/// element of a list. `widget_plan` writes `EDITION` and `LIBRARY_FIELDS`.
const WIDGET_APP: &str = r#"use placedWidgets from "@exact/widgets"

shape LibraryChoice
  book: option<string>
  shelf: option<string>
EDITION
shape ProgressChoice
  shelf: option<string>
  book: option<string>

shape PlacedLibrary
LIBRARY_FIELDS

shape PlacedProgress
  placements: ProgressChoice[]
  readAt: option<number>

component App
  resource library = placedWidgets(kind="library") as shape PlacedLibrary else empty()
  resource perItem = placedWidgets(kind="library") for item in [1, 2] as shape PlacedLibrary
  view
    Child()

component Child
  resource progress = placedWidgets(kind="progress") as shape PlacedProgress else empty()
  view
    text "progress"

shape Props
  title: string

component Library
  props
    title: string
  inject
    snapshot_configuration: LibraryChoice
  view
    text "library widget"

component Progress
  props
    title: string
  inject
    snapshot_configuration: ProgressChoice
  view
    text "progress widget"
"#;

/// `WIDGET_APP` compiled. Without `extra_field` the two choices hold the same
/// fields in opposite orders and both outer shapes put `placements` first, so
/// the readers' type codes are equal and only the field names tell them apart.
/// With it the library's choice has an `edition`, which the progress choice
/// lacks, and its outer shape puts `readAt` first.
fn widget_plan(extra_field: bool) -> exact_plan::Plan {
    let dir = fixture_dir();
    let package = dir.join("node_modules/@exact/widgets");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/widgets");
    for file in ["package.json", "exact.json", "apple/exact.json"] {
        std::fs::create_dir_all(package.join(file).parent().unwrap()).unwrap();
        std::fs::copy(source.join(file), package.join(file)).unwrap();
    }
    let widget = |kind: &str, component: &str, fields: &[&str]| {
        let parameters: Vec<_> = fields
            .iter()
            .map(|name| json!({"name":name,"title":name,"type":"entity","entity":name}))
            .collect();
        json!({"kind":kind,"families":["systemSmall"],"component":component,"props":"Props",
            "refresh":format!("refresh{component}"),"preview":{"title":"Preview"},
            "configuration":{"title":kind,"parameters":parameters}})
    };
    let (library, edition, fields) = if extra_field {
        (
            widget("library", "Library", &["book", "shelf", "edition"]),
            "  edition: option<string>\n",
            "  readAt: option<number>\n  placements: LibraryChoice[]",
        )
    } else {
        (
            widget("library", "Library", &["book", "shelf"]),
            "",
            "  placements: LibraryChoice[]\n  readAt: option<number>",
        )
    };
    let manifest = json!({"name":"T","app":{"id":"com.example.t","name":"T"},
        "intents":{"entities":{"book":{"title":"Book"},"shelf":{"title":"Shelf"},"edition":{"title":"Edition"}}},
        "widgets":[library, widget("progress", "Progress", &["shelf", "book"])]});
    std::fs::write(dir.join("app.json"), manifest.to_string()).unwrap();
    let entry = dir.join("app.contract");
    std::fs::write(
        &entry,
        WIDGET_APP
            .replace("EDITION", edition)
            .replace("LIBRARY_FIELDS", fields),
    )
    .unwrap();
    let compiled = contract::compile_path_all(&entry, false);
    std::fs::remove_dir_all(dir).unwrap();
    compiled.unwrap_or_else(|e| panic!("{e:?}")).0
}

const WIDGET_DRIVE: &str = r#"
modules(rows);
const out = [];
for (const value of values) {
  const result = exact.extensions.prefer({extension: {'widgets.placedWidgets': value}});
  const answers = await Promise.all(names.map(async (name, i) => {
    try {
      return await rt.data.reserved.placedWidgets(null, [[i === 1 ? 'progress' : 'library']], name);
    } catch (e) { return {error: e.message}; }
  }));
  out.push({error: result.error ?? null, answers});
}
console.log(JSON.stringify(out));
"#;

/// After each of `values` is preferred: the refusal, if any, and what each
/// reader is answered, on the JS target (a record is its fields in the reader's
/// order) and in the runner (the agent's `state`).
fn widget_snapshots(extra_field: bool, values: &[Json]) -> Json {
    let plan = widget_plan(extra_field);
    let child = plan
        .resources
        .iter()
        .map(|r| plan.str(r.name))
        .find(|name| name.starts_with("progress#"))
        .expect("the child reader has a component suffix");
    let names = ["library", child, "perItem"];
    let js = run_js(
        &plan,
        &format!(
            "const names={}; const values={};\n{WIDGET_DRIVE}",
            json!(names),
            json!(values)
        ),
    );
    let mut r = boot(&plan);
    let runner: Vec<Json> = values
        .iter()
        .map(|value| {
            let req = json!({"op":"prefer","extension":{"widgets.placedWidgets":value}});
            let result = r.extension_agent(&req.to_string()).unwrap().1;
            let state: Json = serde_json::from_str(&agent::state(&r)).unwrap();
            let answers = names.map(|name| &state["resources"][name]);
            json!({"error":result.err(),"answers":answers})
        })
        .collect();
    json!({"js":js,"runner":runner})
}

const NFC_APP: &str = r#"use write, makeReadOnly, NDEFWriteResult, NDEFMessageInit, NDEFRecordInit from "@exact/nfc"

component App
  mutation written as shape NDEFWriteResult
  mutation locked as shape NDEFWriteResult
  action writeUrl
    send written = write(message=NDEFMessageInit(records=[NDEFRecordInit(recordType="url", mediaType=none, id=none, encoding=none, lang=none, data=some("https://example.com/"))]))
  action lock
    send locked = makeReadOnly()
  view
    text "nfc"
"#;

/// An app that writes and locks through `@exact/nfc`, whose lock asks a
/// permission of its own, `nfc-lock`: separate permissions let a test grant a
/// write before an earlier lock.
fn nfc_plan() -> exact_plan::Plan {
    let dir = fixture_dir();
    let package = dir.join("node_modules/@exact/nfc");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/nfc");
    let files = [
        "package.json",
        "apple/exact.json",
        "android/exact.json",
        "web/exact.json",
    ];
    for file in files {
        std::fs::create_dir_all(package.join(file).parent().unwrap()).unwrap();
        std::fs::copy(source.join(file), package.join(file)).unwrap();
    }
    let mut interface: Json =
        serde_json::from_slice(&std::fs::read(source.join("exact.json")).unwrap()).unwrap();
    let nfc = interface["permission"].take();
    let lock = json!({"name": "nfc-lock", "denied": nfc["denied"], "targets": nfc["targets"]});
    interface["permission"] = json!([nfc, lock]);
    for name in interface["names"].as_array_mut().unwrap() {
        if name["request"] == true {
            let lock = name["send"] == "makeReadOnly";
            name["permission"] = json!(if lock { "nfc-lock" } else { "nfc" });
        }
    }
    std::fs::write(package.join("exact.json"), interface.to_string()).unwrap();
    let entry = dir.join("app.contract");
    std::fs::write(&entry, NFC_APP).unwrap();
    let compiled = contract::compile_path_all(&entry, false);
    std::fs::remove_dir_all(dir).unwrap();
    compiled.unwrap_or_else(|e| panic!("{e:?}")).0
}

const NFC_DRIVE: &str = r#"
rt.data.grants = 'device.nfc';
modules(rows);
const ext = exact.extensions, replies = [], writes = [];
const message = {records: [{recordType: 'url', data: 'https://example.com/'}]};
const send = (send, args = {}) => rt.Origin.run('app', () => ext.call({extension: 'nfc', send, args})).then(v => replies.push([send, v]));
const waiting = async () => {
  await Promise.resolve();
  writes.push(ext.holds().filter(h => h.device.capability === 'write').map(h => h.device.args.request));
};
const allow = permission => {
  const v = ext.answer({op: 'tap', ticket: ext.holds().find(h => h.device.args.capability === permission).ticket, choice: 'allow'});
  if (v.error) throw Error(v.error);
  return waiting();
};
send('makeReadOnly');
send('write', {message});
await allow('nfc');
await allow('nfc-lock');
ext.prefer({permission: {nfc: 'prompt'}});
send('write', {message});
await waiting();
await allow('nfc');
send('makeReadOnly');
await waiting();
console.log(JSON.stringify({writes, replies}));
"#;

/// The JS target's half of `module_nfc.rs`'s test of this name, then a lock
/// held outright, which replaces the write as it is held.
#[test]
fn a_call_claims_the_reader_when_its_permission_is_granted() {
    let abort = json!({"error": "AbortError"});
    let (write, lock) = (json!(["write"]), json!(["makeReadOnly"]));
    assert_eq!(
        run_js(&nfc_plan(), NFC_DRIVE),
        json!({
            "writes": [write, lock, lock, write, lock],
            "replies": [["write", abort], ["makeReadOnly", abort], ["write", abort]],
        })
    );
}

/// Readers whose type codes are equal are each answered in their own field order.
#[test]
fn placed_widgets_decode_equal_type_codes_in_reader_order() {
    let value = json!({"readAt":12,"placements":[{"book":"b1","shelf":"reading"}]});
    let js_library = json!([[["b1", "reading"]], 12]);
    assert_eq!(
        widget_snapshots(false, std::slice::from_ref(&value)),
        json!({
            "js": [{"error":null,"answers":[js_library,[[["reading","b1"]],12],js_library]}],
            "runner": [{"error":null,"answers":[value,value,[value,value]]}],
        })
    );
}

/// One preferred value answers every reader, so a value one reader's shape does
/// not take is refused, naming that reader, and the earlier value still answers.
#[test]
fn placed_widgets_check_a_preferred_value_against_every_reader() {
    let value = json!({"readAt":12,"placements":[{"book":"b1","shelf":"reading"}]});
    let refused =
        json!({"readAt":34,"placements":[{"book":"b2","shelf":"done","edition":"first"}]});
    let js_library = json!([12, [["b1", "reading", null]]]);
    let js = json!([js_library, [[["reading", "b1"]], 12], js_library]);
    let library =
        json!({"readAt":12,"placements":[{"book":"b1","shelf":"reading","edition":null}]});
    let runner = json!([library, value, [library, library]]);
    assert_eq!(
        widget_snapshots(true, &[value, refused]),
        json!({
            "js": [
                {"error":null,"answers":js},
                {"error":"prefer extension: widgets.placedWidgets.placements[0]: field `edition` is not in the shape, as `progress` reads it","answers":js},
            ],
            "runner": [
                {"error":null,"answers":runner},
                {"error":"prefer extension: widgets.placedWidgets: field `placements`: field `edition` is not in the shape, as `progress` reads it","answers":runner},
            ],
        })
    );
}

fn compare(plan: &exact_plan::Plan, steps: &[Json]) {
    let js = js(plan, steps);
    let runner = runner(plan, steps);
    for (i, (got, want)) in js.as_array().unwrap().iter().zip(&runner).enumerate() {
        assert_eq!(got, want, "step {i}: {}", steps[i]);
    }
    assert_eq!(js.as_array().unwrap().len(), runner.len());
}

#[test]
fn declared_substitute_permissions_match_the_runner() {
    let plan = plan();
    let steps = vec![
        schedule(json!({"duration": 60000})),
        json!({"answer": "allow"}),
        json!({"answer": "deny"}),
        prefer("chime", "prompt"),
        call("requestChime", json!({})),
        json!({"answer": "deny"}),
        prefer("chime", "granted"),
        prefer("ping", "denied"),
        schedule(json!({"duration": 60000})),
        prefer("ping", "prompt"),
        schedule(json!({"duration": 60000})),
        json!({"answer": "cancel"}),
        call("requestChime", json!({})),
        json!({"answer": "allow"}),
    ];
    compare(&plan, &steps);
}

#[test]
fn declared_substitute_due_times_and_updates_match_the_runner() {
    let plan = plan();
    let steps = vec![
        prefer("chime", "granted"),
        prefer("ping", "granted"),
        schedule(json!({"at": EPOCH - 1})),
        schedule(json!({"at": EPOCH})),
        schedule(json!({"at": EPOCH + 1})),
        json!({"clock": 1}),
        json!({"clock": 2}),
        json!({"choice": "ack"}),
        json!({"choice": "snooze"}),
        json!({"clock": 10002}),
        call("holdChime", json!({"tag":"t"})),
        json!({"clock": 100000}),
        call("holdChime", json!({"tag":"t"})),
        call("goChime", json!({"tag":"t"})),
        json!({"clock": 120000}),
        json!({"choice": "stop"}),
        call("goChime", json!({"tag":"t"})),
        schedule(json!({"at": EPOCH + 120000})),
        schedule(json!({"at": EPOCH + 119999})),
        schedule(json!({"duration": 60000})),
        schedule(json!({"duration": 1000})),
        json!({"clock": 121000}),
        call("stopChime", json!({"tag":"t"})),
    ];
    compare(&plan, &steps);
    compare(
        &plan,
        &[
            prefer("chime", "granted"),
            prefer("ping", "granted"),
            schedule(json!({"duration": 1000})),
            json!({"arm": true}),
            json!({"clock": 1000}),
        ],
    );
}

#[test]
fn declared_list_identity_matches_the_runner() {
    for scope in ["session", "app"] {
        let mut plan = plan();
        let second = exact_plan::StrId(plan.strings.len() as u32);
        plan.strings.push("second");
        let i = plan
            .modules
            .iter()
            .position(|m| plan.str(m.declared) == "stopChime")
            .unwrap();
        plan.modules[i].extension = second;
        plan.set_module_substitute(
            i,
            &json!({"effect": true, "list": {"state": "chimes", "key": "tag", "scope": scope}})
                .to_string(),
        );
        let row = plan.modules.remove(i);
        plan.modules.push(row);
        let i = plan
            .modules
            .iter()
            .position(|m| plan.str(m.declared) == "setChime")
            .unwrap();
        let mut sub: Json = serde_json::from_str(plan.str(plan.modules[i].substitute)).unwrap();
        sub["list"]["scope"] = json!(scope);
        plan.set_module_substitute(i, &sub.to_string());
        compare(
            &plan,
            &[
                prefer("chime", "granted"),
                prefer("ping", "granted"),
                schedule(json!({"tag": "a", "duration": 1000})),
                json!({"call": {"extension": "second", "send": "stopChime", "args": {"tag": "b"}}}),
                json!({"call": {"extension": "second", "send": "stopChime", "args": {"tag": "a"}}}),
            ],
        );
    }
}

#[test]
fn empty_notification_tags_neither_replace_nor_close_posts() {
    for notification in [true, false] {
        let mut plan = plan();
        let i = plan
            .modules
            .iter()
            .position(|m| plan.str(m.declared) == "setChime")
            .unwrap();
        let mut sub: Json = serde_json::from_str(plan.str(plan.modules[i].substitute)).unwrap();
        sub["list"] = json!({"state": "chimes", "key": "tag", "at": "at",
            "show": {"event": "chimeclick", "args": ["tag"]}});
        if notification {
            sub["list"]["launch"] = json!("notification");
        }
        plan.set_module_substitute(i, &sub.to_string());
        let post = |tag, title| schedule(json!({"tag": tag, "title": title, "at": EPOCH + 1000}));
        let steps = [
            prefer("chime", "granted"),
            prefer("ping", "granted"),
            post(json!(""), "First"),
            post(json!(""), "Second"),
            call("stopChime", json!({"tag": ""})),
            post(json!("named"), "Old"),
            post(json!("named"), "New"),
            call("stopChime", json!({"tag": "named"})),
            post(json!("named"), "Live old"),
            post(json!("named"), "Live new"),
            post(Json::Null, "Untagged"),
            json!({"clock": 1000}),
        ];
        let expected = if notification {
            vec![0, 0, 1, 2, 2, 3, 3, 2, 3, 3, 4, 4]
        } else {
            vec![0, 0, 1, 1, 0, 1, 1, 0, 1, 1, 2, 2]
        };
        let runner = runner(&plan, &steps);
        let js = js(&plan, &steps);
        assert_eq!(js, json!(runner));
        for (target, snapshots) in [("runner", &runner), ("JS", js.as_array().unwrap())] {
            let counts: Vec<_> = snapshots
                .iter()
                .map(|s| s["entries"].as_array().unwrap().len())
                .collect();
            assert_eq!(counts, expected, "{target}, notification={notification}");
            let last = snapshots.last().unwrap();
            assert_eq!(
                last["heard"],
                if notification { 4 } else { 2 },
                "{target}: every retained post is shown"
            );
            assert!(last["entries"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["delivered"] == true));
        }
    }
}

#[test]
fn uncaused_data_call_and_origin_none_match_the_runner() {
    let mut plan = plan();
    let i = plan
        .modules
        .iter()
        .position(|m| plan.str(m.declared) == "setChime")
        .unwrap();
    let mut sub: Json = serde_json::from_str(plan.str(plan.modules[i].substitute)).unwrap();
    sub["origin"] = json!({"none": ["device", "tool"]});
    plan.set_module_substitute(i, &sub.to_string());
    let mut uncaused_req = call("requestChime", json!({}));
    uncaused_req["uncaused"] = json!(true);
    let mut uncaused_set = schedule(json!({"duration": 60000}));
    uncaused_set["uncaused"] = json!(true);
    let steps = vec![
        // Prompting permission without a cause is refused person-required on both targets.
        uncaused_req,
        prefer("chime", "granted"),
        prefer("ping", "granted"),
        // Even with permission granted, origin: {"none": ["device", "tool"]} refuses an uncaused data call (device)
        // and admits a person's call on both targets.
        uncaused_set,
        schedule(json!({"duration": 60000})),
    ];
    compare(&plan, &steps);
    let runner_out = runner(&plan, &steps);
    let replies = runner_out.last().unwrap()["replies"].as_array().unwrap();
    assert_eq!(replies[0]["error"], "NotAllowedError");
    assert_eq!(replies[1]["error"], "NotAllowedError");
    assert_eq!(replies[1]["message"], "person-required");
    assert_eq!(replies[2], Json::Null);
}
