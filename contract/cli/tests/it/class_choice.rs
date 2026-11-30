//! Multi-way `class=` style choice, `none` leaf, leaf cap, and static folding (#2280).

use crate::source::{boxed, NoData, Source};
use exact_kernel::{Color, Dimension, Kernel, PropId, StyleId};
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

fn tap(r: &mut Runner<Source>, id: &str) {
    let key = r.kernel().find_by_test_id(id)[0];
    let node_id = r.kernel().node_by_key(key).unwrap().id;
    r.dispatch(node_id, exact_runner::Event::Press).unwrap();
}

fn style_of(r: &Runner<Source>, id: &str) -> exact_kernel::StyleProps {
    let k = r.kernel();
    k.node_by_key(k.find_by_test_id(id)[0])
        .unwrap()
        .style
        .clone()
}

#[test]
fn multi_way_class_choice_switches_seven_variants_and_folds_constant_props() {
    let src = r##"style SPrimary
  background-color="#112233"
  border-radius=8
  padding-top=10

style SSecondary
  background-color="#223344"
  border-radius=8
  padding-top=12

style SGhost
  background-color="transparent"
  border-radius=8
  padding-top=6

style SDanger
  background-color="#cc0000"
  border-radius=8
  padding-top=10

style SOutline
  background-color="#ffffff"
  border-radius=8
  padding-top=8

style SSubtle
  background-color="#eeeeee"
  border-radius=8
  padding-top=4

style SLink
  border-radius=8
  padding-top=2

component App
  state kind = "primary"
  action next(v: string)
    kind = v
  view
    column
      Btn(variant=kind, id="dyn")
      Btn(variant="ghost", id="static-ghost")
      button "to-danger" testId="to-danger" press=next("danger")
      button "to-link" testId="to-link" press=next("link")

component Btn
  props
    variant: string
    id: string
  view
    view testId=id class=(variant == "primary" ? SPrimary : variant == "secondary" ? SSecondary : variant == "ghost" ? SGhost : variant == "danger" ? SDanger : variant == "outline" ? SOutline : variant == "subtle" ? SSubtle : SLink)
      text variant
"##;

    // Verify static folding: a standalone call with constant prop `variant="ghost"`
    // emits 0 dynamic style bindings (no slot loads, comparisons, or branches),
    // while the dynamic call binds only the 2 varying rows (`background-color` and
    // `padding-top`, keeping shared `border-radius=8` constant).
    let dynamic_style_bindings = |plan: &exact_plan::Plan| {
        plan.bindings
            .iter()
            .filter(|b| {
                b.kind == exact_plan::BindingKind::Style
                    && exact_runner::vm::instructions(plan.code(b.expr)).any(|inst| {
                        matches!(
                            inst.unwrap().op,
                            exact_plan::Opcode::LoadSlot
                                | exact_plan::Opcode::JumpIfFalse
                                | exact_plan::Opcode::Eq
                        )
                    })
            })
            .count()
    };
    let static_only = src.replace(
        "      Btn(variant=kind, id=\"dyn\")\n      Btn(variant=\"ghost\", id=\"static-ghost\")\n      button \"to-danger\" testId=\"to-danger\" press=next(\"danger\")\n      button \"to-link\" testId=\"to-link\" press=next(\"link\")\n",
        "      Btn(variant=\"ghost\", id=\"static-ghost\")\n",
    );
    let static_plan = contract::compile(&static_only).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        dynamic_style_bindings(&static_plan),
        0,
        "constant-prop Btn(variant=\"ghost\") must fold to static styles with 0 dynamic bindings"
    );
    let dyn_only = src.replace(
        "      Btn(variant=\"ghost\", id=\"static-ghost\")\n      button \"to-danger\" testId=\"to-danger\" press=next(\"danger\")\n      button \"to-link\" testId=\"to-link\" press=next(\"link\")\n",
        "",
    );
    let dyn_plan = contract::compile(&dyn_only).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        dynamic_style_bindings(&dyn_plan),
        2,
        "dynamic Btn must bind only varying style rows (background-color, padding-top)"
    );

    let mut r = boot(src);
    // Static ghost folded completely to SGhost.
    let sg = style_of(&r, "static-ghost");
    assert_eq!(sg.background_color, Some(Color::rgba(0, 0, 0, 0).into()));
    assert_eq!(sg.padding_top, Dimension::Points(6.0));
    assert_eq!(sg.border_radius_top_left, Dimension::Points(8.0));

    // Dynamic starts on SPrimary.
    let d0 = style_of(&r, "dyn");
    assert_eq!(
        d0.background_color,
        Some(Color::rgba(0x11, 0x22, 0x33, 0xff).into())
    );
    assert_eq!(d0.padding_top, Dimension::Points(10.0));

    // Switch to SDanger.
    tap(&mut r, "to-danger");
    let d1 = style_of(&r, "dyn");
    assert_eq!(
        d1.background_color,
        Some(Color::rgba(0xcc, 0x00, 0x00, 0xff).into())
    );
    assert_eq!(d1.padding_top, Dimension::Points(10.0));

    // Switch to SLink (omits background-color -> clears to transparent).
    tap(&mut r, "to-link");
    let d2 = style_of(&r, "dyn");
    assert_eq!(d2.background_color, Some(Color::rgba(0, 0, 0, 0).into()));
    assert_eq!(d2.padding_top, Dimension::Points(2.0));
}

