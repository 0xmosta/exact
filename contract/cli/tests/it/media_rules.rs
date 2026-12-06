//! Authored CSS width media queries (`@media`, LLP 1048.003 D3, expo/exact#2256):
//! syntax, formatting, `Plan.media` lowering, cascade ordering, `viewport_reads`,
//! and compile-time refusals.

use exact_plan::Plan;

fn compile(source: &str) -> Result<Plan, String> {
    contract::compile(source).map_err(|e| format!("[{}] {}", e.id, e.message))
}

#[test]
fn parses_and_lowers_mq3_and_mq4_width_queries() {
    let source = r##"style Shell
  flex-direction="column"
  padding=16
  @media (min-width: 900px)
    flex-direction="row"
    padding=32

component App
  view
    box class=Shell testId="shell"
      @media (min-width: 600px) and (max-width: 1199px)
        padding=24
      @media (width >= 1200px)
        padding=48
      @media (600px <= width < 900px)
        gap=12
      @media (width: 0)
        opacity=0.5
      text "Hello"
"##;
    let plan = compile(source).expect("compile");
    assert_eq!(plan.media.len(), 5, "1 from class + 4 own @media blocks");
    let css: Vec<String> = plan.media.iter().map(|m| m.to_css()).collect();
    assert_eq!(
        css,
        vec![
            "(min-width:900px)",
            "(min-width:600px) and (max-width:1199px)",
            "(min-width:1200px)",
            "(min-width:600px) and (width < 900px)",
            "(width:0px)",
        ]
    );
    // Class @media precedes node's own @media in cascade order.
    let node = plan.media[0].node;
    assert!(plan.media.iter().all(|m| m.node == node));
    // Plan encode/decode round-trip preserves media table.
    let decoded = Plan::decode(&plan.encode()).expect("decode");
    assert_eq!(decoded.media.len(), 5);
    assert_eq!(decoded.media[0].to_css(), "(min-width:900px)");
    assert!(decoded.media_matches_differ(899.0, 900.0));
    assert!(!decoded.media_matches_differ(900.0, 1199.0));
    assert!(decoded.media_matches_differ(1199.0, 1200.0));
    // `viewport_reads` collects `@media` bounds for `host/render`.
    let reads = exact_runner::viewport_reads::Reads::of(&plan);
    assert!(reads.reads("width"));
    assert!(reads.media().is_some_and(|m| !m.is_empty()));
}

#[test]
fn formatter_round_trips_media_blocks() {
    let source = r##"style Layout
  flex-direction="column"
  @media (min-width: 900px)
    flex-direction="row"

component App
  view
    box class=Layout
      @media (600px <= width < 1200px)
        padding=24
      text "ok"
"##;
    let formatted = contract_syntax::fmt::format(source).expect("format");
    assert!(
        formatted.contains("@media (min-width: 900px)"),
        "{formatted}"
    );
    assert!(
        formatted.contains("@media (600px <= width < 1200px)"),
        "{formatted}"
    );
    let again = contract_syntax::fmt::format(&formatted).expect("reformat");
    assert_eq!(formatted, again, "formatter must be idempotent");
    compile(&formatted).expect("formatted output must compile");
}

#[test]
fn refuses_unsupported_features_units_contradictions_and_duplicates() {
    let cases = [
        (
            "non-width feature",
            r#"component App
  view
    box
      @media (prefers-color-scheme: dark)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "min-height feature",
            r#"component App
  view
    box
      @media (min-height: 600px)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "non-px unit",
            r#"component App
  view
    box
      @media (min-width: 50rem)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "negative width",
            r#"component App
  view
    box
      @media (min-width: -10px)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "contradictory bounds",
            r#"component App
  view
    box
      @media (min-width: 900px) and (max-width: 600px)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "empty open interval",
            r#"component App
  view
    box
      @media (600px < width < 600px)
        opacity=0.5
      text "a"
"#,
        ),
        (
            "duplicate canonical query",
            r#"component App
  view
    box
      @media (min-width: 900px)
        opacity=0.5
      @media (width >= 900px)
        padding=16
      text "a"
"#,
        ),
        (
            "non-style attribute",
            r#"component App
  view
    box
      @media (min-width: 900px)
        testId="bad"
      text "a"
"#,
        ),
        (
            "computed value inside @media",
            r#"component App
  state big = true
  view
    box
      @media (min-width: 900px)
        padding=(big ? 32 : 16)
      text "a"
"#,
        ),
        (
            "@media inside :hover",
            r#"component App
  view
    button
      :hover
        @media (min-width: 900px)
          opacity=0.5
      text "a"
"#,
        ),
    ];
    for (name, src) in cases {
        let err = compile(src).expect_err(&format!("expected failure for {name}"));
        assert!(!err.is_empty(), "{name}: empty error");
    }
}

