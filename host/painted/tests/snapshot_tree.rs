//! Snapshot tree emission tests for Android widget rendering.
use exact_painted::snapshot::{render, Entry};
use serde_json::{json, Value};

fn compile_widget(kind: &str, src: &str, preview: Value) -> Vec<u8> {
    let widget = contract::Widget {
        requires_secrets: false,
        kind: kind.into(),
        title: None,
        description: None,
        families: vec!["systemMedium".into()],
        watch_families: vec![],
        component: "Card".into(),
        props: "Props".into(),
        refresh: "refresh".into(),
        preview,
        configuration: None,
    };
    contract::snapshot::compile(src, &widget).unwrap().encode()
}

fn render_envelope(plan: &[u8], kind: &str, size: (f32, f32)) -> Value {
    let entry = Entry {
        plan,
        kind,
        props: None,
        configuration: None,
    };
    let text = render(entry, || (), std::path::Path::new("."), &[size], 0.0, 1.0).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn box_paint_emits_gradients_elliptical_radii_styled_borders_and_clip_path() {
    let src = r#"shape Props
  title: string
component Card
  props
    title: string
  view
    column gap=6
      view width=100 height=40 background-image="linear-gradient(90deg, #ff0000, #0000ff)" border-top-left-radius=12 border-bottom-right-radius=4 border="2px dashed #112233"
      view width=60 height=40 background-image="radial-gradient(circle at center, #00ff00, transparent)" clip-path="polygon(50% 0%, 100% 100%, 0% 100%)"
      view width=60 height=20 background-image="linear-gradient(180deg, AccentColor, transparent)" border="1px dotted #445566" border-radius=8
"#;
    let plan = compile_widget("paint", src, json!({"title": "ok"}));
    let envelope = render_envelope(&plan, "paint", (200.0, 200.0));
    let root = &envelope["sizes"][0]["root"];
    let children = root["children"].as_array().unwrap();
    assert_eq!(children.len(), 3);

    // First box: linear gradient, unequal radii, uniform dashed border.
    let first = &children[0];
    assert!(first.get("picture").is_none(), "no refusal tag: {first}");
    let grads = first["gradients"].as_array().unwrap();
    assert_eq!(grads[0]["kind"], "linear");
    assert_eq!(grads[0]["stops"].as_array().unwrap().len(), 2);
    let radii = first["radii"].as_array().unwrap();
    assert_eq!(radii[0][0], 12.0);
    assert_eq!(radii[2][0], 4.0);
    assert_eq!(first["border"]["style"], "dashed");
    assert_eq!(first["border"]["width"], 2.0);

    // Second box: radial gradient and resolved clipPath triangle.
    let second = &children[1];
    assert_eq!(second["gradients"][0]["kind"], "radial");
    let ops = second["clipPath"]["ops"].as_array().unwrap();
    assert!(ops.len() >= 4, "{second}");
    assert_eq!(ops[0][0], "M");

    // Third box: role-color gradient and uniform dotted border.
    let third = &children[2];
    assert_eq!(third["gradients"][0]["kind"], "linear");
    assert!(third["gradients"][0]["stops"][0]["color"]["m"].is_number());
    assert_eq!(third["border"]["style"], "dotted");
    assert_eq!(third["border"]["width"], 1.0);
    assert_eq!(third["radius"], 8.0);
}

#[test]
fn symbols_progress_modes_text_decorations_families_and_privacy_are_emitted() {
    let src = r#"shape Props
  title: string
component Card
  props
    title: string
  view
    column gap=4 data-privacy="public"
      image "symbol:star" width=24 height=24 color="AccentColor"
      image "assets/cover.png" width=40 height=30 border-radius="50%" object-fit="cover"
      progress aria-label="Busy"
      progress value=0.6 max=1 width=40 height=40 border-radius="50%" aria-label="Ring"
      progress start=1787914800000 end=1787915400000 aria-label="Interval"
      text title font-family="monospace" text-decoration="underline line-through" letter-spacing=2
"#;
    let plan = compile_widget("rich", src, json!({"title": "Code"}));
    let envelope = render_envelope(&plan, "rich", (200.0, 200.0));
    let root = &envelope["sizes"][0]["root"];
    assert_eq!(root["privacy"], "public", "{root}");
    let children = root["children"].as_array().unwrap();

    // Symbol image with resolved Material vector paths.
    let sym = &children[0]["image"];
    assert_eq!(sym["src"], "symbol:star");
    assert!(
        sym["symbol"]["paths"]
            .as_array()
            .is_some_and(|p| !p.is_empty()),
        "{sym}"
    );
    assert!(sym["color"].get("m").is_some(), "{sym}");

    // Raster image with content box, position, and elliptical content radii.
    let raster = &children[1]["image"];
    assert_eq!(raster["src"], "assets/cover.png");
    assert_eq!(raster["fit"], "cover");
    assert!(raster["contentRadii"].as_array().is_some(), "{raster}");

    // Indeterminate, circular ring, and interval progress modes.
    assert_eq!(children[2]["progress"]["indeterminate"], true);
    assert_eq!(children[3]["progress"]["circular"], true);
    assert_eq!(children[4]["progress"]["start"], 1_787_914_800_000.0);
    assert_eq!(children[4]["progress"]["end"], 1_787_915_400_000.0);

    // Monospace text with underline, strikethrough and letter-spacing.
    let run = &children[5]["lines"][0]["runs"][0];
    assert_eq!(run["family"], "monospace");
    assert_eq!(run["underline"], true);
    assert_eq!(run["strike"], true);
    assert_eq!(run["letterSpacing"], 2.0);
}

#[test]
fn serif_time_alignment_clip_opacity_and_app_id_are_emitted() {
    let src = r#"shape Props
  at: number
component Card
  props
    at: number
  view
    column gap=4 opacity=0.6 overflow="hidden"
      time datetime=at format="countdown" text-align="end" font-family="serif"
      column text-decoration="underline"
        text "Inherited" font-family="serif"
"#;
    let mut decoded = {
        let widget = contract::Widget {
            requires_secrets: false,
            kind: "time".into(),
            title: None,
            description: None,
            families: vec!["systemMedium".into()],
            watch_families: vec![],
            component: "Card".into(),
            props: "Props".into(),
            refresh: "refresh".into(),
            preview: json!({"at": 60_000.0}),
            configuration: None,
        };
        contract::snapshot::compile(src, &widget).unwrap()
    };
    decoded.app_id = "dev.exact.test".into();
    let plan = decoded.encode();
    let envelope = render_envelope(&plan, "time", (200.0, 200.0));
    assert_eq!(envelope["appId"], "dev.exact.test");
    let root = &envelope["sizes"][0]["root"];
    assert_eq!(root["clip"], true);
    assert_eq!(root["opacity"], 0.6);
    let children = root["children"].as_array().unwrap();
    assert_eq!(children[0]["time"]["align"], "end");
    assert_eq!(children[0]["time"]["format"], "countdown");
    let run = &children[1]["children"][0]["lines"][0]["runs"][0];
    assert_eq!(run["family"], "serif");
    assert_eq!(run["underline"], true);
}

#[test]
fn accessibility_hidden_heading_linear_role_gradient_and_nonlinear_object_position() {
    let src = r#"shape Props
  title: string
component Card
  props
    title: string
  view
    column gap=4
      text title role="heading" aria-level=2
      text "Decorative" aria-hidden=true
      view width=80 height=20 background-image="linear-gradient(in srgb-linear, AccentColor, #0000ff)"
      image "assets/cover.png" width=80 height=40 object-fit="contain" object-position="min(100%, 10px) 50%"
"#;
    let plan = compile_widget("a11y", src, json!({"title": "Updates"}));
    let envelope = render_envelope(&plan, "a11y", (200.0, 200.0));
    let children = envelope["sizes"][0]["root"]["children"].as_array().unwrap();
    assert_eq!(children[0]["heading"], 2, "{}", children[0]);
    assert_eq!(children[1]["hidden"], true, "{}", children[1]);
    assert_eq!(
        children[2]["gradients"][0]["srgbLinear"], true,
        "{}",
        children[2]
    );
    let pos_expr = children[3]["image"]["posExpr"].as_array().unwrap();
    assert_eq!(pos_expr[0], "min(100%, 10px)", "{}", children[3]);
    assert!(pos_expr[1].is_null(), "{}", children[3]);
}

#[test]
fn read_confined_refuses_symlinks_at_root_intermediate_and_leaf_and_enforces_cap() {
    use exact_painted::snapshot::read_confined;
    let tmp = std::env::temp_dir().join(format!("exact-confined-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let root = tmp.join("root");
    let sub = root.join("sub");
    let outside = tmp.join("outside");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(sub.join("ok.bin"), b"hello").unwrap();
    std::fs::write(outside.join("secret.bin"), b"secret").unwrap();

    assert_eq!(
        read_confined(&root, "sub/ok.bin", 64).as_deref(),
        Some(&b"hello"[..])
    );
    assert!(read_confined(&root, "sub/ok.bin", 4).is_none());
    assert!(read_confined(&root, "../outside/secret.bin", 64).is_none());
    std::fs::create_dir_all(root.join(".exact-staging")).unwrap();
    std::fs::write(root.join(".exact-staging/temp.bin"), b"staged").unwrap();
    assert!(read_confined(&root, ".exact-staging/temp.bin", 64).is_none());
    assert!(read_confined(&root, ".EXACT-STAGING/temp.bin", 64).is_none());
    assert!(read_confined(&root, "sub/photo?.png", 64).is_none());
    assert!(read_confined(&root, "sub/CON.png", 64).is_none());
    assert!(read_confined(&root, "sub/CONIN$.png", 64).is_none());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let linked_root = tmp.join("linked-root");
        symlink(&outside, &linked_root).unwrap();
        assert!(read_confined(&linked_root, "secret.bin", 64).is_none());

        let linked_dir = root.join("escape-dir");
        symlink(&outside, &linked_dir).unwrap();
        assert!(read_confined(&root, "escape-dir/secret.bin", 64).is_none());

        let linked_leaf = sub.join("escape.bin");
        symlink(outside.join("secret.bin"), &linked_leaf).unwrap();
        assert!(read_confined(&root, "sub/escape.bin", 64).is_none());
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_privacy_sensitive_and_inline_aria_hidden_cross_the_wire() {
    let src = r#"shape Props
  amount: string
component Card
  props
    amount: string
  view
    column data-privacy="public" gap=4
      text data-privacy="public"
        text "Balance: "
        text amount data-privacy="private"
        text " *" aria-hidden=true
      text "PIN" data-privacy="sensitive"
"#;
    let plan = compile_widget("priv", src, json!({"amount": "$900"}));
    let envelope = render_envelope(&plan, "priv", (200.0, 200.0));
    let root = &envelope["sizes"][0]["root"];
    let children = root["children"].as_array().unwrap();
    let runs = children[0]["lines"][0]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3, "{}", children[0]);
    assert!(runs[0].get("privacy").is_none(), "{}", runs[0]);
    assert_eq!(runs[1]["privacy"], "private", "{}", runs[1]);
    assert_eq!(runs[2]["hidden"], true, "{}", runs[2]);
    assert_eq!(children[1]["privacy"], "sensitive", "{}", children[1]);
}

#[test]
fn cross_run_arabic_ligature_inherits_private_privacy() {
    let src = r#"shape Props
  secret: string
component Card
  props
    secret: string
  view
    column data-privacy="public"
      text data-privacy="public"
        text "ل"
        text secret data-privacy="private"
"#;
    let plan = compile_widget("lig", src, json!({"secret": "ا"}));
    let envelope = render_envelope(&plan, "lig", (200.0, 200.0));
    let line = &envelope["sizes"][0]["root"]["children"][0]["lines"][0];
    assert_eq!(line["text"], "لا", "{line}");
    let runs = line["runs"].as_array().unwrap();
    assert!(!runs.is_empty(), "{line}");
    // Any run covering the private alef (UTF-16 index 1) — including a single joined lam-alef
    // ligature glyph spanning 0..2 — must carry private privacy so Android redacts it on keyguard.
    let alef_runs: Vec<&Value> = runs
        .iter()
        .filter(|r| r["start"].as_u64().unwrap() < 2 && r["end"].as_u64().unwrap() > 1)
        .collect();
    assert!(!alef_runs.is_empty(), "{line}");
    for r in alef_runs {
        assert_eq!(
            r["privacy"], "private",
            "cross-run ligature covering private text must be private: {line}"
        );
    }
}

#[test]
fn cross_run_arabic_ligature_excludes_aria_hidden_from_spoken() {
    let src = r#"shape Props
  hiddenChar: string
component Card
  props
    hiddenChar: string
  view
    column data-privacy="public"
      text data-privacy="public"
        text "ل"
        text hiddenChar aria-hidden=true
"#;
    let plan = compile_widget("lighid", src, json!({"hiddenChar": "ا"}));
    let envelope = render_envelope(&plan, "lighid", (200.0, 200.0));
    let line = &envelope["sizes"][0]["root"]["children"][0]["lines"][0];
    assert_eq!(line["text"], "لا", "{line}");
    let runs = line["runs"].as_array().unwrap();
    if runs.len() == 1 {
        assert_eq!(runs[0]["start"], 0, "{line}");
        assert_eq!(runs[0]["end"], 2, "{line}");
        assert_eq!(
            runs[0].get("spoken").and_then(Value::as_str),
            Some("ل"),
            "joined lam-alef ligature run must emit spoken=\"ل\" omitting aria-hidden alef: {line}"
        );
    }
    let mut spoken = String::new();
    for r in runs {
        if r.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(s) = r.get("spoken").and_then(Value::as_str) {
            spoken.push_str(s);
        } else {
            let text = line["text"].as_str().unwrap();
            let u16s: Vec<u16> = text.encode_utf16().collect();
            let a = r["start"].as_u64().unwrap() as usize;
            let b = r["end"].as_u64().unwrap() as usize;
            spoken.push_str(&String::from_utf16_lossy(&u16s[a..b]));
        }
    }
    assert_eq!(
        spoken, "ل",
        "TalkBack spoken text must omit aria-hidden alef even across a lam-alef ligature: {line}"
    );
}

#[test]
fn inline_images_inside_text_emit_at_shaped_boxes_with_label_and_privacy() {
    let src = r#"shape Props
  dummy: string
component Card
  props
    dummy: string
  view
    column data-privacy="public"
      text font-size=16 data-privacy="public"
        text "ab"
        image "symbol:star" width=24 height=20 aria-label="Star badge" data-privacy="private"
        text "cd"
"#;
    let plan = compile_widget("inimg", src, json!({"dummy": ""}));
    let envelope = render_envelope(&plan, "inimg", (200.0, 200.0));
    let para = &envelope["sizes"][0]["root"]["children"][0];
    let children = para["children"]
        .as_array()
        .expect("text paragraph with inline image must emit children");
    assert_eq!(children.len(), 1, "{para}");
    let img = &children[0];
    assert_eq!(img["w"], 24.0, "{img}");
    assert_eq!(img["h"], 20.0, "{img}");
    assert!(
        img["x"].as_f64().unwrap() > 0.0,
        "inline image must be placed past leading text 'ab': {img}"
    );
    assert_eq!(img["label"], "Star badge", "{img}");
    assert_eq!(img["privacy"], "private", "{img}");
    assert_eq!(img["image"]["src"], "symbol:star", "{img}");
    let line = &para["lines"][0];
    let runs = line["runs"].as_array().unwrap();
    assert_eq!(
        runs.len(),
        2,
        "runs before and after inline box must stay distinct: {line}"
    );
    let run0_right = runs[0]["x"].as_f64().unwrap() + runs[0]["width"].as_f64().unwrap();
    let run1_x = runs[1]["x"].as_f64().unwrap();
    assert!(
        run1_x - run0_right >= 23.0,
        "runs must preserve the 24dp geometric gap for the inline image: {line} vs {img}"
    );
    assert!(
        run1_x >= img["x"].as_f64().unwrap() + 23.0,
        "trailing text run must start past the 24dp inline image: {line} vs {img}"
    );
    assert_eq!(
        runs[0]["run"], 0,
        "leading run index must precede inline box: {line}"
    );
    assert_eq!(
        img["inlineRun"], 1,
        "inline box must carry its logical run index: {img}"
    );
    assert_eq!(
        runs[1]["run"], 2,
        "trailing run index must follow inline box: {line}"
    );
}
