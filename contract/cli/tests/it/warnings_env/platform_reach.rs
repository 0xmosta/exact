use super::ids;
use crate::scratch::Scratch;

#[test]
fn value_moves_reader_respects_platform_reach() {
    let moves = "lower-value-moves-reader";
    let obs = "lower-safe-area-observed-max";

    // (1) Issue #3612's exact form (derive web), direct form, negated else arm, platform match,
    // and child component with hoisted exactPage() + derive all build with no warning.
    let issue_form = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  view\n",
        "    main\n",
        "      scroll id=\"page\" flex=1\n",
        "        if web\n",
        "          view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "        text \"Content\"\n",
    );
    let direct_form = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  view\n",
        "    main\n",
        "      scroll id=\"page\" flex=1\n",
        "        if page.platform == \"web\"\n",
        "          view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "        text \"Content\"\n",
    );
    let negated_and_match_and_child = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  view\n",
        "    column height=844\n",
        "      if !web\n",
        "        text \"native\"\n",
        "      else\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      view margin-top=(page.platform == \"ios\" ? \"0px\" : web ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      match page.platform\n",
        "        case \"web\"\n",
        "          view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      WebOnlyChild()\n\n",
        "component WebOnlyChild\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  view\n",
        "    column\n",
        "      if web\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      view margin-top=(web ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
    );
    // A web-only ternary reaches an `inject` through a `provide` section or a `slot`'s list.
    let provide_form = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  provide\n",
        "    top = web ? \"var(--exact-safe-area-inset-top)\" : \"0px\"\n",
        "  view\n",
        "    column\n",
        "      Item()\n\n",
        "component Item\n",
        "  inject\n",
        "    top: string\n",
        "  view\n",
        "    view margin-top=top height=10\n",
    );
    let slot_form = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  view\n",
        "    Group()\n",
        "      Item()\n\n",
        "component Group\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  slot\n",
        "    top = web ? \"var(--exact-safe-area-inset-top)\" : \"0px\"\n",
        "  view\n",
        "    column\n",
        "      children\n\n",
        "component Item\n",
        "  inject\n",
        "    top: string\n",
        "  view\n",
        "    view margin-top=top height=10\n",
    );
    for (label, src) in [
        ("issue form (derive web)", issue_form),
        ("direct form", direct_form),
        (
            "negated else, platform match, and child derive",
            negated_and_match_and_child,
        ),
        ("provide ternary", provide_form),
        ("slot ternary", slot_form),
    ] {
        assert_eq!(ids(src, moves), [0u32; 0], "{label}:\n{src}");
    }

    // (2) Unbranched, iOS-only, non-web, unreadable tests (state, derive-of-derive in root
    // or child, prop, shadowed, non-platform boolean literal), and dual-instantiated component
    // (web + iOS) still warn.
    let kept_warns = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  state on = true\n",
        "  state a = \"x\"\n",
        "  state b = \"x\"\n",
        "  derive web = page.platform == \"web\"\n",
        "  derive ios = page.platform == \"ios\"\n",
        "  derive web2 = web\n",
        "  view\n",
        "    column height=844\n",
        "      view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      if page.platform == \"ios\"\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      if page.platform != \"web\"\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      if on\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      if web2\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      for web in [true] key=web\n",
        "        if web\n",
        "          view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      view margin-top=(false ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      view margin-top=(true ? \"0px\" : \"var(--exact-safe-area-inset-top)\") height=10\n",
        "      view margin-top=((web ? false : true) ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      view margin-top=(((web ? false : true) || !web) ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      view margin-top=((web ? on : true) && ios ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      view margin-top=((web ? a : b) == \"x\" ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      view margin-top=((page.platform == \"web\" ? a : b) == \"x\" ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n",
        "      ChildDeriveOfDerive()\n",
        "      PropGuard(flag=web)\n",
        "      if web\n",
        "        Banner()\n",
        "      if page.platform == \"ios\"\n",
        "        Banner()\n\n",
        "component ChildDeriveOfDerive\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  derive web2 = web\n",
        "  view\n",
        "    column\n",
        "      if web2\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      view margin-top=(web2 ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n\n",
        "component PropGuard\n",
        "  props\n",
        "    flag: bool\n",
        "  view\n",
        "    column\n",
        "      if flag\n",
        "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "      view margin-top=(flag ? \"var(--exact-safe-area-inset-top)\" : \"0px\") height=10\n\n",
        "component Banner\n",
        "  view\n",
        "    view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
    );
    let (res, warns) = contract::compile_warned(kept_warns);
    res.unwrap();
    let move_lines = |warns: &[contract::CompileError]| -> Vec<u32> {
        warns
            .iter()
            .filter(|w| w.id == moves)
            .map(|w| w.span.line)
            .collect()
    };
    assert_eq!(
        move_lines(&warns),
        [14, 16, 18, 20, 22, 25, 26, 27, 28, 29, 30, 31, 32, 47, 48, 56, 57, 61],
        "{warns:#?}"
    );
    // All five message shapes name native hosts (solved layout) and distinguish browsers.
    let all_five = concat!(
        "routes nav\n  home \"/\"\n",
        "component App\n  view\n",
        "    main id=\"root\" navigationKey=`${top(nav).id}` width=\"100%\" height=\"100%\"\n",
        "      for e in stack(nav) key=e.id\n",
        "        column navigationKey=`${e.id}` navigationPresentation=\"modal\" navigationDetent=\"fit-content\" padding-top=\"var(--exact-safe-area-inset-top)\"\n",
        "          box margin-top=\"var(--exact-safe-area-inset-top)\"\n",
        "          box position=\"absolute\" top=\"var(--exact-safe-area-inset-top)\"\n",
        "          column height=400 justify-content=\"center\"\n",
        "            column padding-top=\"var(--exact-safe-area-inset-top)\"\n",
        "          column\n",
        "            box height=\"var(--exact-safe-area-inset-bottom)\"\n",
    );
    let (_, five_warns) = contract::compile_warned(all_five);
    let five_moves: Vec<_> = five_warns.iter().filter(|w| w.id == moves).collect();
    assert_eq!(five_moves.len(), 5, "{five_moves:#?}");
    for expected in [
        "resizes the route",
        "use `padding` instead of `margin`",
        "pad an outer container",
        "centred vertically",
        "resizes `column`",
    ] {
        assert!(
            five_moves.iter().any(|w| w.message.contains(expected)),
            "missing message shape `{expected}` in {five_moves:#?}"
        );
    }
    for w in &five_moves {
        assert!(
            w.message.contains("native hosts")
                && w.message.contains("browser")
                && w.message.contains("inheritance"),
            "missing host clause: {}",
            w.message
        );
    }

    // `lower-safe-area-observed-max` stays unchanged even under a web-only branch.
    let obs_under_web = concat!(
        "shape Page\n  platform: string\n",
        "routes nav\n  home \"/\"\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive web = page.platform == \"web\"\n",
        "  view\n",
        "    main id=\"root\" navigationKey=`${top(nav).id}` width=\"100%\" height=\"100%\"\n",
        "      for e in stack(nav) key=e.id\n",
        "        column navigationKey=`${e.id}` position=\"absolute\" inset=0\n",
        "          header\n",
        "            h1 \"Explore\"\n",
        "          scroll flex=1 min-height=0\n",
        "            if web\n",
        "              column padding-top=\"var(--exact-safe-area-inset-top)\"\n",
    );
    assert_eq!(ids(obs_under_web, obs), [16], "{obs_under_web}");

    // (3) Ternary form: standalone (`compile_warned`) treats every host as a target, so it warns;
    // path compilation (`compile_path_all_warned`) reads `app.json` targets.
    let ternary_src = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive ios = page.platform == \"ios\"\n",
        "  view\n",
        "    main\n",
        "      scroll id=\"page\" flex=1\n",
        "        view margin-top=(ios ? \"0px\" : \"calc(-56px - var(--exact-safe-area-inset-top))\") height=10\n",
        "        view margin=(ios ? \"0px\" : \"var(--exact-safe-area-inset-top) 0\") height=10\n",
        "        view --t=(ios ? \"0px\" : \"var(--exact-safe-area-inset-top)\") margin-top=\"var(--t)\" height=10\n",
        "        text \"Content\"\n",
    );
    assert_eq!(ids(ternary_src, moves), [10, 11, 12], "{ternary_src}");

    let dir = Scratch::new(format!("exact-safe-area-reach-{}", std::process::id()));
    let path = dir.join("app.contract");
    std::fs::write(&path, ternary_src).unwrap();
    let manifest = dir.join("app.json");

    // Targets include a native host other than iOS -> warns on all three.
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{},"ios":{},"macos":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    res.unwrap();
    assert_eq!(move_lines(&warns), [10, 11, 12], "{warns:#?}");

    // Targets are web and iOS only -> false arm of `ios ? ... : ...` is web-only -> no warnings.
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{},"ios":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    res.unwrap();
    assert_eq!(move_lines(&warns), [0u32; 0], "{warns:#?}");

    // A declared `watch` entry or `terminal.contract` adds OTHER_PLATFORM: watchOS / terminal
    // reach `!= "ios"` arms, while web-only arms remain quiet.
    let watch_path = dir.join("watch.contract");
    std::fs::write(
        &watch_path,
        concat!(
            "shape Page\n  platform: string\n",
            "component WatchApp\n",
            "  resource page = exactPage() as shape Page\n",
            "  view\n",
            "    column\n",
            "      if page.platform != \"ios\"\n",
            "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
            "      if page.platform == \"web\"\n",
            "        view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        ),
    )
    .unwrap();
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"ios":{}},"watch":{"source":"watch.contract","component":"WatchApp"}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&watch_path, false);
    res.unwrap();
    assert_eq!(move_lines(&warns), [8], "watch entry: {warns:#?}");

    let term_path = dir.join("terminal.contract");
    std::fs::write(&term_path, "component App\n  view\n    text \"t\"\n").unwrap();
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{},"ios":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    res.unwrap();
    assert_eq!(
        move_lines(&warns),
        [10, 11, 12],
        "terminal entry: {warns:#?}"
    );
    std::fs::remove_file(&term_path).unwrap();

    // Same web + iOS app with `ios ? var(...) : "0px"` (iOS evaluates the read) -> warns.
    let ios_arm_src = ternary_src.replace(
        "(ios ? \"0px\" : \"calc(-56px - var(--exact-safe-area-inset-top))\")",
        "(ios ? \"var(--exact-safe-area-inset-top)\" : \"0px\")",
    );
    std::fs::write(&path, &ios_arm_src).unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    res.unwrap();
    assert_eq!(move_lines(&warns), [10], "{warns:#?}");

    // Nested entry compiled with explicit owning app uses the owning manifest's targets,
    // both when the nested directory has no manifest and when it holds a conflicting one.
    let stub_dir = dir.join("stub");
    std::fs::create_dir_all(&stub_dir).unwrap();
    let stub_path = stub_dir.join("entry.contract");
    std::fs::write(&stub_path, ternary_src).unwrap();
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_web_js(&stub_path, Some(&dir), None, false);
    res.unwrap();
    assert_eq!(
        move_lines(&warns),
        [0u32; 0],
        "web-only owning app: {warns:#?}"
    );

    // Conflicting web-only manifest beside the nested entry cannot suppress a warning
    // the owning app needs on macOS.
    std::fs::write(
        stub_dir.join("app.json"),
        r#"{"app":{"id":"dev.test.stub","name":"Stub"},"host":{"web":{}}}"#,
    )
    .unwrap();
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{},"macos":{}}}"#,
    )
    .unwrap();
    for (label, (res, warns)) in [
        (
            "compile_web_js",
            contract::compile_web_js(&stub_path, Some(&dir), None, false),
        ),
        (
            "compile_path_in_app_with_warnings",
            contract::compile_path_in_app_with_warnings(&stub_path, &dir, false),
        ),
    ] {
        res.unwrap();
        assert_eq!(move_lines(&warns), [10, 11, 12], "{label}: {warns:#?}");
    }

    // An unrelated analysis error preserves the owning app's targets on the analysis-failure path.
    let cycle_src = concat!(
        "shape Page\n  platform: string\n\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive ios = page.platform == \"ios\"\n",
        "  state n = 0\n",
        "  action bump\n",
        "    n = n + 1\n",
        "  task t key=n\n",
        "    change(bump)\n",
        "  view\n",
        "    main\n",
        "      scroll id=\"page\" flex=1\n",
        "        view margin-top=(ios ? \"0px\" : \"calc(-56px - var(--exact-safe-area-inset-top))\") height=10\n",
        "        text \"Content\"\n",
    );
    std::fs::write(&path, cycle_src).unwrap();
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    let errs = res.err().expect("expected analysis error");
    assert!(
        errs.iter().any(|e| e.id == "analyze-change-cycle"),
        "{errs:#?}"
    );
    assert_eq!(
        move_lines(&warns),
        [0u32; 0],
        "analysis failure in web-only app: {warns:#?}"
    );

    // Same analysis failure in a web + macOS app still warns on the false arm.
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"web":{},"macos":{}}}"#,
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    let errs = res.err().expect("expected analysis error");
    assert!(
        errs.iter().any(|e| e.id == "analyze-change-cycle"),
        "{errs:#?}"
    );
    assert_eq!(
        move_lines(&warns),
        [15],
        "analysis failure in web+macos app: {warns:#?}"
    );

    // An early lowering failure (before `declare_theme`) must not populate icon targets
    // and emit an unrelated `forma-unreachable` warning.
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.test.reach","name":"Reach"},"host":{"macos":{}}}"#,
    )
    .unwrap();
    std::fs::write(
        &path,
        concat!(
            "sound \"assets/missing.wav\"\n",
            "component App\n",
            "  state on = true\n",
            "  action flip(checked: bool)\n",
            "    on = checked\n",
            "  view\n",
            "    input type=\"checkbox\" switch checked=on change=flip accent-color=\"#e0218a\" aria-label=\"A\"\n",
        ),
    )
    .unwrap();
    let (res, warns) = contract::compile_path_all_warned(&path, false);
    assert!(res.is_err());
    assert!(
        warns.iter().all(|w| w.id != "forma-unreachable"),
        "early lowering failure must not emit forma-unreachable: {warns:#?}"
    );

    // Actual bake target: Apple TV builds use `host.ios` in app.json, so a tvOS build adds `tvos`
    // to the target mask while iOS, web, and targetless builds keep `tvos` out (bar item 3 holds).
    let tvos_src = concat!(
        "shape Page\n  platform: string\n",
        "component App\n",
        "  resource page = exactPage() as shape Page\n",
        "  derive ios = page.platform == \"ios\"\n",
        "  view\n",
        "    main\n",
        "      scroll id=\"page\" flex=1\n",
        "        if page.platform == \"tvos\"\n",
        "          view margin-top=\"var(--exact-safe-area-inset-top)\" height=10\n",
        "        view margin-top=(ios ? \"0px\" : \"calc(-56px - var(--exact-safe-area-inset-top))\") height=10\n",
        "        text \"Content\"\n",
    );
    std::fs::write(&path, tvos_src).unwrap();
    let check = |(res, warns): contract::Warned, expected: &[u32], label: &str| {
        res.unwrap();
        assert_eq!(move_lines(&warns), expected, "{label}");
    };
    let build = |target| contract::compile_path_for_target_with_warnings(&path, target, false);
    let targetless = || contract::compile_path_all_warned(&path, false);
    std::fs::write(&manifest, r#"{"app":{"id":"dev.t","name":"T"},"host":{"web":{},"ios":{},"macos":{},"linux":{}},"watch":{"source":"watch.contract","component":"W"}}"#).unwrap();
    check(build("tvos"), &[10, 11], "caltrain tvos");
    check(build("ios"), &[11], "caltrain ios");
    check(targetless(), &[11], "caltrain targetless");
    for (target, expected) in [("tvos", &[10, 11][..]), ("ios", &[11][..])] {
        let (res, warns) =
            contract::forma_gen::compile_path_swift_for_target(&path, Some(target), false);
        res.unwrap();
        assert_eq!(move_lines(&warns), expected, "swift {target}");
    }
    std::fs::write(
        &manifest,
        r#"{"app":{"id":"dev.t","name":"T"},"host":{"web":{},"ios":{}}}"#,
    )
    .unwrap();
    check(build("tvos"), &[10, 11], "web+ios tvos");
    check(build("ios"), &[], "web+ios ios");
    check(build("web"), &[], "web+ios web");
    check(
        contract::compile_web_js(&path, None, None, false),
        &[],
        "web+ios web_js",
    );
    check(targetless(), &[], "web+ios targetless");
}
