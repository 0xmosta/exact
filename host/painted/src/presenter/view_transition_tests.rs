//! `startViewTransition()` on the painted hosts (LLP 1013.003): the
//! action's commit cross-fades the whole window from how it last showed,
//! over 0.25 s with CSS `ease`, as the web's default root transition does.
//! A `Screen` paints the window as Android's and Linux's loops do: only
//! when a picture is owed.
use super::super::stage::tests::{after, phone_source, tap};
use super::super::{PainterChoice, Presenter};
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};
use tiny_skia::Pixmap;

/// A ground that `swap` steps from red to green to blue in a view
/// transition and `plain` steps with none, and an island over the bare
/// page that shows while the ground is green.
const APP: &str = r##"component App
  state n = 0
  action swap
    n = (n + 1) % 3
    startViewTransition()
  action plain
    n = (n + 1) % 3
  view
    column width=200 height=300
      view testId="ground" width=200 height=150 background-color=(n == 0 ? "#ff0000" : (n == 1 ? "#00ff00" : "#0000ff"))
      row height=50
        button press=swap testId="swap"
          text "Swap"
        button press=plain testId="plain"
          text "Plain"
      view width=50 height=50 background-color=(n == 1 ? "#00ff00" : "transparent")
"##;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A window on a display clock the test moves, and the picture it shows.
struct Screen {
    p: Presenter<()>,
    wall: Rc<Cell<f64>>,
    shown: Arc<Pixmap>,
}

impl Screen {
    fn boot() -> Screen {
        Screen::boot_source(APP)
    }

