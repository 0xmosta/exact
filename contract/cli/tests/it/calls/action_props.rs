use super::{boot, boxed, press, refused, text_of, NoData, Scratch};
use exact_kernel::Kernel;
use exact_runner::Runner;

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

#[test]
fn bound_action_prop_is_not_captured_by_child_local_param_or_match_binder() {
    let stepper = r#"component Stepper
  props
    value: number
    onChange: action
  state maybe: option<number> = some(10)
  action bump
    let next = value + 1
    onChange(next)
  action jump(next: number)
    onChange(next)
  action fromMatch
    match maybe
      case some(next)
        onChange(next)
      case none
        onChange(0)
  view
    column
      button "Step" press=bump testId="step"
      button "Jump" press=jump(7) testId="jump"
      button "Match" press=fromMatch testId="match"
"#;
    let root = r#"component Repro
  state count = 0
  action next(n: number)
    count = n
  view
    column
      Stepper(value=count, onChange=next)
      text `${count}` testId="out"
"#;
    let mut r = boot(&format!("{root}\n{stepper}"));
    assert_eq!(text_of(&r, "out"), "0");
    press(&mut r, "step");
    assert_eq!(text_of(&r, "out"), "1");
    press(&mut r, "step");
    assert_eq!(text_of(&r, "out"), "2");
    press(&mut r, "jump");
    assert_eq!(text_of(&r, "out"), "7");
    press(&mut r, "match");
    assert_eq!(text_of(&r, "out"), "10");

    // Same collision when the component lives in a library package.
    let dir = Scratch::new(format!("contract-prop-capture-{}", std::process::id()));
    let pkg = dir.join("node_modules/steplib");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("package.json"),
        r#"{"name":"steplib","version":"0.0.0","exports":{".":"./index.contract"}}"#,
    )
    .unwrap();
    std::fs::write(pkg.join("index.contract"), stepper).unwrap();
    let app = dir.join("app.contract");
    std::fs::write(&app, format!("use Stepper from \"steplib\"\n\n{root}")).unwrap();
    let plan = contract::compile_path(&app).unwrap_or_else(|e| panic!("{e}"));
    let mut r = Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    press(&mut r, "step");
    assert_eq!(text_of(&r, "out"), "1");
}

#[test]
fn bound_action_prop_called_only_from_task_infers_owner_captures() {
    let base = r#"component Screen
  props
    name: string
  state page = 0
  action rotated(n)
    page = n
  view
    column
      Ticker(page=page, onRotate=rotated)
      text `${page}` testId="page"

component Ticker
  props
    page: number
    onRotate: action
  state running = true
  action tick
    if page < 3
      onRotate(page + 1)
  task clock when running
    every(frame, tick)
  view
    text "ticking"
"#;
    for root in [
        "component Repro\n  view\n    Screen(name=\"a\")\n",
        "component Repro\n  state show = true\n  view\n    column\n      if show\n        Screen(name=\"a\")\n",
    ] {
        let mut r = boot(&format!("{root}\n{base}"));
        r.present_frames(true);
        assert_eq!(text_of(&r, "page"), "0");
        assert_eq!(r.frame(16.0).receipts.len(), 1);
        assert_eq!(text_of(&r, "page"), "1");
        assert_eq!(r.frame(32.0).receipts.len(), 1);
        assert_eq!(text_of(&r, "page"), "2");
        assert_eq!(r.frame(48.0).receipts.len(), 1);
        assert_eq!(text_of(&r, "page"), "3");
        assert!(r.frame(64.0).receipts.is_empty());
        assert_eq!(text_of(&r, "page"), "3");
    }
}

fn assert_refusal(src: &str, id: &str, message: &str, line: u32, at: &str) {
    let errors =
        contract::compile_path_source_all(std::path::Path::new("app.contract"), src, false)
            .err()
            .expect("expected a refusal");
    let [e] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    assert_eq!(e.id, id, "{e}");
    assert_eq!(e.message, message, "{e}");
    assert_eq!(e.span.line, line, "{e}");
    let source_line = src.lines().nth(line as usize - 1).unwrap();
    assert_eq!(
        e.span.col as usize,
        source_line.find(at).unwrap() + 1,
        "{e}"
    );
}

