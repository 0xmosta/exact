//! @ref LLP 1069.011.001 D8, LLP 1104 D3 — `-exact-control-size` on native
//! `select` and single-line `input` controls, and refusals on `textarea`,
//! `appearance="none"`, and devolved text inputs.

use crate::source::{boxed, NoData, Source};
use exact_kernel::{ControlSize, Kernel, StyleId};
use exact_runner::{Event, Runner};

fn app(body: &str) -> String {
    let indented = body
        .lines()
        .map(|l| format!("      {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "component App\n  state n = 0\n  action go\n    n = n + 1\n  view\n    column\n{indented}\n"
    )
}

fn boot(src: &str) -> Runner<Source> {
    let plan = contract::compile(src).unwrap_or_else(|e| panic!("compile: {e}\n{src}"));
    Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .expect("boot")
}

fn view_of(r: &Runner<Source>, test_id: &str) -> u32 {
    let key = r.kernel().find_by_test_id(test_id)[0];
    r.kernel().node_by_key(key).unwrap().id
}

#[test]
fn control_size_admits_native_select_and_single_line_inputs() {
    let controls = [
        "select\n  option \"A\"",
        "select multiple=true\n  option \"A\"",
        "input",
        "input type=\"text\"",
        "input type=(n == 0 ? \"text\" : \"password\")",
        "input type=\"search\"",
        "input type=\"email\"",
        "input type=\"url\"",
        "input type=\"tel\"",
        "input type=\"password\"",
        "input type=\"number\"",
        "input type=\"number\" appearance=\"textfield\"",
        "input type=\"date\"",
        "input type=\"time\"",
        "input type=\"datetime-local\"",
        "input type=\"color\"",
        "input type=\"checkbox\"",
        "input type=\"checkbox\" switch",
        "input type=\"radio\" name=\"g\"",
        "input type=\"range\"",
        "input type=\"file\"",
    ];
    for size in ["mini", "small", "medium", "large"] {
        for control in controls {
            let body = match control.split_once('\n') {
                Some((head, tail)) => format!("{head} -exact-control-size=\"{size}\"\n{tail}"),
                None => format!("{control} -exact-control-size=\"{size}\""),
            };
            contract::compile(&app(&body)).unwrap_or_else(|e| panic!("{body}: {e}"));
        }
    }

    // Style class, conditional class, and bound component prop work on `select` and `input`.
    let prop_src = "\
style Small
  -exact-control-size = \"small\"
style Plain
  opacity = 1
component App
  state n = 0
  action go
    n = n + 1
  view
    column
      button press=go testId=\"go\"
        text \"Go\"
      SizedPicker(size=(n == 0 ? \"small\" : \"large\"), dense=(n == 0))
component SizedPicker
  props
    size: enum<\"mini\", \"small\", \"medium\", \"large\">
    dense: bool
  view
    column
      select -exact-control-size=size testId=\"sel\"
        option \"One\" value=\"1\"
      input type=\"search\" class=(dense ? Small : Plain) testId=\"inp\"
";
    let mut r = boot(prop_src);
    let (sel, inp) = (view_of(&r, "sel"), view_of(&r, "inp"));
    assert_eq!(
        r.kernel().node(sel).unwrap().style.control_size,
        ControlSize::Small
    );
    assert!(r
        .kernel()
        .node(inp)
        .unwrap()
        .style
        .mask
        .has(StyleId::ControlSize));
    r.dispatch(view_of(&r, "go"), Event::Press).unwrap();
    assert_eq!(
        r.kernel().node(sel).unwrap().style.control_size,
        ControlSize::Large
    );
    assert!(!r
        .kernel()
        .node(inp)
        .unwrap()
        .style
        .mask
        .has(StyleId::ControlSize));

    // Valid `@media`, segmented containers, and per-branch conditional `class=` choices
    // (where only the native arm carries `-exact-control-size`) compile cleanly.
    for src in [
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"large\"\n  option \"A\""),
        app("select\n  @media (min-width: 600px)\n    -exact-control-size = \"small\"\n  option \"A\""),
        app("input\n  @media (min-width: 500px)\n    padding = 8\n    -exact-control-size = \"small\""),
        app("row role=\"tablist\" -exact-control-size=\"small\"\n  button role=\"tab\" \"A\""),
        app("row role=\"radiogroup\" -exact-control-size=\"small\"\n  button role=\"radio\" \"A\""),
        format!(
            "style Auto\n  appearance=\"auto\"\nstyle Plain\n  opacity=1\n{}",
            app("select class=(n == 0 ? Auto : Plain) -exact-control-size=\"small\"\n  option \"A\"")
        ),
        format!(
            "style Bare\n  appearance=\"none\"\n{}",
            app("select class=Bare appearance=\"auto\" -exact-control-size=\"small\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare)\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare)\n  @media (min-width: 600px)\n    opacity = 0.5\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Large\n  -exact-control-size=\"large\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Bare : n == 1 ? Compact : Large)\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("input type=\"checkbox\" class=(n == 0 ? Compact : Bare)")
        ),
    ] {
        contract::compile(&src).unwrap_or_else(|e| panic!("expected compile: {src}: {e}"));
    }

    // Devolved text inputs (direct, shorthand, or folded state paint rows), `appearance="none"`
    // (direct, class, same-branch conditional class, state-bound, or `@media`), unsupported `input`
    // types (e.g. `week`), `textarea`, and `progress` refuse `-exact-control-size` (even with a
    // segmented `role`).
    for src in [
        app("input background-color=\"#fff\" -exact-control-size=\"small\""),
        app("input border=\"1px solid #000\" -exact-control-size=\"small\""),
        "component App\n  state off = true\n  view\n    column\n      input disabled=off -exact-control-size=\"small\"\n        :disabled\n          background-color = \"#eee\"\n".to_string(),
        "component App\n  state off = true\n  view\n    column\n      input disabled=off -exact-control-size=\"small\"\n        :disabled\n          border-color = \"#ccc\"\n".to_string(),
        app("input background-color=\"#fff\"\n  @media (min-width: 500px)\n    -exact-control-size = \"small\""),
        app("input\n  @media (min-width: 500px)\n    background-color = \"#fff\"\n    -exact-control-size = \"small\""),
        app("input -exact-control-size=\"small\"\n  @media (min-width: 500px)\n    border = \"1px solid #000\""),
        app("input\n  @media (min-width: 500px)\n    border-radius = 8\n    -exact-control-size = \"small\""),
        app("input type=\"color\" appearance=\"none\" -exact-control-size=\"small\""),
        app("input type=\"checkbox\" appearance=\"none\" -exact-control-size=\"small\""),
        app("input type=\"checkbox\" switch appearance=\"none\" -exact-control-size=\"small\""),
        app("select appearance=\"none\" -exact-control-size=\"small\"\n  option \"A\""),
        "component App\n  state mode = \"none\"\n  view\n    column\n      select appearance=mode -exact-control-size=\"small\"\n        option \"A\" value=\"a\"\n".to_string(),
        "component App\n  state mode = \"auto\"\n  view\n    column\n      select appearance=mode -exact-control-size=\"small\"\n        option \"A\" value=\"a\"\n".to_string(),
        "component App\n  state mode = \"none\"\n  view\n    column\n      input type=\"checkbox\" appearance=mode -exact-control-size=\"small\"\n".to_string(),
        app("select -exact-control-size=\"small\"\n  @media (min-width: 500px)\n    appearance = \"none\"\n  option \"A\""),
        app("select\n  @media (min-width: 400px)\n    -exact-control-size = \"small\"\n  @media (min-width: 600px)\n    appearance = \"none\"\n  option \"A\""),
        app("select appearance=\"none\"\n  @media (min-width: 500px)\n    -exact-control-size = \"small\"\n  option \"A\""),
        app("select appearance=\"none\"\n  @media (min-width: 500px)\n    appearance = \"auto\"\n    -exact-control-size = \"small\"\n  option \"A\""),
        app("input type=\"week\" -exact-control-size=\"large\""),
        app("input type=\"week\" role=\"tablist\" -exact-control-size=\"large\""),
        app("input type=\"month\" -exact-control-size=\"small\""),
        app("input type=\"hidden\" -exact-control-size=\"small\""),
        app("input type=(n == 0 ? \"text\" : \"week\") -exact-control-size=\"small\""),
        app("textarea -exact-control-size=\"small\""),
        app("textarea role=\"tablist\" -exact-control-size=\"small\""),
        app("textarea role=\"radiogroup\" -exact-control-size=\"small\""),
        app("textarea\n  @media (min-width: 600px)\n    -exact-control-size = \"small\""),
        app("progress value=0.5 max=1 -exact-control-size=\"small\""),
        app("progress role=\"tablist\" value=0.5 max=1 -exact-control-size=\"small\""),
        format!(
            "style Bare\n  appearance=\"none\"\n{}",
            app("input class=Bare -exact-control-size=\"small\"")
        ),
        format!(
            "style Bare\n  appearance=\"none\"\nstyle Auto\n  appearance=\"auto\"\nstyle Plain\n  opacity=1\n{}",
            app("select class=(n == 0 ? Bare : Auto) -exact-control-size=\"small\"\n  option \"A\"")
        ),
        format!(
            "style Bare\n  appearance=\"none\"\nstyle Plain\n  opacity=1\n{}",
            app("select class=(n == 0 ? Bare : Plain) -exact-control-size=\"small\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Both\n  appearance=\"none\"\n  -exact-control-size=\"small\"\n{}",
            app("select class=(n == 0 ? Compact : Both)\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare) appearance=\"none\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare) -exact-control-size=\"medium\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare)\n  @media (min-width: 600px)\n    -exact-control-size = \"large\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\nstyle Bare\n  appearance=\"none\"\n{}",
            app("select class=(n == 0 ? Compact : Bare)\n  @media (min-width: 600px)\n    appearance = \"none\"\n  option \"A\"")
        ),
        format!(
            "style Compact\n  -exact-control-size=\"small\"\n{}",
            app("textarea class=Compact")
        ),
    ] {
        let e = contract::compile(&src).unwrap_err();
        assert_eq!(e.id, "lower-button-style-attr", "{src}: {e}");
    }
}

#[test]
fn unsized_input_with_media_paint_keeps_native_appearance() {
    let src = app(
        "input testId=\"unsized-media-bg\"\n  @media (min-width: 2000px)\n    background-color = \"#fff\"",
    );
    let r = boot(&src);
    let node = r.kernel().node(view_of(&r, "unsized-media-bg")).unwrap();
    assert!(
        !node.style.mask.has(StyleId::Appearance),
        "unsized input with @media paint must keep native base appearance: {:?}",
        node.style.appearance
    );

    // Disjoint `@media` paint does not devolve an unrelated `@media` `-exact-control-size`,
    // and keeps the base field native.
    let disjoint = app(
        "input testId=\"disjoint-media\"\n  @media (max-width: 499px)\n    -exact-control-size = \"small\"\n  @media (min-width: 500px)\n    background-color = \"#fff\"",
    );
    let r2 = boot(&disjoint);
    let node2 = r2.kernel().node(view_of(&r2, "disjoint-media")).unwrap();
    assert!(
        !node2.style.mask.has(StyleId::Appearance),
        "input with disjoint @media paint must keep native base appearance: {:?}",
        node2.style.appearance
    );

    // Overlapping `@media` paint and `-exact-control-size` remain refused.
    let overlap = app(
        "input\n  @media (min-width: 400px)\n    background-color = \"#fff\"\n  @media (min-width: 600px)\n    -exact-control-size = \"small\"",
    );
    assert_eq!(
        contract::compile(&overlap).unwrap_err().id,
        "lower-button-style-attr"
    );
}

#[test]
fn constant_folded_appearance_conditions_admit_or_refuse_by_reachable_arm() {
    // Component called with `bare=false` folds `(bare ? "none" : "auto")` to `"auto"`.
    let native_call = "\
component App
  view
    column
      SelectBox(bare=false)
      DerivedSelect(bare=false)
      OverrideSelect(bare=false)
      MatchSelect(maybe=none)

component SelectBox
  props
    bare: bool
  view
    select appearance=(bare ? \"none\" : \"auto\") -exact-control-size=\"small\"
      option \"One\"

component DerivedSelect
  props
    bare: bool
  derive isBare = bare
  view
    select appearance=(isBare ? \"none\" : \"auto\") -exact-control-size=\"small\"
      option \"One\"

component OverrideSelect
  props
    bare: bool
  view
    select appearance=(bare ? \"none\" : none) -exact-control-size=\"small\"
      option \"One\"

component MatchSelect
  props
    maybe: option<number>
  view
    select appearance=(match maybe { case some(_) => \"none\", case none => \"auto\" }) -exact-control-size=\"small\"
      option \"One\"
";
    contract::compile(native_call).expect("folded native appearance compiles");

    // Reaching `"none"` (via `bare=true`, runtime state, or `some(...)`) stays refused.
    for bad in [
        "\
component App
  view
    SelectBox(bare=true)

component SelectBox
  props
    bare: bool
  view
    select appearance=(bare ? \"none\" : \"auto\") -exact-control-size=\"small\"
      option \"One\"
",
        "\
component App
  state flag = false
  view
    SelectBox(bare=flag)

component SelectBox
  props
    bare: bool
  view
    select appearance=(bare ? \"none\" : \"auto\") -exact-control-size=\"small\"
      option \"One\"
",
        "\
component App
  view
    OverrideSelect(bare=true)

component OverrideSelect
  props
    bare: bool
  view
    select appearance=(bare ? \"none\" : none) -exact-control-size=\"small\"
      option \"One\"
",
        "\
component App
  view
    MatchSelect(maybe=some(1))

component MatchSelect
  props
    maybe: option<number>
  view
    select appearance=(match maybe { case some(_) => \"none\", case none => \"auto\" }) -exact-control-size=\"small\"
      option \"One\"
",
    ] {
        let e = contract::compile(bad).unwrap_err();
        assert_eq!(e.id, "lower-button-style-attr", "{bad}: {e}");
    }
}

#[test]
fn constant_folded_input_type_stays_native_in_field_appearance_and_control_size() {
    let direct = app(
        "input testId=\"folded\" type=(true ? \"text\" : \"week\") -exact-control-size=\"small\"",
    );
    let r = boot(&direct);
    let node = r.kernel().node(view_of(&r, "folded")).unwrap();
    assert!(
        !node.style.mask.has(StyleId::Appearance),
        "folded native text input must not devolve to appearance:none: {:?}",
        node.style.appearance
    );
    assert_eq!(node.style.control_size, ControlSize::Small);

    let prop_folded = "\
component App
  view
    Field(isText=true)

component Field
  props
    isText: bool
  derive useText = isText
  view
    input testId=\"prop-folded\" type=(useText ? \"text\" : \"week\") -exact-control-size=\"small\"
";
    let r2 = boot(prop_folded);
    let node2 = r2.kernel().node(view_of(&r2, "prop-folded")).unwrap();
    assert!(
        !node2.style.mask.has(StyleId::Appearance),
        "prop-folded native text input must not devolve to appearance:none: {:?}",
        node2.style.appearance
    );
    assert_eq!(node2.style.control_size, ControlSize::Small);

    for bad in [
        app("input type=(false ? \"text\" : \"week\") -exact-control-size=\"small\""),
        app("input type=(true ? \"text\" : \"week\") background-color=\"#fff\" -exact-control-size=\"small\""),
        app("input type=(true ? \"text\" : \"week\") -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    background-color = \"#fff\""),
    ] {
        let e = contract::compile(&bad).unwrap_err();
        assert_eq!(e.id, "lower-button-style-attr", "{bad}: {e}");
    }
}

#[test]
fn media_control_size_clear_allows_appearance_none_in_same_breakpoint() {
    for ok in [
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n    appearance = \"none\"\n  option \"One\""),
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    appearance = \"none\"\n    -exact-control-size = \"unset\"\n  option \"One\""),
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"\"\n    appearance = \"none\"\n  option \"One\""),
        app("select\n  @media (min-width: 400px)\n    -exact-control-size = \"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n    appearance = \"none\"\n  option \"One\""),
        app("input -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n    background-color = \"#fff\""),
    ] {
        contract::compile(&ok).unwrap_or_else(|e| panic!("expected compile:\n{ok}\n{e}"));
    }

    for bad in [
        format!(
            "style ClearAt600\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n{}",
            app("select class=ClearAt600 -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"large\"\n    appearance = \"none\"\n  option \"One\"")
        ),
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n    appearance = \"none\"\n  @media (min-width: 800px)\n    -exact-control-size = \"large\"\n  option \"One\""),
        app("select -exact-control-size=\"small\"\n  @media (min-width: 600px)\n    appearance = \"none\"\n  @media (min-width: 800px)\n    -exact-control-size = \"unset\"\n  option \"One\""),
        app("select appearance=\"none\"\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\"\n  option \"One\""),
        app("textarea\n  @media (min-width: 600px)\n    -exact-control-size = \"unset\""),
    ] {
        let e = contract::compile(&bad).unwrap_err();
        assert_eq!(e.id, "lower-button-style-attr", "{bad}: {e}");
    }
}
