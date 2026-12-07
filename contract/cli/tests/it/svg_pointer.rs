//! LLP 1055.000 D17 (stage 6b): `hover` and `cursor` on SVG elements,
//! owed refusals, and the staged `lower-svg-pointer-host` Apple gate.

use crate::source::{boxed, NoData};
use exact_kernel::{Cursor, Kernel};
use exact_plan::EventKind;
use exact_runner::Runner;

fn check(msg: &str, id: &str, needle: &str) {
    assert!(msg.contains(id) && msg.contains(needle), "{needle}\n{msg}");
}

fn attr_err(src: &str, needle: &str) -> String {
    let msg = contract::compile(src).unwrap_err().to_string();
    check(&msg, "lower-svg-attr", needle);
    msg
}

#[test]
fn svg_hover_and_cursor_admission() {
    let issue = "component App\n  state hot = false\n  state picked = \"\"\n  action enter(h: bool)\n    hot = h\n  action pick(s: string)\n    picked = s\n  view\n    main\n      svg width=100 height=100 viewBox=\"0 0 100 100\"\n        path testId=\"a\" d=\"M10 10 L90 10 L90 90 Z\" fill=\"currentColor\" hover=enter\n        path testId=\"b\" d=\"M10 10 L10 90 L90 90 Z\" fill=\"currentColor\" press=pick(\"b\") cursor=\"pointer\"\n";
    let plan = contract::bake(contract::compile(issue).unwrap(), boxed(NoData)).unwrap();
    let k0 = Kernel::with_monospace();
    let r = Runner::boot(plan, boxed(NoData), k0, Default::default(), "/").unwrap();
    let k = r.kernel();
    let a = k.node_by_key(k.find_by_test_id("a")[0]).unwrap();
    let b = k.node_by_key(k.find_by_test_id("b")[0]).unwrap();
    assert!(r.handlers_of(a.id).contains(&EventKind::Hover));
    assert!(r.handlers_of(b.id).contains(&EventKind::Press));
    assert_eq!(b.style.cursor, Cursor::Pointer);

    let wrap = |body: &str| {
        format!("component A\n  state on = false\n  action go\n    on = true\n  action enter(h: bool)\n    on = h\n  view\n    svg width=40 height=40\n      {body}\n")
    };
    let ok = "g\npath d=\"M0 0 L10 10\"\npolyline points=\"0,0 10,10\"\npolygon points=\"0,0 10,0 10,10\"\ncircle cx=5 cy=5 r=4\nellipse cx=5 cy=5 rx=4 ry=2\nline x1=0 y1=0 x2=10 y2=10\nrect width=10 height=10\nuse href=\"#x\"\nforeignObject width=10 height=10\nsvg width=10 height=10\ntext \"hi\"";
    for elem in ok.lines() {
        let src = wrap(&format!("{elem} press=go hover=enter cursor=\"pointer\""));
        contract::compile(&src).unwrap_or_else(|e| panic!("{elem}: {e}"));
    }
    let def_why =
        "a definition handles no events: it renders only where it is referenced (LLP 1055.000 D17)";
    let blocked = "defs|linearGradient id=\"g\"|radialGradient id=\"g\"|linearGradient id=\"g\"\n        stop offset=\"0%\"|symbol id=\"s\"|clipPath id=\"c\"|marker id=\"m\"|mask id=\"m\"|pattern id=\"p\" width=4 height=4|filter id=\"f\"|filter id=\"f\"\n        feFlood|text\n        tspan \"hi\"";
    for base in blocked.split('|') {
        let last = base.rsplit('\n').next().unwrap();
        let tag = last.split_whitespace().next().unwrap();
        let cur = wrap(&format!("{base} cursor=\"pointer\""));
        contract::compile(&cur).unwrap_or_else(|e| panic!("{tag} cursor: {e}"));
        for (attr, expr) in [("press", "press=go"), ("hover", "hover=enter")] {
            let want = if tag == "tspan" {
                format!("`{attr}` on `tspan`: a `tspan` is a text run inside `text` and handles no events of its own (LLP 1055.000 D17). Put `{attr}` on its parent `text` or the `svg`")
            } else {
                format!("`{attr}` on `{tag}`: {def_why}")
            };
            attr_err(&wrap(&format!("{base} {expr}")), &want);
        }
    }
}

