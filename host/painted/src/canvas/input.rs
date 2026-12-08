//! A driver's scroll steps and the reader's touches (LLP 1076 §3.3): a
//! driver's scroll moves the feed (a finger's is `scroll.rs`), and a touch
//! is the presenter's pointer at the view's pixels. Each touch says what touched (LLP 1115.001 D7.4): this entry is
//! where a finger is told from a mouse, while desktop Linux's own inputs
//! (evdev, VNC) remain a mouse and painted agent contacts default to a finger unless `mouse: true`.

#[cfg(target_os = "android")]
use super::{CanvasHost, Section};
use crate::presenter::{PointerKind, Presenter};
use exact_runner::DataSource;

pub(super) fn pointer_kind(tool: i32) -> PointerKind {
    match tool {
        3 => PointerKind::Mouse,
        2 | 4 => PointerKind::Pen,
        _ => PointerKind::Touch,
    }
}

/// Translate one Android touch sample (physical pixels and Android's tool type)
/// into presenter input: 0 down, 1 up, 2 move, 3 cancel, 4 long press.
pub(super) fn deliver_touch<D: DataSource>(
    p: &mut Presenter<D>,
    scale: f32,
    action: i32,
    point: (f32, f32),
    tool: i32,
    (now, at): (f64, f64),
    crossing: Option<i32>,
) -> ((f32, f32), Result<(), String>) {
    debug_assert!(scale.is_finite() && scale > 0.0);
    p.set_pointer_kind(pointer_kind(tool));
    let (x, y) = (point.0 / scale, point.1 / scale);
    let r = if matches!(action, 1 | 2) {
        p.transform_finger((u64::MAX, (x, y)), None, action, now, at)
    } else {
        Ok(false)
    }
    .and_then(|took| {
        if took {
            Ok(())
        } else {
            p.reader_touch_with_crossing(action, x, y, (now, at), crossing.filter(|_| tool != 3))
        }
    });
    ((x, y), r)
}

#[cfg(target_os = "android")]
impl<D: DataSource + Default> CanvasHost<D> {
    /// A driver from outside (a benchmark's, a test's) scrolls the feed by
    /// `dy` pixels: the scroller a finger last moved, else what is under
    /// the viewport's center.
    pub fn scroll(&mut self, dy: f32) {
        let (x, y) = (self.viewport.0 / 2.0, self.viewport.1 / 2.0);
        let _s = Section::begin(c"exact scroll");
        self.driven();
        self.scroll_hold.note_scroll(self.prefetching);
        self.scrolled_at = self.now();
        self.travel.scrolled(dy / self.scale, self.scrolled_at);
        self.p.hold_collections(self.prefetching);
        // The feed: the scroller the first wheel at the centre took, moved
        // directly after (a nested list under the centre would take it).
        let moved = self
            .feed
            .is_some_and(|id| self.p.scroll_by(id, dy / self.scale));
        if !moved && self.feed.is_none() {
            self.p.wheel_at(x, y, 0.0, dy / self.scale);
            self.feed = self.p.last_wheel();
        }
        self.p.hold_collections(false);
    }

    /// Selection commands use the reader's pixel coordinates and return visible handle
    /// geometry, or the selected text for a clipboard or share action.
    #[cfg(target_os = "android")]
    pub fn reader_selection(&mut self, action: i32, x: f32, y: f32) -> Option<String> {
        let (now, scale) = (self.now(), self.scale);
        let reply = self.p.person(now, |p| {
            p.reader_select(action, x / scale, y / scale, scale)
        })?;
        Some(match reply {
            serde_json::Value::String(text) => text,
            geometry => geometry.to_string(),
        })
    }

