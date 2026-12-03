//! @ref LLP 1123 D2, D17 — the painted hosts' owner updates, as the shell lays the routes out.
use super::super::bars::tests::{barred, tap, Nothing, APP};
use super::super::stage::{sheet_span, SHEET_HANDLE};
use super::super::*;
use exact_kernel::{Keyboard, KeyboardReport, OwnerUpdate};

fn update(p: &Presenter<Nothing>, test_id: &str) -> OwnerUpdate {
    let kernel = p.host().kernel();
    let view = kernel
        .node_by_key(kernel.find_by_test_id(test_id)[0])
        .unwrap()
        .id;
    let found = p.owner_updates().into_iter().find(|(v, _)| *v == view);
    found.unwrap_or_else(|| panic!("no update for {test_id}")).1
}

/// A barred route's band is the room its bars take of it, the local insets its content reads now, with nothing the
/// painted host has no native form of; its map is a translation to where the page shows it; and the kernel takes it.
#[test]
fn a_routes_update_is_the_room_its_bars_take() {
    let (mut p, _) = barred(APP);
    let home = update(&p, "route-home");
    let kernel = p.host().kernel();
    let route = kernel
        .node_by_key(kernel.find_by_test_id("route-home")[0])
        .unwrap()
        .id;
    let [top, _, bottom, _] = home.band.unwrap();
    assert!(top > 0.0 && bottom > 0.0, "{:?}", home.band);
    assert_eq!(
        home.band,
        kernel.local_insets(route),
        "the room the route is inset by"
    );
    assert!(home.contributions.is_empty());
    assert_eq!(home.targets, Default::default(), "no native targets");
    assert_eq!(
        (&home.margins, &home.segments, &home.chrome, &home.regions),
        (&None, &None, &None, &None)
    );
    assert_eq!(
        home.keyboard,
        KeyboardReport::Dismissed,
        "Android's window has a software keyboard, none showing"
    );
    let page = p.page_origin();
    assert_eq!(
        home.window_map.unwrap().0,
        [1.0, 0.0, 0.0, 1.0, page.0, page.1],
        "at the page's origin"
    );
    let kernel = p.host.runner_mut().kernel_mut();
    assert_eq!(
        kernel.update_owner(route, home),
        Ok(false),
        "taken, as the local insets already hold it"
    );
    // Every route of every stack has one: the other tab's, once it has a route, barred too
    tap(&mut p, "tab-other").unwrap();
    assert!(update(&p, "route-other").band.unwrap()[0] > 0.0);
}