#[test]
fn svg_owed_attributes_refuse_with_stage_and_alternative() {
    let wrap = |action: &str, svg_attr: &str, rest: &str| {
        format!("style Glow\n  :hover\n    opacity = 0.5\ncomponent A\n  state s = \"\"\n  {action}\n    s = \"x\"\n  view\n    svg width=20 height=20{svg_attr}\n      path d=\"M0 0 L10 10\"{rest}\n")
    };
    let path_err = |action: &str, rest: &str, attr: &str, why: &str| {
        let want = format!("`{attr}` on `path`: {why}");
        attr_err(&wrap(action, "", rest), &want)
    };
    let focus = "a shape takes no focus yet. That stage (a per-shape accessibility element, a visible ring, the keyboard's press) is owed to LLP 1055.000 D17. Today, give a box beside the drawing, such as a legend row, the same action";
    let a11y = "a shape is not an accessibility element yet (owed to LLP 1055.000 D17). Today, name the drawing on its `svg` and give each part a row outside it";
    let state = "a state block on an SVG element is a later stage (LLP 1055.000 D17). Today, `hover=` sets a state that `fill` or `opacity` reads";
    let other = "it does not apply to an SVG element";
    for (attr, rest, why) in [
        ("focus", " focus=h", focus),
        ("blur", " blur=h", focus),
        ("tabindex", " tabindex=0", focus),
        ("role", " role=\"button\"", a11y),
        ("aria-label", " aria-label=\"Slice\"", a11y),
        ("aria-hidden", " aria-hidden=true", a11y),
        (":hover opacity", " class=Glow", state),
        ("padding", " padding=4", other),
    ] {
        path_err("action h", rest, attr, why);
    }
    for st in [":hover", ":active", ":focus-visible"] {
        let rest = format!("\n        {st}\n          opacity = 0.5");
        path_err("action h", &rest, &format!("{st} opacity"), state);
    }
    let later = "an SVG element takes `press` and `hover`; its other handlers are a later stage (LLP 1055.000 D17). Today, put";
    for attr in "pointermove dblclick pointerdown focusin beforeunload scrollend".split(' ') {
        let (rest, why) = (
            format!(" {attr}=h"),
            format!("{later} `{attr}` on the `svg`"),
        );
        path_err("action h", &rest, attr, &why);
        contract::compile(&wrap("action h", &rest, "")).unwrap_or_else(|e| panic!("{attr}: {e}"));
    }
    let sw = format!("{later} `swipe` with `swipe-flick` or `swipe-follow` on the `svg`");
    path_err("action h", " swipe=h", "swipe", &sw);
    let stage = "an SVG element takes `press` and `hover`; its other handlers are a later stage (LLP 1055.000 D17)";
    let tx_acts = "action geom(bw: number, bh: number, pw: number, ph: number)\n    s = \"x\"\n  action rel(x: number, y: number, scale: number, vx: number, vy: number, vs: number)";
    let pair = " transformgeometry=geom transformrelease=rel";
    let rev = " transformrelease=rel transformgeometry=geom";
    for (attr, rest) in [("transformgeometry", pair), ("transformrelease", rev)] {
        let msg = path_err(tx_acts, rest, attr, stage);
        assert!(!msg.contains("Today, put"), "{attr}: {msg}");
    }
    contract::compile(&wrap(tx_acts, pair, "")).unwrap_or_else(|e| panic!("svg transform: {e}"));
    let plain = "it requires a plain text `input` or `textarea`";
    let ctl = "it belongs to `input`, `textarea` or `select`";
    let sel = "it belongs to `text`, a plain text `input` or `textarea`";
    let sel_in = "it belongs to `input` or `textarea`";
    let (a0, as_) = ("action h", "action h(v: string)");
    for (attrs, action, why) in [
        ("beforeinput", "action h(e: InputEvent)", plain),
        ("compositionstart compositionend", as_, plain),
        ("selectionchange", a0, sel),
        ("input change", as_, ctl),
        ("select", "action h(m: MarkdownSelection)", sel_in),
        ("submit", a0, "it belongs to `input`"),
        ("load play", a0, other),
    ] {
        for attr in attrs.split(' ') {
            let msg = path_err(action, &format!(" {attr}=h"), attr, why);
            assert!(!msg.contains("put `"), "{attr}: {msg}");
        }
    }
}

