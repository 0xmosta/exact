//! Basic CSS clip shapes (`clip-path`), SVG clipping, masking, and filters.

use crate::source::{boxed, NoData, Source};
use exact_kernel::{Kernel, NodeType, PropId};
use exact_runner::Runner;

fn boot(src: &str) -> Runner<Source> {
    let plan = contract::compile(src).unwrap_or_else(|e| panic!("{e}"));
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

fn refused(src: &str) -> String {
    match contract::compile(src) {
        Ok(_) => panic!("compiled: {src}"),
        Err(e) => {
            eprintln!("{e}");
            e.to_string()
        }
    }
}

#[test]
fn basic_clip_shapes_compile_and_bad_values_name_the_supported_grammar() {
    for css in [
        "polygon(0% 2%, 50% 0%, 100% 3%, 100% 97%, 50% 100%, 0% 98%)",
        "inset(4px round 8px)",
        "circle(40% at 50% 50%)",
        "ellipse(40% 30% at center)",
        "path('m2 2h20v20h-20z')",
    ] {
        boot(&format!(
            "component A\n  view\n    view clip-path=\"{css}\"\n"
        ));
    }
    for css in [
        "polygon(0% 0%,)",
        "inset(4px round -1px)",
        "path('M 0 NaN')",
    ] {
        let message = refused(&format!(
            "component A\n  view\n    view clip-path=\"{css}\"\n"
        ));
        assert!(message.contains("lower-attr-value"));
        assert!(message.contains("CSS pixels"));
        assert!(!message.contains("explicit absolute"));
    }
}

// LLP 1055.000 stage 4: clipPath and clip-path on SVG elements.
#[test]
fn stage_four_clipping() {
    let r = boot(
        "component A\n  view\n    svg width=10 height=10\n      clipPath id=\"c\" clipPathUnits=\"objectBoundingBox\"\n        circle cx=0.5 cy=0.5 r=0.5 clip-rule=\"evenodd\"\n      rect testId=\"r\" width=4 height=4 clip-path=\"url(#c)\"\n",
    );
    let k = r.kernel();
    let rect = k.node_by_key(k.find_by_test_id("r")[0]).unwrap();
    assert_eq!(rect.style.rare.clip_path.url(), Some("c"));
    assert!(
        refused("component A\n  view\n    column clip-path=\"url(#c)\"\n")
            .contains("clips SVG elements")
    );
    assert!(
        refused("component A\n  view\n    svg\n      clipPath\n        g\n")
            .contains("does not hold")
    );
}

// LLP 1055.000 stage 8: `mask` and `pattern`, their attributes, and the
// `mask` and `mask-type` rows.
#[test]
fn stage_eight_masks_and_patterns() {
    let r = boot(
        "component A\n  view\n    svg width=10 height=10\n      mask id=\"m\" testId=\"m\" maskUnits=\"userSpaceOnUse\" x=0 y=0 width=10 height=10 mask-type=\"alpha\"\n        rect width=5 height=5 fill=\"#ffffff\"\n      pattern id=\"p\" testId=\"p\" width=4 height=4 patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(45)\" viewBox=\"0 0 2 2\"\n        circle cx=1 cy=1 r=1\n      rect testId=\"r\" width=10 height=10 fill=\"url(#p)\" mask=\"url(#m)\"\n",
    );
    let k = r.kernel();
    let node = |id: &str| k.node_by_key(k.find_by_test_id(id)[0]).unwrap();
    let m = node("m");
    assert_eq!(m.node_type, NodeType::SvgMask);
    assert_eq!(m.props.str(PropId::MaskUnits), Some("userSpaceOnUse"));
    assert_eq!(m.style.mask_type, exact_kernel::MaskType::Alpha);
    let p = node("p");
    assert_eq!(p.node_type, NodeType::SvgPattern);
    assert_eq!(p.props.str(PropId::PatternTransform), Some("rotate(45)"));
    assert_eq!(node("r").style.rare.svg_mask.url(), Some("m"));
    let svg =
        |body: &str| format!("component A\n  view\n    svg width=10 height=10\n      {body}\n");
    assert!(refused(&svg("rect maskUnits=\"userSpaceOnUse\"")).contains("lower-attr-tag"));
    let act = "component A\n  state n = 0\n  action go\n    n = 1\n  view\n    svg width=10 height=10\n      mask press=go\n";
    assert!(
        refused(act).contains("lower-svg-attr"),
        "a mask handles no events"
    );
}

// LLP 1055.000 stage 9: `filter`, its primitives as `SvgFe` nodes named by
// their `fe` prop, the renamed attributes, and the filter rows.
#[test]
fn stage_nine_filters() {
    let r = boot(
        "component A\n  view\n    svg width=10 height=10\n      filter id=\"f\" testId=\"f\" filterUnits=\"userSpaceOnUse\" x=0 y=0 width=10 height=10\n        feFlood testId=\"fl\" flood-color=\"#0f172a\" flood-opacity=0.45 result=\"a\"\n        feOffset testId=\"o\" in=\"a\" dx=3 dy=4\n        feDiffuseLighting testId=\"l\" lighting-color=\"#ffffff\"\n          fePointLight testId=\"p\" x=1 y=2 z=3\n      rect testId=\"r\" width=10 height=10 filter=\"url(#f) blur(2px) drop-shadow(1px 2px 3px #000000)\"\n",
    );
    let k = r.kernel();
    let node = |id: &str| k.node_by_key(k.find_by_test_id(id)[0]).unwrap();
    assert_eq!(node("f").node_type, NodeType::SvgFilter);
    let fl = node("fl");
    assert_eq!(fl.node_type, NodeType::SvgFe);
    assert_eq!(fl.props.str(PropId::Fe), Some("feFlood"));
    assert_eq!(fl.style.rare.flood_opacity, 0.45);
    let o = node("o");
    assert_eq!(o.props.str(PropId::In), Some("a"));
    assert_eq!(o.props.str(PropId::FeDx), Some("3"));
    assert_eq!(node("p").props.str(PropId::LightZ), Some("3"));
    assert_eq!(node("r").style.filter.0.len(), 3);
    let svg =
        |body: &str| format!("component A\n  view\n    svg width=10 height=10\n      {body}\n");
    assert!(refused(&svg("feFlood")).contains("lower-svg-content"));
    assert!(refused(&svg("rect filter=\"wobble(2)\"")).contains("lower-attr-value"));
}

#[test]
fn svg_basic_clips_are_web_only_and_native_errors_name_alternatives() {
    let dir = crate::scratch::Scratch::new(format!("exact-svg-clips-{}", std::process::id()));
    let source = dir.join("app.contract");
    for host in [
        "web", "ios", "macos", "tvos", "watchos", "linux", "windows", "android",
    ] {
        std::fs::write(
            dir.join("app.json"),
            format!(
                r#"{{"app":{{"id":"dev.test.clips","name":"Clips"}},"host":{{"{host}":{{}}}}}}"#
            ),
        )
        .unwrap();
        for tag in [
            "rect width=100 height=80",
            "g",
            "text \"Hello\"",
            "svg x=40 y=30",
        ] {
            for value in [
                "\"inset(25%)\"",
                "\"circle(10px)\"",
                "(on ? \"ellipse(30% 40%)\" : \"none\")",
            ] {
                let src = format!("component App\n  state on = true\n  state clip = \"polygon(0 0, 100% 0, 0 100%)\"\n  view\n    svg\n      {tag} clip-path={value}\n");
                std::fs::write(&source, &src).unwrap();
                let result = contract::compile_path(&source);
                if host == "web" {
                    result.unwrap_or_else(|e| panic!("{src}: {e}"));
                } else {
                    let message = result
                        .err()
                        .unwrap_or_else(|| panic!("{host} compiled {src}"))
                        .to_string();
                    assert!(message.contains("lower-svg-clip-host"), "{message}");
                    assert!(
                        message.contains("path()") && message.contains("userSpaceOnUse"),
                        "{message}"
                    );
                    assert!(message.contains(host), "{message}");
                }
            }
        }
        for body in [
            "view clip-path=\"inset(25%)\"",
            "svg clip-path=\"circle(40%)\"",
            "svg\n      rect clip-path=\"path('m0 0h20v20h-20z')\"",
            "svg\n      g clip-path=\"url(#cut)\"",
            "svg\n      rect clip-path=clip",
            "svg\n      rect clip-path=`path('M0 0H${n}V20Z')`",
            "svg\n      text \"Hello\" clip-path=(on ? \"path('M0 0H20V20Z')\" : \"none\")",
        ] {
            std::fs::write(
                &source,
                format!("component App\n  state on = true\n  state n = 20\n  state clip = \"url(#cut)\"\n  view\n    {body}\n"),
            )
            .unwrap();
            contract::compile_path(&source).unwrap_or_else(|e| panic!("{host}: {body}: {e}"));
        }
        std::fs::write(&source, "style Cut\n  clip-path=\"inset(0)\"\ncomponent App\n  view\n    svg\n      g class=Cut\n").unwrap();
        assert_eq!(contract::compile_path(&source).is_ok(), host == "web");
    }
}

// LLP 1055.000 stage 10: geometry keyframes and blending on SVG elements only.
#[test]
fn stage_ten_geometry_and_blend() {
    let r = boot(
        "keyframes slide\n  from cx=1\n  to cx=9\ncomponent A\n  view\n    svg width=10 height=10\n      circle testId=\"c\" r=1 animation=\"slide 1s\" mix-blend-mode=\"screen\" isolation=\"isolate\"\n",
    );
    let k = r.kernel();
    let c = k.node_by_key(k.find_by_test_id("c")[0]).unwrap();
    assert_eq!(c.style.mix_blend_mode, exact_kernel::MixBlendMode::Screen);
    assert!(c
        .style
        .animation
        .properties()
        .contains(&exact_motion::Property::Cx));
    assert!(
        refused("component A\n  view\n    column mix-blend-mode=\"multiply\"\n")
            .contains("lower-attr-tag")
    );
}

// LLP 1055.000 D15: a path's `d` is a transition property, as
// CSS names it; `all` covers it. No keyframe names it yet.
#[test]
fn d_transitions_and_all_covers_it() {
    use exact_motion::Property;
    let r = boot(
        "component A\n  view\n    svg width=10 height=10\n      path testId=\"p\" d=\"M0 0 L5 5\" transition=\"d 400ms linear\"\n      path testId=\"q\" d=\"M0 0 L5 5\" transition=\"all 400ms linear\"\n",
    );
    let k = r.kernel();
    for id in ["p", "q"] {
        let n = k.node_by_key(k.find_by_test_id(id)[0]).unwrap();
        let t = n.style.transition.matching(Property::D).expect("covers d");
        assert_eq!(t.duration, 0.4);
    }
    assert!(refused(
        "keyframes morph\n  from d=\"M0 0 L5 5\"\n  to d=\"M0 0 L9 9\"\ncomponent A\n  view\n    svg width=10 height=10\n      path d=\"M0 0 L5 5\" animation=\"morph 1s\"\n"
    )
    .contains("lower-"));
}
