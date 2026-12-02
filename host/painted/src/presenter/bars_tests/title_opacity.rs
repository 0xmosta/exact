//! LLP 1075.003 §9.10 (#2508): a projected Material top app bar mirrors the
//! authored and motion-presented opacity of its heading and title wrappers
//! onto the painted title/subtitle without re-laying out text or dimming bar
//! buttons, hides titles below 0.01 from accessibility, and keeps header
//! opacity animations sampled.
use super::*;
use crate::canvas::{stream, Recorder, GLYPHS, LAYER};
use crate::presenter::access::role;

fn opacity_layers_and_glyphs(ops: &[u32]) -> (Vec<f32>, usize) {
    let mut layers = Vec::new();
    let mut glyphs = 0usize;
    let mut i = 0;
    while i < ops.len() {
        if ops[i] == LAYER {
            layers.push(f32::from_bits(ops[i + 1]));
        } else if ops[i] == GLYPHS {
            glyphs += 1;
        }
        i = stream::end(ops, i).expect("well-formed op");
    }
    (layers, glyphs)
}

#[test]
fn top_bar_mirrors_static_heading_and_wrapper_opacity_and_ignores_header_opacity() {
    const SRC: &str = r#"routes nav
  tab home "/"
component App
  state titleAlpha = 0.0
  state groupAlpha = 1.0
  state headerAlpha = 0.25
  action showHalf
    titleAlpha = 0.5
  action showFull
    titleAlpha = 1.0
  action dimGroup
    groupAlpha = 0.4
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" width="100%" height="100%" display="flex" flex-direction="column"
      for t in nav.tabs key = t.name
        for e in t.stack key = e.id
          column navigationKey=`${e.id}` testId="route-home" position="absolute" inset=0 display="flex" flex-direction="column"
            header testId="hdr" opacity=headerAlpha
              column testId="group" opacity=groupAlpha
                text "Home" role="heading" aria-level=2 testId="title" opacity=titleAlpha
                text "Online" testId="sub"
              button press=showHalf testId="btn-half"
                text "Half"
              button press=showFull testId="btn-full"
                text "Full"
              button press=dimGroup testId="btn-group"
                text "Dim"
            column flex=1
              text "Body"
"#;
    let (mut p, _) = barred(SRC);
    p.reader_bars(1.0).unwrap();

    // Header's own opacity (0.25) must NOT dim the bar title or buttons;
    // heading's own opacity (0.0) skips painting the heading while keeping
    // the subtitle and the three text buttons painted.
    let opacity = p.current_top_title_opacity();
    assert!(
        near(opacity.group, 1.0),
        "header opacity must not leak: {opacity:?}"
    );
    assert!(
        near(opacity.title, 0.0),
        "heading starts hidden: {opacity:?}"
    );
    assert!(
        near(opacity.subtitle, 1.0),
        "subtitle stays opaque: {opacity:?}"
    );

    let layout = &p.bars.top.as_ref().unwrap().layout;
    let ops = Recorder::record_surface(1.0, |r| {
        layout.paint_with_title_opacity(r, &mut p.text.borrow_mut(), None, opacity)
    });
    let (layers, glyphs) = opacity_layers_and_glyphs(&ops);
    assert!(
        layers.is_empty(),
        "zero-opacity title skips drawing rather than pushing layer: {layers:?}"
    );
    // 3 text buttons + 1 subtitle = 4 glyph runs (heading skipped at 0.0).
    assert_eq!(glyphs, 4);

    // Accessibility omits the heading while opacity < 0.01, keeping subtitle & buttons.
    let ax_hidden = p.reader_access(1.0, true).unwrap();
    let heading_id = id(&p, "title") as i32;
    assert!(
        !ax_hidden
            .windows(2)
            .any(|w| w[0] == heading_id && w[1] == role::HEADING),
        "opacity 0 heading must not appear in bar accessibility"
    );

    // Move heading opacity to 0.5: heading paints inside a 0.5 opacity layer and
    // re-appears in accessibility without dimming buttons.
    tap(&mut p, "btn-half").unwrap();
    assert!(
        p.reader_bars(1.0).is_some(),
        "changing heading opacity repaints top bar"
    );
    let opacity = p.current_top_title_opacity();
    assert!(near(opacity.title, 0.5));
    let layout = &p.bars.top.as_ref().unwrap().layout;
    let ops = Recorder::record_surface(1.0, |r| {
        layout.paint_with_title_opacity(r, &mut p.text.borrow_mut(), None, opacity)
    });
    let (layers, glyphs) = opacity_layers_and_glyphs(&ops);
    assert_eq!(layers.len(), 1);
    assert!(near(layers[0], 0.5));
    assert_eq!(glyphs, 5, "3 buttons + title + subtitle");

    // Dim the shared wrapper to 0.4 while heading is 1.0: one shared 0.4 group
    // layer wraps both title and subtitle.
    tap(&mut p, "btn-full").unwrap();
    tap(&mut p, "btn-group").unwrap();
    let opacity = p.current_top_title_opacity();
    assert!(near(opacity.group, 0.4));
    assert!(near(opacity.title, 1.0));
    assert!(near(opacity.subtitle, 1.0));
    let layout = &p.bars.top.as_ref().unwrap().layout;
    let ops = Recorder::record_surface(1.0, |r| {
        layout.paint_with_title_opacity(r, &mut p.text.borrow_mut(), None, opacity)
    });
    let (layers, glyphs) = opacity_layers_and_glyphs(&ops);
    assert_eq!(
        layers.len(),
        1,
        "group wrapper composites title + subtitle in one layer"
    );
    assert!(near(layers[0], 0.4));
    assert_eq!(glyphs, 5);
}