#[test]
fn class_none_leaf_clears_styles_and_preserves_popover_default_surface_and_link_fallbacks() {
    let src = r##"style Highlight
  background-color="#ff0000"
  color="#00ff00"

style Subtle
  background-color="#eeeeee"

component App
  state tier = 0
  action setTier(n: number)
    tier = n
  view
    column
      view testId="box" class=(tier == 2 ? Highlight : tier == 1 ? Subtle : none)
        text "box"
      link href="https://example.com" testId="lnk" class=(tier == 2 ? Highlight : tier == 1 ? Subtle : none)
        text "Go"
      column popover="auto" id="pop" testId="pop" class=(tier == 2 ? Highlight : tier == 1 ? Subtle : none)
        text "Menu"
      view testId="bare-none" class=none
        text "plain"
      button "t1" testId="t1" press=setTier(1)
      button "t2" testId="t2" press=setTier(2)
      button "t0" testId="t0" press=setTier(0)
"##;

    let mut r = boot(src);
    let clear = Some(Color::rgba(0, 0, 0, 0).into());
    // tier = 0 -> `none` arm: box background is cleared (transparent), popover gets defaultSurface="true".
    assert_eq!(style_of(&r, "box").background_color, clear);
    let pop_surface = |r: &Runner<Source>| {
        let k = r.kernel();
        let node = k.node_by_key(k.find_by_test_id("pop")[0]).unwrap();
        node.props.bool(PropId::DefaultSurface)
    };
    assert_eq!(pop_surface(&r), Some(true));
    // Bare `class=none` compiles cleanly with no authored background.
    assert_eq!(style_of(&r, "bare-none").background_color, clear);
    assert!(!style_of(&r, "bare-none").mask.has(StyleId::BackgroundColor));

    // tier = 2 -> Highlight: box and link get #ff0000 / #00ff00, popover loses defaultSurface.
    tap(&mut r, "t2");
    assert_eq!(
        style_of(&r, "box").background_color,
        Some(Color::rgba(0xff, 0x00, 0x00, 0xff).into())
    );
    assert_eq!(
        style_of(&r, "lnk").text_color,
        Color::rgba(0x00, 0xff, 0x00, 0xff).into()
    );
    assert_eq!(pop_surface(&r), Some(false));

    // tier = 1 -> Subtle (omits color): link keeps fallback color rather than clearing mask,
    // popover has authored background so defaultSurface stays false.
    tap(&mut r, "t1");
    assert_eq!(
        style_of(&r, "box").background_color,
        Some(Color::rgba(0xee, 0xee, 0xee, 0xff).into())
    );
    assert_eq!(pop_surface(&r), Some(false));

    // Back to tier = 0 -> `none`: box background clears to transparent, popover defaultSurface returns to true.
    tap(&mut r, "t0");
    assert_eq!(style_of(&r, "box").background_color, clear);
    assert!(!style_of(&r, "box").mask.has(StyleId::BackgroundColor));
    assert_eq!(pop_surface(&r), Some(true));
}

#[test]
fn class_choice_enforces_leaf_cap_unknown_styles_in_dead_arms_and_styleable_props() {
    // 17 leaves exceeds MAX_CLASS_LEAVES (16).
    let mut styles = String::new();
    for i in 0..17 {
        styles.push_str(&format!("style S{i}\n  padding-top={i}\n"));
    }
    let mut expr = String::from("S16");
    for i in (0..16).rev() {
        expr = format!("n == {i} ? S{i} : {expr}");
    }
    let too_many = format!(
        "{styles}component App\n  state n = 0\n  view\n    view class=({expr})\n      text \"x\"\n"
    );
    let err = contract::compile(&too_many).unwrap_err();
    assert_eq!(err.id, "type-class-limit", "{err}");

    // Unknown style in a statically untaken arm is still refused.
    let dead_typo = "style Good\n  padding-top=4\ncomponent App\n  view\n    C(k=\"ok\")\ncomponent C\n  props\n    k: string\n  view\n    view class=(k == \"ok\" ? Good : MissingStyle)\n      text \"x\"\n";
    let err = contract::compile(dead_typo).unwrap_err();
    assert_eq!(err.id, "lower-unknown-class", "{err}");

    // Styleable prop paired with `none` is refused with `lower-style-prop`.
    let prop_with_none = "style Glassy\n  appearance=\"auto\"\n  buttonStyle=\"glass\"\ncomponent App\n  state on = false\n  action go\n    on = not on\n  view\n    button class=(on ? Glassy : none) press=go\n      text \"Go\"\n";
    let err = contract::compile(prop_with_none).unwrap_err();
    assert_eq!(err.id, "lower-style-prop", "{err}");

    // Non-bool condition in a nested arm is refused with `type-condition`.
    let bad_cond = "style A\n  padding-top=1\nstyle B\n  padding-top=2\nstyle C\n  padding-top=3\ncomponent App\n  state ok = true\n  state n = 1\n  view\n    view class=(ok ? A : n ? B : C)\n      text \"x\"\n";
    let err = contract::compile(bad_cond).unwrap_err();
    assert_eq!(err.id, "type-condition", "{err}");
}