#[test]
fn refuses_computed_base_colliding_with_media_same_style_id() {
    let colliding = r#"component App
  state wide = true
  view
    box padding=(wide ? 24 : 12)
      @media (min-width: 900px)
        padding=32
      text "a"
"#;
    let err = compile(colliding).expect_err("colliding dynamic base and @media must fail");
    assert!(
        err.contains("lower-media-dynamic"),
        "expected lower-media-dynamic diagnostic, got: {err}"
    );

    // Computed base on a DIFFERENT style property is allowed.
    let disjoint = r#"component App
  state muted = false
  view
    box opacity=(muted ? 0.5 : 1) padding=12
      @media (min-width: 900px)
        padding=32
      text "a"
"#;
    let plan = compile(disjoint).expect("disjoint dynamic base and @media must compile");
    assert_eq!(plan.media.len(), 1);
}

#[test]
fn refuses_conditional_class_with_differing_media_rows() {
    let cases = [
        (
            "width",
            "(max-width:899px)",
            r#"style PaneMain
  width="60%"
  @media (max-width: 899px)
    width="44%"

style Pane
  width="40%"

component App
  state main = true
  view
    box class=(main ? PaneMain : Pane)
      text "a"
"#,
        ),
        (
            "padding",
            "(max-width:899px)",
            r#"style PaneMain
  opacity=1
  @media (max-width: 899px)
    padding=8

style Pane
  opacity=0.8

component App
  state main = true
  view
    box class=(main ? PaneMain : Pane)
      text "a"
"#,
        ),
        (
            "padding",
            "(max-width:899px)",
            r#"style Narrow
  @media (max-width: 899px)
    padding=8

style Wide
  padding=16

component App
  state on = true
  view
    list appearance="auto" class=(on ? Narrow : Wide)
      section
        text "a"
"#,
        ),
        (
            "width",
            "(max-width:899px)",
            r#"style PaneMain
  @media (max-width: 899px)
    width="44%"

style PaneMid
  @media (max-width: 899px)
    width="50%"

style Pane
  width="40%"

component App
  state a = true
  state b = false
  view
    box class=(a ? PaneMain : b ? PaneMid : Pane)
      text "a"
"#,
        ),
    ];
    for (prop, query, src) in cases {
        let err = contract::compile(src).expect_err("conditional class with @media must fail");
        assert_eq!(err.id, "lower-media-class", "{err}");
        assert!(
            err.message.contains(&format!("`{prop}`")),
            "{}",
            err.message
        );
        assert!(
            err.message.contains(&format!("@media {query}")),
            "{}",
            err.message
        );
        assert!(
            err.message.contains("conditional `class=`"),
            "{}",
            err.message
        );
        assert!(err.message.contains("class=Name"), "{}", err.message);
        assert!(err.message.contains("exactViewport()"), "{}", err.message);
        assert!(!err.message.contains("literal constant"), "{}", err.message);
    }
}

#[test]
fn keeps_lower_media_value_for_authored_computed_media_row() {
    let expected = "`animation-timeline` inside `@media (min-width:900px)` must be a literal constant so static pages (`render=build`) can emit CSS `@media` rules without JavaScript";
    let plain = r#"component App
  state tl = "auto"
  view
    box
      @media (min-width: 900px)
        animation-timeline=tl
      text "a"
"#;
    // Also verify when `compose_animation` shortens the class rows ahead of `extract`.
    let with_anim_class = r#"keyframes fade
  to opacity=0

style S
  animation-name="fade"
  animation-duration="1s"

component App
  state tl = "auto"
  view
    box class=S
      @media (min-width: 900px)
        animation-timeline=tl
      text "a"
"#;
    for src in [plain, with_anim_class] {
        let err = contract::compile(src).expect_err("computed own @media row must fail");
        assert_eq!(err.id, "lower-media-value", "{err}");
        assert_eq!(err.message, expected);
    }
    // Authored computed expressions inside `@media` are rejected at parse time.
    let authored_expr = r#"component App
  state wide = true
  view
    box
      @media (min-width: 900px)
        width=(wide ? "44%" : "60%")
      text "a"
"#;
    let err = contract::compile(authored_expr).expect_err("computed expression in @media fails");
    assert_eq!(err.id, "contract-style-literal", "{err}");
}