/// A shell with no bars gives each route the window's insets, which a desktop shell has none of: a band of 0, not an
/// unavailable one.
#[test]
fn a_shell_without_bars_reports_bands_of_zero() {
    let (p, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let updates = p.owner_updates();
    assert!(!updates.is_empty());
    for (_, u) in &updates {
        assert_eq!(u.band, Some([0.0; 4]));
        assert_eq!(u.window_map.unwrap().0, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }
}

/// A route in a sheet reports the sheet's band, its handle and projected bar at the top, and lies
/// where the stage shows the sheet; once the sheet has gone its route has no update.
#[test]
fn a_sheets_route_reports_its_sheet_and_goes_with_it() {
    let (mut p, _) = barred(include_str!("../../../../apps/shelf/app.contract"));
    let expected_top = SHEET_HANDLE + crate::presenter::bars::look::top_height();
    let sheeted = |p: &Presenter<Nothing>| {
        let updates = p.owner_updates();
        updates
            .into_iter()
            .filter(|(_, u)| u.band.unwrap()[0] == expected_top)
            .collect::<Vec<_>>()
    };
    assert!(sheeted(&p).is_empty());
    tap(&mut p, "add-book").unwrap();
    let open = p.host().now() + 1000.;
    p.tick(open);
    let _ = p.frame();
    let found = sheeted(&p);
    assert_eq!(found.len(), 1, "the sheet's route");
    let [_, _, _, _, x, y] = found[0].1.window_map.unwrap().0;
    let (page, key) = (
        p.page_origin(),
        p.host().kernel().node(found[0].0).unwrap().key,
    );
    assert_eq!(
        x,
        page.0 + sheet_span(p.viewport.0).0,
        "at the sheet's left edge"
    );
    assert_eq!(
        y,
        page.1 + p.sheet_origin(key).unwrap().1,
        "at the stage's top for the sheet"
    );
    assert!(y >= page.1 && y < page.1 + p.viewport.1, "in the page: {y}");
    assert!(p.system_back(open));
    let closed = open + 1000.;
    p.tick(closed);
    let _ = p.frame();
    assert!(sheeted(&p).is_empty(), "gone with its sheet");
}

/// A route's configuration holds while nothing changes, and changes with the window.
#[test]
fn a_routes_configuration_follows_the_window() {
    let (mut p, _) = barred(APP);
    let configuration = |p: &Presenter<Nothing>| update(p, "route-home").configuration.unwrap();
    let before = configuration(&p);
    assert_eq!(configuration(&p), before);
    let mut window = *p.window().unwrap();
    window.size = (window.size.1, window.size.0);
    assert_eq!(p.set_window(window), None);
    let _ = p.after_commit();
    assert_ne!(configuration(&p), before);
}

/// A desktop shell's (Linux's, Windows's): with no bars and no window insets, each route's band stays 0 through a
/// resize while its configuration follows the window, and a route that leaves its stack has no update.
#[test]
fn a_desktop_shells_routes_keep_bands_of_zero_and_retire_with_their_stack() {
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        Nothing,
        (900., 600.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let home = update(&p, "route-home");
    assert_eq!(home.band, Some([0.0; 4]), "0, not unavailable");
    p.resize(1200., 800.);
    let _ = p.after_commit();
    let resized = update(&p, "route-home");
    assert_eq!(resized.band, Some([0.0; 4]));
    assert_ne!(
        resized.configuration, home.configuration,
        "the page's size is its configuration's"
    );
    tap(&mut p, "open").unwrap();
    let _ = p.after_commit();
    let detail = update(&p, "route-detail");
    assert_eq!(detail.band, Some([0.0; 4]));
    let kernel = p.host.runner_mut().kernel_mut();
    let route = kernel
        .node_by_key(kernel.find_by_test_id("route-detail")[0])
        .unwrap()
        .id;
    assert!(
        kernel.update_owner(route, detail).is_ok(),
        "the kernel takes it"
    );
    tap(&mut p, "back").unwrap();
    let settled = p.host().now() + 2000.;
    p.tick(settled);
    let _ = p.after_commit();
    let kernel = p.host().kernel();
    let gone = kernel
        .find_by_test_id("route-detail")
        .first()
        .and_then(|k| kernel.node_by_key(*k))
        .map(|n| n.id);
    assert!(
        p.owner_updates().iter().all(|(v, _)| Some(*v) != gone),
        "no update once it has left its stack"
    );
}

/// Android's software keyboard is the window's bottom inset, docked across its width, in each owner's space; a desktop
/// shell, which tells no window, leaves it unreported.
#[test]
fn a_routes_keyboard_is_the_windows_in_its_own_space() {
    let (mut p, _) = barred(APP);
    let mut window = *p.window().unwrap();
    window.keyboard = [0., 0., 300., 0.];
    assert_eq!(p.set_window(window), None);
    let _ = p.after_commit();
    let home = update(&p, "route-home");
    let [.., ox, oy] = home.window_map.unwrap().0;
    let (width, height) = window.size;
    let shown = Keyboard {
        frame: [-ox, height - 300. - oy, width, 300.],
        docked: true,
    };
    assert_eq!(home.keyboard, KeyboardReport::Shown(shown));
    let kernel = p.host.runner_mut().kernel_mut();
    let route = kernel
        .node_by_key(kernel.find_by_test_id("route-home")[0])
        .unwrap()
        .id;
    assert!(
        kernel.update_owner(route, home).is_ok(),
        "the kernel takes it"
    );
    let (desktop, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(
        update(&desktop, "route-home").keyboard,
        KeyboardReport::Unreported
    );
}

/// A route's map is its published frame once, which is already in the page, less the page's scroll: under a
/// navigation root at (20, 30) the route lies at (20, 30), and 10 higher once the page has scrolled 10.
#[test]
fn a_routes_map_is_its_frame_in_the_page_less_the_pages_scroll() {
    let source = APP.replace(
        "    main navigationKey",
        "    main margin-left=20 margin-top=30 navigationKey",
    );
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(&source),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let [.., x, y] = update(&p, "route-home").window_map.unwrap().0;
    assert_eq!((x, y), (20., 30.));
    p.page = (0., 10.);
    let [.., x, y] = update(&p, "route-home").window_map.unwrap().0;
    assert_eq!((x, y), (20., 20.));
}

/// A fold's segments are each route's, clipped to it and in its space: a route across a 12-point hinge has both, and
/// one that lies on one segment has none.
#[test]
fn a_routes_segments_are_the_documents_clipped_to_it() {
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(APP),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    let kernel = p.host.runner_mut().kernel_mut();
    let halves = vec![
        exact_kernel::Rect {
            x: 0.,
            y: 0.,
            width: 200.,
            height: 840.,
        },
        exact_kernel::Rect {
            x: 212.,
            y: 0.,
            width: 200.,
            height: 840.,
        },
    ];
    kernel.set_segments(2, 1, halves.clone()).unwrap();
    let home = update(&p, "route-home");
    let grid = home.segments.clone().expect("across the hinge");
    // Clipped to the route, which the tab bar's row leaves short of the page's height
    let h = p
        .host()
        .kernel()
        .node(id_of(&p, "route-home"))
        .unwrap()
        .frame
        .height;
    let clipped: Vec<_> = halves
        .iter()
        .map(|r| exact_kernel::Rect { height: h, ..*r })
        .collect();
    assert!(h < 840.);
    assert_eq!((grid.cols, grid.rows, grid.rects), (2, 1, clipped));
    let route = id_of(&p, "route-home");
    assert!(
        p.host
            .runner_mut()
            .kernel_mut()
            .update_owner(route, home)
            .is_ok(),
        "the kernel takes it"
    );
    let source = APP.replace(
        "    main navigationKey",
        "    main margin-left=220 navigationKey",
    );
    let (mut right, _) = Presenter::boot_with(
        &crate::test_plan(&source),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    let kernel = right.host.runner_mut().kernel_mut();
    kernel
        .set_segments(
            2,
            1,
            vec![
                exact_kernel::Rect {
                    x: 0.,
                    y: 0.,
                    width: 200.,
                    height: 840.,
                },
                exact_kernel::Rect {
                    x: 212.,
                    y: 0.,
                    width: 200.,
                    height: 840.,
                },
            ],
        )
        .unwrap();
    assert_eq!(
        update(&right, "route-home").segments,
        None,
        "on one segment"
    );
}

fn id_of(p: &Presenter<Nothing>, test_id: &str) -> ViewId {
    let kernel = p.host().kernel();
    kernel
        .node_by_key(kernel.find_by_test_id(test_id)[0])
        .unwrap()
        .id
}

/// While the keyboard's inset animation runs, a route's keyboard is its depth now, not the window's inset, which gives
/// only its ends; once it ends, the window's again.
#[test]
fn a_routes_keyboard_follows_the_keyboards_animation() {
    let (mut p, _) = barred(APP);
    let mut window = *p.window().unwrap();
    window.keyboard = [0., 0., 300., 0.];
    assert_eq!(p.set_window(window), None);
    let depth = |p: &Presenter<Nothing>| match update(p, "route-home").keyboard {
        KeyboardReport::Shown(k) => k.frame[3],
        other => panic!("{other:?}"),
    };
    assert_eq!(depth(&p), 300.);
    p.set_keyboard_progress(Some(120.));
    assert_eq!(depth(&p), 120., "halfway up");
    p.set_keyboard_progress(None);
    assert_eq!(depth(&p), 300., "the window's once it ends");
}

/// Under the owner layout every route the page shows is an owner: it takes a block of the page's area and the kernel
/// its update, whose band its content root clears, and no cover pads it (LLP 1123 D2, D3). Its list stays where the
/// cover put it without the owner layout, below the room its bars take.
#[test]
fn under_the_owner_layout_a_route_is_an_owner_its_band_cleared_with_no_cover() {
    let (mut p, _) = barred(APP);
    let id = |p: &Presenter<Nothing>, name: &str| {
        let kernel = p.host().kernel();
        kernel
            .node_by_key(kernel.find_by_test_id(name)[0])
            .unwrap()
            .id
    };
    let (route, list) = (id(&p, "route-home"), id(&p, "list"));
    let cover = |p: &Presenter<Nothing>| {
        let arena = p.host().kernel().arena();
        arena.slot_of(route).and_then(|slot| arena.cover(slot))
    };
    assert!(
        cover(&p).is_some(),
        "without the owner layout a cover pads the route"
    );
    let before = p.rect_of(list).unwrap();
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    assert_eq!(cover(&p), None, "no cover pads an owner");
    assert!(
        p.host().kernel().host_block(route).is_some(),
        "the route has a block of its own"
    );
    assert_eq!(
        p.rect_of(list),
        Some(before),
        "its content root clears the room its bars take"
    );
}

/// Under the owner layout a route's scroller under its bars reaches under them and takes their room as its content
/// inset, D14's band term with no native adjustment, so its content starts where it did and scrolls under the bars
/// (LLP 1123 D13, D14); without the owner layout it has no claim.
#[test]
fn under_the_owner_layout_a_routes_scroller_reaches_under_its_bars_and_is_inset_by_them() {
    let (mut p, _) = barred(APP);
    let kernel = p.host().kernel();
    let list = kernel.find_by_test_id("list")[0];
    assert_eq!(p.host().safe_area.scroll_claim(list), None);
    let before = p.rect_of(kernel.node_by_key(list).unwrap().id).unwrap();
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    let claim = p.host().safe_area.scroll_claim(list).expect("a claim");
    assert!(
        claim.reach[0] > 0.0,
        "it reaches under the top bar: {claim:?}"
    );
    assert_eq!(claim.insets[0], claim.reach[0], "and is inset by as much");
    let id = p.host().kernel().node_by_key(list).unwrap().id;
    assert_eq!(p.rect_of(id), Some(before), "its box stays where it was");
    assert_eq!(
        claim.displacement((0.0, 0.0)),
        (0.0, 0.0),
        "its content starts where it did"
    );
}

/// Under the owner layout, `set_keyboard_progress` delivers owner updates immediately without
/// waiting for a commit: readers of `--exact-keyboard-inset-bottom` and scroller keyboard insets
/// move step by step through the animation and return to the window's inset once it ends (LLP 1123 D7).
#[test]
fn under_the_owner_layout_keyboard_progress_updates_owners_immediately() {
    let source = |policy: &str| {
        format!(
            r##"routes nav
  home "/"
component App
  action back
    nav = back(nav)
  view
    main navigationKey=`${{top(nav).id}}` navigationBack="back" viewport-fit="cover" interactive-widget="{policy}" width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${{e.id}}` testId="route-home" position="absolute" inset=0
            column testId="list" flex-grow=1 overflow-y="scroll"
              column height=1500 flex-shrink=0
            column testId="probe" flex-shrink=0 padding-bottom="var(--exact-keyboard-inset-bottom, 5px)"
              column height=20 flex-shrink=0
"##
        )
    };

    // Under overlays-content: `--exact-keyboard-inset-bottom` and keyboard facts update live at
    // each progress step without waiting for a commit. `WINDOW` has a 24pt bottom bar, so the
    // content root ends 24pt above the window's bottom; a keyboard of depth `d` overlaps `probe`
    // by `d - 24`.
    let (mut p, _) = barred(&source("overlays-content"));
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    let probe = id_of(&p, "probe");
    assert!((p.rect_of(probe).unwrap().3 - 20.0).abs() < 0.5);
    assert!(!p.host().kernel().keyboard_facts(probe).unwrap().docked);
    p.dirty = false;
    p.set_keyboard_progress(Some(120.0));
    assert!(p.dirty, "progress step marks the presenter dirty");
    assert!(
        (p.rect_of(probe).unwrap().3 - 116.0).abs() < 0.5,
        "probe height with 120pt keyboard over 24pt bar: {:?}",
        p.rect_of(probe)
    );
    assert_eq!(
        p.host().kernel().keyboard_facts(probe).unwrap().occupancy[3],
        120.0
    );
    p.set_keyboard_progress(Some(240.0));
    assert!(
        (p.rect_of(probe).unwrap().3 - 236.0).abs() < 0.5,
        "probe height with 240pt keyboard over 24pt bar: {:?}",
        p.rect_of(probe)
    );
    p.set_keyboard_progress(None);
    assert!(
        (p.rect_of(probe).unwrap().3 - 20.0).abs() < 0.5,
        "probe returns once progress ends: {:?}",
        p.rect_of(probe)
    );

    // Under resizes-visual: a scroller filling the route takes the keyboard inset live at each
    // progress step and restores its base inset when progress clears.
    let scroller_source = r##"routes nav
  home "/"
component App
  action back
    nav = back(nav)
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" viewport-fit="cover" interactive-widget="resizes-visual" width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${e.id}` testId="route-home" position="absolute" inset=0
            column testId="list" flex-grow=1 overflow-y="scroll"
              column height=1500 flex-shrink=0
"##;
    let (mut p, _) = barred(scroller_source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    let list_key = p.host().kernel().find_by_test_id("list")[0];
    let base_bottom = p
        .host()
        .safe_area
        .scroll_claim(list_key)
        .map_or(0.0, |c| c.insets[2]);
    p.set_keyboard_progress(Some(180.0));
    let during = p
        .host()
        .safe_area
        .scroll_claim(list_key)
        .expect("scroller claim during keyboard progress");
    assert!(
        (during.insets[2] - 180.0).abs() < 0.5,
        "scroller bottom inset follows progress: {during:?}"
    );
    p.set_keyboard_progress(None);
    let after = p
        .host()
        .safe_area
        .scroll_claim(list_key)
        .map_or(0.0, |c| c.insets[2]);
    assert!(
        (after - base_bottom).abs() < 0.5,
        "{after} vs {base_bottom}"
    );
}

/// Under the owner layout, a first `set_window` whose size and zero insets leave the page frame
/// unchanged (so `fit_view` lays nothing out) and a later `overlays-content` keyboard change still
/// deliver owner updates immediately without waiting for a commit (LLP 1123 D7).
#[test]
fn under_the_owner_layout_a_first_window_at_the_same_size_delivers_owner_updates() {
    let source = r##"routes nav
  home "/"
component App
  action back
    nav = back(nav)
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" viewport-fit="cover" interactive-widget="overlays-content" width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${e.id}` testId="route-home" position="absolute" inset=0 justify-content="flex-end"
            column testId="probe" flex-shrink=0 padding-bottom="var(--exact-keyboard-inset-bottom, 5px)"
              column height=20 flex-shrink=0
"##;
    let (mut p, error) = Presenter::boot_with(
        &crate::test_plan(source),
        Nothing,
        (412., 840.),
        1.,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    let _ = p.after_commit();
    let probe = id_of(&p, "probe");
    // No window told yet: keyboard is unreported so D6 keyboard facts are None.
    assert_eq!(
        p.host().kernel().keyboard_facts(probe),
        None,
        "before set_window keyboard is unreported"
    );
    // First set_window at the exact same size with zero insets lays nothing out in fit_view.
    let mut window = Window {
        size: (412., 840.),
        bars: [0.0; 4],
        cutout: [0.0; 4],
        keyboard: [0.0; 4],
        gestures: [0.0; 4],
    };
    assert_eq!(p.set_window(window), None);
    let dismissed = p
        .host()
        .kernel()
        .keyboard_facts(probe)
        .expect("first set_window transitions keyboard from unreported to dismissed");
    assert!(!dismissed.docked && dismissed.occupancy[3] == 0.0);
    assert!((p.rect_of(probe).unwrap().3 - 20.0).abs() < 0.5);
    // Raising the keyboard under overlays-content changes neither viewport size nor env insets.
    window.keyboard = [0.0, 0.0, 260.0, 0.0];
    assert_eq!(p.set_window(window), None);
    let shown = p
        .host()
        .kernel()
        .keyboard_facts(probe)
        .expect("overlays-content keyboard facts delivered immediately");
    assert!(shown.docked && (shown.occupancy[3] - 260.0).abs() < 0.5);
    assert!(
        (p.rect_of(probe).unwrap().3 - 280.0).abs() < 0.5,
        "overlays-content keyboard delivers immediately: {:?}",
        p.rect_of(probe)
    );
}

/// Under the owner layout, a fit that changes nothing tells the owners nothing (no per-frame
/// owner-sync work on redraws).
#[test]
fn under_the_owner_layout_a_fit_that_changes_nothing_syncs_no_owners() {
    let (mut p, _) = barred(APP);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    let before = p.window.owner_syncs;
    assert_eq!(p.fit_window(), None);
    assert_eq!(p.fit_window(), None);
    assert_eq!(
        p.window.owner_syncs, before,
        "a no-op fit re-sent the owners' updates"
    );
}

/// Under the owner layout, rooms that `set_bar_rooms` stores without a layout (`Ok(false)`) still
/// reach the owners, whose configurations read them; the same rooms again sync nothing.
#[test]
fn under_the_owner_layout_rooms_stored_without_a_layout_reach_the_owners() {
    let (mut p, _) = barred(APP);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    // With edge covers already stripped under owner_layout and no legacy inset readers in APP,
    // `set_bar_rooms` stores new rooms/bands and returns `Ok(false)`.
    assert_eq!(
        p.host.set_bar_rooms(Some((0.0, 0.0, 0.0)), 0.0, (0.0, 0.0)),
        Ok(false)
    );
    let _ = p.after_commit();
    let list = id_of(&p, "list");
    let unbarred_top = p.rect_of(list).unwrap().1;
    let before = p.window.owner_syncs;
    assert_eq!(p.fit_bars(), None);
    assert_eq!(p.window.owner_syncs, before + 1);
    assert!(
        (p.rect_of(list).unwrap().1 - (unbarred_top + crate::presenter::bars::look::top_height()))
            .abs()
            < 0.5,
        "restored bar rooms must reach the route's owner band"
    );
    assert_eq!(p.fit_bars(), None);
    assert_eq!(
        p.window.owner_syncs,
        before + 1,
        "unchanged rooms must not re-sync owners"
    );
}

/// Under the owner layout and the default `resizes-content`, a route's content root clears the
/// keyboard as its animation shows it where the page does not (dismissal: window inset already 0),
/// clears nothing more where the page already ends at the window's inset (rise: no double
/// clearance), and switching `interactive-widget` on a commit moves clearance between the content
/// root and the scroller's claim (LLP 1123 D7).
#[test]
fn under_the_owner_layout_resizes_content_follows_progress_without_clearing_twice() {
    let source = r##"routes nav
  home "/"
component App
  state visual = false
  action back
    nav = back(nav)
  action toggle
    visual = !visual
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" viewport-fit="cover" interactive-widget=(visual ? "resizes-visual" : "resizes-content") width="100%" height="100%"
      for e in stack(nav) key=e.id
        if e.name == "home"
          column navigationKey=`${e.id}` testId="route-home" position="absolute" inset=0
            button press=toggle testId="toggle" height=40 flex-shrink=0
              text "Toggle"
            column testId="list" flex-grow=1 overflow-y="scroll"
              column height=1500 flex-shrink=0
            column testId="probe" height=20 flex-shrink=0
"##;
    let (mut p, _) = barred(source);
    p.host.runner_mut().kernel_mut().set_owner_layout(true);
    p.host.project_bars();
    let _ = p.after_commit();
    let probe = id_of(&p, "probe");
    let list_key = p.host().kernel().find_by_test_id("list")[0];
    let base_bottom = {
        let r = p.rect_of(probe).unwrap();
        r.1 + r.3
    };
    // 1. Dismissal: window keyboard is already 0 while progress is 200; the content root lifts
    //    above the 200pt keys (replacing the 24pt bottom bar, net rise 176pt).
    p.set_keyboard_progress(Some(200.0));
    let during_dismiss = {
        let r = p.rect_of(probe).unwrap();
        r.1 + r.3
    };
    assert!(
        (during_dismiss - (base_bottom - (200.0 - 24.0))).abs() < 0.5,
        "dismissal lifts content root: {during_dismiss} vs base {base_bottom}"
    );
    // 2. Progress clears: probe returns to base.
    p.set_keyboard_progress(None);
    let restored = {
        let r = p.rect_of(probe).unwrap();
        r.1 + r.3
    };
    assert!(
        (restored - base_bottom).abs() < 0.5,
        "{restored} vs {base_bottom}"
    );
    // 3. Rise: window keyboard is 300 (page frame already shortened by 300), progress 100 then
    //    300: the keys sit at or below the shortened page frame, so no extra clearance is added.
    let base_window = *p.window().unwrap();
    let mut risen = base_window;
    risen.keyboard = [0.0, 0.0, 300.0, 0.0];
    assert_eq!(p.set_window(risen), None);
    let page_bottom = p.viewport.1;
    for progress in [Some(100.0), Some(300.0), None] {
        p.set_keyboard_progress(progress);
        let r = p.rect_of(probe).unwrap();
        assert!(
            ((r.1 + r.3) - page_bottom).abs() < 0.5,
            "rise progress {progress:?} must not double-clear: bottom {} vs page {page_bottom}",
            r.1 + r.3
        );
    }
    // 4. Policy flip on commit: back to window keyboard 0 with progress 180 held, toggling from
    //    `resizes-content` to `resizes-visual` returns the probe to base and moves the 180pt
    //    keyboard term onto the scroller's claim.
    assert_eq!(p.set_window(base_window), None);
    p.set_keyboard_progress(Some(180.0));
    let lifted = {
        let r = p.rect_of(probe).unwrap();
        r.1 + r.3
    };
    assert!((lifted - (base_bottom - (180.0 - 24.0))).abs() < 0.5);
    let toggle = id_of(&p, "toggle");
    let tr = p.rect_of(toggle).unwrap();
    let _ = p.pointer_down(tr.0 + 10.0, tr.1 + 10.0, 0.0);
    let _ = p.pointer_up(tr.0 + 10.0, tr.1 + 10.0, 0.0);
    let after_flip_bottom = {
        let r = p.rect_of(probe).unwrap();
        r.1 + r.3
    };
    assert!(
        (after_flip_bottom - base_bottom).abs() < 0.5,
        "resizes-visual keeps content root at base: {after_flip_bottom} vs {base_bottom}"
    );
    let claim = p
        .host()
        .safe_area
        .scroll_claim(list_key)
        .expect("scroller takes keyboard term under resizes-visual");
    // `list` ends 20pt (probe) + 24pt (bottom bar) above the window's bottom, so 180pt keys
    // overlap `list` by 180 - 44 = 136pt.
    assert!(
        (claim.insets[2] - 136.0).abs() < 0.5,
        "scroller bottom inset under resizes-visual: {claim:?}"
    );
}
