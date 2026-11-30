//! `position: fixed` painting, hit-testing, clip escape, and scroll extent on the painted host
//! (LLP 1083.001 D4, expo/exact#2257).
use exact_painted::{presenter::PainterChoice, Presenter};
use std::path::PathBuf;

fn boot(source: &str, viewport: (f32, f32)) -> Presenter<()> {
    let (p, error) = Presenter::boot_with(
        &contract::compile(source).unwrap().encode(),
        (),
        viewport,
        1.,
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/caltrain")),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    p
}

fn id(p: &Presenter<()>, name: &str) -> u32 {
    let key = p.host().kernel().find_by_test_id(name)[0];
    p.host().kernel().node_by_key(key).unwrap().id
}

#[test]
fn fixed_header_stays_pinned_and_hittable_after_document_scroll() {
    let mut p = boot(
        r##"component App
  view
    column width="100%"
      row testId="header" position="fixed" top=0 left=0 right=0 height=56 z-index=10 background-color="#111"
        text "Pinned Header"
      box testId="spacer" height=2000 width="100%"
        box testId="body" margin-top=100 height=40 width=200
"##,
        (400.0, 600.0),
    );
    let header = id(&p, "header");
    let body = id(&p, "body");
    assert_eq!(p.rect_of(header), Some((0.0, 0.0, 400.0, 56.0)));
    assert_eq!(p.rect_of(body), Some((0.0, 100.0, 200.0, 40.0)));
    assert_eq!(p.hit(200.0, 28.0), Some(header));

    // Scroll the document down by 300px.
    p.wheel_at(200.0, 300.0, 0.0, 300.0);
    assert_eq!(
        p.rect_of(header),
        Some((0.0, 0.0, 400.0, 56.0)),
        "fixed header stays at the viewport top after document scroll"
    );
    assert_eq!(
        p.rect_of(body),
        Some((0.0, -200.0, 200.0, 40.0)),
        "document content scrolls underneath"
    );
    assert_eq!(
        p.hit(200.0, 28.0),
        Some(header),
        "fixed header remains the hit target at the viewport top"
    );
}

#[test]
fn fixed_fab_inside_scroll_escapes_clip_and_does_not_enlarge_content_size() {
    let mut p = boot(
        r##"component App
  view
    column width=400 height=600
      scroll testId="scroller" width=300 height=200
        box width=300 height=800
          box testId="fab" position="fixed" right=16 bottom=16 width=48 height=48 background-color="#06f"
"##,
        (400.0, 600.0),
    );
    let scroller = id(&p, "scroller");
    let fab = id(&p, "fab");
    assert_eq!(
        p.rect_of(fab),
        Some((336.0, 536.0, 48.0, 48.0)),
        "FAB is placed relative to the 400x600 viewport, outside the 300x200 scroll container"
    );
    assert_eq!(
        p.hit(360.0, 560.0),
        Some(fab),
        "FAB escapes the scroll container's overflow clip and receives hits"
    );
    let scroller_node = p.host().kernel().node(scroller).unwrap();
    assert_eq!(
        exact_painted::paint::content_size(&scroller_node, p.host().kernel()),
        (300.0, 800.0),
        "viewport-fixed child does not enlarge its enclosing scroller's content size"
    );

    // Scrolling the inner scroll container leaves the viewport-fixed FAB unmoved.
    p.wheel_at(100.0, 100.0, 0.0, 250.0);
    assert_eq!(p.rect_of(fab), Some((336.0, 536.0, 48.0, 48.0)));
    assert_eq!(p.hit(360.0, 560.0), Some(fab));
}

#[test]
fn fixed_inside_translated_ancestor_moves_with_page_scroll() {
    let mut p = boot(
        r#"component App
  view
    column width="100%"
      box testId="card" margin-top=100 width=200 height=120 translate="10px 0px"
        box testId="badge" position="fixed" right=8 bottom=8 width=24 height=24
      box height=1500 width="100%"
"#,
        (400.0, 600.0),
    );
    let badge = id(&p, "badge");
    // card is at (0, 100, 200x120) + translate(10, 0) => (10, 100, 200x120);
    // badge is right=8, bottom=8 inside card => (10 + 200 - 8 - 24, 100 + 120 - 8 - 24) = (178, 188).
    assert_eq!(p.rect_of(badge), Some((178.0, 188.0, 24.0, 24.0)));
    p.wheel_at(200.0, 300.0, 0.0, 80.0);
    assert_eq!(
        p.rect_of(badge),
        Some((178.0, 108.0, 24.0, 24.0)),
        "fixed descendant of a translated ancestor scrolls with that ancestor"
    );
}
