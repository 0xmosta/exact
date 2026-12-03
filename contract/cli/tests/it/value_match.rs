//! A value `match`'s checks (LLP 1035.005.005 D1, D2), each reported as a
//! `match` refusal at the place it was written. Its meaning on the runner,
//! the Lean semantics and the web runtime is `semantics/corpus/fns/value-match.contract`.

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
