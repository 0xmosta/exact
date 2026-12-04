//! `keyboardgeometrychange` on the root `main` (LLP 1039 D11): carries an
//! optional `KeyboardGeometryEvent(height: number)` after D9 commits, and is
//! refused on any element other than the root `main`.

use crate::source::boxed;
use exact_kernel::{Kernel, PropId};
use exact_runner::{Event, Runner};

const APP: &str = r#"component App
  state seen = ""
  action onKeys(e: KeyboardGeometryEvent)
    seen = `${seen}${e.height};`
  view
    main keyboardgeometrychange=onKeys
      text seen testId="seen"
"#;

#[test]
fn root_main_hears_keyboard_geometry_change_with_and_without_event_record() {
    let plan = contract::compile(APP).unwrap_or_else(|e| panic!("{e}"));
    let mut r = Runner::boot(
        plan,
        boxed(()),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let root = r.kernel().roots()[0];
    for payload in ["291", "336.5", "0"] {
        r.dispatch(root, Event::of_host_kind(73, payload).unwrap())
            .unwrap();
    }
    let key = r.kernel().find_by_test_id("seen")[0];
    let seen = r.kernel().node_by_key(key).unwrap().id;
    assert_eq!(
        r.kernel().node(seen).unwrap().props.str(PropId::Text),
        Some("291;336.5;0;")
    );
    for bad in ["", "-1", "NaN", "Infinity", "10,20", "abc"] {
        assert!(Event::of_host_kind(73, bad).is_err(), "{bad:?}");
    }

    let no_arg = r#"component App
  state count = 0
  action ping()
    count = count + 1
  view
    main keyboardgeometrychange=ping
      text `${count}` testId="count"
"#;
    let plan = contract::compile(no_arg).unwrap_or_else(|e| panic!("{e}"));
    let mut r = Runner::boot(
        plan,
        boxed(()),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let root = r.kernel().roots()[0];
    r.dispatch(root, Event::of_host_kind(73, "291").unwrap())
        .unwrap();
    let key = r.kernel().find_by_test_id("count")[0];
    let count = r.kernel().node_by_key(key).unwrap().id;
    assert_eq!(
        r.kernel().node(count).unwrap().props.str(PropId::Text),
        Some("1")
    );
}

#[test]
fn keyboardgeometrychange_belongs_to_the_root_main_alone() {
    for src in [
        "component App\n  action ping()\n    let x = 1\n  view\n    column keyboardgeometrychange=ping\n      text \"x\"\n",
        "component App\n  action ping()\n    let x = 1\n  view\n    main\n      column keyboardgeometrychange=ping\n        text \"x\"\n",
        "component App\n  action ping()\n    let x = 1\n  view\n    column\n      main keyboardgeometrychange=ping\n        text \"x\"\n",
    ] {
        let error = contract::compile(src).unwrap_err();
        assert_eq!(error.id, "lower-keyboardgeometrychange-root", "{error}");
        assert!(
            error
                .message
                .contains("`keyboardgeometrychange` belongs to the root `main`"),
            "{error}"
        );
    }
}
