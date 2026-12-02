//! The stage under the owner layout (LLP 1123, stage 5): a sheet's routes
//! are owners in blocks of their own, which the sheet's handle bands.
use super::*;

/// The frame `ms` on, rendered once.
fn sample(p: &mut Presenter<()>, ms: f64) -> std::sync::Arc<Pixmap> {
    let now = p.host().now() + ms;
    p.tick(now);
    p.frame()
}

/// A pixel's colour, down the sheet's middle.
fn color(frame: &Pixmap, y: f32) -> [u8; 3] {
    let c = frame.pixel(206, y as u32).unwrap();
    [c.red(), c.green(), c.blue()]
}

#[test]
fn under_the_owner_layout_a_sheets_route_lies_below_its_handle_shown_and_leaving() {
    const GREEN: [u8; 3] = [0, 255, 0];
    let source = APP.replace(
        r#"text "Top of the modal" testId="form-body""#,
        r##"text "Top of the modal" testId="form-body"
            column testId="form-mark" height=20 background-color="#00ff00""##,
    );
    let mut p = phone_source(&source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    tap(&mut p, "open-form");
    let rest = p.stage_settles_at().unwrap() - p.host().now();
    let shown = sample(&mut p, rest);
    let route = p.host().kernel().node(id(&p, "route-form")).unwrap().frame;
    assert!(near(route.y, SHEET_HANDLE), "{route:?}");
    let body = rect(&mut p, "form-body");
    assert!(near(body.1, STATUS + SHEET_HANDLE), "{body:?}");
    let mark = rect(&mut p, "form-mark");
    let below = mark.1 + mark.3 / 2.0 - STATUS;
    assert_eq!(color(&shown, STATUS + below), GREEN);
    // A frame into its exit after a Back, its kept drawing as it lay
    assert!(p.system_back(p.host().now()));
    p.run_commands(|| ());
    let leaving = sample(&mut p, 16.0);
    let top = p.stage.closing.first().unwrap().top.at(p.host.now());
    assert!(top > STATUS + 1.0, "its exit plays: {top}");
    assert_eq!(color(&leaving, top + below), GREEN, "{top}");
    assert_ne!(color(&leaving, top + below - SHEET_HANDLE), GREEN, "{top}");
}

/// The bar a stage item draws after `route`'s drawing, in the route's own
/// space, with the route's own transform: an unscaled offset to where the bar
/// lies above its border box when the bar is posed with it.
fn bar_in_route(
    items: &[Item],
    route: impl Fn(&Item) -> Option<Place>,
    inset: (f32, f32),
) -> (Transform, Transform) {
    let at = items
        .iter()
        .position(|item| route(item).is_some())
        .expect("the route");
    let posed = route(&items[at]).unwrap().at(inset);
    let bar = (items[at..].iter())
        .find_map(|item| match item {
            Item::Picture(_, ts) => Some(*ts),
            _ => None,
        })
        .expect("its bar");
    (posed, posed.invert().unwrap().pre_concat(bar))
}

/// The sheet fixture with an authored scale in and out of the route pushed
/// inside the sheet, which has a header.
fn scales_source() -> String {
    let parts = "keyframes grow\n  from scale=0.5\nkeyframes shrink\n  to scale=0.5\nstyle Scales\n  ::view-transition-new\n    animation=\"grow 400ms linear both\"\n  ::view-transition-old\n    animation=\"shrink 400ms linear both\"\ncomponent App";
    (APP.replace("component App", parts)).replace(
        r#"testId="route-settings" position="absolute" inset=0
            text "Settings, inside the sheet""#,
        r#"class=Scales testId="route-settings" position="absolute" inset=0
            header
              text "Settings" role="heading"
            text "Settings, inside the sheet""#,
    )
}

/// While an authored part scales a route into and out of a sheet, it is posed
/// about its settled border box's centre, and its bar keeps its place above
/// that border box, posed with it.
#[test]
fn under_the_owner_layout_a_scaled_route_in_a_sheet_keeps_its_bar() {
    let source = scales_source();
    let mut p = phone_source(&source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    tap(&mut p, "open-info");
    after(&mut p, 1000.0);
    tap(&mut p, "open-settings");
    after(&mut p, 200.0);
    let view = id(&p, "route-settings");
    let frame = p.host().kernel().node(view).unwrap().frame;
    let inset = (frame.x, frame.y);
    let live = |item: &Item| match item {
        Item::Route { id, place, .. } if *id == view => Some(*place),
        _ => None,
    };
    let (posed, bar) = bar_in_route(&p.brush.stage.sheets, live, inset);
    assert!(posed.sx < 0.99, "the part scales it: {posed:?}");
    // Its centre stays where it rests
    let Place::Block { origin, .. } = live(
        &p.brush
            .stage
            .sheets
            .iter()
            .find(|i| live(i).is_some())
            .unwrap(),
    )
    .unwrap() else {
        unreachable!()
    };
    let (cx, cy) = (frame.width / 2.0, frame.height / 2.0);
    let map = |ts: Transform, (x, y): (f32, f32)| {
        (ts.sx * x + ts.kx * y + ts.tx, ts.ky * x + ts.sy * y + ts.ty)
    };
    let (at, rest) = (
        map(posed, (cx, cy)),
        map(origin, (inset.0 + cx, inset.1 + cy)),
    );
    assert!(near(at.0, rest.0) && near(at.1, rest.1), "{at:?} {rest:?}");
    let (dx, dy) = (-inset.0, SHEET_HANDLE - inset.1);
    let placed = |own: Transform| {
        (own.sx - 1.0).abs() < 1e-3
            && (own.sy - 1.0).abs() < 1e-3
            && near(own.tx, dx)
            && near(own.ty, dy)
    };
    assert!(placed(bar), "arriving: {bar:?} against {dx} {dy}");
    // Its exit, played from its kept drawing, keeps its bar too and is posed about the border box it was drawn with:
    // a reader's fling settles the sheet at its tallest detent, one frame lays the route out taller, and Back follows
    after(&mut p, 1000.0);
    let before = p.host().kernel().node(view).unwrap().frame.height;
    let (modal, [top, highest, _]) = p.nested_sheet_bounds().unwrap();
    let (half, now) = ((top + highest) / 2.0, p.host().now());
    p.reader_sheet_drag(modal, half, None, now);
    p.reader_sheet_drag(modal, half, Some(-1000.0), now);
    let rest = p.stage_settles_at().unwrap() - p.host().now();
    after(&mut p, rest);
    let drawn = p.host().kernel().node(view).unwrap().frame;
    assert!(drawn.height > before + 1.0, "{before} to {drawn:?}");
    let key = p.host().kernel().node(view).unwrap().key;
    assert!(p.system_back(p.host().now()));
    p.run_commands(|| ());
    after(&mut p, 200.0);
    let kept = |item: &Item| match item {
        Item::Taped(k, place) if *k == key => Some(*place),
        _ => None,
    };
    let inset = p.brush.kept_in_block(key).unwrap();
    let (posed, bar) = bar_in_route(&p.brush.stage.sheets, kept, inset);
    assert!(posed.sx < 0.99, "the part scales it: {posed:?}");
    assert!(placed(bar), "leaving: {bar:?} against {dx} {dy}");
    let (w, h) = (drawn.width, drawn.height);
    let Some(Place::Block { origin, .. }) = p.brush.stage.sheets.iter().find_map(kept) else {
        unreachable!()
    };
    let (at, rest) = (
        map(posed, (w / 2.0, h / 2.0)),
        map(origin, (inset.0 + w / 2.0, inset.1 + h / 2.0)),
    );
    assert!(near(at.0, rest.0) && near(at.1, rest.1), "{at:?} {rest:?}");
}

/// A route pushed into a sheet and popped before it is drawn has no bar of
/// its own to leave with, and takes none of the route beneath it.
#[test]
fn under_the_owner_layout_a_route_popped_before_it_is_drawn_takes_no_other_routes_bar() {
    let parts = "keyframes shrink\n  to scale=0.5\nstyle Shrinks\n  ::view-transition-old\n    animation=\"shrink 400ms linear both\"\ncomponent App";
    let source = APP
        .replace("component App", parts)
        .replace(
            r#"testId="route-info" position="absolute" inset=0
            text "About" testId="info-body""#,
            r#"testId="route-info" position="absolute" inset=0
            header
              text "About" role="heading"
            text "About" testId="info-body""#,
        )
        .replace(
            r#"testId="route-settings" position="absolute" inset=0
            text "Settings, inside the sheet""#,
            r#"class=Shrinks testId="route-settings" position="absolute" inset=0
            header
              text "Settings" role="heading"
            text "Settings, inside the sheet""#,
        );
    let mut p = phone_source(&source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    tap(&mut p, "open-info");
    after(&mut p, 1000.0);
    assert!(
        p.stage.sheets[0].bar.is_some(),
        "the sheet's own route's bar"
    );
    tap(&mut p, "open-settings");
    assert!(p.system_back(p.host().now()));
    p.run_commands(|| ());
    let shift = p.stage.shift.as_ref().expect("its exit plays");
    assert!(shift.bar.is_none());
}

/// A sheet that closes right after a pop inside it, with no frame between,
/// slides out with no bar: its last bar picture is of the route the pop took.
#[test]
fn under_the_owner_layout_a_sheet_closing_after_a_pop_takes_no_other_routes_bar() {
    let source = APP
        .replace(
            r#"testId="route-info" position="absolute" inset=0
            text "About" testId="info-body""#,
            r#"testId="route-info" position="absolute" inset=0
            header
              text "About" role="heading"
            text "About" testId="info-body""#,
        )
        .replace(
            r#"testId="route-settings" position="absolute" inset=0
            text "Settings, inside the sheet""#,
            r#"testId="route-settings" position="absolute" inset=0
            header
              text "Settings" role="heading"
            text "Settings, inside the sheet""#,
        );
    let mut p = phone_source(&source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    tap(&mut p, "open-info");
    after(&mut p, 1000.0);
    // A frame during the push, which keeps both routes' drawings and pictures the pushed route's bar
    tap(&mut p, "open-settings");
    after(&mut p, 200.0);
    for _ in 0..2 {
        assert!(p.system_back(p.host().now()));
        p.run_commands(|| ());
    }
    let closing = p.stage.closing.first().expect("the sheet slides out");
    assert!(closing.bar.is_none());
}

/// A predictive Back previews an authored exit about the route's border box
/// as it is laid out now: begun before the first frame at a new detent, which
/// reads the part before it lays the route out taller.
#[test]
fn under_the_owner_layout_a_previewed_exit_in_a_sheet_turns_about_the_route_as_laid_out() {
    let mut p = phone_source(&scales_source());
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    tap(&mut p, "open-info");
    after(&mut p, 1000.0);
    tap(&mut p, "open-settings");
    after(&mut p, 1000.0);
    let view = id(&p, "route-settings");
    let before = p.host().kernel().node(view).unwrap().frame.height;
    let (modal, [top, highest, _]) = p.nested_sheet_bounds().unwrap();
    let (half, now) = ((top + highest) / 2.0, p.host().now());
    p.reader_sheet_drag(modal, half, None, now);
    p.reader_sheet_drag(modal, half, Some(-1000.0), now);
    let rest = p.stage_settles_at().unwrap();
    p.tick(rest);
    assert!(p.back_progress(0, 0.0, 0, rest));
    assert!(p.back_progress(1, 0.5, 0, rest));
    p.frame();
    let frame = p.host().kernel().node(view).unwrap().frame;
    assert!(frame.height > before + 1.0, "{before} to {frame:?}");
    let items = &p.brush.stage.sheets;
    let place = (items.iter())
        .find_map(|item| match item {
            Item::Route { id, place, .. } if *id == view => Some(*place),
            _ => None,
        })
        .expect("the previewed route");
    let Place::Block { origin, .. } = place else {
        unreachable!()
    };
    let inset = (frame.x, frame.y);
    let posed = place.at(inset);
    assert!(posed.sx < 0.99, "the preview scales it: {posed:?}");
    let map = |ts: Transform, (x, y): (f32, f32)| {
        (ts.sx * x + ts.kx * y + ts.tx, ts.ky * x + ts.sy * y + ts.ty)
    };
    let centre = (frame.width / 2.0, frame.height / 2.0);
    let (at, rest) = (
        map(posed, centre),
        map(origin, (inset.0 + centre.0, inset.1 + centre.1)),
    );
    assert!(near(at.0, rest.0) && near(at.1, rest.1), "{at:?} {rest:?}");
}
