//! The commands Linux refuses say so in the journal, where an agent reads them.
use super::*;
use crate::presenter::{PainterChoice, PAGE};
use std::path::PathBuf;

const APP: &str = r#"component App
  action start
    startTrace_EXPERIMENTAL()
  action stop
    stopTrace_EXPERIMENTAL(7500)
  view
    column
      button press=start testId="start" height=30
        text "Start"
      button press=stop testId="stop" height=30
        text "Stop"
"#;

fn tap(p: &mut Presenter<()>, name: &str) {
    let kernel = p.host().kernel();
    let view = kernel
        .node_by_key(kernel.find_by_test_id(name)[0])
        .unwrap()
        .id;
    p.tap(view).unwrap();
    p.run_commands(|| ());
}

#[test]
fn a_trace_command_is_refused_in_the_journal() {
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        (),
        (400., 800.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    tap(&mut p, "start");
    tap(&mut p, "stop");
    let journal = crate::agent::handle(&mut p, r#"{"op":"logs"}"#);
    for name in ["startTrace_EXPERIMENTAL", "stopTrace_EXPERIMENTAL"] {
        assert!(
            journal.contains(&format!(
                "{name} refused: trace recording is on Apple hosts only"
            )),
            "{journal}"
        );
    }
}

#[test]
fn window_full_screen_reaches_the_owner_or_names_the_refusal() {
    let app = APP
        .replace("startTrace_EXPERIMENTAL()", "requestFullscreen()")
        .replace("stopTrace_EXPERIMENTAL(7500)", "exitFullscreen()");
    for (window, reason) in [
        (false, "this host has no window"),
        (true, "not built on this host yet"),
    ] {
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(&app),
            (),
            (400., 800.),
            1.,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        if window {
            p.refuse_window_fullscreen();
        }
        tap(&mut p, "start");
        tap(&mut p, "stop");
        let journal = crate::agent::handle(&mut p, r#"{"op":"logs"}"#);
        for name in ["requestFullscreen", "exitFullscreen"] {
            assert!(
                journal.contains(&format!("{name} refused: {reason}")),
                "{journal}"
            );
        }

        let commands = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = commands.clone();
        p.set_window_fullscreen(move |enter| {
            seen.borrow_mut().push(enter);
            Ok(())
        });
        tap(&mut p, "start");
        tap(&mut p, "stop");
        assert_eq!(*commands.borrow(), [true, false]);
    }
}

// `openURL(url, id)`: `change` at `id` hears whether the URL opened; the
// headless host opens nothing, so it hears `failed`.
#[test]
fn an_open_is_answered_at_the_named_element() {
    const OPEN: &str = r#"component App
  state heard = ""
  action open
    openURL("https://example.com/", "opened")
  action answered(value: string)
    heard = value
  view
    column
      button press=open testId="open" height=30
        text "Open"
      input id="opened" display="none" change=answered
      text heard testId="heard"
"#;
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(OPEN),
        (),
        (400., 800.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    tap(&mut p, "open");
    let tree = crate::agent::handle(&mut p, r#"{"op":"tree"}"#);
    assert!(tree.contains("\"failed\""), "{tree}");
}

#[test]
fn scroll_by_moves_the_page_clamps_both_ends_and_leaves_child_scrollers_alone() {
    const TALL: &str = r#"component App
  state divisor = 0
  action down
    scrollBy(0, 200)
  action right
    scrollBy(50, 0)
  action nonFinite
    scrollBy(1 / divisor, 1 / divisor)
  action toEnd
    scrollBy(99999, 99999)
  action toStart
    scrollBy(-99999, -99999)
  action childDown
    scrollBy("child", 0, 80)
  action childEnd
    scrollBy("child", 0, 1 / divisor)
  view
    column width=600
      button "Down" press=down testId="down" height=30
      button "Right" press=right testId="right" height=30
      button "NonFinite" press=nonFinite testId="non-finite" height=30
      button "End" press=toEnd testId="end" height=30
      button "Start" press=toStart testId="start" height=30
      button "Child" press=childDown testId="child-down" height=30
      button "Child end" press=childEnd testId="child-end" height=30
      scroll id="child" testId="child" width=200 height=100
        column height=500
          text "inner"
      column height=1500
        text "spacer"
"#;
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(TALL),
        (),
        (400., 600.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let _ = p.frame();
    let child = {
        let k = p.host().kernel();
        k.node_by_key(k.find_by_test_id("child")[0]).unwrap().id
    };
    tap(&mut p, "child-down");
    assert_eq!(p.scroll_of(child), (0., 80.));
    assert_eq!(p.page, (0., 0.));

    // Page moves by (x, y) while the scrollable child stays put; non-finite deltas read as zero.
    tap(&mut p, "down");
    assert_eq!(p.page, (0., 200.));
    assert_eq!(p.scroll_of(child), (0., 80.));
    tap(&mut p, "right");
    assert_eq!(p.page, (50., 200.));
    assert_eq!(p.scroll_of(child), (0., 80.));
    tap(&mut p, "non-finite");
    assert_eq!(p.page, (50., 200.));

    // Clamped at both ends.
    let doc = p.live_document();
    tap(&mut p, "end");
    assert_eq!(p.page, (doc.0 - 400., doc.1 - 600.));
    tap(&mut p, "start");
    assert_eq!(p.page, (0., 0.));
    assert_eq!(p.scroll_of(child), (0., 80.));
    tap(&mut p, "child-end");
    assert_eq!(p.scroll_of(child), (0., 400.));

    // Zero travel moves zero with no refusal.
    const SHORT: &str = r#"component App
  action down
    scrollBy(0, 200)
  view
    column
      button "Down" press=down testId="down" height=30
"#;
    let (mut s, error) = Presenter::boot_with(
        &crate::test_plan(SHORT),
        (),
        (400., 600.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let _ = s.frame();
    tap(&mut s, "down");
    assert_eq!(s.page, (0., 0.));
    let logs = crate::agent::handle(&mut s, r#"{"op":"logs"}"#);
    assert!(!logs.contains("refused"), "{logs}");
}

#[test]
fn scroll_by_on_a_displayed_page_updates_timelines_and_composes_with_later_scrolls() {
    let app = r#"keyframes progress
  from opacity=0.1
  to opacity=1

component App
  action down
    scrollBy(0, 200)
  action downThenTop
    scrollBy(0, 200)
    scrollIntoView("top", behavior="instant")
  action downThenVisible
    scrollBy(0, 200)
    scrollIntoView("mid", block="nearest")
  view
    column
      button "Down" id="top" press=down testId="down" height=30
      button "Then top" press=downThenTop testId="down-top" height=30
      button "Then visible" press=downThenVisible testId="down-visible" height=30
      box testId="bar" width=200 height=10 animation="progress 1s linear both" animation-timeline="scroll(root y)"
      box height=200
      box id="mid" height=40
      box height=1600
"#;
    let plan = crate::test_plan(app);
    for (input, expected) in [
        ("down", 200.),
        ("reveal-top", 0.),
        ("reveal-visible", 200.),
        ("absolute", 500.),
        ("wheel", 250.),
    ] {
        let (mut p, error) = Presenter::boot_with(
            &plan,
            (),
            (400., 600.),
            1.,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert_eq!(error, None);
        let first = p.display_frame().unwrap();
        assert!(p.display_complete(&first));
        let bar = {
            let k = p.host().kernel();
            k.node_by_key(k.find_by_test_id("bar")[0]).unwrap().id
        };
        let at_top = p.host().presented(bar).opacity;
        match input {
            "down" => {
                tap(&mut p, "down");
                assert!(p.host().presented(bar).opacity > at_top);
            }
            "reveal-top" => tap(&mut p, "down-top"),
            "reveal-visible" => tap(&mut p, "down-visible"),
            "absolute" => {
                tap(&mut p, "down");
                assert_eq!(p.scroll_to(PAGE, (0., expected)), Some((0., expected)));
            }
            "wheel" => {
                tap(&mut p, "down");
                p.wheel_at(300., 200., 0., 50.);
            }
            _ => unreachable!(),
        }
        let next = p.display_frame().unwrap();
        assert!(p.display_complete(&next));
        assert_eq!((p.boxes_page.1, p.page.1), (expected, expected), "{input}");
    }
}
