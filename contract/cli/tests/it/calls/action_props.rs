use super::{boot, press, refused, text_of};

const PARENT: &str = r#"component App
  view
    A()

component A
  state picked = "idle"
  action pick(x)
    picked = x
  view
    column
      text picked testId="picked"
      B(run=pick)

"#;

const LEAF: &str = r#"component B
  props
    run: action
  state mode: enum<"idle", "busy"> = "busy"
  view
    button "Go" press=run(mode) testId="go"
"#;

#[test]
fn a_child_action_inferred_through_props_runs_on_press() {
    let middle = "component B\n  props\n    run: action\n  view\n    C(go=run)\n\n";
    let leaf = LEAF
        .replace("component B", "component C")
        .replace("run", "go");
    for src in [format!("{PARENT}{LEAF}"), format!("{PARENT}{middle}{leaf}")] {
        let mut r = boot(&src);
        assert_eq!(text_of(&r, "picked"), "idle");
        press(&mut r, "go");
        assert_eq!(text_of(&r, "picked"), "busy");
    }
}

#[test]
fn disagreeing_prop_calls_report_the_argument_type() {
    let leaf = LEAF.replace("mode: enum<\"idle\", \"busy\">", "mode");
    let two_children = PARENT.replace("B(run=pick)", "B(run=pick)\n      C(run=pick)");
    let number_child = leaf
        .replace("component B", "component C")
        .replace("\"busy\"", "2")
        .replace("testId=\"go\"", "testId=\"number\"");
    let two_sites = leaf.replace(
        "  view\n    button \"Go\" press=run(mode) testId=\"go\"",
        "  state number = 2\n  view\n    column\n      button \"Go\" press=run(mode) testId=\"go\"\n      button \"Number\" press=run(number)",
    );
    let extra_arg = LEAF.replace("press=run(mode)", "press=run(mode, mode)");
    let bad_literal = PARENT.replace(
        "B(run=pick)",
        "B(run=pick)\n      button \"Own\" press=pick(\"other\")",
    );
    let number = PARENT
        .replace("pick(x)", "pick(x: number)")
        .replace("picked = x", "picked = `${x}`");
    let field = "component B\n  props\n    run: action\n  view\n    input change=run\n";
    for (src, id, message) in [
        (
            format!("{two_children}{leaf}\n{number_child}"),
            "type-argument",
            "`pick` expects `string`, given `number`",
        ),
        (
            format!("{PARENT}{two_sites}"),
            "type-argument",
            "`pick` expects `string`, given `number`",
        ),
        (
            format!("{PARENT}{extra_arg}"),
            "type-arity",
            "`pick` takes at most 1 argument(s), given 2",
        ),
        (
            format!("{bad_literal}{LEAF}"),
            "type-argument",
            "`pick` expects `enum<\"idle\", \"busy\">`, given `string`; \"other\" is not a declared member",
        ),
        (
            format!("{number}{field}"),
            "type-handler-payload",
            "declare `x: string` in `pick`, and read the number with `match parseNumber(x)`: `change=` passes its captured arguments, then its payload, a `string`, which lands on `x`, declared `number`",
        ),
    ] {
        let e = refused(&src);
        assert_eq!(e.id, id, "{e}");
        assert_eq!(e.message, message, "{e}");
    }
}
