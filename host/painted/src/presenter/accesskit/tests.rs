use super::*;
use crate::presenter::PainterChoice;
use ::accesskit::{ActionRequest, TextPosition, TextSelection};

fn window(source: &str) -> Presenter<()> {
    let (p, warning) = Presenter::boot_with(
        &crate::test_plan(source),
        (),
        (320., 240.),
        1.,
        Default::default(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(warning.is_none(), "{warning:?}");
    p
}

fn update(tree: &mut WindowTree, p: &mut Presenter<()>) -> Option<TreeUpdate> {
    let (update, changed) = tree.update(p, "Editor", (320., 240.), 1., false, |_| false);
    changed.then_some(update)
}

fn request(action: Action, target_node: NodeId, data: Option<ActionData>) -> ActionRequest {
    ActionRequest {
        action,
        target_node,
        data,
        target_tree: TreeId::ROOT,
    }
}

#[test]
fn focus_click_and_caret_requests_address_the_published_controls() {
    let mut p = window(
        r#"component Editor
  state status = "Ready"
  action save
    status = "Saved"
  view
    column
      button "Save" press=save
      input aria-label="Draft" value="A😀Z"
      box tabindex=0 aria-label="Preview" height=30
      text status
"#,
    );
    let mut tree = WindowTree::default();
    let first = update(&mut tree, &mut p).unwrap();
    let root = &first.nodes.iter().find(|(id, _)| *id == ROOT).unwrap().1;
    assert_eq!(first.focus, ROOT);
    assert!(!root.supports_action(Action::Focus));
    let named = |name| {
        first
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap()
            .0
    };
    let (save, field) = (named("Save"), named("Draft"));
    tree.action(&mut p, request(Action::Focus, save, None), 40.);
    assert_eq!(update(&mut tree, &mut p).unwrap().focus, save);
    tree.action(&mut p, request(Action::Click, save, None), 40.);
    let changed = update(&mut tree, &mut p).unwrap();
    assert!(changed
        .nodes
        .iter()
        .any(|(_, n)| n.label() == Some("Saved")));
    tree.action(&mut p, request(Action::Focus, field, None), 40.);
    assert_eq!(update(&mut tree, &mut p).unwrap().focus, field);
    let run = first
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextRun && n.value() == Some("A😀Z"))
        .unwrap()
        .0;
    // Two AccessKit graphemes in this run span three UTF-16 units in the editor.
    let caret = TextPosition {
        node: run,
        character_index: 2,
    };
    let selection = TextSelection {
        anchor: caret,
        focus: caret,
    };
    tree.action(
        &mut p,
        request(
            Action::SetTextSelection,
            field,
            Some(ActionData::SetTextSelection(selection)),
        ),
        40.,
    );
    let changed = update(&mut tree, &mut p).unwrap();
    let node = &changed.nodes.iter().find(|(id, _)| *id == field).unwrap().1;
    assert_eq!(node.value(), Some("A😀Z"));
    assert_eq!(node.text_selection(), Some(&selection));
    assert_eq!(p.access_selection(field.0 as i32).unwrap().start, 3);
    assert!(update(&mut tree, &mut p).is_none());
    p.key_down("Tab", 1.);
    let preview = named("Preview");
    assert_eq!(update(&mut tree, &mut p).unwrap().focus, preview);
    let preview = &first.nodes.iter().find(|(id, _)| *id == preview).unwrap().1;
    assert!(preview.supports_action(Action::Focus));
    assert!(!preview.supports_action(Action::Click));
}

#[test]
fn status_alert_and_explicit_live_settings_reach_both_desktop_adapters() {
    let mut p = window(
        r#"component App
  view
    column
      text "Status" role="status"
      text "Alert" role="alert"
      text "Slow alert" role="alert" aria-live="polite"
      text "Explicit" aria-live="assertive"
      text "Ordinary"
      column aria-live="assertive" aria-label="Updates"
        column aria-live="off"
          text "Muted"
          text "Resumed" role="status"
      text role="status"
        text "Items"
        text "Inline muted" aria-live="off"
"#,
    );
    let frame = p.display_frame().unwrap();
    p.display_complete(&frame);
    let first = update(&mut WindowTree::default(), &mut p).unwrap();
    use ::accesskit::Live;
    for (name, expected) in [
        ("Status", Some(Live::Polite)),
        ("Alert", Some(Live::Assertive)),
        ("Slow alert", Some(Live::Polite)),
        ("Explicit", Some(Live::Assertive)),
        ("Ordinary", None),
        ("Muted", Some(Live::Off)),
        ("Inline muted", Some(Live::Off)),
        ("Resumed", Some(Live::Polite)),
    ] {
        let node = &first
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(name))
            .unwrap()
            .1;
        assert_eq!(node.live(), expected, "{name}");
    }
}