#[test]
fn svg_pointer_host_gate_refuses_unimplemented_targets() {
    let dir = crate::scratch::Scratch::new(format!("exact-svg-pointer-{}", std::process::id()));
    let source = dir.join("app.contract");
    let compile = |src: &str| {
        std::fs::write(&source, src).unwrap();
        contract::compile_path(&source)
    };
    let set_hosts = |h: &str| {
        let j = format!(r#"{{"app":{{"id":"dev.test.svgptr","name":"SvgPtr"}},"host":{{{h}}}}}"#);
        std::fs::write(dir.join("app.json"), j).unwrap();
    };
    let app = |svg_a: &str, body: &str| {
        format!("style Hand\n  cursor=\"pointer\"\ncomponent App\n  state hot = false\n  action enter(h: bool)\n    hot = h\n  view\n    svg width=20 height=20{svg_a}\n      {body}\n")
    };
    let p = "path d=\"M0 0 L10 10\"";
    let cases = [
        (app("", &format!("{p} hover=enter")), "hover"),
        (app("", &format!("{p} cursor=\"pointer\"")), "cursor"),
        (app("", "g class=Hand"), "cursor"),
        (app(" hover=enter cursor=\"pointer\"", p), ""),
    ];
    let gate_err = |src: &str, id: &str, needle: &str| {
        let msg = compile(src).unwrap_err().to_string();
        check(&msg, id, needle);
        msg
    };
    let gate = "lower-svg-pointer-host";
    for host in "web linux windows tvos watchos android macos ios".split(' ') {
        set_hosts(&format!(r#""{host}":{{}}"#));
        let desc = format!("{host} (app.json `host.{host}`)");
        for (src, attr) in &cases {
            let blocked = (*attr == "hover" && matches!(host, "android" | "macos" | "ios"))
                || (*attr == "cursor" && host == "macos");
            if blocked {
                let tail = if *attr == "hover" {
                    "It works on the web, Linux and Windows; `hover` on the `svg` works on macOS and iOS, while Android forwards no mouse hover yet"
                } else {
                    "It works on the web, Linux and Windows, and `cursor` on the `svg` works everywhere today"
                };
                let want = format!(
                    "`{attr}` on an SVG element is not implemented on {desc} yet (LLP 1055.000 D17). {tail}"
                );
                gate_err(src, gate, &want);
            } else {
                compile(src).unwrap_or_else(|e| panic!("{host} {attr}: {e}"));
            }
        }
    }
    // An `android/` target crate also blocks SVG shape `hover` while admitting `cursor`.
    set_hosts(r#""web":{}"#);
    std::fs::create_dir_all(dir.join("android")).unwrap();
    std::fs::write(dir.join("android/Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
    gate_err(&cases[0].0, gate, "android (the `android/` crate)");
    compile(&cases[1].0).unwrap_or_else(|e| panic!("android crate cursor: {e}"));
    std::fs::remove_dir_all(dir.join("android")).unwrap();

    set_hosts(r#""android":{},"ios":{},"macos":{}"#);
    let all = "android (app.json `host.android`), ios (app.json `host.ios`), macos (app.json `host.macos`)";
    gate_err(&cases[0].0, gate, all);
    let msg = gate_err(&cases[1].0, gate, "macos (app.json `host.macos`)");
    assert!(!msg.contains("ios") && !msg.contains("android"), "{msg}");
    let defs = app("", "defs hover=enter");
    gate_err(&defs, "lower-svg-attr", "a definition handles no events");

    // Nested entry compiled against an owning app (`--app`) reads targets from the
    // owning manifest, not from the nested entry's directory.
    let views = dir.join("views");
    std::fs::create_dir_all(&views).unwrap();
    let nested = views.join("detail.contract");
    let nested_hover = app("", "rect width=10 height=10 hover=enter");
    let nested_cursor = app("", "rect width=10 height=10 cursor=\"pointer\"");
    let check_nested_refused = |src: &str, needle: &str| {
        std::fs::write(&nested, src).unwrap();
        for (label, res) in [
            (
                "compile_web_js",
                contract::compile_web_js(&nested, Some(&dir), None, false).0,
            ),
            (
                "compile_path_in_app",
                contract::compile_path_in_app_with_warnings(&nested, &dir, false).0,
            ),
        ] {
            let errs = res
                .err()
                .unwrap_or_else(|| panic!("{label}: expected refusal"));
            let text = errs
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            check(&text, gate, needle);
        }
    };
    let check_nested_ok = |src: &str| {
        std::fs::write(&nested, src).unwrap();
        contract::compile_web_js(&nested, Some(&dir), None, false)
            .0
            .unwrap_or_else(|e| panic!("compile_web_js: {e:?}"));
        contract::compile_path_in_app_with_warnings(&nested, &dir, false)
            .0
            .unwrap_or_else(|e| panic!("compile_path_in_app: {e:?}"));
    };
    set_hosts(r#""macos":{}"#);
    check_nested_refused(&nested_hover, "macos (app.json `host.macos`)");
    check_nested_refused(&nested_cursor, "macos (app.json `host.macos`)");
    check_nested_ok(&cases[3].0);
    set_hosts(r#""android":{}"#);
    check_nested_refused(&nested_hover, "android (app.json `host.android`)");
    check_nested_ok(&nested_cursor);
    // A conflicting web-only manifest beside `views/detail.contract` cannot hide the owning app's macOS target.
    std::fs::write(
        views.join("app.json"),
        r#"{"app":{"id":"dev.test.views","name":"Views"},"host":{"web":{}}}"#,
    )
    .unwrap();
    set_hosts(r#""macos":{}"#);
    check_nested_refused(&nested_hover, "macos (app.json `host.macos`)");
    // Conversely, a web-only owning app admits `views/detail.contract` even if `views/app.json` names macOS.
    std::fs::write(
        views.join("app.json"),
        r#"{"app":{"id":"dev.test.views","name":"Views"},"host":{"macos":{}}}"#,
    )
    .unwrap();
    set_hosts(r#""web":{}"#);
    check_nested_ok(&nested_hover);
    check_nested_ok(&nested_cursor);
}