#[test]
fn allows_conditional_class_with_equal_media_rows() {
    let equal_static_base = r#"style PaneMain
  opacity=1
  @media (max-width: 899px)
    width="44%"

style Pane
  opacity=0.8
  @media (max-width: 899px)
    width="44%"

component App
  state main = true
  view
    box class=(main ? PaneMain : Pane)
      text "hi"
"#;
    let plan = contract::compile(equal_static_base)
        .expect("conditional class with identical @media rows must compile");
    assert_eq!(plan.media.len(), 1);
    assert_eq!(plan.media[0].to_css(), "(max-width:899px)");

    // Equal `@media` rows still collide with a computed base on the same property.
    let equal_computed_base = r#"style PaneMain
  width="60%"
  @media (max-width: 899px)
    width="44%"

style Pane
  width="40%"
  @media (max-width: 899px)
    width="44%"

component App
  state main = true
  view
    box class=(main ? PaneMain : Pane)
      text "hi"
"#;
    let err = contract::compile(equal_computed_base)
        .expect_err("equal @media rows beside computed base must fail");
    assert_eq!(err.id, "lower-media-dynamic", "{err}");
}

fn media_widget() -> contract::Widget {
    contract::Widget {
        requires_secrets: false,
        kind: "media-check".into(),
        title: None,
        description: None,
        families: vec!["systemSmall".into()],
        watch_families: vec![],
        component: "Card".into(),
        props: "Props".into(),
        refresh: "refreshCard".into(),
        preview: serde_json::json!({"on": true}),
        configuration: None,
    }
}

#[test]
fn snapshot_non_literal_media_rows_keep_lower_media_value() {
    let widget = media_widget();
    let expected = "`animation-timeline` inside `@media (min-width:900px)` must be a literal constant so static pages (`render=build`) can emit CSS `@media` rules without JavaScript";
    let plain = r#"shape Props
  on: bool

timeline TL

style S
  @media (min-width: 900px)
    animation-timeline=TL

component Card
  props
    on: bool
  view
    box class=S
      text "a"
"#;
    let conditional_none = r#"shape Props
  on: bool

timeline TL

style S
  @media (min-width: 900px)
    animation-timeline=TL

component Card
  props
    on: bool
  view
    box class=(on ? S : none)
      text "a"
"#;
    let conditional_mixed = r#"shape Props
  on: bool

timeline TL

style S
  @media (min-width: 900px)
    animation-timeline=TL

style Other
  @media (min-width: 900px)
    animation-timeline="auto"

component Card
  props
    on: bool
  view
    box class=(on ? S : Other)
      text "a"
"#;
    for (label, src) in [
        ("plain class=S", plain),
        ("conditional class=(on ? S : none)", conditional_none),
        ("conditional class=(on ? S : Other)", conditional_mixed),
    ] {
        let errs = contract::snapshot::compile(src, &widget).expect_err(&format!(
            "{label}: non-literal animation-timeline in @media must fail"
        ));
        assert_eq!(errs.len(), 1, "{label}: {errs:?}");
        assert_eq!(errs[0].id, "lower-media-value", "{label}: {}", errs[0]);
        assert_eq!(errs[0].message, expected, "{label}");
    }
}

#[test]
fn deduplicates_lower_media_class_across_distinct_arm_sets() {
    let mut src = String::from(
        "style Panel\n  width=\"60%\"\n  @media (max-width: 899px)\n    width=\"44%\"\n\n",
    );
    for i in 0..contract::MAX_DIAGNOSTICS {
        src.push_str(&format!("style Other{i}\n  width=\"40%\"\n\n"));
    }
    src.push_str("component App\n  state main = true\n  view\n    column\n");
    for i in 0..contract::MAX_DIAGNOSTICS {
        src.push_str(&format!(
            "      box class=(main ? Panel : Other{i})\n        text \"{i}\"\n"
        ));
    }
    src.push_str(
        "      box\n        @media (max-width: 899px)\n          testId=\"x\"\n        text \"tail\"\n",
    );
    let errs = contract::compile_path_source_all(std::path::Path::new("app.contract"), &src, false)
        .err()
        .expect("must report lower-media-class and trailing lower-media-attr");
    let ids: Vec<&str> = errs.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["lower-media-class", "lower-media-attr"],
        "{errs:?}"
    );
    assert_eq!(errs[0].span.line, 4);
}

