//! The ink on a translucent accent, chosen over the ground it shows on
//! (`paint/ground.rs`).
use super::material_tests::id;
use super::*;
use tiny_skia::Pixmap;

const MARKS: &str = r##"component App
  view
    row
      column padding=8 gap=8 align-items="flex-start" background-color="#000000" accent-color="#ffffff10"
        input type="checkbox" role="switch" width=52 height=32 checked=true testId="dark-switch"
        input type="checkbox" width=32 height=32 checked=true testId="dark-check"
        button buttonStyle="filled" testId="dark-button"
          text "Read"
      column padding=8 gap=8 align-items="flex-start" background-color="#ffffff" accent-color="#00000010"
        input type="checkbox" role="switch" width=52 height=32 checked=true testId="light-switch"
        input type="checkbox" width=32 height=32 checked=true testId="light-check"
        button buttonStyle="filled" testId="light-button"
          text "Read"
"##;

const DESIGNED: &str = r##"theme
  AccentColor = "#ffffff10"
component App
  view
    column padding=8 align-items="flex-start" background-color="#000000"
      input type="checkbox" width=32 height=32 checked=true testId="check"
"##;

fn boot(source: &str) -> Presenter<()> {
    let (p, error) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(source),
        (),
        (240., 200.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    p
}

fn rect(p: &mut Presenter<()>, name: &str) -> crate::paint::Rect4 {
    p.rect_of(id(p, name)).unwrap()
}

fn rgb(frame: &Pixmap, x: f32, y: f32) -> [u8; 3] {
    let c = frame.pixel(x as u32, y as u32).unwrap();
    [c.red(), c.green(), c.blue()]
}

fn assert_ink(frame: &Pixmap, rect: crate::paint::Rect4, ink: u8, name: &str) {
    let (x, y, w, h) = rect;
    assert!(
        (4..h as u32 - 4).any(|dy| (4..w as u32 - 4).any(|dx| rgb(
            frame,
            x + dx as f32,
            y + dy as f32
        ) == [ink; 3])),
        "{name} has no ink at {ink}"
    );
}

/// A faint white accent over black takes white ink and a faint black one
/// over white takes black: a check, a filled button's title and, where the
/// look draws it in the accent's ink (`thumb`), a switch's thumb.
pub(super) fn assert_accent_ink(thumb: bool) {
    let mut p = boot(MARKS);
    let frame = p.frame();
    for (ground, track, ink) in [("dark", 16, 255), ("light", 239, 0)] {
        if thumb {
            let (x, y, _, _) = rect(&mut p, &format!("{ground}-switch"));
            assert_eq!(rgb(&frame, x + 12., y + 16.), [track; 3], "{ground} track");
            assert_eq!(rgb(&frame, x + 36., y + 16.), [ink; 3], "{ground} thumb");
        }
        for control in ["check", "button"] {
            let name = format!("{ground}-{control}");
            assert_ink(&frame, rect(&mut p, &name), ink, &name);
        }
    }
}

#[test]
fn plain_translucent_accent_takes_the_ink_that_reads_over_its_ground() {
    assert_accent_ink(true);
}

#[test]
fn neutral_translucent_accent_takes_the_ink_that_reads_over_its_ground() {
    if super::range_tests::in_neutral_child() {
        // The look's thumb is white on any track.
        assert_accent_ink(false);
        assert_designed_accent_ink(None);
    }
}

/// A design's faint white `AccentColor` with no `AccentColorText` takes
/// white ink over black, as an authored one does.
pub(super) fn assert_designed_accent_ink(palette: Option<&Palette>) {
    let mut p = boot(DESIGNED);
    if let Some(palette) = palette {
        p.set_palette(palette);
    }
    let frame = p.frame();
    let check = rect(&mut p, "check");
    assert_eq!(rgb(&frame, check.0 + 3., check.1 + 3.), [16; 3], "its fill");
    assert_ink(&frame, check, 255, "designed accent");
}

#[test]
fn translucent_accent_reads_stacked_backgrounds_in_each_boxs_scheme() {
    let mut p = boot(
        r##"component App
  view
    column
      column padding=8 background-color="#000000"
        column background-color="#ffffffcc"
          column background-color="#00000080"
            input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#ffffff10" testId="layers"
      column padding=8 background-color="light-dark(#ffffff, #000000)"
        column color-scheme="dark" background-color="light-dark(#000000, #00000040)"
          input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#00000010" testId="schemes"
      column padding=8 background-color="#000000"
        input type="checkbox" role="switch" width=52 height=32 checked=true background-color="#ffffff" accent-color="#00000010" testId="own"
      column padding=8 accent-color="#000000"
        column accent-color="AccentColor" background-color="AccentColor"
          input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#ffffff10" testId="tint"
"##,
    );
    let frame = p.frame();
    for (name, ink) in [("layers", 255), ("schemes", 0), ("own", 0), ("tint", 255)] {
        let (x, y, _, _) = rect(&mut p, name);
        assert_eq!(rgb(&frame, x + 36., y + 16.), [ink; 3], "{name} thumb");
    }
}

#[test]
fn translucent_accent_in_a_bare_sheet_reads_its_container() {
    use super::super::stage::tests::{after, phone_source, tap};
    let mut p = phone_source(
        r##"routes nav
  home "/"
    sheet "/sheet"
component App
  action open
    nav = push(nav, "/sheet")
  view
    main navigationKey=`${top(nav).id}` width="100%" height="100%" background-color="#000000"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${e.id}` position="absolute" inset=0
            button press=open testId="open"
              text "Open"
        if e.name == "sheet"
          column navigationKey=`${e.id}` navigationPresentation="modal" navigationDetent="medium" position="absolute" inset=0 padding=16
            input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#00000010" testId="switch"
"##,
    );
    tap(&mut p, "open");
    after(&mut p, 1000.);
    let (x, y, _, _) = rect(&mut p, "switch");
    let frame = p.frame();
    assert_eq!(rgb(&frame, x + 36., y + 16.), [0; 3]);
}

#[test]
fn translucent_accent_in_a_split_pane_reads_the_panes_fill() {
    let (mut p, error) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(
            r##"routes nav
  home "/"
    item "/item"
component App
  action open
    nav = push(nav, "/item")
  view
    main navigationKey=`${top(nav).id}` width="100%" height="100%" background-color="#000000"
      for e in stack(nav) key=e.id
        column navigationKey=`${e.id}` position="absolute" inset=0
          if e.name == "home"
            list
              button press=open height=48 testId="open"
                text "Open"
          if e.name == "item"
            input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#00000010" testId="switch"
"##,
        ),
        (),
        (1200., 400.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    super::super::stage::tests::tap(&mut p, "open");
    super::super::stage::tests::after(&mut p, 1000.);
    let (x, y, _, _) = rect(&mut p, "switch");
    let frame = p.frame();
    assert_eq!(
        rgb(&frame, x + 12., y + 16.),
        [239; 3],
        "its track on the pane"
    );
    assert_eq!(rgb(&frame, x + 36., y + 16.), [0; 3], "its thumb");
}

#[test]
fn a_row_is_not_kept_with_ink_chosen_over_a_ground_outside_it() {
    use super::super::kept_rows_tests::{Heard, Keeps};
    let mut p = boot(
        r##"component App
  state night = false
  action flip
    night = true
  view
    column background-color=(night ? "#000000" : "#ffffff")
      box testId="flip" press=flip width=40 height=20
      scroll width=200 height=120
        column
          input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#80808010"
          button buttonStyle="filled" accent-color="#80808010"
            text "Read"
          input type="checkbox" role="switch" width=52 height=32 checked=true accent-color="#808080"
          button buttonStyle="filled" accent-color="#808080"
            text "Read"
"##,
    );
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Heard::default()));
    p.brush.replace_backend(Box::new(Keeps {
        heard: heard.clone(),
        row: 0,
    }));
    let _ = p.frame();
    assert_eq!(heard.take().begun.len(), 4, "each control a row");
    super::super::stage::tests::tap(&mut p, "flip");
    let _ = p.frame();
    // A kept row recorded again names the recording it had.
    let again: Vec<_> = heard.borrow().begun.iter().map(|row| row.1).collect();
    assert_eq!(again, [None, None], "the translucent two, never kept");
}