#[test]
fn top_bar_scroll_timeline_opacity_repaints_bar_and_header_transitions_stay_sampled() {
    const SRC: &str = r#"routes nav
  tab home "/"
keyframes fadeTitle
  from opacity=0
  to opacity=1
component App
  state show = false
  action toggle
    show = not show
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" width="100%" height="100%" display="flex" flex-direction="column"
      for t in nav.tabs key = t.name
        for e in t.stack key = e.id
          column navigationKey=`${e.id}` testId="route-home" timeline-scope="--feed" position="absolute" inset=0 display="flex" flex-direction="column"
            header testId="hdr"
              text "Scrolling Title" role="heading" aria-level=2 testId="title" animation="fadeTitle 1s linear both" animation-timeline="--feed" animation-range="0px 200px"
              button press=toggle testId="toggle"
                text "Go"
            scroll testId="list" flex=1 min-height=0 scroll-timeline="--feed y"
              column height=2000 flex-shrink=0
                text "Tall"
"#;
    let (mut p, _) = barred(SRC);
    p.reader_bars(1.0).unwrap();
    assert!(near(p.current_top_title_opacity().effective_title(), 0.0));

    // Scrolling partway (50px -> 100px) changes the title's scroll-timeline opacity
    // even though `bar_scrolled()` stays true at both offsets.
    let list = id(&p, "list");
    p.scroll_to(list, (0.0, 50.0));
    p.scroll_timelines();
    assert!(
        p.bar_scroll_changed(),
        "scroll-timeline opacity change must flag bar_scroll_changed"
    );
    assert!(
        p.reader_bars(1.0).is_some(),
        "reader_bars must re-emit updated top bar"
    );
    let at_50 = p.current_top_title_opacity().effective_title();
    assert!(
        at_50 > 0.15 && at_50 < 0.35,
        "expected ~0.25 at 50/200px, got {at_50}"
    );

    p.scroll_to(list, (0.0, 150.0));
    p.scroll_timelines();
    assert!(p.bar_scroll_changed());
    assert!(p.reader_bars(1.0).is_some());
    let at_150 = p.current_top_title_opacity().effective_title();
    assert!(
        at_150 > 0.65 && at_150 < 0.85,
        "expected ~0.75 at 150/200px, got {at_150}"
    );

    // Also verify that under Canvas lowering, a time-based opacity transition
    // inside `<header>` stays engine-sampled rather than lowering to a hidden layer.
    const TRANS: &str = r#"routes nav
  tab home "/"
component App
  state show = false
  action reveal
    show = not show
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" width="100%" height="100%" display="flex" flex-direction="column"
      for t in nav.tabs key = t.name
        for e in t.stack key = e.id
          column navigationKey=`${e.id}` position="absolute" inset=0 display="flex" flex-direction="column"
            header
              text "Fade" role="heading" aria-level=2 testId="title" opacity=(show ? 1 : 0) transition="opacity 200ms linear"
              button press=reveal testId="reveal"
                text "Reveal"
            column flex=1
              text "Body"
"#;
    let (mut p2, _) = barred(TRANS);
    p2.host_mut().lowering = true;
    p2.reader_bars(1.0).unwrap();
    tap(&mut p2, "reveal").unwrap();
    let title_key = p2.host().kernel().node(id(&p2, "title")).unwrap().key;
    assert_eq!(
        p2.host().lowered_mask(title_key),
        0,
        "opacity transition inside <header> must stay sampled, not lowered"
    );
    p2.advance(100.0);
    let mid = p2.current_top_title_opacity().effective_title();
    assert!(
        mid > 0.2 && mid < 0.8,
        "expected sampled mid-transition opacity ~0.5, got {mid}"
    );
}