#[test]
fn snapshot_media_value_and_class_share_a_diagnostic_slot() {
    let mut src = String::from(
        "shape Props\n  on: bool\n\ntimeline TL\n\nstyle Other\n  @media (min-width: 900px)\n    animation-timeline=TL\n\n",
    );
    let row_count = contract::MAX_DIAGNOSTICS / 2;
    for i in 0..row_count {
        src.push_str(&format!(
            "style S{i}\n  @media (min-width: 900px)\n    animation-timeline=\"auto\"\n\n"
        ));
    }
    src.push_str("component Card\n  props\n    on: bool\n  view\n    column\n");
    let mut expected = Vec::new();
    for i in 0..row_count {
        let arms = if i % 2 == 0 {
            expected.push("lower-media-class");
            ["none", "Other"]
        } else {
            expected.push("lower-media-value");
            ["Other", "none"]
        };
        for arm in arms {
            src.push_str(&format!("      box class=(on ? S{i} : {arm})\n"));
        }
    }
    src.push_str("      box\n        @media (min-width: 900px)\n          testId=\"tail\"\n");
    expected.push("lower-media-attr");
    let errors = contract::snapshot::compile(&src, &media_widget()).unwrap_err();
    let ids: Vec<_> = errors.iter().map(|error| error.id.as_str()).collect();
    assert_eq!(ids, expected);
}

#[test]
fn snapshot_conditional_class_suggests_the_viewport_inject() {
    let src = r#"shape Props
  on: bool

shape V
  width: number

style Wide
  width="60%"
  @media (max-width: 899px)
    width="44%"

style Narrow
  width="44%"

component Card
  props
    on: bool
  view
    box class=(on ? Wide : Narrow)
      text "a"
"#;
    let widget = media_widget();
    let errors = contract::snapshot::compile(src, &widget).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].id, "lower-media-class");
    let message = &errors[0].message;
    assert!(message.contains("`snapshot_viewport: V`"), "{message}");
    assert!(message.contains("`snapshot_viewport.width`"), "{message}");

    let with_inject = src
        .replace("  @media (max-width: 899px)\n    width=\"44%\"\n", "")
        .replace("  view\n", "  inject\n    snapshot_viewport: V\n  view\n")
        .replace("on ? Wide", "on and snapshot_viewport.width >= 900 ? Wide");
    contract::snapshot::compile(&with_inject, &widget).expect("viewport inject compiles");
}

