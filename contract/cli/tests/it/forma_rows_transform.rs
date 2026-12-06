//! Box `transform` edge cases for the design server's row check: invalid
//! `button` appearance, span-free grouping across repeated transformed views,
//! constant templates, and native module props sharing transform row names.
#![cfg(unix)]

use super::forma_package_params::reading;
use super::forma_rows_check::{same_words, transaction};
use super::forma_serve::Serve;
use crate::scratch::Scratch;
use serde_json::{json, Value};

/// An element rejected by `buttons::button_appearance` before
/// `box_transform::lower` (invalid `appearance`, disallowed native-button
/// style/transition, empty face, or enclosing button context) leaves its box
/// `transform` to the build both while the background build is held and after
/// it reports failure.
#[test]
fn invalid_button_appearance_leaves_box_transform_regardless_of_build_timing() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let rm = json!({"op": "remove-token", "name": "space.row"});
    let ink = json!({"method": "propose", "ops": [{"op": "set-token", "name": "ink", "value": "#444444"}]});
    for (kind, btn, expected_id) in [
        (
            "invalid",
            "button \"X\" appearance=\"invalid\" transform=\"translate(space.row)\"",
            "lower-appearance",
        ),
        (
            "native-display",
            "button \"X\" appearance=\"auto\" display=\"block\" transform=\"translate(space.row)\"",
            "lower-button-style-attr",
        ),
        (
            "native-transition",
            "button \"X\" appearance=\"auto\" transition=\"background-color 200ms\" transform=\"translate(space.row)\"",
            "lower-button-style-attr",
        ),
        (
            "titleless-auto",
            "button appearance=\"auto\" transform=\"translate(space.row)\"",
            "lower-button-content",
        ),
        (
            "nested-in-custom",
            "button appearance=\"none\"\n        button \"Inner\" appearance=\"auto\" transform=\"translate(space.row)\"",
            "lower-button-context",
        ),
        (
            "undeclared-icon",
            "button appearance=\"auto\" aria-label=\"Go\" transform=\"translate(space.row)\"\n        image \"symbol:missing\"",
            "lower-button-content",
        ),
        (
            "malformed-transition",
            "button \"X\" appearance=\"auto\" transition=\"garbage 1s\" transform=\"translate(space.row)\"",
            "lower-attr-value",
        ),
        (
            "missing-animation",
            "button \"X\" appearance=\"auto\" animation=\"missing 1s\" transform=\"translate(space.row)\"",
            "lower-button-style-attr",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      {btn}\n      Card()\n"
        );
        for wait in [false, true] {
            let dir = reading(&format!(
                "rows-tx-btn-{kind}-{}",
                if wait { "after" } else { "before" }
            ));
            std::fs::write(dir.join("app.forma"), design).unwrap();
            std::fs::write(dir.join("app.contract"), &contract).unwrap();
            let built = contract::compile_path(&dir.join("app.contract")).unwrap_err();
            assert_eq!(built.id, expected_id, "{kind}");
            let gate = Scratch::adopt(std::path::PathBuf::from(format!("{}.gate", dir.display())));
            let _ = std::fs::remove_file(&gate);
            let env: Vec<(&str, &str)> = match wait {
                false => vec![("EXACT_FORMA_CHECK_GATE", gate.to_str().unwrap())],
                true => Vec::new(),
            };
            let mut s = Serve::start(&dir, &env);
            s.ask(ink.clone());
            if wait {
                let mut said = false;
                for _ in 0..200 {
                    if s.ask(ink.clone()).0["ok"]["class"] == "rebuild" {
                        said = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                assert!(said, "{kind}: the whole build's failure is never said");
            }
            let w = transaction(&mut s, &dir, rm.clone());
            assert!(w.get("ok").is_some(), "{kind} wait {wait}: {w}");
            std::fs::write(&gate, "").unwrap();
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// A breaking ancestor transform under a conditional class must not suppress
/// judging its child under `after`: `nodes.rs` records the transform error and
/// continues lowering the child, so `remove-token` is refused in `contract
/// build`'s exact words both while held and after the build passes.
#[test]
fn conditional_class_parent_transform_and_child_width_refuses_token_removal() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let contract = "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  state on = false\n  view\n    column\n      view class=(on ? Moved : none)\n        view width=\"space.row\"\n      Card()\n";
    same_words(
        &reading("rows-tx-parent-choice-child-width"),
        design,
        contract,
        json!({"op": "remove-token", "name": "space.row"}),
        &design.replace("  space.row = 12px\n", ""),
    );
}

/// Repeated views with the same literal or dynamic-choice box `transform`
/// deduplicate by span-free structural value so `rows::check` evaluates the
/// transform and sibling row once across 500 copies.
#[test]
fn five_hundred_identical_transformed_views_deduplicate_into_one_row_check() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  gap = 8px\n  space.row = 12px\n";
    for (tag, line) in [
        (
            "rows-tx-dedup-500-lit",
            "view transform=\"scale(2)\" padding=\"gap\"",
        ),
        (
            "rows-tx-dedup-500-choice",
            "view transform=(n > 1 ? \"translate(space.row)\" : \"none\") padding=\"gap\"",
        ),
    ] {
        let dir = reading(tag);
        let mut views = String::new();
        for _ in 0..500 {
            views.push_str("      ");
            views.push_str(line);
            views.push('\n');
        }
        let contract = format!("component App\n  state n = 2\n  view\n    column\n{views}");
        std::fs::write(dir.join("app.forma"), design).unwrap();
        std::fs::write(dir.join("app.contract"), &contract).unwrap();
        let retained = contract::retention_build(&dir.join("app.contract"), None);
        let tx_rows: Vec<_> = retained
            .rows
            .iter()
            .filter(|r| r.attr.name == "transform")
            .collect();
        let pad_rows: Vec<_> = retained
            .rows
            .iter()
            .filter(|r| r.attr.name == "padding")
            .collect();
        assert_eq!(
            tx_rows.len(),
            1,
            "{tag}: transform rows should merge into 1"
        );
        assert_eq!(tx_rows[0].places.len(), 500, "{tag}");
        assert_eq!(pad_rows.len(), 1, "{tag}: padding rows should merge into 1");
        assert_eq!(pad_rows[0].places.len(), 500, "{tag}");

        let before = exact_forma::parse(design).unwrap();
        let after = exact_forma::parse(&design.replace("gap = 8px", "gap = #444444")).unwrap();
        let folded =
            exact_forma::check_design(after.clone(), &contract_lower::forma_vocab()).unwrap();
        let start = std::time::Instant::now();
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["gap"],
            &folded.design,
            &folded,
            || Some(before),
            &[],
            &[],
        );
        eprintln!("{tag} rows::check: {:?}", start.elapsed());
        assert_eq!(broken.len(), 500, "{tag}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// 2,000 distinct literal transforms stay O(n) in retention grouping, 128-deep
/// nested transforms share O(depth) interned ancestor links (1 link when
/// identical, 128 when distinct), and a file with many functions does not copy
/// its function table per element.
#[test]
fn distinct_nested_and_many_fn_views_stay_linear_in_retention_build() {
    use std::collections::HashSet;

    let design = "forma t\n\ntheme\n  ink = #111111\n  gap = 8px\n";
    let dir = reading("rows-tx-distinct-2000");
    let mut views = String::new();
    for i in 0..2_000 {
        views.push_str(&format!("      view transform=\"scale(1.{i:04})\"\n"));
    }
    std::fs::write(dir.join("app.forma"), design).unwrap();
    std::fs::write(
        dir.join("app.contract"),
        format!("component App\n  view\n    column\n{views}"),
    )
    .unwrap();
    let retained = contract::retention_build(&dir.join("app.contract"), None);
    assert_eq!(
        retained
            .rows
            .iter()
            .filter(|r| r.attr.name == "transform")
            .count(),
        2_000
    );
    let _ = std::fs::remove_dir_all(&dir);

    for (tag, distinct, expected_links) in [
        ("rows-tx-nested-128-same", false, 1usize),
        ("rows-tx-nested-128-distinct", true, 128usize),
    ] {
        let dir = reading(tag);
        let mut src = String::from("component App\n  view\n");
        for depth in 0..128 {
            let indent = "  ".repeat(depth + 2);
            let scale = if distinct {
                format!("scale(1.{depth:03})")
            } else {
                "scale(2)".into()
            };
            src.push_str(&format!("{indent}view transform=\"{scale}\"\n"));
        }
        src.push_str(&format!("{}view padding=\"gap\"\n", "  ".repeat(130)));
        std::fs::write(dir.join("app.forma"), design).unwrap();
        std::fs::write(dir.join("app.contract"), &src).unwrap();
        let retained = contract::retention_build(&dir.join("app.contract"), None);
        let mut links = HashSet::new();
        for r in &retained.rows {
            let mut cur = r.within_transforms.as_ref();
            while let Some(node) = cur {
                links.insert(node.link_ptr());
                cur = node.parent();
            }
        }
        assert_eq!(links.len(), expected_links, "{tag}");
        let before = exact_forma::parse(design).unwrap();
        let after = exact_forma::parse(&design.replace("gap = 8px", "gap = #444444")).unwrap();
        let folded =
            exact_forma::check_design(after.clone(), &contract_lower::forma_vocab()).unwrap();
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["gap"],
            &folded.design,
            &folded,
            || Some(before),
            &[],
            &[],
        );
        assert_eq!(broken.len(), 1, "{tag}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Many functions + many elements (including a tighter `if` scope) share the
    // single function table constructed in `scan::Read::of`.
    let dir = reading("rows-tx-many-fns");
    let mut src = String::new();
    for i in 0..300 {
        src.push_str(&format!("fn f{i}(x: number): number = x\n"));
    }
    src.push_str("component App\n  state on = true\n  view\n    column\n      if on\n");
    for _ in 0..250 {
        src.push_str("        view width=3\n");
    }
    for _ in 0..250 {
        src.push_str("      view width=3\n");
    }
    std::fs::write(dir.join("app.forma"), design).unwrap();
    std::fs::write(dir.join("app.contract"), &src).unwrap();
    let retained = contract::retention_build(&dir.join("app.contract"), None);
    assert!(!retained.rows.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Constant templates on `transform` fold before box-transform lowering just as
/// `nodes.rs` folds them, keeping sibling rows and token-naming templates judged.
#[test]
fn constant_template_box_transform_keeps_sibling_and_self_judged() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  gap = 8px\n  space.row = 12px\n";
    same_words(
        &reading("rows-tx-template-sibling"),
        design,
        "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column transform=`scale(${2})` padding=\"gap\"\n      Card()\n",
        json!({"op": "set-token", "name": "gap", "value": "#444444"}),
        &design.replace("gap = 8px", "gap = #444444"),
    );
    same_words(
        &reading("rows-tx-template-token"),
        design,
        "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column transform=`translate(${\"space.row\"})`\n      Card()\n",
        json!({"op": "remove-token", "name": "space.row"}),
        &design.replace("  space.row = 12px\n", ""),
    );
}

/// A native module prop declared as `scale` belongs to the module (split out
/// before `box_transform::lower`), so the tag's `transform` stays `Alone`.
#[test]
fn native_module_declared_scale_prop_keeps_box_transform_alone() {
    let dir = reading("rows-tx-module-scale");
    let pkg = dir.join("node_modules/@fixture/zoom");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("package.json"),
        json!({"name": "@fixture/zoom", "version": "1.0.0", "exports": {".": "./exact.json"}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        pkg.join("exact.json"),
        json!({
            "kind": "interface",
            "name": "@fixture/zoom",
            "version": "1.0.0",
            "views": { "zoom-box": { "props": { "scale": "option<number>" } } },
            "names": []
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("package.json"),
        json!({"name": "app", "dependencies": {"@fixture/zoom": "1.0.0"}}).to_string(),
    )
    .unwrap();

    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      zoom-box scale=2 transform=\"translate(space.row)\"\n      Card()\n";
    same_words(
        &dir,
        design,
        contract,
        json!({"op": "remove-token", "name": "space.row"}),
        &design.replace("  space.row = 12px\n", ""),
    );
}

/// Native buttons accept `transition="opacity 200ms"`: `scan::prepared` must
/// not mark them `left` and skip judging their box `transform`.
#[test]
fn native_button_transition_keeps_box_transform_judged() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let after = design.replace("  space.row = 12px\n", "");
    let rm = json!({"op": "remove-token", "name": "space.row"});
    for (tag, btn) in [
        (
            "rows-tx-btn-default-transition",
            "button \"X\" transition=\"opacity 200ms\" transform=\"translate(space.row)\"",
        ),
        (
            "rows-tx-btn-auto-transition",
            "button \"X\" appearance=\"auto\" transition=\"opacity 200ms\" transform=\"translate(space.row)\"",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      {btn}\n      Card()\n"
        );
        same_words(&reading(tag), design, &contract, rm.clone(), &after);
    }
}

/// An ancestor box `transform` that lowers to a row failing `check_style_value`
/// (`scale(1e40)` overflows f32) is already failing under `before`, so retyping
/// a child row is accepted consistently while held and after failure settles.
#[test]
fn failing_emitted_ancestor_transform_leaves_child_regardless_of_build_timing() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  gap = 8px\n";
    let contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view transform=\"scale(1e40)\"\n        view width=\"gap\"\n      Card()\n";
    let ink = json!({"method": "propose", "ops": [{"op": "set-token", "name": "ink", "value": "#444444"}]});
    let retype = json!({"op": "set-token", "name": "gap", "value": "#444444"});
    for wait in [false, true] {
        let dir = reading(&format!(
            "rows-tx-scale-overflow-{}",
            if wait { "after" } else { "before" }
        ));
        std::fs::write(dir.join("app.forma"), design).unwrap();
        std::fs::write(dir.join("app.contract"), contract).unwrap();
        let built = contract::compile_path(&dir.join("app.contract")).unwrap_err();
        assert_eq!(built.id, "lower-attr-value");
        let gate = Scratch::adopt(std::path::PathBuf::from(format!("{}.gate", dir.display())));
        let _ = std::fs::remove_file(&gate);
        let env: Vec<(&str, &str)> = match wait {
            false => vec![("EXACT_FORMA_CHECK_GATE", gate.to_str().unwrap())],
            true => Vec::new(),
        };
        let mut s = Serve::start(&dir, &env);
        s.ask(ink.clone());
        if wait {
            let mut said = false;
            for _ in 0..200 {
                if s.ask(ink.clone()).0["ok"]["class"] == "rebuild" {
                    said = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(said, "the whole build's failure is never said");
        }
        let w = transaction(&mut s, &dir, retype.clone());
        assert!(w.get("ok").is_some(), "wait {wait}: {w}");
        std::fs::write(&gate, "").unwrap();
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Assert a failing-baseline app accepts `op` consistently both while the
/// background whole-build verdict is held and once it has settled.
fn assert_held_and_settled_accept(
    tag: &str,
    design: &str,
    contract: &str,
    expected_before_id: &str,
    op: Value,
) {
    let ink = json!({"method": "propose", "ops": [{"op": "set-token", "name": "ink", "value": "#444444"}]});
    for wait in [false, true] {
        let dir = reading(&format!("{tag}-{}", if wait { "settled" } else { "held" }));
        std::fs::write(dir.join("app.forma"), design).unwrap();
        std::fs::write(dir.join("app.contract"), contract).unwrap();
        assert_eq!(
            contract::compile_path(&dir.join("app.contract"))
                .unwrap_err()
                .id,
            expected_before_id,
            "{tag}"
        );
        let gate = Scratch::adopt(std::path::PathBuf::from(format!("{}.gate", dir.display())));
        let _ = std::fs::remove_file(&gate);
        let env: Vec<(&str, &str)> = match wait {
            false => vec![("EXACT_FORMA_CHECK_GATE", gate.to_str().unwrap())],
            true => Vec::new(),
        };
        let mut s = Serve::start(&dir, &env);
        s.ask(ink.clone());
        if wait {
            let mut said = false;
            for _ in 0..200 {
                if s.ask(ink.clone()).0["ok"]["class"] == "rebuild" {
                    said = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(said, "{tag}: baseline failure never settled");
        }
        let w = transaction(&mut s, &dir, op.clone());
        std::fs::write(&gate, "").unwrap();
        drop(s);
        assert!(w.get("ok").is_some(), "{tag} wait {wait}: {w}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Two instances of the same component share the authored row span (`p.row`),
/// so keying `failed_before` per `(p.row, p.element, p.order)` keeps one
/// instance's unjudged/failing context from hiding an independent sibling:
/// - direct `rows::check`: only the outside `Box()` is broken;
/// - passing baseline: one `Box` instance returning `Ok(false)` (literal font)
///   does not hide a second `Box` instance (`type.body`), so held & settled
///   both refuse consistently;
/// - failing baseline with no independent sibling: held & settled both accept.
#[test]
fn component_instance_under_failing_transform_does_not_hide_independent_sibling() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  step = 0.5\n";
    let after = design.replace("step = 0.5", "step = 4px");
    let retype = json!({"op": "set-token", "name": "step", "value": "4px"});

    for (tag, ancestor, expected_before_id) in [
        (
            "rows-tx-component-translate",
            "translate(step)",
            "lower-attr-tag",
        ),
        ("rows-tx-component-scale", "scale(1e40)", "lower-attr-value"),
    ] {
        let with_sibling = format!(
            "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view transform=\"{ancestor}\"\n        Box()\n      Box()\n      Card()\ncomponent Box\n  view\n    view opacity=\"step\"\n"
        );
        let dir = reading(tag);
        std::fs::write(dir.join("app.forma"), design).unwrap();
        std::fs::write(dir.join("app.contract"), &with_sibling).unwrap();
        assert_eq!(
            contract::compile_path(&dir.join("app.contract"))
                .unwrap_err()
                .id,
            expected_before_id,
            "{tag}"
        );
        let retained = contract::retention_build(&dir.join("app.contract"), None);
        let before_d = exact_forma::parse(design).unwrap();
        let after_d = exact_forma::parse(&after).unwrap();
        let folded =
            exact_forma::check_design(after_d.clone(), &contract_lower::forma_vocab()).unwrap();
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["step"],
            &folded.design,
            &folded,
            || Some(before_d),
            &[],
            &[],
        );
        assert_eq!(broken.len(), 1, "{tag}: expected only outside Box()");
        assert_eq!(broken[0].error.id, "forma-kind", "{tag}");
        let _ = std::fs::remove_dir_all(&dir);

        // Without an independent sibling, both held and settled timings accept.
        let single = format!(
            "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view transform=\"{ancestor}\"\n        Box()\n      Card()\ncomponent Box\n  view\n    view opacity=\"step\"\n"
        );
        assert_held_and_settled_accept(
            &format!("{tag}-single"),
            design,
            &single,
            expected_before_id,
            retype.clone(),
        );
    }

    // Passing baseline: two instances of the same component share `font=v`'s
    // `p.row`; the first returns `Ok(false)` (literal font), and per-instance
    // keying ensures the second (`type.body`) is refused consistently in both
    // held and settled timings.
    let font_design =
        "forma t\n\ntheme\n  ink = #111111\n  family.serif: family = Georgia\n  type.body = 400 16px/24px system-ui\n";
    let font_after = font_design.replace(
        "  type.body = 400 16px/24px system-ui\n",
        "  type.body = family.serif\n",
    );
    let font_contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      Label(v=\"-exact-body\")\n      Label(v=\"type.body\")\n      Card()\ncomponent Label\n  props\n    v: string\n  view\n    text \"hi\" font=v\n";
    let retype_font = json!({"op": "set-token", "name": "type.body", "value": "family.serif"});
    let ink = json!({"method": "propose", "ops": [{"op": "set-token", "name": "ink", "value": "#444444"}]});
    let expected_dir = reading("rows-tx-component-font-expected");
    std::fs::write(expected_dir.join("app.forma"), font_design).unwrap();
    std::fs::write(expected_dir.join("app.contract"), font_contract).unwrap();
    contract::compile_path(&expected_dir.join("app.contract")).unwrap();
    std::fs::write(expected_dir.join("app.forma"), &font_after).unwrap();
    let built_after = contract::compile_path(&expected_dir.join("app.contract")).unwrap_err();
    let _ = std::fs::remove_dir_all(&expected_dir);
    for wait in [false, true] {
        let dir = reading(&format!(
            "rows-tx-component-font-{}",
            if wait { "settled" } else { "held" }
        ));
        std::fs::write(dir.join("app.forma"), font_design).unwrap();
        std::fs::write(dir.join("app.contract"), font_contract).unwrap();
        let gate = Scratch::adopt(std::path::PathBuf::from(format!("{}.gate", dir.display())));
        let _ = std::fs::remove_file(&gate);
        let env: Vec<(&str, &str)> = match wait {
            false => vec![("EXACT_FORMA_CHECK_GATE", gate.to_str().unwrap())],
            true => Vec::new(),
        };
        let mut s = Serve::start(&dir, &env);
        s.ask(ink.clone());
        if wait {
            let mut said = false;
            for _ in 0..200 {
                if s.ask(ink.clone()).0["ok"]["class"] == "live" {
                    said = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(said, "font baseline never settled");
        }
        let w = transaction(&mut s, &dir, retype_font.clone());
        std::fs::write(&gate, "").unwrap();
        drop(s);
        assert!(w.get("error").is_some(), "font wait {wait}: {w}");
        assert_eq!(w["error"]["diagnostics"][0]["id"], built_after.id);
        assert_eq!(w["error"]["diagnostics"][0]["message"], built_after.message);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Valid opacity-only `animation` / `-exact-exit-animation` on a native button
/// or enclosing view must not mark the element or its subtree `left = true`.
#[test]
fn valid_animations_keep_button_and_subtree_transforms_judged() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let after = design.replace("  space.row = 12px\n", "");
    let rm = json!({"op": "remove-token", "name": "space.row"});
    let kf = "keyframes fade\n  from opacity=0\n  to opacity=1\n";
    for (tag, body) in [
        (
            "rows-tx-valid-btn-anim",
            "button \"X\" appearance=\"auto\" animation=\"fade 1s\" transform=\"translate(space.row)\"",
        ),
        (
            "rows-tx-valid-btn-exit-anim",
            "button \"X\" appearance=\"auto\" -exact-exit-animation=\"fade 1s\" transform=\"translate(space.row)\"",
        ),
        (
            "rows-tx-valid-parent-anim",
            "view animation=\"fade 1s\"\n        view transform=\"translate(space.row)\"",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\n{kf}component App\n  view\n    column\n      {body}\n      Card()\n"
        );
        same_words(&reading(tag), design, &contract, rm.clone(), &after);
    }
}

/// One unjudged style application (button or conditional class) must not erase
/// an independently judged application on a `view`, and an SVG element's plain
/// `class=` rows (such as `fill="fill.ink"`) are judged directly.
#[test]
fn shared_style_and_svg_class_keep_effective_rows_judged() {
    let tx_design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let tx_after = tx_design.replace("  space.row = 12px\n", "");
    let rm_row = json!({"op": "remove-token", "name": "space.row"});
    for (tag, contract) in [
        (
            "rows-tx-shared-view-then-btn",
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  view\n    column\n      view class=Moved\n      button \"X\" class=Moved\n      Card()\n",
        ),
        (
            "rows-tx-shared-btn-then-view",
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  view\n    column\n      button \"X\" class=Moved\n      view class=Moved\n      Card()\n",
        ),
        (
            "rows-tx-shared-view-and-choice",
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\nstyle Other\n  opacity = 0.5\ncomponent App\n  state on = false\n  view\n    column\n      view class=Moved\n      view class=(on ? Moved : Other)\n      Card()\n",
        ),
    ] {
        same_words(&reading(tag), tx_design, contract, rm_row.clone(), &tx_after);
    }

    let svg_design = "forma t\n\ntheme\n  ink = #111111\n  fill.ink = #222222\n";
    let svg_after = svg_design.replace("  fill.ink = #222222\n", "");
    let svg_contract = "use Card from \"@acme/reading\"\nstyle Filled\n  fill = \"fill.ink\"\ncomponent App\n  view\n    column\n      svg width=40 height=40\n        rect class=Filled width=20 height=20\n      Card()\n";
    same_words(
        &reading("rows-svg-rect-class-fill"),
        svg_design,
        svg_contract,
        json!({"op": "remove-token", "name": "fill.ink"}),
        &svg_after,
    );
}

/// Folded `toolbarPlacement` grants bar context to a native button with a badge,
/// and SVG length coercion receives the real typing scope so numeric templates
/// beside token arms agree with `contract build`.
#[test]
fn folded_toolbar_placement_and_typed_svg_coercion_match_build() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let after = design.replace("  space.row = 12px\n", "");
    let rm = json!({"op": "remove-token", "name": "space.row"});

    let toolbar = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view toolbarPlacement=`win${\"dow\"}`\n        button appearance=\"auto\" transform=\"translate(space.row)\"\n          text \"Inbox\"\n          view\n            text \"3\"\n      Card()\n";
    same_words(
        &reading("rows-tx-folded-toolbar"),
        design,
        toolbar,
        rm.clone(),
        &after,
    );

    let svg_rect = "use Card from \"@acme/reading\"\ncomponent App\n  state on = false\n  state n = 4\n  view\n    column\n      svg width=40 height=40\n        rect x=(on ? `${n}` : \"space.row\") y=0 width=10 height=10\n      Card()\n";
    same_words(
        &reading("rows-svg-typed-coercion"),
        design,
        svg_rect,
        rm,
        &after,
    );
}

/// A declared Forma icon on an explicit native button passes `within_icons`
/// under `before` and keeps the button's box `transform` judged, while a
/// broken icon SVG asset fails resolution and accepts edits consistently across
/// held and settled timings.
#[test]
fn declared_forma_icon_on_native_button_keeps_box_transform_judged() {
    let design =
        "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n\nicons\n  icon.go = icon(sf \"star\")\n";
    let after = design.replace("  space.row = 12px\n", "");
    let contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      button appearance=\"auto\" aria-label=\"Go\" transform=\"translate(space.row)\"\n        image \"symbol:icon.go\"\n      Card()\n";
    same_words(
        &reading("rows-tx-declared-icon"),
        design,
        contract,
        json!({"op": "remove-token", "name": "space.row"}),
        &after,
    );

    let broken_design =
        "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n\nicons\n  icon.broken = icon(svg \"absent.svg\")\n";
    let broken_contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      button appearance=\"auto\" aria-label=\"Go\" transform=\"translate(space.row)\"\n        image \"symbol:icon.broken\"\n      Card()\n";
    assert_held_and_settled_accept(
        "rows-tx-broken-icon-svg",
        broken_design,
        broken_contract,
        "forma-icon-svg",
        json!({"op": "remove-token", "name": "space.row"}),
    );
}

/// Round 8 regression coverage:
/// 1. Fully overridden SVG `class=Plain` strips `class` before SVG validation.
/// 2. Non-conditional `button "Go" class=Moved` judges `Moved`'s box transform
///    while conditional `class=(on ? Moved : none)` stays left to the build.
/// 3. Component duration prop `d="duration.fast"` substitutes before animation
///    composition in scan mode.
/// 4. CSS `unset` on `animation` and `-exact-exit-animation` is accepted.
/// 5. Overwritten spatial rotation in `keyframes` uses last-wins merge per
///    `(offset, easing)`, matching lowering.
#[test]
fn svg_class_override_button_class_duration_prop_unset_and_keyframe_merge() {
    let tx_design =
        "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n  duration.fast = 150ms\n";
    let tx_after = tx_design.replace("  space.row = 12px\n", "");
    let rm_row = json!({"op": "remove-token", "name": "space.row"});

    let svg_design = "forma t\n\ntheme\n  ink = #111111\n  fill.ink = #222222\n";
    let svg_after = svg_design.replace("  fill.ink = #222222\n", "");
    let rm_fill = json!({"op": "remove-token", "name": "fill.ink"});

    // 1. Overridden SVG class strips consumed `class` before SVG validation.
    let overridden_svg = "use Card from \"@acme/reading\"\nstyle Plain\n  fill = \"#000000\"\ncomponent App\n  view\n    column\n      svg width=40 height=40\n        rect class=Plain fill=\"fill.ink\" width=20 height=20\n      Card()\n";
    same_words(
        &reading("rows-svg-overridden-class"),
        svg_design,
        overridden_svg,
        rm_fill.clone(),
        &svg_after,
    );

    // 2. Non-conditional `button "Go" class=Moved` (sole use) judges transform.
    for (tag, btn) in [
        ("rows-tx-btn-class-plain", "button \"Go\" class=Moved"),
        (
            "rows-tx-btn-class-auto",
            "button \"Go\" appearance=\"auto\" class=Moved",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  view\n    column\n      {btn}\n      Card()\n"
        );
        same_words(
            &reading(tag),
            tx_design,
            &contract,
            rm_row.clone(),
            &tx_after,
        );
    }

    // 3. Component duration prop on native button animation longhands.
    let prop_duration = "use Card from \"@acme/reading\"\nkeyframes fade\n  from opacity=0\n  to opacity=1\ncomponent App\n  view\n    column\n      Btn(d=\"duration.fast\")\n      Card()\ncomponent Btn\n  props\n    d: string\n  view\n    button \"Go\" appearance=\"auto\" animation-name=\"fade\" animation-duration=d transform=\"translate(space.row)\"\n";
    same_words(
        &reading("rows-tx-component-duration-prop"),
        tx_design,
        prop_duration,
        rm_row.clone(),
        &tx_after,
    );

    // 4. CSS `unset` on `animation` and `-exact-exit-animation`.
    for (tag, body) in [
        (
            "rows-tx-view-anim-unset",
            "view animation=\"unset\" transform=\"translate(space.row)\"",
        ),
        (
            "rows-tx-btn-exit-anim-unset",
            "button \"Go\" appearance=\"auto\" -exact-exit-animation=\"unset\" transform=\"translate(space.row)\"",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      {body}\n      Card()\n"
        );
        same_words(&reading(tag), tx_design, &contract, rm_row.clone(), &tx_after);
    }

    // 5. Overwritten spatial rotation in `keyframes` merges last-wins per `(offset, easing)`.
    let merged_kf = "use Card from \"@acme/reading\"\nkeyframes spin\n  from rotate=\"10deg x\"\n  from rotate=\"10deg\"\n  to rotate=\"20deg\"\ncomponent App\n  view\n    column\n      svg width=40 height=40\n        rect animation=\"spin 1s\" fill=\"fill.ink\" width=20 height=20\n      Card()\n";
    same_words(
        &reading("rows-svg-keyframe-rotate-merge"),
        svg_design,
        merged_kf,
        rm_fill,
        &svg_after,
    );
}

/// Unrelated token edits and single-row breaking edits both skip thousands of
/// distinct transforms in O(1) via `Rows`'s word and place indices, and deeply
/// nested guards across non-shadowing binding frames stay O(G + S).
#[test]
fn unrelated_edit_skips_thousands_of_transforms_and_nested_guards_stay_linear() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let dir = reading("rows-tx-o1-unrelated");
    let mut views = String::new();
    for i in 0..4_000 {
        views.push_str(&format!("      view transform=\"scale(1.{i:04})\"\n"));
    }
    views.push_str("      view color=\"ink\"\n");
    std::fs::write(dir.join("app.forma"), design).unwrap();
    std::fs::write(
        dir.join("app.contract"),
        format!("component App\n  view\n    column\n{views}"),
    )
    .unwrap();
    let retained = contract::retention_build(&dir.join("app.contract"), None);
    assert_eq!(retained.rows.len(), 4_001);
    let before = exact_forma::parse(design).unwrap();
    let after_ok = exact_forma::parse(&design.replace("ink = #111111", "ink = #222222")).unwrap();
    let folded_ok =
        exact_forma::check_design(after_ok.clone(), &contract_lower::forma_vocab()).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..50 {
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["ink"],
            &folded_ok.design,
            &folded_ok,
            || Some(before.clone()),
            &[],
            &[],
        );
        assert!(broken.is_empty());
    }
    let ok_per_call = start.elapsed() / 50;
    assert!(
        ok_per_call < std::time::Duration::from_millis(20),
        "4,000 transforms unrelated edit too slow: {ok_per_call:?}/call"
    );

    let after_bad = exact_forma::parse(&design.replace("ink = #111111", "ink = 8px")).unwrap();
    let folded_bad =
        exact_forma::check_design(after_bad.clone(), &contract_lower::forma_vocab()).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..50 {
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["ink"],
            &folded_bad.design,
            &folded_bad,
            || Some(before.clone()),
            &[],
            &[],
        );
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].error.id, "forma-kind");
    }
    let bad_per_call = start.elapsed() / 50;
    assert!(
        bad_per_call < std::time::Duration::from_millis(20),
        "4,000 transforms breaking edit too slow: {bad_per_call:?}/call"
    );
    eprintln!("4,000 transforms ink edit: ok={ok_per_call:?}/call, breaking={bad_per_call:?}/call");
    let _ = std::fs::remove_dir_all(&dir);

    // 50 nested guarded `if`s + 50 nested non-shadowing `for` binding frames
    // exercise `guard_chain_matches` in O(G + S) without re-walking guards per frame.
    let mut nested = String::from(
        "use Card from \"@acme/reading\"\ncomponent App\n  state xs = [1]\n  view\n    column\n      for n in [1] key=n\n        Guarded(n=n, xs=xs)\n      Card()\ncomponent Guarded\n  props\n    n: number\n    xs: number[]\n  derive label = n == 1 ? \"Go\" : \"\"\n  view\n    column\n",
    );
    for d in 0..50 {
        let indent = "  ".repeat(d + 3);
        nested.push_str(&format!("{indent}if label != \"\"\n"));
    }
    for d in 0..50 {
        let indent = "  ".repeat(d + 53);
        nested.push_str(&format!("{indent}for k{d} in xs key=k{d}\n"));
    }
    let leaf = "  ".repeat(103);
    nested.push_str(&format!(
        "{leaf}button appearance=\"auto\" aria-label=label transform=\"translate(space.row)\"\n{leaf}  image \"symbol:add\"\n"
    ));
    same_words(
        &reading("rows-tx-nested-guards"),
        design,
        &nested,
        json!({"op": "remove-token", "name": "space.row"}),
        &design.replace("  space.row = 12px\n", ""),
    );

    // Shadowing `n` cancels the outer guard on `derive label` so the failing
    // inner native button agrees across held and settled timings.
    let shadowed = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      for n in [1] key=n\n        Item(n=n, omitted=\"\", tx=\"none\")\n          for n in [0] key=n\n            Item(n=n, omitted=\"hidden\", tx=\"translate(space.row)\")\n      Card()\ncomponent Item\n  props\n    n: number\n    omitted: string\n    tx: string\n  slot\n  derive label = n == 1 ? \"Add\" : \"\"\n  view\n    if label != omitted\n      button appearance=\"auto\" aria-label=label transform=tx\n        image \"symbol:add\"\n      children\n";
    assert_held_and_settled_accept(
        "rows-tx-shadowed-guard",
        design,
        shadowed,
        "lower-button-content",
        json!({"op": "remove-token", "name": "space.row"}),
    );
}

/// Round 9 regression coverage:
/// 1. Unconditional `class=Moved` on `audio` (with and without `controls`) and
///    `video` judges `Moved`'s box `transform`.
/// 2. Plain judged box `transform` stays out of `uses_left` so `forma serve`
///    refuses `remove-token` in O(1) via `first_failing` even alongside 2,000
///    unrelated literal transforms, and matches pre-row diagnostic precedence
///    when `padding` precedes `transform` on the same element.
/// 3. Invalid `keyframes` declarations and invalid native button control attrs
///    (`checked=true`) set `left = true` consistently across held and settled.
/// 4. A token named `scale` skips CSS `scale(...)` function calls in `by_word`.
#[test]
fn audio_class_fast_refusal_invalid_keyframes_control_attrs_and_scale_token() {
    let design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n  scale = 2\n";
    let after = design.replace("  space.row = 12px\n", "");
    let rm_row = json!({"op": "remove-token", "name": "space.row"});

    // 1. Plain `class=Moved` on `audio` and `video` judges `transform`.
    for (tag, elem) in [
        (
            "rows-tx-audio-controls-class",
            "audio \"https://example.com/a.mp3\" controls=true class=Moved",
        ),
        (
            "rows-tx-audio-plain-class",
            "audio \"https://example.com/a.mp3\" class=Moved",
        ),
        (
            "rows-tx-video-class",
            "video \"https://example.com/v.mp4\" class=Moved",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  view\n    column\n      {elem}\n      Card()\n"
        );
        same_words(&reading(tag), design, &contract, rm_row.clone(), &after);
    }

    // 2a. Same-element precedence: `padding="space.row"` before `transform="translate(space.row)"`
    // refuses at `transform` (`nodes.rs`'s pre-row `box_transform::lower`), matching `contract build`.
    let same_elem = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view padding=\"space.row\" transform=\"translate(space.row)\"\n      Card()\n";
    same_words(
        &reading("rows-tx-pre-row-precedence"),
        design,
        same_elem,
        rm_row.clone(),
        &after,
    );

    // 2b. Fast O(1) `forma serve` refusal across 2,000 unrelated literal transforms:
    // `space.row` is NOT in `retained.left.words`, so `forma_scrub` answers from
    // `rows::first_failing` without walking all 2,000 elements.
    let dir = reading("rows-tx-serve-fast-2000");
    let mut views = String::new();
    for i in 0..2_000 {
        views.push_str(&format!("      view transform=\"scale(1.{i:04})\"\n"));
    }
    views.push_str("      view transform=\"translate(space.row)\"\n");
    views.push_str("      Card()\n");
    let big_contract =
        format!("use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n{views}");
    std::fs::write(dir.join("app.forma"), design).unwrap();
    std::fs::write(dir.join("app.contract"), &big_contract).unwrap();
    let retained = contract::retention_build(&dir.join("app.contract"), None);
    let after_d = exact_forma::parse(&after).unwrap();
    let after_folded = exact_forma::check_design(after_d, &contract_lower::forma_vocab()).unwrap();
    assert!(
        !retained.left.reaches(&["space.row"], &after_folded),
        "judged literal box transform must not fall into uses_left"
    );
    let start = std::time::Instant::now();
    let mut first_diag = None;
    for _ in 0..50 {
        first_diag = contract_lower::rows::first_failing(
            &retained.rows,
            &["space.row"],
            &after_folded.design,
            &after_folded,
            &[],
            &[],
        );
    }
    let first_per_call = start.elapsed() / 50;
    let first_diag = first_diag.expect("first_failing must catch box transform directly");
    assert!(
        first_per_call < std::time::Duration::from_millis(5),
        "first_failing scanned unrelated transforms: {first_per_call:?}/call"
    );
    eprintln!("2,000 transforms `rows::first_failing`: {first_per_call:?}/call");
    // 4. Editing a token named `scale` touches 0 of the 2,000 `scale(1.xxxx)` rows.
    let scale_after = exact_forma::parse(&design.replace("scale = 2", "scale = 3")).unwrap();
    let scale_folded =
        exact_forma::check_design(scale_after.clone(), &contract_lower::forma_vocab()).unwrap();
    let before_d = exact_forma::parse(design).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..50 {
        let broken = contract_lower::rows::check(
            &retained.rows,
            &["scale"],
            &scale_folded.design,
            &scale_folded,
            || Some(before_d.clone()),
            &[],
            &[],
        );
        assert!(broken.is_empty());
    }
    let scale_per_call = start.elapsed() / 50;
    assert!(
        scale_per_call < std::time::Duration::from_millis(5),
        "token named `scale` scanned literal `scale(...)` calls: {scale_per_call:?}/call"
    );
    eprintln!("2,000 scale(...) rows, `scale` token edit: {scale_per_call:?}/call");

    std::fs::write(dir.join("app.forma"), &after).unwrap();
    let built_after = contract::compile_path(&dir.join("app.contract")).unwrap_err();
    std::fs::write(dir.join("app.forma"), design).unwrap();

    let mut s = Serve::start(&dir, &[]);
    let ink = json!({"method": "propose", "ops": [{"op": "set-token", "name": "ink", "value": "#444444"}]});
    let mut settled = false;
    for _ in 0..400 {
        if s.ask(ink.clone()).0["ok"]["class"] == "live" {
            settled = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(settled, "2,000-transform baseline never settled");
    let start = std::time::Instant::now();
    let w = transaction(&mut s, &dir, rm_row.clone());
    let serve_elapsed = start.elapsed();
    drop(s);
    eprintln!("2,000 transforms `forma serve` refusal: {serve_elapsed:?}");
    let d = &w["error"]["diagnostics"][0];
    assert_eq!(d["id"], built_after.id, "{w}");
    assert_eq!(d["message"], built_after.message, "{w}");
    assert_eq!(d["line"], built_after.span.line, "{w}");
    assert_eq!(d["col"], built_after.span.col, "{w}");
    assert_eq!(first_diag.error.id, built_after.id);
    assert_eq!(first_diag.error.message, built_after.message);
    assert_eq!(first_diag.error.span, built_after.span);
    let _ = std::fs::remove_dir_all(&dir);

    // 3a. Invalid `keyframes` declaration leaves referencing button & view to the build.
    for (tag, elem) in [
        (
            "rows-tx-invalid-kf-button",
            "button \"Go\" appearance=\"auto\" animation=\"bad 1s\" transform=\"translate(space.row)\"",
        ),
        (
            "rows-tx-invalid-kf-view",
            "view animation=\"bad 1s\" transform=\"translate(space.row)\"",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\nkeyframes bad\n  from opacity=\"bogus\"\ncomponent App\n  view\n    column\n      {elem}\n      Card()\n"
        );
        assert_held_and_settled_accept(tag, design, &contract, "lower-keyframes", rm_row.clone());
    }

    // 3b. Invalid control attribute (`checked=true`) on native button leaves transform to the build.
    let bad_control = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      button \"Go\" appearance=\"auto\" checked=true transform=\"translate(space.row)\"\n      Card()\n";
    assert_held_and_settled_accept(
        "rows-tx-native-btn-checked",
        design,
        bad_control,
        "lower-attr-tag",
        rm_row,
    );
}

/// Round 10 regression coverage:
/// 1. Unary `-infinity` inside `max(...)` indexes `infinity` (matching
///    `exact_kernel::style::theme::math_with`) so adding token `infinity = 8px`
///    is refused with `contract build`'s exact diagnostic.
/// 2. Grouped-list `yielding` applies only to the grouped row node itself, so
///    descendant `view class=Moved` and `button "Go" class=Moved` inside
///    `section { row { ... } }` still judge `Moved`'s box `transform`.
#[test]
fn unary_minus_math_constant_and_grouped_row_descendant_class_match_build() {
    let base_design = "forma t\n\ntheme\n  ink = #111111\n  space.row = 12px\n";
    let with_inf = format!("{base_design}  infinity = 8px\n");
    let inf_contract = "use Card from \"@acme/reading\"\ncomponent App\n  view\n    column\n      view transform=\"translate(max(1px, -infinity * 1px))\"\n      Card()\n";
    same_words(
        &reading("rows-tx-neg-infinity"),
        base_design,
        inf_contract,
        json!({"op": "add-token", "name": "infinity", "value": "8px"}),
        &with_inf,
    );

    let removed = base_design.replace("  space.row = 12px\n", "");
    let rm_row = json!({"op": "remove-token", "name": "space.row"});
    for (tag, body) in [
        ("rows-tx-grouped-desc-view", "            view class=Moved"),
        (
            "rows-tx-grouped-desc-col-view",
            "            column\n              view class=Moved",
        ),
        (
            "rows-tx-grouped-desc-col-btn",
            "            column\n              button \"Go\" class=Moved",
        ),
    ] {
        let contract = format!(
            "use Card from \"@acme/reading\"\nstyle Moved\n  transform = \"translate(space.row)\"\ncomponent App\n  view\n    column\n      list appearance=\"auto\" listStyle=\"grouped\"\n        section\n          row\n{body}\n      Card()\n"
        );
        same_words(
            &reading(tag),
            base_design,
            &contract,
            rm_row.clone(),
            &removed,
        );
    }
}
