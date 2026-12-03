//! A value `match`'s checks (LLP 1035.005.005 D1, D2), each reported as a
//! `match` refusal at the place it was written. Its meaning on the runner,
//! the Lean semantics and the web runtime is `semantics/corpus/fns/value-match.contract`.

use crate::source::{boxed, NoData, Source};
use exact_kernel::Kernel;
use exact_plan::Value;
use exact_runner::Runner;

fn boot(src: &str) -> Runner<Source> {
    let plan = contract::compile(src).unwrap_or_else(|e| panic!("compile failed: {e}"));
    let plan = contract::bake(plan, boxed(NoData)).unwrap();
    Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

fn refused(src: &str) -> (String, u32) {
    let e = contract::compile(src).expect_err("refused");
    (e.id.to_string(), e.span.line)
}

fn app(decls: &str, derive: &str) -> String {
    format!("{decls}component A\n  state s = \"a\"\n  derive d = {derive}\n  view\n    text \"\"\n")
}

#[test]
fn an_open_subject_needs_else_in_an_expression_only() {
    let missing = app("", "match s { case \"a\" => 1, case \"b\" => 2 }");
    assert_eq!(refused(&missing), ("type-match-missing".into(), 3));
    let block = "component A\n  state s = \"a\"\n  state n = 0\n  action go\n    match s\n      case \"a\"\n        n = 1\n  view\n    column\n      match s\n        case \"a\"\n          text \"a\"\n";
    contract::compile(block).expect("a block needs no else");
}

#[test]
fn an_enum_or_bool_without_else_names_what_it_misses() {
    let e = "enum Tone\n  \"plain\"\n  \"loud\"\n  \"quiet\"\n";
    let src = format!(
        "{e}component A\n  state t: Tone = \"plain\"\n  derive d = match t {{ case \"plain\" => 1, case \"loud\" => 2 }}\n  view\n    text \"\"\n"
    );
    let err = contract::compile(&src).expect_err("refused");
    assert_eq!(err.id, "type-match-missing");
    assert!(err.message.contains("\"quiet\""), "{}", err.message);
    let all = src.replace(
        "case \"loud\" => 2",
        "case \"loud\" => 2, case \"quiet\" => 3",
    );
    contract::compile(&all).expect("every member has a case");
    let bool_src = app("", "match s == \"a\" { case true => 1 }");
    assert_eq!(refused(&bool_src), ("type-match-missing".into(), 3));
}

#[test]
fn a_case_is_of_the_subject_type_and_in_its_enum() {
    assert_eq!(
        refused(&app("", "match s { case 1 => 1, else => 0 }")),
        ("type-match-case".into(), 3)
    );
    let src = "component A\n  state t: enum<\"x\", \"y\"> = \"x\"\n  derive d = match t { case \"z\" => 1, else => 0 }\n  view\n    text \"\"\n";
    assert_eq!(refused(src), ("type-match-case".into(), 3));
    let list = "component A\n  state xs = [1]\n  derive d = match xs { case 1 => 1, else => 0 }\n  view\n    text \"\"\n";
    assert_eq!(refused(list), ("type-match-subject".into(), 3));
}

#[test]
fn an_empty_statement_case_arm_does_nothing_and_satisfies_exhaustiveness() {
    let src = "\
enum Drag
  \"idle\"
  \"moving\"
  \"done\"

component A
  state drag: Drag = \"idle\"
  state n = 0
  action set(next: Drag)
    drag = next
  action handle
    match drag
      case \"idle\"
      case \"moving\"
        n = n + 1
      case \"done\"
  action withElse
    match drag
      case \"idle\"
      else
        n = n + 10
  action alone
    match drag
      case \"idle\"
      case \"moving\"
      case \"done\"
  view
    text `${n}`
";
    let mut r = boot(src);
    // Empty first arm does nothing.
    r.act("handle", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(0.0)));
    // Empty arm before `else` does not fall through into `else`.
    r.act("withElse", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(0.0)));
    // Non-empty arm assigns.
    r.act("set", vec![Value::str("moving")]).unwrap();
    r.act("handle", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(1.0)));
    // `else` runs when the empty arm does not match.
    r.act("withElse", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(11.0)));
    // Empty last arm does nothing.
    r.act("set", vec![Value::str("done")]).unwrap();
    r.act("handle", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(11.0)));
    // All-empty exhaustive match does nothing.
    r.act("alone", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(11.0)));

    // Missing an enum member is still `type-match-missing`, even with empty arms.
    let missing = "\
enum Drag
  \"idle\"
  \"moving\"
  \"done\"

component A
  state drag: Drag = \"idle\"
  state n = 0
  action handle
    match drag
      case \"idle\"
      case \"moving\"
        n = 1
  view
    text \"\"
";
    let err = contract::compile(missing).expect_err("missing member refused");
    assert_eq!(err.id, "type-match-missing");
    assert!(err.message.contains("\"done\""), "{}", err.message);

    // An empty arm naming a value outside the enum is still `type-match-case`.
    let bad_case = "\
enum Drag
  \"idle\"
  \"moving\"

component A
  state drag: Drag = \"idle\"
  action handle
    match drag
      case \"idle\"
      case \"bogus\"
      case \"moving\"
  view
    text \"\"
";
    assert_eq!(refused(bad_case), ("type-match-case".into(), 10));

    // A single empty arm over an open string compiles and does nothing.
    let open_alone = "\
component A
  state s = \"a\"
  state n = 0
  action go
    match s
      case \"a\"
  view
    text `${n}`
";
    let mut r = boot(open_alone);
    r.act("go", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(0.0)));

    // An exhaustive `bool` match in an action counts an empty arm, and refuses a missing one.
    let bool_ok = "\
component A
  state on = true
  state n = 0
  action go
    match on
      case true
      case false
        n = 1
  view
    text `${n}`
";
    let mut r = boot(bool_ok);
    r.act("go", vec![]).unwrap();
    assert_eq!(r.slot("n"), Some(&Value::Number(0.0)));
    let bool_missing = "\
component A
  state on = true
  action go
    match on
      case true
  view
    text \"\"
";
    assert_eq!(refused(bool_missing), ("type-match-missing".into(), 4));
}

#[test]
fn an_empty_statement_case_arm_lowers_identically_to_calling_an_empty_action() {
    let empty_arm = "\
enum Drag
  \"idle\"
  \"moving\"

component A
  state drag: Drag = \"idle\"
  state n = 0
  action noop
  action go
    match drag
      case \"idle\"
      case \"moving\"
        n = 1
  view
    text `${n}`
";
    let noop_call = empty_arm.replace(
        "      case \"idle\"\n",
        "      case \"idle\"\n        noop()\n",
    );
    let a = contract::compile(empty_arm).unwrap().encode();
    let b = contract::compile(&noop_call).unwrap().encode();
    assert_eq!(a, b);
}