#[test]
fn a_lifted_call_rechecks_in_place_arguments_at_matching_arity() {
    let parent = PARENT.replace(
        "    picked = x",
        "    picked = `${x}`\n  action own\n    pick(123)",
    );
    let leaf = LEAF.replace("run(mode)", "run(\"hello\")");
    assert_refusal(
        &format!("{parent}{leaf}"),
        "type-argument",
        "`pick` expects `string`, given `number`",
        10,
        "123",
    );

    let derive = parent.replace(
        "  action own\n    pick(123)",
        "  derive num = 123\n  action own\n    pick(num)",
    );
    contract::compile(&format!("{derive}{leaf}")).unwrap_or_else(|e| panic!("{e}"));

    let wrong_arity = parent.replace("pick(123)", "pick(123, 456)");
    assert_refusal(
        &format!("{wrong_arity}{leaf}"),
        "type-call-arity",
        "`pick` takes 1 argument(s), given 2",
        10,
        "pick(",
    );
}

#[test]
fn a_lifted_call_preserves_enum_narrowing() {
    let parent = PARENT
        .replace(
            "  view\n    A()",
            "  state mode: enum<\"idle\", \"busy\"> = \"idle\"\n  view\n    A(value=mode)",
        )
        .replace("component A\n", "component A\n  props\n    value: string\n")
        .replace(
            "    picked = x",
            "    picked = \"ok\"\n  action own\n    pick(value)",
        )
        .replace("B(run=pick)", "B(run=pick)\n      button \"Own\" press=own");
    for (body, leaf) in [
        ("pick(value)", LEAF.to_owned()),
        ("let local = value\n    pick(local)", LEAF.to_owned()),
        (
            "pick(some(value))",
            LEAF.replace("run(mode)", "run(some(mode))"),
        ),
    ] {
        let parent = parent.replace("pick(value)", body);
        contract::compile(&format!("{parent}{leaf}")).unwrap_or_else(|e| panic!("{e}"));
    }

    let inject = parent
        .replace(
            "  view\n    A(value=mode)",
            "  provide\n    value = mode\n  view\n    A()",
        )
        .replace(
            "enum<\"idle\", \"busy\"> = \"idle\"",
            "enum<\"idle\", \"common\"> = \"idle\"",
        )
        .replace(
            "  props\n    value: string",
            "  inject\n    value: enum<\"idle\", \"other\", \"common\">",
        );
    let leaf = LEAF.replace("\"idle\", \"busy\"", "\"idle\", \"busy\", \"common\"");
    contract::compile(&format!("{inject}{leaf}")).unwrap_or_else(|e| panic!("{e}"));

    let leaf = LEAF.replace("run(mode)", "run(123)");
    assert_refusal(
        &format!("{parent}{leaf}"),
        "type-argument",
        "`pick` expects `number`, given `string`",
        13,
        "value",
    );
}

const RELAY: &str = r#"component B
  props
    run: action
  view
    Leaf(go=run("hello"))

"#;

const BODY_LEAF: &str = r#"component Leaf
  props
    go: action
  action fire
    go()
  view
    button "Go" press=fire testId="go"
"#;

fn number_parent() -> String {
    PARENT
        .replace("pick(x)", "pick(x: number)")
        .replace("picked = x", "picked = `${x}`")
}

#[test]
fn a_body_call_checks_the_curried_argument_where_it_is_supplied() {
    let parent = number_parent();
    assert_refusal(
        &format!("{parent}{RELAY}{BODY_LEAF}"),
        "type-argument",
        "`pick` expects `number`, given `string`",
        18,
        "\"hello\"",
    );
}

