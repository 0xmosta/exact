//! A textarea's paint-only decorations: declarations, the record, and what
//! the narrowing removed (LLP 1114.007).
use crate::scratch;
use crate::source::{boxed, NoData, Source};
use exact_kernel::{Kernel, PropId, StyleId};
use exact_runner::{Event, Runner, Value};
use scratch::Scratch;
use serde_json::Value as Json;

fn boot(source: &str) -> Runner<Source> {
    Runner::boot(
        contract::compile(source).unwrap(),
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}
fn prop(runner: &Runner<Source>, test: &str, prop: PropId) -> Json {
    let key = runner.kernel().find_by_test_id(test)[0];
    serde_json::from_str(
        runner
            .kernel()
            .node_by_key(key)
            .unwrap()
            .props
            .str(prop)
            .unwrap(),
    )
    .unwrap()
}
const RECORD: &str =
    r##"TextDecorations(value=draft, spans=[TextDecorationSpan(name="mention", start=0, end=6)])"##;

#[test]
fn source_identity_drives_the_named_record_and_declarations_are_paint_rows() {
    let source = format!(
        r##"decoration mention color="#1083fe" text-decoration="underline"
decoration tag background-color="#eef" text-shadow="0 0 1px #000"
component App
  state draft = "@alice"
  derive marks = {RECORD}
  action replace
    draft = "@carol"
  view
    column
      textarea value=draft decorations=marks testId="editor"
      button press=replace testId="replace"
        text "Replace"
"##
    );
    let plan = contract::compile(&source).unwrap();
    let entry = contract::web_linked(&plan, &serde_json::json!({}));
    assert!(entry.contains("shadows"), "{entry}");
    let mut runner = boot(&source);
    let first = prop(&runner, "editor", PropId::Decorations);
    assert_eq!(
        first,
        serde_json::json!({"value":"@alice","spans":[{"name":"mention","start":0,"end":6}]})
    );
    let styles = prop(&runner, "editor", PropId::DecorationStyles);
    assert_eq!(
        styles["mention"],
        serde_json::json!([
            [StyleId::TextColor as u16, "#1083fe"],
            [StyleId::TextDecorationLine as u16, "underline"],
            [StyleId::TextDecorationStyle as u16, "solid"],
            [StyleId::TextDecorationColor as u16, "currentcolor"],
            [StyleId::TextDecorationThickness as u16, "auto"]
        ])
    );
    assert_eq!(styles["tag"].as_array().unwrap().len(), 2);
    let key = runner.kernel().find_by_test_id("replace")[0];
    let id = runner.kernel().node_by_key(key).unwrap().id;
    runner.dispatch(id, Event::Press).unwrap();
    let second = prop(&runner, "editor", PropId::Decorations);
    assert_eq!(second["value"], "@carol");
    assert_eq!(first["spans"], second["spans"]);
    assert_ne!(
        first, second,
        "an equal span list for new text is a new record"
    );
}

#[test]
fn text_decoration_shorthand_and_longhands_match_css_text_decoration_3_4() {
    use exact_kernel::style::TextDecorationThickness;
    use exact_kernel::{Color, Dimension, TextDecorationLine, TextDecorationStyle};

    // Reproducer from #2903 plus any-order 4-part shorthand, all styles,
    // thicknesses (`from-font`, `px`, `%`, `em`), colours, and inherited offset.
    let source = r##"
component App
  view
    column text-underline-offset="6px"
      text "saved" text-decoration="underline dotted #2f6bff 2px" text-underline-offset=6 testId="repro"
      text "reordered" text-decoration="2px #ff0000 wavy underline line-through" testId="reordered"
      text "from-font" text-decoration="underline double from-font" testId="from_font"
      text "percent" text-decoration-line="underline" text-decoration-style="dashed" text-decoration-color="light-dark(#112233, #ddeeff)" text-decoration-thickness="12%" text-underline-offset="-2px" testId="longhands"
      text "inherited" text-decoration="underline" testId="inherited"
      text "reset" text-decoration-style="wavy" text-decoration-color="#ff0000" text-decoration-thickness="4px" text-decoration="underline" testId="reset"
"##;
    let r = boot(source);
    let style_of = |id: &str| {
        let key = r.kernel().find_by_test_id(id)[0];
        r.kernel().node_by_key(key).unwrap().style.clone()
    };
    let node_of = |id: &str| {
        let key = r.kernel().find_by_test_id(id)[0];
        r.kernel().node_by_key(key).unwrap()
    };

    let repro = style_of("repro");
    assert_eq!(repro.text_decoration_line, TextDecorationLine::Underline);
    assert_eq!(
        repro.rare.text_decoration_style,
        TextDecorationStyle::Dotted
    );
    assert_eq!(
        repro.rare.text_decoration_color.map(|c| c.resolve(false)),
        Some(Color::rgba(0x2f, 0x6b, 0xff, 255))
    );
    assert_eq!(
        repro.rare.text_decoration_thickness,
        TextDecorationThickness::Length(2.0)
    );
    assert_eq!(repro.text_underline_offset, Dimension::Points(6.0));

    let reordered = style_of("reordered");
    assert_eq!(
        reordered.text_decoration_line,
        TextDecorationLine::UnderlineLineThrough
    );
    assert_eq!(
        reordered.rare.text_decoration_style,
        TextDecorationStyle::Wavy
    );
    assert_eq!(
        reordered
            .rare
            .text_decoration_color
            .map(|c| c.resolve(false)),
        Some(Color::rgba(0xff, 0x00, 0x00, 255))
    );
    assert_eq!(
        reordered.rare.text_decoration_thickness,
        TextDecorationThickness::Length(2.0)
    );

    let from_font = style_of("from_font");
    assert_eq!(
        from_font.rare.text_decoration_style,
        TextDecorationStyle::Double
    );
    assert_eq!(
        from_font.rare.text_decoration_thickness,
        TextDecorationThickness::FromFont
    );

    let longhands = style_of("longhands");
    assert_eq!(
        longhands.rare.text_decoration_style,
        TextDecorationStyle::Dashed
    );
    assert_eq!(
        longhands
            .rare
            .text_decoration_color
            .map(|c| (c.resolve(false), c.resolve(true))),
        Some((
            Color::rgba(0x11, 0x22, 0x33, 255),
            Color::rgba(0xdd, 0xee, 0xff, 255)
        ))
    );
    assert_eq!(
        longhands.rare.text_decoration_thickness,
        TextDecorationThickness::Percent(12.0)
    );
    assert_eq!(longhands.text_underline_offset, Dimension::Points(-2.0));

    // `text-underline-offset` inherits from the parent column; `text-decoration`
    // shorthand resets style/color/thickness to defaults without resetting offset.
    assert_eq!(
        node_of("inherited").computed_row(StyleId::TextUnderlineOffset, |s| {
            s.text_underline_offset.clone()
        }),
        Dimension::Points(6.0)
    );
    let reset = style_of("reset");
    assert_eq!(reset.rare.text_decoration_style, TextDecorationStyle::Solid);
    assert_eq!(reset.rare.text_decoration_color, None);
    assert_eq!(
        reset.rare.text_decoration_thickness,
        TextDecorationThickness::Auto
    );
    assert_eq!(
        node_of("reset").computed_row(StyleId::TextUnderlineOffset, |s| {
            s.text_underline_offset.clone()
        }),
        Dimension::Points(6.0)
    );

    // Invalid shorthands & negative thickness are refused at compile time.
    for bad in [
        r#"text "x" text-decoration="underline dotted dashed""#,
        r#"text "x" text-decoration="underline #ff0000 #00ff00""#,
        r#"text "x" text-decoration="underline 2px 3px""#,
        r#"text "x" text-decoration="underline -2px""#,
        r#"text "x" text-decoration="underline 2""#,
        r#"text "x" text-decoration-thickness="-1px""#,
        r#"text "x" text-decoration-style="zigzag""#,
    ] {
        let src = format!("component App\n  view\n    {bad}\n");
        assert!(contract::compile(&src).is_err(), "should refuse: {bad}");
    }
}

#[test]
fn textarea_decoration_admits_text_decoration_style_color_and_thickness() {
    let source = r##"
decoration typo text-decoration="underline wavy #e53935 2px"
decoration note text-decoration-line="underline" text-decoration-style="dotted" text-decoration-color="#2f6bff" text-decoration-thickness="from-font"
component App
  view
    textarea value="helo world" decorations=TextDecorations(value="helo world", spans=[TextDecorationSpan(name="typo", start=0, end=4), TextDecorationSpan(name="note", start=5, end=10)]) testId="ed"
"##;
    let r = boot(source);
    let styles = prop(&r, "ed", PropId::DecorationStyles);
    assert_eq!(styles["typo"].as_array().unwrap().len(), 4);
    assert_eq!(styles["note"].as_array().unwrap().len(), 4);
}

#[test]
fn a_decoration_takes_only_what_highlight_admits() {
    for declaration in [
        "font-size=\"1.25rem\"",
        "font-weight=600",
        "font-family=\"serif\"",
        "line-height=1.3",
        "margin=\"1rem 0\"",
        "padding-left=3",
        "border-left=\"2px solid #888\"",
        "width=100",
        "display=\"flex\"",
        "press=\"bad\"",
    ] {
        let source =
            format!("decoration bad {declaration}\ncomponent App\n  view\n    text \"hi\"\n");
        let error = contract::compile(&source).unwrap_err();
        assert_eq!(error.id, "lower-decoration-style", "{error}");
        for allowed in [
            "`color`",
            "`background-color`",
            "`text-decoration`",
            "`text-shadow`",
        ] {
            assert!(error.message.contains(allowed), "{error}");
        }
    }
    let record = "TextDecorations(value=\"\", spans=[])";
    for tag in ["input", "text", "textarea markup=\"markdown\""] {
        let source = format!("component App\n  view\n    {tag} decorations={record}\n");
        let error = contract::compile(&source).unwrap_err();
        assert_eq!(error.id, "lower-decoration-field", "{error}");
    }
    let error = contract::compile("component App\n  view\n    textarea decorations=\"json\"\n")
        .unwrap_err();
    assert_eq!(error.id, "lower-attr-type", "{error}");
    for removed in [
        "TextDecorations(value=\"\", spans=[], blocks=[], hidden=[], atoms=[])",
        "TextDecorationAtom(name=\"a\", start=0, end=1, label=\"A\")",
    ] {
        let source = format!("component App\n  view\n    textarea decorations={removed}\n");
        assert!(contract::compile(&source).is_err(), "{removed}");
    }
}

#[test]
fn a_forma_app_accepts_leading_unicode_space_in_a_decoration_colour() {
    let dir = Scratch::new(format!("exact-decoration-space-{}", std::process::id()));
    std::fs::write(dir.join("app.forma"), "forma t\n\ntheme\n  ink = #123456\n").unwrap();
    std::fs::write(
        dir.join("app.contract"),
        "decoration ink color=\"\u{00a0}light-dark(#ff0060, #0060ff)\"\n\ncomponent App\n  view\n    textarea decorations=TextDecorations(value=\"\", spans=[])\n",
    )
    .unwrap();
    contract::compile_path(&dir.join("app.contract")).unwrap();
}

#[test]
fn set_range_text_has_no_undo_mode_and_range_geometry_is_action_only() {
    for (tail, count) in [("", 2), (", 0, 1", 4), (", 0, 1, \"preserve\"", 5)] {
        let source = format!("component App\n  action replace\n    setRangeText(\"editor\", \"x\"{tail})\n  view\n    text \"Editor\"\n");
        let mut runner = boot(&source);
        runner.act("replace", vec![]).unwrap();
        let commands = runner.take_commands();
        assert_eq!(commands[0].name, "setRangeText");
        assert_eq!(commands[0].args.len(), count);
    }
    for tail in [", \"undo\"", ", 0, 1, \"select\", \"undo\"", ", 1"] {
        let source = format!("component App\n  action replace\n    setRangeText(\"editor\", \"x\"{tail})\n  view\n    text \"Editor\"\n");
        assert_eq!(
            contract::compile(&source).unwrap_err().id,
            "type-set-range-text",
            "{tail}"
        );
    }
    let mut runner = boot("component App\n  state absent = false\n  action read\n    absent = rangeFrame(\"editor\", 0, 1).unavailable\n  view\n    textarea id=\"editor\"\n");
    runner.act("read", vec![]).unwrap();
    assert_eq!(
        runner.slot("absent"),
        Some(&Value::Bool(true)),
        "a runner with no host reader answers unavailable"
    );
    let error = contract::compile("component App\n  derive width = rangeFrame(\"editor\", 0, 1).width\n  view\n    text width\n").unwrap_err();
    assert_eq!(error.id, "type-geometry-outside-action");
    for source in [
        "component App\n  derive h = match scrollMetrics(\"feed\") { case some(m) => m.scrollHeight, case none => 0 }\n  view\n    scroll id=\"feed\" height=100\n      text `${h}`\n",
        "component App\n  view\n    scroll id=\"feed\" height=100\n      text (match scrollMetrics(\"feed\") { case some(m) => `${m.scrollHeight}`, case none => \"none\" })\n",
    ] {
        assert_eq!(
            contract::compile(source).unwrap_err().id,
            "type-geometry-outside-action",
            "{source}"
        );
    }
}

#[test]
fn imported_aliases_and_private_declarations_stay_in_the_fields_source_scope() {
    let dir = Scratch::new(format!("exact-decoration-scope-{}", std::process::id()));
    std::fs::write(
        dir.join("child.contract"),
        r##"decoration shared color="#111111"
decoration private color="#333333"
component Child
  view
    textarea decorations=TextDecorations(value="", spans=[]) testId="child"
"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("app.contract"),
        r##"use Child, shared as imported from "./child.contract"
decoration shared color="#222222"
component App
  view
    column
      textarea decorations=TextDecorations(value="", spans=[]) testId="root"
      Child()
"##,
    )
    .unwrap();
    let plan = contract::compile_path(&dir.join("app.contract")).unwrap();
    let runner = Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let root = prop(&runner, "root", PropId::DecorationStyles);
    let child = prop(&runner, "child", PropId::DecorationStyles);
    assert_eq!(root["shared"][0][1], "#222222");
    assert_eq!(root["imported"][0][1], "#111111");
    assert!(root.get("private").is_none());
    assert_eq!(child["shared"][0][1], "#111111");
    assert!(child.get("private").is_some());
    assert!(child.get("imported").is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_toggle_event_is_a_popovers_alone() {
    let mut runner = boot(
        r#"component App
  state heard = ""
  action toggled(e: ToggleEvent)
    heard = `${e.oldState}>${e.newState}`
  view
    column popover="auto" id="menu" toggle=toggled testId="menu"
      text "Menu"
"#,
    );
    let key = runner.kernel().find_by_test_id("menu")[0];
    let id = runner.kernel().node_by_key(key).unwrap().id;
    runner
        .dispatch(id, Event::of_host_kind(50, "closed,open").unwrap())
        .unwrap();
    assert_eq!(runner.slot("heard"), Some(&Value::str("closed>open")));
    for bad in ["unchecked,checked,2,5", "closed,open,2,3", "open"] {
        assert!(Event::of_host_kind(50, bad).is_err(), "{bad}");
    }
    let error = contract::compile(
        "component App\n  state at = 0\n  action toggled(e: ToggleEvent)\n    at = e.start\n  view\n    text \"hi\"\n",
    )
    .unwrap_err();
    assert!(error.message.contains("start"), "{error}");
}
