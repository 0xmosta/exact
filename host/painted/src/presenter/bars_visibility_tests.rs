use super::*;

#[test]
fn an_unseen_header_button_has_no_top_bar_target_until_shown() {
    let source = r#"routes nav
  home "/"
component App
  state hidden = true
  state edits = 0
  action toggle
    hidden = !hidden
  action edit
    edits = edits + 1
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=`${e.id}`
          header
            button "Edit" press=edit testId="edit" visibility=(hidden ? "hidden" : "visible")
          button "Toggle edit" press=toggle testId="toggle"
          text `Edits ${edits}` testId="count"
"#;
    let (mut p, _) = barred(source);
    let edit = id(&p, "edit");
    let top = p
        .read_bars()
        .0
        .expect("an untitled header is still the top bar");
    assert!(top.leading.is_empty() && top.trailing.is_empty());
    assert!(
        p.bars().0.unwrap().targets.is_empty(),
        "the unseen button is no target"
    );
    assert!(tap(&mut p, "edit").is_err());

    tap(&mut p, "toggle").unwrap();
    let top = p.read_bars().0.unwrap();
    assert!(top.leading.is_empty());
    assert_eq!(
        top.trailing
            .iter()
            .map(|button| button.node)
            .collect::<Vec<_>>(),
        [edit]
    );
    let top = p.bars().0.unwrap();
    assert_eq!(top.targets.len(), 1);
    assert!(matches!(top.targets[0].what, What::Item(id) if id == edit));
    tap(&mut p, "edit").unwrap();
    assert_eq!(text(&p, "count"), "Edits 1");
}
