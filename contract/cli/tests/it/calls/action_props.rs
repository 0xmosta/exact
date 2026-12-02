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
