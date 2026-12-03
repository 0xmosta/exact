use exact_terminal::host::{Host, Mode};
use exact_terminal::vt::Vt;

#[test]
fn a_nested_list_has_no_block_margins() {
    let plan = contract::compile_terminal(
        r#"component App
  view
    column
      text "before"
      ul
        li
          text "outer"
          ul
            li "inner"
        li "second"
      text "after"
"#,
    )
    .unwrap();
    let mut host = Host::boot(plan, (), Mode::Fullscreen, 40, 16).unwrap();
    let mut vt = Vt::new(&mut host);
    vt.render(&mut host);
    assert_eq!(
        vt.text(false).trim_end(),
        "before\n\n   • outer\n        ◦ inner\n   • second\n\nafter"
    );
}

#[test]
fn a_popover_item_counts_while_open() {
    let plan = contract::compile_terminal(
        r#"component App
  view
    column
      button commandfor="m" command="toggle-popover" testId="open"
        text "open"
      ol
        li "menu" popover="auto" id="m"
        li "first"
        li "second"
"#,
    )
    .unwrap();
    let mut host = Host::boot(plan, (), Mode::Fullscreen, 40, 12).unwrap();
    let mut vt = Vt::new(&mut host);
    let button = host.by_test_id("open").unwrap();
    let closed = "                  open\n\n  1. first\n  2. second";
    vt.render(&mut host);
    assert_eq!(vt.text(false).trim_end(), closed);
    host.press(button);
    vt.render(&mut host);
    assert_eq!(
        vt.text(false).trim_end(),
        "                  open\nmenu\n  2. first\n  3. second"
    );
    host.press(button);
    vt.render(&mut host);
    assert_eq!(vt.text(false).trim_end(), closed);
}
