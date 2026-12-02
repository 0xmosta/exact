//! A password field's text in `state` (LLP 1156.001 D6): the slot it writes,
//! and a derive that copies it, read `•••` as the tree shows the field; a
//! string that only contains it, and every other slot, read as they are;
//! `expect state` asks `reveal` and reads the text. The tree gives a text
//! field the value it shows, an input's without line breaks, and `state`
//! masks that value of a password field too.
use exact_kernel::Kernel;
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