    fn boot_source(source: &str) -> Screen {
        let (mut p, error) = Presenter::boot_with(
            &crate::test_plan(source),
            (),
            (200., 300.),
            1.,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        let wall = Rc::new(Cell::new(0.));
        let read = wall.clone();
        p.set_live_clock(Some(Rc::new(move || read.get())));
        let shown = p.frame();
        Screen { p, wall, shown }
    }

    /// The loop's turn at `at` ms: commands, timers, frame tasks and
    /// motion, then a paint only if one is owed. It ticks every turn, so
    /// that a press lands at `at`, as the person's would.
    fn at(&mut self, at: f64) -> &Pixmap {
        self.wall.set(at);
        let p = &mut self.p;
        p.run_commands(|| ());
        if p.wake_due_ms().is_some_and(|due| due <= at) {
            assert_eq!(p.advance(at), None);
        }
        if p.wants_frames() {
            assert_eq!(p.animation_frame(at), None);
        }
        p.tick(at);
        if p.dirty() {
            self.shown = p.frame();
        }
        &self.shown
    }

    /// The ground's colour on screen at `at` ms.
    fn ground(&mut self, at: f64) -> [u8; 3] {
        color(self.at(at), 100, 75)
    }

    fn press(&mut self, name: &str) {
        let k = self.p.host().kernel();
        let id = k.node_by_key(k.find_by_test_id(name)[0]).unwrap().id;
        self.p.tap(id).unwrap();
    }

    fn reduce_motion(&mut self) {
        let mut preferences = self.p.host().runner().viewport().preferences;
        preferences.reduced_motion = true;
        assert_eq!(self.p.set_preferences(preferences), None);
    }
}

fn color(pixels: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let pixel = pixels.pixel(x, y).unwrap();
    [pixel.red(), pixel.green(), pixel.blue()]
}

/// Every pixel of `a` within 2 of `b`'s.
fn same(a: &Pixmap, b: &Pixmap) -> bool {
    (a.data().iter().zip(b.data())).all(|(a, b)| a.abs_diff(*b) <= 2)
}

#[test]
fn a_view_transition_fades_the_window_from_how_it_showed() {
    let mut s = Screen::boot();
    assert_eq!(s.ground(10.), RED);
    s.press("swap");
    assert!(s.p.needs_animation_frame(), "a fade owes frames");
    // The commit's first frame, at the fade's start, shows the window as it was.
    assert_eq!(s.ground(10.), RED);
    // Halfway, CSS `ease` is 80 % through: the old look's share is 20 %.
    let [red, green, _] = s.ground(10. + 125.);
    assert!((45..=60).contains(&red), "red {red}");
    let sum = u16::from(red) + u16::from(green);
    assert!(sum.abs_diff(255) <= 2, "the shares add up: {red} + {green}");
    let [red, green, _] = s.ground(10. + 200.);
    assert!(red < 10 && green > 245, "{red} {green}");
    // After 0.25 s the commit shows alone, and no frame is owed.
    assert_eq!(s.ground(10. + 250.), GREEN);
    assert!(!s.p.needs_animation_frame());
    // A commit with no transition cuts.
    s.press("plain");
    assert_eq!(s.ground(300.), BLUE);
}

/// What showed is what fades: the page under content that the commit adds
/// over the bare page, as well as the content.
#[test]
fn a_view_transitions_first_frame_is_the_frame_before() {
    let mut s = Screen::boot();
    let before = s.at(10.).clone();
    s.press("swap");
    assert!(same(s.at(10.), &before));
    assert_ne!(color(s.at(500.), 25, 225), color(&before, 25, 225));
}

/// A frame task's commit has painted nothing when its transition starts,
/// though its commands run on the loop's next turn.
#[test]
fn a_frame_tasks_view_transition_fades_from_the_frame_before() {
    let task = "  task later mount\n    after(100, swap, wait=frame)\n  view\n";
    let mut s = Screen::boot_source(&APP.replace("  view\n", task));
    assert_eq!(s.ground(10.), RED);
    assert_eq!(s.ground(110.), RED);
    let [red, green, _] = s.ground(110. + 125.);
    assert!((45..=60).contains(&red) && green > 190, "{red} {green}");
    assert_eq!(s.ground(110. + 250.), GREEN);
}

#[test]
fn a_view_transition_started_mid_fade_starts_from_what_showed() {
    let mut s = Screen::boot();
    s.press("swap");
    s.at(0.);
    let [red, green, _] = s.ground(125.);
    assert!(red > 0 && green > 0);
    // Swapped on halfway: the blend that showed fades into blue.
    s.press("swap");
    let [again, green_again, _] = s.ground(125.);
    assert!(again.abs_diff(red) <= 2 && green_again.abs_diff(green) <= 2);
    assert_eq!(s.ground(125. + 250.), BLUE);
}

/// However often a fade is interrupted, the look that fades nests no
/// layer: each frame draws a bounded number of flat drawings.
#[test]
fn interrupted_view_transitions_keep_their_look_flat() {
    let mut s = Screen::boot();
    for at in (0..8).map(|k| f64::from(k) * 30.) {
        s.press("swap");
        s.at(at);
        s.at(at + 15.);
    }
    assert_eq!(s.p.brush.window.fading_depth(), 0);
}

#[test]
fn less_motion_cuts_a_view_transition() {
    let mut s = Screen::boot();
    s.reduce_motion();
    s.at(10.);
    s.press("swap");
    assert_eq!(s.ground(10.), GREEN);
}

/// Less motion asked for during a fade ends it, and the next commit cuts
/// with nothing over it.
#[test]
fn less_motion_asked_for_during_a_fade_ends_it() {
    let mut s = Screen::boot();
    s.press("swap");
    s.at(0.);
    assert_ne!(s.ground(100.), GREEN);
    s.reduce_motion();
    s.press("swap");
    assert_eq!(s.ground(110.), BLUE);
}

/// Under a driver's clock, an agent's, the fade runs on that clock: a drive
/// that moves it halfway sees the blend, and one 0.25 s on sees the commit.
#[test]
fn a_view_transition_runs_on_a_drivers_clock() {
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        (),
        (200., 300.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let ground = |p: &mut Presenter<()>| color(&p.frame(), 100, 75);
    assert_eq!(ground(&mut p), RED);
    let start = p.host().now();
    let k = p.host().kernel();
    let swap = k.node_by_key(k.find_by_test_id("swap")[0]).unwrap().id;
    p.tap(swap).unwrap();
    p.run_commands(|| ());
    assert_eq!(ground(&mut p), RED);
    p.clock(start + 125.);
    let [red, ..] = ground(&mut p);
    assert!((45..=60).contains(&red), "red {red}");
    p.clock(start + 250.);
    assert_eq!(ground(&mut p), GREEN);
}

/// Routes, a sheet over the first, and in each a swap of the page's ground
/// in a view transition; `next` pushes a page in one.
const ROUTES: &str = r##"routes nav
  home "/"
    detail "/detail"
    info "/info"
component App
  state blue = false
  action open(url: string)
    nav = push(nav, url)
  action next(url: string)
    nav = push(nav, url)
    startViewTransition()
  action back
    nav = back(nav)
  action swap
    blue = !blue
    startViewTransition()
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" viewport-fit="cover" width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${e.id}` testId="route-home" position="absolute" inset=0 background-color=(blue ? "#0000ff" : "#ff0000")
            button press=open("/detail") testId="open-detail" height=40
              text "Detail"
            button press=next("/detail") testId="next-detail" height=40
              text "Next"
            button press=open("/info") testId="open-info" height=40
              text "About"
        if e.name == "detail"
          column navigationKey=`${e.id}` testId="route-detail" position="absolute" inset=0 background-color="#ffffff"
            button press=swap testId="detail-swap" height=40
              text "Swap"
        if e.name == "info"
          column navigationKey=`${e.id}` navigationPresentation="modal" navigationDetent="medium large" testId="route-info" position="absolute" inset=0
            button press=swap testId="info-swap" height=40
              text "Swap"
"##;

/// A sheet and its scrim are where they showed in the look that fades.
#[test]
fn a_view_transition_under_a_sheet_fades_from_the_sheet_where_it_showed() {
    let mut p = phone_source(ROUTES);
    tap(&mut p, "open-info");
    after(&mut p, 1000.);
    let before = p.frame();
    tap(&mut p, "info-swap");
    assert!(same(&p.frame(), &before));
}

/// The commit's own push lands without its motion; a route's motion that
/// an earlier commit started goes on under a commit's fade.
#[test]
fn a_view_transition_lands_only_its_own_commits_push() {
    let mut p = phone_source(ROUTES);
    tap(&mut p, "next-detail");
    assert!(!p.stage_moving(), "the commit's push lands");
    assert!(p.brush.window.fading());
    let mut p = phone_source(ROUTES);
    tap(&mut p, "open-detail");
    after(&mut p, 50.);
    assert!(p.stage_moving());
    let before = p.frame();
    tap(&mut p, "detail-swap");
    assert!(p.brush.window.fading());
    assert!(p.stage_moving(), "the push before goes on");
    // The routes crossing are where they showed in the look that fades.
    assert!(same(&p.frame(), &before));
}