#[test]
fn media_length_reads_ancestor_custom_property() {
    let class_form = r#"style Scroller
  --inset-top="var(--exact-safe-area-inset-top)"

style Spacer
  padding-top="calc(56px + var(--inset-top))"
  @media (min-width: 900px)
    padding-top="calc(68px + var(--inset-top))"

component App
  view
    main class=Scroller
      view class=Spacer testId="spacer"
        view height=10 testId="probe"
      text "Content"
"#;
    let element_form = r#"component App
  view
    main --inset-top="10px"
      view padding-top="calc(56px + var(--inset-top))" testId="spacer"
        @media (min-width: 900px)
          padding-top="calc(68px + var(--inset-top))"
        view height=10 testId="probe"
      text "Content"
"#;
    let class_plan = contract::compile(class_form).expect("class-level @media reading custom prop");
    assert_eq!(class_plan.media.len(), 1);
    let elem_plan =
        contract::compile(element_form).expect("element-level @media reading custom prop");
    assert_eq!(elem_plan.media.len(), 1);

    // Runner + kernel: resolves to the matching @media block's length at >= 900px and base otherwise.
    let plan = Plan::decode(&elem_plan.encode()).unwrap();
    let mut runner = exact_runner::Runner::boot(
        plan,
        crate::source::boxed(()),
        exact_kernel::Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let probe_y = |r: &mut exact_runner::Runner<crate::source::Source>, width: f64| -> f32 {
        r.set_viewport(width, 800.0).unwrap();
        r.kernel_mut()
            .compute_layout(1, exact_kernel::Offer::definite(width as f32, 800.0))
            .unwrap();
        let k = r.kernel();
        k.node_by_key(k.find_by_test_id("probe")[0])
            .unwrap()
            .frame
            .y
    };
    assert_eq!(probe_y(&mut runner, 600.0), 66.0);
    assert_eq!(probe_y(&mut runner, 1000.0), 78.0);
    assert_eq!(probe_y(&mut runner, 600.0), 66.0);
}

#[test]
fn media_refuses_custom_property_declaration_and_non_length_var() {
    let style_decl = r#"style Spacer
  --head="56px"
  @media (min-width: 900px)
    --head="68px"
  padding-top="var(--head)"

component App
  view
    view class=Spacer
      text "Content"
"#;
    let elem_decl = r#"component App
  view
    view --head="56px" padding-top="var(--head)"
      @media (min-width: 900px)
        --head="68px"
      text "Content"
"#;
    for (label, src) in [("style", style_decl), ("element", elem_decl)] {
        let err = contract::compile(src).expect_err(&format!("{label}: declaration in @media"));
        assert_eq!(err.id, "lower-media-attr", "{label}: {err}");
        assert!(
            err.message.contains("one row")
                && err.message.contains("replace")
                && err.message.contains("reader's own `@media` row"),
            "{label}: {}",
            err.message
        );
        assert!(
            !err.message
                .contains("expected `--name: <length>` declarations"),
            "{label}: {}",
            err.message
        );
    }

    // Non-length rows inside @media still refuse a node's custom property with the base row's message.
    for (row, value) in [
        ("color", "var(--inset-top)"),
        ("box-shadow", "0 0 var(--inset-top) #000"),
    ] {
        let base_src = format!(
            "component App\n  view\n    main --inset-top=\"10px\"\n      view {row}=\"{value}\"\n"
        );
        let media_src = format!(
            "component App\n  view\n    main --inset-top=\"10px\"\n      view\n        @media (min-width: 900px)\n          {row}=\"{value}\"\n"
        );
        let base_err = contract::compile(&base_src).expect_err(row);
        let media_err = contract::compile(&media_src).expect_err(row);
        assert_eq!(media_err.id, "lower-attr-value", "{row}: {media_err}");
        assert_eq!(media_err.message, base_err.message, "{row}");
        assert!(!media_err.message.contains("@media"), "{row}: {media_err}");
    }

    // `:hover` and `:active` holding a length with a node's custom property fail with `lower-state-row`.
    for state in ["hover", "active"] {
        let src = format!(
            "style Scroller\n  --inset-top=\"var(--exact-safe-area-inset-top)\"\n\nstyle Spacer\n  padding-top=\"calc(56px + var(--inset-top))\"\n  :{state}\n    padding-top=\"calc(68px + var(--inset-top))\"\n\ncomponent App\n  view\n    main class=Scroller\n      view class=Spacer\n      text \"Content\"\n"
        );
        let err = contract::compile(&src).expect_err(state);
        assert_eq!(err.id, "lower-state-row", ":{state}: {err}");
    }

    // Unknown token inside `@media`, `:hover`, or unmapped `:active` names the property and kind, never the carrier name.
    for (label, block, kind_word) in [
        (
            "@media",
            "@media (min-width: 900px)\n          padding-top=\"var(--missing)\"",
            "length",
        ),
        (
            ":hover",
            ":hover\n          color=\"var(--missing)\"",
            "colour",
        ),
        (
            ":active",
            ":active\n          border-color=\"var(--missing)\"",
            "colour",
        ),
    ] {
        let src = format!(
            "theme\n  ink=\"#111111\"\ncomponent App\n  view\n    view\n      view\n        {block}\n"
        );
        let err = contract::compile(&src).expect_err(label);
        assert_eq!(err.id, "forma-unknown-token", "{label}: {err}");
        assert!(
            !err.message.contains(label) && err.message.contains(kind_word),
            "{label}: unexpected diagnostic: {}",
            err.message
        );
    }

    // Custom property declaration inside `@media` referencing itself or an unknown name reports `lower-media-attr`, not `forma-unknown-token`.
    let style_self_var = r#"style Spacer
  @media (min-width: 900px)
    --head="var(--head)"

component App
  view
    view class=Spacer
      text "Content"
"#;
    let elem_self_var = r#"component App
  view
    view
      @media (min-width: 900px)
        --head="var(--head)"
      text "Content"
"#;
    for (label, src) in [("style-self", style_self_var), ("elem-self", elem_self_var)] {
        let err = contract::compile(src).expect_err(label);
        assert_eq!(err.id, "lower-media-attr", "{label}: {err}");
        assert!(
            err.message.contains("one row") && err.message.contains("reader's own `@media` row"),
            "{label}: {}",
            err.message
        );
    }

    // One-sidedness: a grouped list section with `@media` layout rows and no `var()` still builds.
    let grouped_section = r#"component App
  view
    list appearance="auto"
      section
        @media (min-width: 900px)
          padding-top=0
        view
          text "Row"
"#;
    contract::compile(grouped_section).expect("grouped section @media without var builds");

    // Unmapped `:active` rows on a `buttonStyle` button report `lower-state-row`, not `lower-button-style`.
    for (style, row) in [
        ("plain", "border-color=\"#abcdef\""),
        ("bordered", "border-color=\"red\""),
        ("bordered", "border=\"1px solid red\""),
    ] {
        let src = format!(
            "component App\n  view\n    button \"Go\" buttonStyle=\"{style}\"\n      :active\n        {row}\n"
        );
        let err = contract::compile(&src).expect_err(row);
        assert_eq!(err.id, "lower-state-row", "{style} {row}: {err}");
    }
}
