//! `position: fixed` viewport pinning on the terminal host (LLP 1083.001 D4).
use exact_terminal::host::{Host, Key, Mode};
use exact_terminal::vt::Vt;

#[test]
fn fixed_header_stays_at_viewport_top_while_document_scrolls() {
    let mut lines = String::new();
    for i in 1..=25 {
        lines.push_str(&format!("      text \"row {i:02}\"\n"));
    }
    let source = format!(
        r#"component App
  view
    scroll width="100%" height="100%"
      row position="fixed" top=0 left=0 right=0 height="1lh"
        text "PINNED HEADER"
      column padding-top="1lh"
{lines}"#
    );
    let plan = contract::compile_terminal(&source).unwrap();
    let mut host = Host::boot(plan, (), Mode::Fullscreen, 24, 8).unwrap();
    let mut vt = Vt::new(&mut host);
    vt.render(&mut host);
    let before = vt.text(false);
    assert!(
        before
            .lines()
            .next()
            .is_some_and(|l| l.starts_with("PINNED HEADER")),
        "{before}"
    );
    assert!(before.contains("row 01"), "{before}");

    // Scroll down several rows with PageDown.
    host.person(|h| {
        let _ = h.key(Key::Named("PageDown"));
    });
    vt.render(&mut host);
    let after = vt.text(false);
    assert!(
        after
            .lines()
            .next()
            .is_some_and(|l| l.starts_with("PINNED HEADER")),
        "fixed header remains pinned at row 0 after scrolling:\n{after}"
    );
    assert!(
        !after.contains("row 01"),
        "document body scrolled underneath the fixed header:\n{after}"
    );
}
