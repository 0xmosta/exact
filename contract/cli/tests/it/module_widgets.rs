//! LLP 1126.005 D4: `placedWidgets` from the repository's `@exact/widgets`
//! is checked against `app.json` wherever the program reads it, here from a
//! second source file of the app.

use crate::scratch::Scratch;
use crate::source::{boxed, NoData, Source};
use exact_runner::{Outcome, Reply, Response, Runner};
use serde_json::{json, Value as Json};
use std::path::Path;
use std::sync::Arc;

const STATS: &str = r#"use placedWidgets from "@exact/widgets"

shape Choice
  book: option<string>

shape Placed
  readAt: option<number>
  placements: Choice[]

shape Listed
  readAt: option<number>
  placements: string[]

shape OtherChoice
  book: option<string>

shape OtherPlaced
  readAt: option<number>
  placements: OtherChoice[]

shape Titled
  book: string

shape Retitled
  readAt: option<number>
  placements: Titled[]

component Stats
  resource placed = placedWidgets(RESOURCE) as shape ANSWER else empty()
  view
    text "stats"
"#;

const APP: &str = r#"use Stats, Choice, Titled from "./stats.contract"

component App
  view
    Stats()

shape Props
  title: string

component Card
  props
    title: string
  INJECT
  view
    Line()

component Line
  INNER
  view
    text "card"
"#;

fn compile(
    resource: &str,
    answer: &str,
    inject: &str,
    inner: &str,
) -> Result<(), Vec<contract::CompileError>> {
    let dir = app("widgets", resource, answer, inject, inner);
    contract::compile_path_all(&dir.join("app.contract"), false).map(|_| ())
}

