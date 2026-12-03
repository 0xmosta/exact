//! A password field's text in `state` (LLP 1156.001 D6): the slot it writes,
//! and a derive that copies it, read `•••` as the tree shows the field; a
//! string that only contains it, and every other slot, read as they are;
//! `expect state` asks `reveal` and reads the text. The tree gives a text
//! field the value it shows, an input's without line breaks, and `state`
//! masks that value of a password field too.
use exact_kernel::{Kernel, Op, PropId};
use exact_plan::Value;
use exact_runner::{agent, DataError, DataSource, Runner};

struct NoData;
impl DataSource for NoData {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        unreachable!()
    }
}

fn boot(source: &str) -> Runner<NoData> {
    Runner::boot(
        contract::compile(source).expect("the fixture compiles"),
        NoData,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

const SRC: &str = r#"
component App
  state pw = "hunter2"
  state who = "alice"
  derive copy = pw
  derive said = "pw is " + pw
  action typed(v: string)
    pw = v
  view
    column
      input testId="who" value=who
      input type="password" testId="pw" value=pw input=typed
"#;

#[test]
fn state_masks_a_password_fields_text_unless_a_test_asks_to_compare() {
    let r = boot(SRC);
    let state: serde_json::Value = serde_json::from_str(&agent::state(&r)).unwrap();
    assert_eq!(state["slots"]["pw"], "•••");
    assert_eq!(state["derives"]["copy"], "•••");
    assert_eq!(state["derives"]["said"], "pw is hunter2");
    assert_eq!(state["slots"]["who"], "alice");
    let revealed: serde_json::Value =
        serde_json::from_str(&agent::handle(&r, r#"{"op":"state","reveal":true}"#)).unwrap();
    assert_eq!(revealed["slots"]["pw"], "hunter2");
}

#[test]
fn state_masks_the_displayed_password_as_well_as_its_bound_value() {
    let r = boot(
        r#"component App
  state bound = "pa\nss"
  state displayed = "pass"
  view
    input type="password" value=bound
"#,
    );
    let state: serde_json::Value = serde_json::from_str(&agent::state(&r)).unwrap();
    assert_eq!(state["slots"]["bound"], "•••");
    assert_eq!(state["slots"]["displayed"], "•••");
}

#[test]
fn state_leaves_a_textareas_value_readable_with_password_type() {
    let mut r = boot(
        r#"component App
  state draft = "textarea text"
  view
    textarea testId="draft" value=draft
"#,
    );
    let kernel = r.kernel();
    let id = kernel
        .node_by_key(kernel.find_by_test_id("draft")[0])
        .unwrap()
        .id;
    // Contract rejects `type` on a textarea. Set the prop on its kernel node.
    r.kernel_mut()
        .apply(
            0,
            0,
            &[Op::SetProp {
                id,
                prop: PropId::Type,
                value: "password".into(),
            }],
        )
        .unwrap();
    let state: serde_json::Value = serde_json::from_str(&agent::state(&r)).unwrap();
    assert_eq!(state["slots"]["draft"], "textarea text");
}

#[test]
fn state_masks_the_bound_and_displayed_values_of_a_hidden_portal_field() {
    let r = boot(
        r#"component App
  state bound = "pa\nss"
  state displayed = "pass"
  view
    column
      input type="password" value=bound portal="missing"
"#,
    );
    assert_eq!(r.hidden_movers().len(), 1);
    let state: serde_json::Value = serde_json::from_str(&agent::state(&r)).unwrap();
    assert_eq!(state["slots"]["bound"], "•••");
    assert_eq!(state["slots"]["displayed"], "•••");
}

#[test]
fn a_password_spelled_like_json_leaves_the_reply_whole() {
    let r = boot(
        r#"component App
  state colon = ":"
  state key = "slots"
  view
    column
      input type="password" value=colon
      input type="password" value=key
"#,
    );
    let text = agent::state(&r);
    let state: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(state["slots"]["colon"], "•••");
    assert_eq!(state["slots"]["key"], "•••");
    assert!(state["derives"].is_object());
}

#[test]
fn state_masks_editor_passwords_unless_revealed() {
    let r = boot(
        r#"component App
  state typed = "edited"
  state empty = ""
  view
    input type="password"
"#,
    );
    for (request, expected) in [
        (
            r#"{"op":"state","passwords":["\u0065dited",""],"reveal":false}"#,
            "•••",
        ),
        (
            r#"{"op":"state","passwords":["edited",""],"reveal":true}"#,
            "edited",
        ),
    ] {
        let reply: serde_json::Value = serde_json::from_str(&agent::handle(&r, request)).unwrap();
        assert_eq!(reply["slots"]["typed"], expected);
        assert_eq!(reply["slots"]["empty"], "");
    }
}

#[test]
fn state_refuses_an_invalid_password_list_without_returning_slots() {
    let r = boot(
        r#"component App
  state typed = "edited"
  view
    input type="password"
"#,
    );
    for request in [
        r#"{"op":"state","passwords":["edited","\ud800"]}"#,
        r#"{"op":"state","passwords":"edited"}"#,
        r#"{"op":"state","passwords":["edited",42]}"#,
        r#"{"op":"state","passwords":null,"reveal":true}"#,
    ] {
        let reply = agent::handle(&r, request);
        assert!(!reply.contains("edited"), "{reply}");
        let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(
            reply["error"],
            "state: passwords must be an array of strings"
        );
        assert!(reply.get("slots").is_none());
    }
}

#[test]
fn tree_reports_displayed_field_values() {
    let r = boot(
        r#"component App
  state value = "a\nb"
  view
    column
      input testId="field" value=value
      textarea testId="area" value=value
      input testId="password" type="password" value="\n"
"#,
    );
    let tree: serde_json::Value = serde_json::from_str(&agent::tree(&r)).unwrap();
    let nodes = tree["nodes"].as_array().unwrap();
    for (name, value) in [("field", "ab"), ("area", "a\nb"), ("password", "")] {
        let node = nodes
            .iter()
            .find(|node| node["props"]["testId"] == name)
            .unwrap();
        assert_eq!(node["props"]["value"], value, "{name}");
    }
}