    /// A touch (0 down, 1 up, 2 move, 3 cancel) at pixels, by Android's
    /// tool type `tool`: a mouse (3) is a mouse, a stylus or its eraser (2,
    /// 4) a pen, and anything else a finger. Action 4 is no new touch: the
    /// one that is down has been held still for the system's long-press
    /// time, which the reader measures; what names a context menu there
    /// takes it ([`crate::presenter::Presenter::long_press`]), and the
    /// touch then presses nothing when it lifts. `at_ns`: when it happened,
    /// the `MotionEvent`'s time (`CLOCK_MONOTONIC`, `SystemClock`'s
    /// uptime), or -1 for one the reader made itself.
    pub fn touch(
        &mut self,
        action: i32,
        x: f32,
        y: f32,
        tool: i32,
        at_ns: i64,
        crossing: i32,
    ) -> Option<[i32; 4]> {
        let _s = Section::begin(c"exact touch");
        if action == 5 {
            let now = self.now();
            let at = self.input_clock.android(false, at_ns, now);
            let (px, py) = (x / self.scale, y / self.scale);
            if self.p.record_pan_sample(px, py, at) {
                return None;
            }
            return self.touch(2, x, y, tool, at_ns, crossing);
        }
        let waited = self.p.waits_on_pair();
        self.scroll_hold.touch(action);
        self.force |= action != 2;
        if action != 2 && self.painted_once {
            self.p.slice_collections(self.feed, Some(0), 0.0);
            self.responding = true;
            self.lead = false;
            self.travel.stopped();
        }
        let now = self.now();
        let at = self.input_clock.android(action == 0, at_ns, now);
        let scale = self.scale;
        let ((x, y), r) = self.p.person_if(now, action != 3, |p| {
            deliver_touch(p, scale, action, (x, y), tool, (now, at), Some(crossing))
        });
        self.touched(action, x, y, now, r);
        if waited {
            self.p.note_pair(self.scale);
        }
        if action == 1 {
            if let Some((id, velocity, [kx, ky])) = self.p.take_height_scroll_release() {
                return Some([
                    id as i32,
                    (velocity * self.scale).to_bits() as i32,
                    kx.to_bits() as i32,
                    ky.to_bits() as i32,
                ]);
            }
        }
        None
    }

    /// Whether a touch is down on the reader's view, said where Android
    /// delivers it and before the reader routes it
    /// ([`crate::presenter::Presenter::set_touching`]).
    pub fn touching(&mut self, on: bool) -> bool {
        self.p.set_touching(on)
    }

    /// A finger past the touch's first (0 down, 1 up, 2 move, 3 cancel) at
    /// pixels, by Android's pointer `id`: the canvas holding the touch takes
    /// it first. A second finger can join a photo hold. Other recognizers
    /// keep their first contact, and an ordinary pending press is cancelled.
    /// `peer`: another finger down at that sample and where it was then (-1
    /// the touch's own; NaN none), so a pair moved in one sample is measured
    /// as one.
    #[allow(clippy::too_many_arguments)]
    pub fn finger(
        &mut self,
        action: i32,
        id: i32,
        x: f32,
        y: f32,
        tool: i32,
        at_ns: i64,
        peer: i32,
        primary: (f32, f32),
    ) {
        let _s = Section::begin(c"exact finger");
        // The reader waits on what a second finger makes of the touch.
        let waited = action == 0 || self.p.waits_on_pair();
        let now = self.now();
        let scale = self.scale;
        let event = self.input_clock.android(false, at_ns, now);
        let (took_force, cancel_primary) = self.p.person_if(now, action != 3, |p| {
            let taken = p.canvas_finger(id, action, x / scale, y / scale, now);
            if taken {
                return (false, false);
            }
            let pos = (x / scale, y / scale);
            let id = id as u64;
            let own = u64::try_from(peer).unwrap_or(u64::MAX);
            let first = (own, (primary.0 / scale, primary.1 / scale));
            let peer = primary.0.is_finite().then_some(first);
            let result = if action == 0 && tool != 1 {
                Ok(p.tracking_transform_pinch())
            } else {
                p.transform_finger((id, pos), peer, action, now, event)
                    .and_then(|took| {
                        if !took && action == 0 && peer.is_some_and(|p| p.0 == u64::MAX) {
                            p.begin_transform_pinch(first, id, pos, event)
                        } else {
                            Ok(took)
                        }
                    })
            };
            let tool_kind = match tool {
                3 => PointerKind::Mouse,
                2 | 4 => PointerKind::Pen,
                _ => PointerKind::Touch,
            };
            match result {
                Ok(false) => {
                    let took = crate::presenter::pointer::finger(
                        p, id as i32, action, pos.0, pos.1, tool_kind, now,
                    );
                    if took {
                        (action != 2, false)
                    } else {
                        (
                            false,
                            action == 0 && !crate::presenter::pointer::has_primary(p),
                        )
                    }
                }
                Err(e) => {
                    p.host_mut().log(e);
                    (false, false)
                }
                _ => (false, false),
            }
        });
        self.force |= took_force;
        if cancel_primary {
            self.touch(3, x, y, 0, -1, 0);
        }
        if waited {
            self.p.note_pair(self.scale);
        }
    }