fn app(name: &str, resource: &str, answer: &str, inject: &str, inner: &str) -> Scratch {
    let dir = Scratch::new(format!("exact-placed-{name}-{}", std::process::id()));
    let package = dir.join("node_modules/@exact/widgets");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/widgets");
    for file in ["package.json", "exact.json", "apple/exact.json"] {
        std::fs::create_dir_all(package.join(file).parent().unwrap()).unwrap();
        std::fs::copy(source.join(file), package.join(file)).unwrap();
    }
    let widget = |kind: &str, configured: bool| {
        let mut widget = json!({"kind":kind,"families":["systemSmall"],"component":"Card",
            "props":"Props","refresh":"refresh","preview":{"title":"Preview"}});
        if configured {
            widget["configuration"] = json!({"title":"Card","parameters":[
                {"name":"book","title":"Book","type":"entity","entity":"book"}]});
        }
        widget
    };
    let manifest = json!({"name":"T","app":{"id":"com.example.t","name":"T"},
        "intents":{"entities":{"book":{"title":"Book"}}},
        "widgets":[widget("card", true), widget("count", false)]});
    std::fs::write(dir.join("app.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("stats.contract"),
        STATS
            .replace("RESOURCE", resource)
            .replace("ANSWER", answer),
    )
    .unwrap();
    std::fs::write(
        dir.join("app.contract"),
        APP.replace("INJECT", inject).replace("INNER", inner),
    )
    .unwrap();
    dir
}

const SLOT: &str = "inject\n    snapshot_configuration: Choice";
/// An inject the widget's bake refuses: `Titled.book` is a `string`, and an
/// entity row's field is an `option<string>`.
const TITLED: &str = "inject\n    snapshot_configuration: Titled";
const REFUSED_FIELD: &str = "`placed` reads placements of `Titled`, which widget `card` cannot inject: `snapshot_configuration`: declare `Titled.book` as `option<string>`";

#[test]
fn placed_widgets_in_another_file_answers_the_configuration_its_widget_injects() {
    compile("kind=\"card\"", "Placed", SLOT, "").unwrap();
    compile("kind=\"card\"", "Placed", "", SLOT)
        .expect("a component the widget uses may inject it");
    for (resource, answer, inject, edit) in [
        ("kind=\"cards\"", "Placed", SLOT, "`placedWidgets(kind=\"cards\")` names no widget of app.json; name one of: card"),
        ("kind=\"count\"", "Placed", SLOT, "widget `count` has no configuration, so its placements carry nothing to read"),
        ("kind=\"ca\" + \"rd\"", "Placed", SLOT, "`placed` reads `placedWidgets` with `kind` a string literal"),
        ("kind=\"card\"", "Listed", SLOT, "`placed` answers `readAt: option<number>` and `placements: Choice[]`, the shape widget `card` injects as its configuration"),
        ("kind=\"card\"", "Choice", SLOT, "`placed` answers `readAt: option<number>` and `placements: Choice[]`"),
        ("kind=\"card\"", "Placed", "", "widget `card` reads its configuration in no component, so `placed` has no shape to answer; inject `snapshot_configuration: <shape>` in `Card` or one it uses"),
        ("kind=\"card\"", "Retitled", TITLED, REFUSED_FIELD),
    ] {
        let errors = compile(resource, answer, inject, "").unwrap_err();
        let found = errors.iter().find(|e| e.id == "snapshot-placed-widgets");
        assert!(
            found.is_some_and(|e| e.message.contains(edit)
                && e.file.as_deref().is_some_and(|f| f.ends_with("stats.contract"))),
            "{resource} as {answer}: {errors:?}"
        );
    }
}

#[test]
fn a_frame_without_the_widgets_component_builds() {
    for (resource, answer, inject, refusal) in [
        ("kind=\"card\"", "Placed", SLOT, None),
        ("kind=\"card\"", "Retitled", TITLED, Some(REFUSED_FIELD)),
        (
            "kind=\"cards\"",
            "Placed",
            SLOT,
            Some("names no widget of app.json"),
        ),
        (
            "kind=\"card\"",
            "OtherPlaced",
            SLOT,
            Some("the shape widget `card` injects"),
        ),
        (
            "kind=\"card\"",
            "Listed",
            SLOT,
            Some("the shape widget `card` injects"),
        ),
        (
            "kind=\"card\"",
            "Retitled",
            SLOT,
            Some("the shape widget `card` injects"),
        ),
        (
            "kind=\"card\"",
            "Choice",
            SLOT,
            Some("the shape widget `card` injects"),
        ),
    ] {
        let dir = app("frame", resource, answer, inject, "");
        let frame = dir.join("frames/stats.contract");
        std::fs::create_dir_all(frame.parent().unwrap()).unwrap();
        let source = "use Stats from \"../stats.contract\"\n\ncomponent App\n  view\n    Stats()\n";
        std::fs::write(&frame, source).unwrap();
        let (built, _) =
            contract::compile_frame_with_warnings(&dir.join("app.contract"), &frame, false);
        match (built, refusal) {
            (Ok(_), None) => {}
            (Err(errors), Some(refusal)) => assert!(
                errors.iter().any(|e| e.message.contains(refusal)),
                "{resource} as {answer}: {errors:?}"
            ),
            (built, _) => panic!("{resource} as {answer}: {:?}", built.err()),
        }
    }
}

const TWO_KINDS: &str = r#"use placedWidgets from "@exact/widgets"

shape Book
  book: option<string>

shape ShelfBook
  shelf: option<string>
  book: option<string>

shape PlacedLibrary
  readAt: option<number>
  placements: Book[]

shape PlacedProgress
  readAt: option<number>
  placements: ShelfBook[]

component App
  FIRST
  view
    Other()

component Other
  SECOND
  view
    text "other"

shape Props
  title: string

component Library
  props
    title: string
  inject
    snapshot_configuration: Book
  view
    text "library"

component Progress
  props
    title: string
  inject
    snapshot_configuration: ShelfBook
  view
    text "progress"
"#;

const LIBRARY: &str =
    "resource library = placedWidgets(kind=\"library\") as shape PlacedLibrary else empty()";
const PROGRESS: &str =
    "resource progress = placedWidgets(kind=\"progress\") as shape PlacedProgress else empty()";

/// `TWO_KINDS` with `first` in `App` and `second` in `Other`, booted on iOS
/// with no implementation bound, in a directory `name` makes its own.
fn two_kinds(name: &str, first: &str, second: &str) -> (Scratch, Runner<Source>) {
    let dir = Scratch::new(format!("exact-placed-{name}-{}", std::process::id()));
    let package = dir.join("node_modules/@exact/widgets");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/widgets");
    for file in ["package.json", "exact.json", "apple/exact.json"] {
        std::fs::create_dir_all(package.join(file).parent().unwrap()).unwrap();
        std::fs::copy(source.join(file), package.join(file)).unwrap();
    }
    let row = |name: &str| json!({"name":name,"title":name,"type":"entity","entity":name});
    let widget = |kind: &str, component: &str, rows: Json| {
        json!({"kind":kind,"families":["systemSmall"],
        "component":component,"props":"Props","refresh":format!("refresh{component}"),"preview":{"title":"Preview"},
        "configuration":{"title":kind,"parameters":rows}})
    };
    let manifest = json!({"name":"T","app":{"id":"com.example.t","name":"T"},
        "intents":{"entities":{"shelf":{"title":"Shelf"},"book":{"title":"Book"}}},
        "widgets":[widget("library", "Library", json!([row("book")])),
            widget("progress", "Progress", json!([row("shelf"), row("book")]))]});
    std::fs::write(dir.join("app.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("app.contract"),
        TWO_KINDS.replace("FIRST", first).replace("SECOND", second),
    )
    .unwrap();
    let (plan, _) = contract::compile_path_all(&dir.join("app.contract"), false)
        .unwrap_or_else(|e| panic!("{first} / {second}: {e:?}"));
    let mut r = Runner::boot(
        plan,
        boxed(NoData),
        exact_kernel::Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    r.set_module_target("ios");
    (dir, r)
}

/// What resource `name` holds, as the agent's `state` reads it.
fn held(r: &Runner<Source>, name: &str) -> Json {
    let state: Json =
        serde_json::from_str(&exact_runner::agent::handle(r, r#"{"op":"state"}"#)).unwrap();
    let resources = state["resources"].as_object().unwrap();
    let (_, value) = (resources.iter())
        .find(|(key, _)| key.split('#').next() == Some(name))
        .unwrap();
    value.clone()
}

/// One app reads the placements of two kinds whose configurations differ
/// (LLP 1126.005 D4), in one component or in two, and each resource holds
/// the answer for its own kind.
#[test]
fn placed_widgets_of_two_kinds_each_answer_their_own_configuration() {
    for (name, first, second) in [
        (
            "one-reader",
            format!("{LIBRARY}\n  {PROGRESS}"),
            String::new(),
        ),
        ("two-readers", LIBRARY.to_owned(), PROGRESS.to_owned()),
    ] {
        let (_dir, mut r) = two_kinds(name, &first, &second);
        r.bind_extensions(&["widgets"], &[]);
        r.native_slot().host(Some(Arc::new(move |body: Vec<u8>, reply: Reply| {
            let asked: Json = serde_json::from_slice(&body).unwrap();
            let answer = match asked["args"]["kind"].as_str() {
                Some("library") => json!({"readAt":1764374400000_i64,"placements":[{"book":"b1"}]}),
                Some("progress") => json!({"readAt":null,"placements":[{"shelf":"reading","book":null},{"shelf":"done","book":"b2"}]}),
                _ => json!({"error":"NotSupportedError"}),
            };
            reply.send(Outcome::Response(Response { status: 200, headers: Vec::new(), body: answer.to_string().into_bytes() }));
        })));
        crate::module_seam::pump(&mut r, &mut Vec::new());
        assert_eq!(
            held(&r, "library"),
            json!({"readAt":1764374400000_i64,"placements":[{"book":"b1"}]})
        );
        assert_eq!(
            held(&r, "progress"),
            json!({"readAt":null,"placements":[{"shelf":"reading","book":null},{"shelf":"done","book":"b2"}]})
        );
    }
}

/// With no implementation bound (a host that has none, or a drive that binds
/// none), each kind's resource holds the package's default, an empty list
/// never read, and neither has failed.
#[test]
fn placed_widgets_with_no_implementation_answer_an_empty_list_never_read() {
    let (_dir, mut r) = two_kinds("unbound", &format!("{LIBRARY}\n  {PROGRESS}"), "");
    crate::module_seam::pump(&mut r, &mut Vec::new());
    for name in ["library", "progress"] {
        assert_eq!(held(&r, name), json!({"readAt":null,"placements":[]}));
    }
    assert_eq!(r.failed_resources(), []);
    assert_eq!(r.journal().find(|l| l.contains("refused")), None);
}