#[test]
fn a_body_call_does_not_compare_a_prop_read_its_literal_replaced() {
    let parent = number_parent().replace("B(run=pick)", "B(run=pick, msg=\"hello\")");
    let relay = RELAY
        .replace("    run: action", "    run: action\n    msg: string")
        .replace("run(\"hello\")", "run(msg)");
    contract::compile(&format!("{parent}{relay}{BODY_LEAF}")).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_body_call_reports_its_own_bad_argument_before_its_curried_prefix() {
    let parent = number_parent().replace("pick(x: number)", "pick(x: number, tag: string)");
    let leaf = BODY_LEAF.replace("    go()", "    go(123)\n    go(false)");
    let src = format!("{parent}{RELAY}{leaf}");
    let errors =
        contract::compile_path_source_all(std::path::Path::new("app.contract"), &src, false)
            .err()
            .expect("expected a refusal for each call");
    let actual: Vec<_> = errors
        .iter()
        .map(|e| (e.id.as_str(), e.message.as_str(), e.span.line, e.span.col))
        .collect();
    assert_eq!(
        actual,
        [
            (
                "type-argument",
                "`pick` expects `string`, given `number`",
                24,
                8
            ),
            (
                "type-argument",
                "`pick` expects `string`, given `bool`",
                25,
                8
            ),
        ]
    );

    let leaf = BODY_LEAF.replace("    go()", "    go(\"ok\")");
    assert_refusal(
        &format!("{parent}{RELAY}{leaf}"),
        "type-argument",
        "`pick` expects `number`, given `string`",
        18,
        "\"hello\"",
    );
}

#[test]
fn a_curried_body_argument_reads_the_match_binding() {
    let parent = number_parent();
    let relay = RELAY.replace(
        "    Leaf(go=run(\"hello\"))",
        "    match some(\"no\")\n      case some(count)\n        Leaf(go=run(count))\n      case none\n        text \"no\"",
    );
    assert_refusal(
        &format!("{parent}{relay}{BODY_LEAF}"),
        "type-argument",
        "`pick` expects `number`, given `string`",
        20,
        "count",
    );
}

#[test]
fn curried_body_arguments_read_the_binders_state_and_row() {
    let parent = number_parent();
    let relay = RELAY.replace(
        "  view\n    Leaf(go=run(\"hello\"))",
        "  state count = 41\n  view\n    column\n      Leaf(go=run(count), id=\"state\")\n      for count in [42] key=count\n        Leaf(go=run(count), id=\"row\")",
    );
    let leaf = BODY_LEAF
        .replace("    go: action", "    go: action\n    id: string")
        .replace("testId=\"go\"", "testId=id");
    let mut r = boot(&format!("{parent}{relay}{leaf}"));
    for (id, value) in [("state", "41"), ("row", "42")] {
        press(&mut r, id);
        assert_eq!(text_of(&r, "picked"), value);
    }
    for (relay, line) in [
        (relay.replace("[42]", "[\"bad\"]"), 22),
        (relay.replace("= 41", "= \"bad\""), 20),
    ] {
        assert_refusal(
            &format!("{parent}{relay}{leaf}"),
            "type-argument",
            "`pick` expects `number`, given `string`",
            line,
            "count",
        );
    }
}

#[test]
fn a_curried_enum_literal_is_checked_as_written() {
    let parent = PARENT.replace("pick(x)", "pick(x: enum<\"idle\", \"busy\">)");
    let relay = RELAY.replace("\"hello\"", "\"busy\"");
    let mut r = boot(&format!("{parent}{relay}{BODY_LEAF}"));
    press(&mut r, "go");
    assert_eq!(text_of(&r, "picked"), "busy");
    assert_refusal(
        &format!("{parent}{RELAY}{BODY_LEAF}"),
        "type-argument",
        "`pick` expects `enum<\"idle\", \"busy\">`, given `string`; \"hello\" is not a declared member",
        18,
        "\"hello\"",
    );
}

#[test]
fn handler_arity_counts_only_the_parameters_and_arguments_written() {
    let parent = PARENT
        .replace("A()", "A(label=\"x\")")
        .replace("component A\n", "component A\n  props\n    label: string\n")
        .replace("picked = x", "picked = `${label}${x}`");
    let nested = parent
        .replace("    A(label=\"x\")", "    Wrapper()")
        .replace("    label: string", "    label: string\n    suffix: string")
        .replace("`${label}${x}`", "`${label}${x}${suffix}`");
    let wrapper = "\ncomponent Wrapper\n  view\n    A(label=\"x\", suffix=\"y\")\n";
    let too_many = LEAF.replace("run(mode)", "run(mode, mode)");
    for (src, line) in [
        (format!("{parent}{too_many}"), 21),
        (format!("{nested}{too_many}{wrapper}"), 22),
    ] {
        assert_refusal(
            &src,
            "type-arity",
            "`pick` takes at most 1 argument(s), given 2",
            line,
            "run(",
        );
    }

    let none = parent
        .replace("pick(x)", "bump")
        .replace("picked = `${label}${x}`", "picked = label")
        .replace("run=pick", "run=bump");
    let one = LEAF.replace("run(mode)", "run(\"extra\")");
    assert_refusal(
        &format!("{none}{one}"),
        "type-arity",
        "`bump` takes at most 0 argument(s), given 1",
        21,
        "run(",
    );
}
