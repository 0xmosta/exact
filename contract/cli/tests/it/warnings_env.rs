use super::warnings::warned;

#[test]
fn the_windows_env_in_a_route_is_named_with_the_routes_var() {
    // LLP 1123 D9: under a bar, `env(safe-area-inset-top)` clears the
    // status bar a second time; a route reads its own values. A dialog is
    // the window's.
    let src = "routes nav\n  home \"/\"\ncomponent App\n  view\n    main navigationKey=`${top(nav).id}` width=\"100%\" height=\"100%\"\n      for e in stack(nav) key=e.id\n        column navigationKey=`${e.id}`\n          text \"x\" padding-top=\"calc(env(safe-area-inset-top) + 8px)\"\n          text \"y\" width=\"env(viewport-segment-width 0 0)\" padding-left=\"var(--exact-safe-area-inset-left)\"\n          dialog\n            text \"z\" padding-top=\"env(safe-area-inset-top)\"\n      text \"outside\" padding-top=\"env(safe-area-inset-top)\"\n";
    let mut owner: Vec<u32> = warned(src)
        .into_iter()
        .filter(|(id, _)| id == "lower-env-in-owner")
        .map(|(_, line)| line)
        .collect();
    owner.sort();
    assert_eq!(owner, [8, 9], "{src}");
    let (_, warnings) = contract::compile_warned(src);
    let first = warnings.iter().find(|w| w.span.line == 8).unwrap();
    assert!(
        first
            .message
            .contains("`padding-top=\"calc(var(--exact-safe-area-inset-top) + 8px)\"`"),
        "{first:?}"
    );
}

#[test]
fn the_windows_env_with_a_fallback_in_a_route_is_named_with_the_routes_var() {
    let route = |value: &str| {
        format!("routes nav\n  home \"/\"\ncomponent App\n  view\n    main navigationKey=`${{top(nav).id}}` width=\"100%\" height=\"100%\"\n      for e in stack(nav) key=e.id\n        column navigationKey=`${{e.id}}`\n          text \"x\" padding-top=\"{value}\"\n")
    };
    let src = route("env(safe-area-inset-top, 0px)");
    let (_, warnings) = contract::compile_warned(&src);
    let named = warnings
        .iter()
        .find(|w| w.id == "lower-env-in-owner")
        .unwrap_or_else(|| panic!("{warnings:?}"));
    assert!(
        named
            .message
            .contains("`padding-top=\"var(--exact-safe-area-inset-top)\"`"),
        "{named:?}"
    );
    // What it names compiles, and is the route's.
    let owned = warned(&route("var(--exact-safe-area-inset-top)"));
    assert!(
        owned.iter().all(|(id, _)| id != "lower-env-in-owner"),
        "{owned:?}"
    );
}

/// A one-route app whose route is written with `route` and holds `rows`.
fn sided(route: &str, rows: &str) -> String {
    format!("routes nav\n  home \"/\"\ncomponent App\n  view\n    main navigationKey=`${{top(nav).id}}` width=\"100%\" height=\"100%\"\n      for e in stack(nav) key=e.id\n        column navigationKey=`${{e.id}}` {route}\n{rows}")
}

fn ids(src: &str, id: &str) -> Vec<u32> {
    warned(src)
        .into_iter()
        .filter(|(found, _)| found == id)
        .map(|(_, line)| line)
        .collect()
}

#[test]
fn a_side_turned_off_and_read_nowhere_is_named() {
    // The colour fills the display, and the words pad only the top: beside a
    // side bar they are drawn under it.
    let top_only = sided(
        "-exact-safe-area=\"none\"",
        "          text \"x\" padding-top=\"var(--exact-safe-area-inset-top)\"\n",
    );
    assert_eq!(
        ids(&top_only, "lower-safe-area-unpadded"),
        [7],
        "{top_only}"
    );
    // One side read leaves the other named.
    let left_only = sided(
        "-exact-safe-area=\"left right\"",
        "          text \"x\" padding-left=\"calc(20px + var(--exact-safe-area-inset-left))\"\n",
    );
    let (_, warnings) = contract::compile_warned(&left_only);
    let named = warnings
        .iter()
        .find(|w| w.id == "lower-safe-area-unpadded")
        .unwrap_or_else(|| panic!("{warnings:?}"));
    assert!(
        named.message.contains("the display's right side")
            && named
                .message
                .contains("`padding-right=\"var(--exact-safe-area-inset-right)\"`"),
        "{named:?}"
    );
    // Both read, in a choice or beside a bar's inset, or a spacing the compiler cannot read.
    for rows in [
        "          text \"x\" padding-left=\"var(--exact-safe-area-inset-left)\" padding-right=(e.id == 0 ? \"var(--exact-safe-area-inset-right)\" : \"calc(20px + var(--exact-safe-area-inset-right))\")\n",
        "          text \"x\" padding-right=\"var(--exact-bar-inset-end)\"\n",
        "          text \"x\" padding-left=e.id\n",
    ] {
        let src = sided("-exact-safe-area=\"left right\"", rows);
        assert_eq!(ids(&src, "lower-safe-area-unpadded"), [0u32; 0], "{src}");
    }
    // The top alone is a picture under the bar: no side is off.
    let top = sided("-exact-safe-area=\"top\"", "          text \"x\"\n");
    assert_eq!(ids(&top, "lower-safe-area-unpadded"), [0u32; 0], "{top}");
}
