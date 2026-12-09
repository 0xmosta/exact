//! LLP 1017.000 P7: `expect state.<record>` reads a top-level record of the `state` reply.
use serde_json::{json, Value};
use std::{fs, path::absolute, process::Command};

#[test]
fn dotted_state_records_parse_format_and_refuse_state_operands() {
    let source = r#"test "records"
  expect state.badge == 3
  expect state.badge == none
  expect state.badge != 0
  expect state.badge >= 1
  expect state.badge <= 3
  expect state.badge in 3 "flag"
  expect state.notifications.0.title == "Ready"
  clock until state.badge == 3 within 100
  clock until state.notifications.0.title == "Ready" within 250
"#;
    let tests = contract::tests(source).unwrap();
    let j: Value = serde_json::from_str(&contract::tests_json(&tests)).unwrap();
    let s = &j[0]["steps"];
    assert_eq!(s[0]["name"], ".badge");
    assert_eq!(s[0]["value"], 3);
    assert_eq!(s[1]["value"], Value::Null);
    assert_eq!(s[5]["comparison"], "in");
    assert_eq!(s[5]["value"], json!([3, "flag"]));
    assert_eq!(s[6]["name"], ".notifications.0.title");
    assert_eq!(s[7]["op"], "clock");
    assert_eq!(s[7]["arg"], "until state.badge == 3 within 100");
    assert_eq!(s[8]["op"], "clock");
    assert_eq!(
        s[8]["arg"],
        "until state.notifications.0.title == \"Ready\" within 250"
    );
    assert_eq!(contract_syntax::fmt::format(source).unwrap(), source);
    for bad in [
        "expect state..badge == 3",
        "expect state. == 3",
        "expect state.0 == 3",
        "expect state count == state.badge",
        "clock until state..badge == 3 within 100",
        "clock until state. == 3 within 100",
        "clock until state.0 == 3 within 100",
    ] {
        assert!(contract::tests(&format!("test \"b\"\n  {bad}\n")).is_err());
    }
    for line in [
        "  expect state.badge == state n\n",
        "  perf\n    expect state.badge == state n\n",
        "  tap \"a\" drag 0 10 during \"expect state.badge == state n\"\n",
    ] {
        let err = contract::tests(&format!("test \"b\"\n{line}")).unwrap_err();
        assert!(err.message.contains("expect state.<record>"), "{err:?}");
    }
    let p = absolute(format!("target/state-rec-{}", std::process::id())).unwrap();
    let dir = crate::scratch::Scratch::new(p);
    let file = dir.join("standalone.test.contract");
    fs::write(&file, "test \"b\"\n  expect state.badge == state n\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_contract"))
        .args(["test", file.to_str().unwrap()])
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("expect state.<record>") && !err.contains("no test program"));
}