    /// What became of the pair of fingers the reader waits on, once
    /// ([`crate::presenter::Presenter::note_pair`]).
    pub fn paired(&mut self) -> Option<Vec<i32>> {
        self.p.take_pair()
    }
}

#[cfg(test)]
mod tests {
    use super::deliver_touch;
    use crate::presenter::top::SurfacePainter;
    use crate::presenter::{PainterChoice, PointerKind, Presenter};
    use std::path::PathBuf;

    struct Windows;
    impl SurfacePainter for Windows {
        fn record(
            &mut self,
            _: (f32, f32),
            _: f32,
            _: &mut dyn FnMut(&mut dyn crate::paint::Backend),
        ) -> Vec<u32> {
            Vec::new()
        }
    }

    fn boot(source: &str, scale: f32, separate_windows: bool) -> Presenter<()> {
        let (mut p, error) = Presenter::boot_with_fixture_fonts(
            &crate::test_plan(source),
            (),
            (400., 600.),
            scale,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        if separate_windows {
            p.serve_windows(Box::new(Windows));
        }
        p.frame();
        p
    }

    fn slot_str(p: &Presenter<()>, name: &str) -> String {
        p.host()
            .runner()
            .slot(name)
            .and_then(|v| v.as_str())
            .expect("string slot")
            .to_string()
    }

    fn view_id(p: &Presenter<()>, test_id: &str) -> u32 {
        let k = p.host().kernel();
        k.node_by_key(k.find_by_test_id(test_id)[0]).unwrap().id
    }

    #[test]
    fn reader_crossing_survives_density_rounding_and_yields_permitted_moves() {
        let source = r#"component App
  state log = ""
  action moved(e: PointerEvent)
    log = `${log}m`
  action ended(e: PointerEvent)
    log = `${log}u`
  action swiped
    log = `${log}s`
  view
    scroll width=400 height=300
      box width=400 height=160 swipe=swiped swipe-follow="right" touch-action="pan-right pan-y" pointermove=moved pointerup=ended
      box height=600
"#;
        let scale = 2.625;
        for (way, start, samples, expected) in [
            ("right", 88., &[(67., 0), (140., 1), (420., 0)][..], "mmmus"),
            ("left", 320., &[(160., 32), (40., 0)][..], "mmu"),
        ] {
            let mut p = boot(
                &source.replace("swipe-follow=\"right\"", &format!("swipe-follow=\"{way}\"")),
                scale,
                false,
            );
            assert!(p
                .set_device(&crate::presenter::Device {
                    touch: true,
                    touch_slop: 8.,
                    night: false,
                    font_scale: 1.,
                    screen_reader: exact_runner::ScreenReader::Off,
                    orientation: None,
                    locale: "en-US".into(),
                    rtl: false,
                    hour24: false,
                    reduced_motion: false,
                    bold_text: false,
                    high_contrast: false,
                    tv: false,
                    dates: String::new(),
                    format_locale: String::new(),
                })
                .is_none());
            assert!(67. / scale - 88. / scale < -8.0_f32);
            deliver_touch(&mut p, scale, 0, (start, 100.), 1, (0., 0.), None)
                .1
                .unwrap();
            for (i, &(x, crossing)) in samples.iter().enumerate() {
                let at = (i + 1) as f64 * 64.;
                deliver_touch(&mut p, scale, 2, (x, 100.), 1, (at, at), Some(crossing))
                    .1
                    .unwrap();
            }
            let end = samples.last().unwrap().0;
            deliver_touch(&mut p, scale, 1, (end, 100.), 1, (256., 256.), None)
                .1
                .unwrap();
            assert_eq!(slot_str(&p, "log"), expected);
        }

        let mut p = boot(
            &source.replace("swipe-follow=\"right\"", "swipe-follow=\"left\""),
            1.,
            false,
        );
        p.set_pointer_kind(PointerKind::Touch);
        p.pointer_down(320., 80., 0.).unwrap();
        p.pointer_move(160., 80., 64.).unwrap();
        p.pointer_move(40., 80., 128.).unwrap();
        p.pointer_up(40., 80., 256.).unwrap();
        assert_eq!(slot_str(&p, "log"), "mmu");
    }

    #[test]
    fn an_unowned_reader_crossing_can_pan_and_disarms_a_plain_press() {
        let source = r#"component App
  state log = ""
  action panned(dx: number, dy: number)
    log = `${log}p`
  action released(vx: number, vy: number)
    log = `${log}r`
  action pressed
    log = `${log}c`
  action moved(e: PointerEvent)
    log = `${log}m`
  action ended(e: PointerEvent)
    log = `${log}u`
  view
    box width=300 height=160 press=pressed pointermove=moved pointerup=ended
"#;
        for (bindings, expected) in [("", "mmu"), (" pan=panned panrelease=released", "pmpmur")] {
            let mut p = boot(
                &source.replace(" press=pressed", &format!("{bindings} press=pressed")),
                1.,
                false,
            );
            for (action, x, at, crossing) in [
                (0, 40., 0., None),
                (2, 60., 16., Some(32)),
                (2, 240., 32., Some(0)),
                (1, 240., 48., None),
            ] {
                deliver_touch(&mut p, 1., action, (x, 50.), 1, (at, at), crossing)
                    .1
                    .unwrap();
            }
            assert_eq!(slot_str(&p, "log"), expected);
        }
    }

    #[test]
    fn a_reader_lift_past_slop_disarms_a_plain_press_without_a_move() {
        let source = r#"component App
  state log = ""
  action pressed
    log = `${log}c`
  action ended(e: PointerEvent)
    log = `${log}u`
  view
    box width=300 height=160 press=pressed pointerup=ended
"#;
        for (x, crossing, expected) in [(240., 1, "u"), (43., 0, "uc")] {
            let mut p = boot(source, 1., false);
            deliver_touch(&mut p, 1., 0, (40., 50.), 1, (0., 0.), None)
                .1
                .unwrap();
            deliver_touch(&mut p, 1., 1, (x, 50.), 1, (16., 16.), Some(crossing))
                .1
                .unwrap();
            assert_eq!(slot_str(&p, "log"), expected);
        }
    }

    #[test]
    fn a_long_press_through_android_touch_delivers_contextmenu_point_and_contact() {
        let source = r##"component App
  state log = ""
  action pressed(e: MouseEvent)
    log = `${log}press(${e.clientX},${e.clientY});`
  action down(e: PointerEvent)
    log = `${log}down(${e.pointerType}#${e.pointerId});`
  action cancelled(e: PointerEvent)
    log = `${log}cancel(${e.pointerType}#${e.pointerId});`
  action held(e: PointerEvent)
    let p = frame("pad")
    log = `${log}held(${round(e.clientX - p.x)},${round(e.clientY - p.y)}@${e.offsetX},${e.offsetY}|${e.button}:${e.buttons}:${e.pressure}|${e.pointerType}#${e.pointerId}|${e.shiftKey},${e.ctrlKey},${e.altKey},${e.metaKey});`
  action heldPadded(e: PointerEvent)
    let p = frame("padded")
    log = `${log}padded(${round(e.clientX - p.x)},${round(e.clientY - p.y)}@${e.offsetX},${e.offsetY}|${e.button}:${e.buttons}:${e.pressure}|${e.pointerType}#${e.pointerId}|${e.shiftKey});`
  view
    main viewport-fit="cover" width="100%" height="100%"
      column padding="80px 24px" gap=20
        column id="pad" testId="pad" press=pressed contextmenu=held width=200 height=100 background-color="#8899aa"
        column id="padded" testId="padded" padding="6px 12px" pointerdown=down pointercancel=cancelled contextmenu=heldPadded width=200 height=100 background-color="#8899aa"
"##;
        let scale = 2.0_f32;
        let mut p = boot(source, scale, true);
        let pad = view_id(&p, "pad");
        let (ox, oy, ..) = p.rect_of(pad).unwrap();
        let px = ((ox + 60.) * scale, (oy + 35.) * scale);

        // Finger long press (Android tool 1) with Shift held: delivers client & content-box point,
        // button -1, buttons 0, pressure 0, pointerType "touch", and does not press on lift.
        p.hold_modifier("ShiftLeft", true);
        let (_, r) = deliver_touch(&mut p, scale, 0, px, 1, (0., 0.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 4, px, 1, (500., 500.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 1, px, 1, (600., 600.), None);
        r.unwrap();
        p.hold_modifier("ShiftLeft", false);
        assert_eq!(
            slot_str(&p, "log"),
            "held(60,35@60,35|-1:0:0|touch#2|true,false,false,false);"
        );

        // Stylus long press (Android tool 2) on a padded node with pointerdown + pointercancel:
        // keeps the active contact's pointerId and subtracts content-box padding from offsetX/Y.
        let padded = view_id(&p, "padded");
        let (px0, py0, ..) = p.rect_of(padded).unwrap();
        let pen = ((px0 + 42.) * scale, (py0 + 26.) * scale);
        let (_, r) = deliver_touch(&mut p, scale, 0, pen, 2, (700., 700.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 4, pen, 2, (1200., 1200.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 1, pen, 2, (1300., 1300.), None);
        r.unwrap();
        assert_eq!(
            slot_str(&p, "log"),
            "held(60,35@60,35|-1:0:0|touch#2|true,false,false,false);down(pen#2);cancel(pen#2);padded(42,26@30,20|-1:0:0|pen#2|false);"
        );
    }

    #[test]
    fn a_long_press_on_visible_word_inside_hidden_inline_ancestor_keeps_client_point() {
        let source = r##"component App
  state log = ""
  action pressed
    log = `${log}press;`
  action held(e: PointerEvent)
    log = `${log}held(${round(e.clientX)},${round(e.clientY)}@${e.offsetX},${e.offsetY}|${e.button}:${e.buttons}:${e.pressure}|${e.pointerType}#${e.pointerId}|${e.shiftKey});`
  view
    main viewport-fit="cover" width="100%" height="100%"
      column padding="20px 20px"
        text width=200 font-size=20 line-height="40px"
          text visibility="hidden" contextmenu=held testId="hidden-inline"
            text visibility="visible" press=pressed testId="word" "Visible word"
"##;
        let scale = 2.0_f32;
        let mut p = boot(source, scale, true);
        let hidden = view_id(&p, "hidden-inline");
        let word = view_id(&p, "word");
        assert!(
            p.rect_of(hidden).is_none(),
            "hidden inline ancestor must have no painted box"
        );
        let (wx, wy, ww, wh) = p.rect_of(word).expect("visible inline word has a box");
        let (cx, cy) = ((wx + ww * 0.5).round(), (wy + wh * 0.5).round());
        let px = (cx * scale, cy * scale);
        p.hold_modifier("ShiftLeft", true);
        let (_, r) = deliver_touch(&mut p, scale, 0, px, 1, (0., 0.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 4, px, 1, (500., 500.), None);
        r.unwrap();
        let (_, r) = deliver_touch(&mut p, scale, 1, px, 1, (600., 600.), None);
        r.unwrap();
        p.hold_modifier("ShiftLeft", false);
        assert_eq!(
            slot_str(&p, "log"),
            format!("held({cx},{cy}@0,0|-1:0:0|touch#2|true);")
        );
    }

    #[test]
    fn android_agent_contextmenu_delivers_issue_3144_point() {
        let source = r##"component App
  state at = "none"
  action pressed(e: MouseEvent)
    let p = frame("pad")
    at = `press ${round(e.clientX - p.x)},${round(e.clientY - p.y)}`
  action held(e: PointerEvent)
    let p = frame("pad")
    at = `held ${round(e.clientX - p.x)},${round(e.clientY - p.y)}`
  view
    main viewport-fit="cover" width="100%" height="100%"
      column padding="80px 24px" gap=20
        text at testId="at"
        column id="pad" testId="pad" press=pressed contextmenu=held width=200 height=100 background-color="#8899aa"
"##;
        let mut p = boot(source, 1.0, true);
        let pad = view_id(&p, "pad");
        let reply: serde_json::Value = serde_json::from_str(&crate::agent::answer(
            &mut p,
            &format!(r#"{{"op":"tap","id":{pad},"contextmenu":true}}"#),
        ))
        .unwrap();
        assert_eq!(reply["tapped"], pad, "{reply}");
        assert_eq!(slot_str(&p, "at"), "held 100,50");

        let reply: serde_json::Value = serde_json::from_str(&crate::agent::answer(
            &mut p,
            &format!(r#"{{"op":"tap","id":{pad},"contextmenu":true,"at":[30,20]}}"#),
        ))
        .unwrap();
        assert_eq!(reply["tapped"], pad, "{reply}");
        assert_eq!(slot_str(&p, "at"), "held 30,20");
    }
}
