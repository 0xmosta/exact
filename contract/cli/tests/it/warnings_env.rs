use super::warnings::warned;

#[test]
fn the_windows_env_in_a_route_is_named_with_the_routes_var() {
    // Not every host defines an owner's name for a region or a segment, so neither is warned.
    let src = "routes nav\n  home \"/\"\ncomponent App\n  view\n    main navigationKey=`${top(nav).id}` width=\"100%\" height=\"100%\"\n      for e in stack(nav) key=e.id\n        column navigationKey=`${e.id}`\n          text \"x\" padding-top=\"calc(env(safe-area-inset-top) + 8px)\"\n          text \"y\" width=\"env(viewport-segment-width 0 0)\" padding-left=\"var(--exact-safe-area-inset-left)\"\n          text \"region\" padding-left=\"env(-exact-layout-margins-inset-left)\"\n          dialog\n            text \"z\" padding-top=\"env(safe-area-inset-top)\"\n      text \"outside\" padding-top=\"env(safe-area-inset-top)\"\n";
    let (result, warnings) = contract::compile_warned(src);
    result.unwrap_or_else(|e| panic!("{e}\n{src}"));
    let owner: Vec<_> = warnings
        .iter()
        .filter(|w| w.id == "lower-env-in-owner")
        .collect();
    assert_eq!(owner.iter().map(|w| w.span.line).collect::<Vec<_>>(), [8]);
    let first = owner[0];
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
    format!("routes nav\n  home \"/\"\ncomponent App\n  view\n    main id=\"root\" navigationKey=`${{top(nav).id}}` width=\"100%\" height=\"100%\"\n      for e in stack(nav) key=e.id\n        column navigationKey=`${{e.id}}` {route}\n{rows}")
}

fn ids(src: &str, id: &str) -> Vec<u32> {
    warned(src)
        .into_iter()
        .filter(|(found, _)| found == id)
        .map(|(_, line)| line)
        .collect()
}

#[test]
fn owner_env_suggestions_compile() {
    let inset = r#"--exact-safe-area-inset-top="calc(env(safe-area-inset-top) + 8px)""#;
    let src = format!(
        "style RoutePadding\n  @media (min-width: 600px)\n    padding-bottom=\"env(safe-area-inset-bottom)\"\n\n{}",
        sided(
            inset,
            concat!(
                "          view padding-top=\"env(safe-area-inset-top)\"\n",
                "          view width=\"env(safe-area-inset-left)\"\n",
                "          view min-height=\"env(safe-area-inset-top)\"\n",
                "          view top=\"env(safe-area-inset-top)\"\n",
                "          view object-position=\"env(safe-area-inset-left) center\"\n",
                "          view --gutter=\"env(safe-area-inset-top)\" padding-left=\"var(--gutter)\"\n",
                "          view margin=\"env(safe-area-inset-top) auto\"\n",
                "          view class=RoutePadding\n",
            ),
        ),
    );
    let (result, warnings) = contract::compile_warned(&src);
    result.unwrap_or_else(|e| panic!("{e}\n{src}"));
    let owner: Vec<_> = warnings
        .iter()
        .filter(|w| w.id == "lower-env-in-owner")
        .collect();
    let mut lines: Vec<_> = owner.iter().map(|w| w.span.line).collect();
    lines.sort_unstable();
    // Line 11 sets the route's own inset over the window's and is not warned.
    assert_eq!(lines, [3, 12, 13, 14, 15, 16, 17, 18], "{owner:#?}");

    let mut fixed: Vec<_> = src.lines().map(str::to_owned).collect();
    for warning in owner {
        let original = warning.message.split('`').nth(1).unwrap();
        let (suggested, _) = warning
            .message
            .split_once("Write `")
            .and_then(|(_, rest)| rest.split_once('`'))
            .unwrap_or_else(|| panic!("{warning}"));
        let row = &mut fixed[warning.span.line as usize - 1];
        assert!(row.contains(original), "{warning}\n{row}");
        *row = row.replacen(original, suggested, 1);
    }
    let fixed = fixed.join("\n") + "\n";
    assert!(ids(&fixed, "lower-env-in-owner").is_empty(), "{fixed}");
}

#[test]
fn window_env_warns_in_route_content_and_headers_drawn_there() {
    let header = concat!(
        "          header padding-top=\"env(safe-area-inset-top)\"\n",
        "            text \"Title\" role=\"heading\" padding-top=\"env(safe-area-inset-top)\"\n",
    );
    let body = "          text \"Body\" padding-top=\"env(safe-area-inset-top)\"\n";
    let other_heading = "            text \"Subtitle\" role=\"heading\"\n";
    let kept = "            view appearance=\"none\" padding-top=\"env(safe-area-inset-top)\"\n";
    let repeated = "            for n in [1] key=n\n              text \"More\" role=\"heading\"\n";
    let label = "          text \"Body\" aria-label=\"env(safe-area-inset-top)\"\n";
    for (route, rows, expected) in [
        ("", format!("{header}{body}"), &[10][..]),
        ("navigationBar=\"none\"", header.into(), &[8, 9][..]),
        (
            "navigationBar=(e.name == \"home\" ? \"none\" : \"auto\")",
            header.into(),
            &[8, 9][..],
        ),
        ("", format!("{header}{kept}"), &[8, 9, 10][..]),
        ("", format!("{header}{repeated}"), &[8, 9][..]),
        ("", label.into(), &[][..]),
        (
            "",
            format!("          column popover=none\n  {body}"),
            &[9][..],
        ),
        ("", format!("{header}{other_heading}"), &[8, 9][..]),
        ("", format!("{body}{header}"), &[8, 9, 10][..]),
        (
            "navigationPresentation=\"modal\"",
            header.into(),
            &[8, 9][..],
        ),
        (
            "navigationPresentation=\"popover\" navigationPopoverAnchor=\"root\"",
            header.into(),
            &[8, 9][..],
        ),
    ] {
        let src = sided(route, &rows);
        let mut lines = ids(&src, "lower-env-in-owner");
        lines.sort_unstable();
        assert_eq!(lines, expected, "{src}");
    }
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