#[test]
fn visibility_hidden_controls_are_omitted_and_reject_stale_set_value() {
    let mut p = window(
        r#"component App
  state hide = false
  state text = "init"
  state level = 30
  action edit(value: string)
    text = value
  action slide(value: number)
    level = value
  action conceal
    hide = true
  view
    column
      button "Conceal" press=conceal
      input aria-label="Always hidden" value="no" visibility="hidden"
      input aria-label="Draft" value=text input=edit visibility=(hide ? "hidden" : "visible")
      input type="range" min=0 max=100 step=10 value=level input=slide aria-label="Level" visibility=(hide ? "hidden" : "visible")
"#,
    );
    let mut tree = WindowTree::default();
    let first = update(&mut tree, &mut p).unwrap();
    assert!(
        !first
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Always hidden")),
        "visibility:hidden input must not appear in AccessKit tree"
    );
    let named = |name| {
        first
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap()
            .0
    };
    let (conceal, draft, level) = (named("Conceal"), named("Draft"), named("Level"));

    // Hide the controls without syncing the AccessKit tree yet.
    tree.action(&mut p, request(Action::Click, conceal, None), 40.);
    let focus_before = p.focus();

    // Stale AT actions must not focus or edit the now-hidden controls.
    tree.action(
        &mut p,
        request(
            Action::SetValue,
            draft,
            Some(ActionData::Value("mutated".into())),
        ),
        40.,
    );
    tree.action(
        &mut p,
        request(Action::SetValue, level, Some(ActionData::NumericValue(80.))),
        40.,
    );
    tree.action(&mut p, request(Action::Increment, level, None), 40.);

    assert_eq!(p.focus(), focus_before);
    assert_eq!(
        p.host().runner().slot("text"),
        Some(&exact_runner::Value::str("init"))
    );
    assert_eq!(
        p.host().runner().slot("level"),
        Some(&exact_runner::Value::Number(30.0))
    );
}

#[test]
fn show_context_menu_request_dispatches_bare_contextmenu_without_pointer_state() {
    let mut p = window(
        r##"component App
  state log = "none"
  action opened(e: PointerEvent)
    log = `${round(e.clientX)},${round(e.clientY)}@${e.offsetX},${e.offsetY}|${e.button}:${e.buttons}:${e.pressure}|${e.pointerType}#${e.pointerId}|${e.shiftKey}`
  view
    column padding="40px 24px"
      column contextmenu=opened width=200 height=80
        text "Message body"
"##,
    );
    p.serve_overlays();
    p.frame();
    let mut tree = WindowTree::default();
    let first = update(&mut tree, &mut p).unwrap();
    let msg = first
        .nodes
        .iter()
        .find(|(_, n)| {
            n.label() == Some("Message body") && n.supports_action(Action::ShowContextMenu)
        })
        .expect("node supporting ShowContextMenu")
        .0;

    p.hold_modifier("ShiftLeft", true);
    tree.action(&mut p, request(Action::ShowContextMenu, msg, None), 40.);
    p.hold_modifier("ShiftLeft", false);

    assert_eq!(
        p.host().runner().slot("log"),
        Some(&exact_runner::Value::str("0,0@0,0|0:0:0|mouse#1|false"))
    );
}

#[test]
fn aria_mixed_multiselectable_readonly_and_roledescription_reach_accesskit() {
    let mut p = window(
        r#"component App
  view
    column padding="16px" gap="8px"
      button "Select all" role="checkbox" aria-checked="mixed" aria-readonly=true width=160 height=32
      column role="listbox" aria-label="Fruits" aria-multiselectable=true width=160 height=60
        text "Apple" role="option" aria-selected=true
      box role="slider" aria-label="Locked" aria-valuemin=0 aria-valuemax=100 aria-valuenow=40 aria-readonly=true width=160 height=20
      section aria-label="Intro" aria-roledescription="slide" width=160 height=40
        text "Hello"
"#,
    );
    p.frame();
    let mut tree = WindowTree::default();
    let first = update(&mut tree, &mut p).unwrap();
    let find = |label: &str| {
        first
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .map(|(_, n)| n)
            .unwrap_or_else(|| panic!("missing node `{label}` in {:?}", first.nodes))
    };
    let cb = find("Select all");
    assert_eq!(cb.toggled(), Some(::accesskit::Toggled::Mixed));
    assert!(cb.is_read_only());

    let lb = find("Fruits");
    assert_eq!(lb.role(), ::accesskit::Role::ListBox);
    assert!(lb.is_multiselectable());

    let slider = find("Locked");
    assert!(slider.is_read_only());
    assert!(!slider.supports_action(Action::Increment));
    assert!(!slider.supports_action(Action::Decrement));

    let sec = find("Intro");
    assert_eq!(sec.role_description(), Some("slide"));
}
