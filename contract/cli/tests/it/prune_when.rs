//! Dead `if` / `else-if` view branch pruning after type-checking (#2279).

use crate::source::{boxed, NoData, Source};
use exact_kernel::Kernel;
use exact_plan::RegionKind;
use exact_runner::Runner;

fn boot(src: &str) -> Runner<Source> {
    let plan = contract::compile(src).unwrap_or_else(|e| panic!("compile failed: {e}"));
    let plan = contract::bake(plan, boxed(NoData)).unwrap();
    Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap()
}

fn tap(r: &mut Runner<Source>, id: &str) {
    let key = r.kernel().find_by_test_id(id)[0];
    let node_id = r.kernel().node_by_key(key).unwrap().id;
    r.dispatch(node_id, exact_runner::Event::Press).unwrap();
}

fn text_of(r: &Runner<Source>, id: &str) -> String {
    let k = r.kernel();
    let key = k.find_by_test_id(id)[0];
    k.node_by_key(key)
        .unwrap()
        .props
        .str(exact_kernel::PropId::Text)
        .unwrap_or("")
        .into()
}

#[test]
fn constant_prop_if_else_if_chain_prunes_dead_branches_and_regions() {
    let src = r##"component App
  view
    column
      Badge(variant="ghost", keys="")
      Badge(variant="primary", keys="Cmd+K")

component Badge
  props
    variant: string
    keys: string
  view
    if variant == "primary"
      row testId="primary-badge"
        text "Primary"
        if keys != ""
          text keys testId="primary-keys"
    else if variant == "secondary"
      row testId="secondary-badge"
        text "Secondary"
    else if variant == "ghost"
      row testId="ghost-badge"
        text "Ghost"
        if keys != ""
          text keys testId="ghost-keys"
    else
      row testId="fallback-badge"
        text "Fallback"
"##;
    let plan = contract::compile(src).expect("compile");
    let shared = contract::lean::sharing_context(src, None).expect("sharing_context");
    let when_regions = plan
        .regions
        .iter()
        .filter(|r| r.kind == RegionKind::When)
        .count();
    assert_eq!(
        when_regions, 0,
        "constant prop branches splice to 0 When regions"
    );
    assert_eq!(shared.regions.len(), plan.regions.len());

    let r = boot(src);
    assert_eq!(r.kernel().find_by_test_id("ghost-badge").len(), 1);
    assert!(r.kernel().find_by_test_id("ghost-keys").is_empty());
    assert_eq!(r.kernel().find_by_test_id("primary-badge").len(), 1);
    assert_eq!(text_of(&r, "primary-keys"), "Cmd+K");
    assert!(r.kernel().find_by_test_id("secondary-badge").is_empty());
    assert!(r.kernel().find_by_test_id("fallback-badge").is_empty());
}

#[test]
fn type_errors_inside_statically_dead_branches_are_still_refused() {
    let src = r##"component App
  view
    column
      Guard(flag=false)

component Guard
  props
    flag: bool
  view
    if flag
      text (1 + "bad")
    else
      text "ok"
"##;
    let err = contract::compile(src).expect_err("type error in dead arm must still fail");
    assert!(
        err.to_string().contains("type-"),
        "expected type error, got: {err}"
    );
}

#[test]
fn page_platform_branch_is_never_pruned() {
    let src = r##"shape PageInfo
  platform: string

component App
  resource page = exactPage() as shape PageInfo
  view
    column
      if page.platform == "ios"
        text "iOS"
      else
        text "Other"
"##;
    let plan = contract::compile(src).expect("compile");
    let when_regions = plan
        .regions
        .iter()
        .filter(|r| r.kind == RegionKind::When)
        .count();
    assert_eq!(when_regions, 1, "exactPage().platform must stay dynamic");
}

#[test]
fn tabpanel_lazy_when_is_preserved_while_inner_constant_if_prunes() {
    let src = r##"routes nav
  tab a "/"
  tab b "/b"

component App
  action pick(url: string)
    nav = go(nav, url)
  action back
    nav = back(nav)
  view
    main navigationKey=`${top(nav).id}` navigationBack="back"
      row role="tablist"
        button role="tab" aria-controls="panel-a" aria-selected=(top(nav).name == "a") press=pick("/")
          text "A"
        button role="tab" aria-controls="panel-b" aria-selected=(top(nav).name == "b") press=pick("/b")
          text "B"
      column role="tabpanel" id="panel-a"
        PanelContent(showExtra=false)
      column role="tabpanel" id="panel-b"
        PanelContent(showExtra=true)

component PanelContent
  props
    showExtra: bool
  view
    column
      text "Base"
      if showExtra
        text "Extra" testId="extra"
"##;
    let plan = contract::compile(src).expect("compile");
    let when_regions = plan
        .regions
        .iter()
        .filter(|r| r.kind == RegionKind::When)
        .count();
    // Both synthetic lazy tabpanel When regions stay; both constant `if showExtra`
    // branches inside them are pruned away.
    assert_eq!(
        when_regions, 2,
        "expected only the 2 lazy tabpanel When regions"
    );
}

#[test]
fn dead_branch_stateful_child_is_dropped_and_live_branch_stateful_child_works() {
    let src = r##"component App
  view
    column
      Switcher(mode="live")

component Switcher
  props
    mode: string
  view
    if mode == "dead"
      DeadCounter()
    else
      LiveCounter()

component DeadCounter
  state deadCount = 0
  action incDead
    deadCount = deadCount + 1
  task tickDead mount
    every(1000, incDead)
  view
    button press=incDead testId="dead-btn"
      text `${deadCount}`

component LiveCounter
  state liveCount = 0
  action incLive
    liveCount = liveCount + 1
  view
    button press=incLive testId="live-btn"
      text `${liveCount}` testId="live-val"
"##;
    let plan = contract::compile(src).expect("compile");
    assert!(
        plan.timers.is_empty(),
        "dead arm task timer should be pruned, found {}",
        plan.timers.len()
    );
    assert!(
        plan.slots
            .iter()
            .all(|s| !plan.str(s.name).starts_with("deadCount")),
        "dead arm state slot should be pruned"
    );
    assert!(
        plan.actions
            .iter()
            .all(|a| !plan.str(a.name).starts_with("incDead")),
        "dead arm action should be pruned"
    );

    let mut r = boot(src);
    assert_eq!(text_of(&r, "live-val"), "0");
    tap(&mut r, "live-btn");
    assert_eq!(text_of(&r, "live-val"), "1");
}

#[test]
fn root_if_still_refuses_lower_root_region() {
    let src = r##"component App
  view
    if true
      column
        text "nope"
"##;
    let err = contract::compile(src).expect_err("root if must remain refused");
    assert!(
        err.to_string().contains("lower-root-region"),
        "expected lower-root-region, got: {err}"
    );
}

#[test]
fn live_branch_with_computed_thunk_keeps_owner_parity_and_drops_dead_arm() {
    let src = r##"component App
  state count = 1
  action inc
    count = count + 1
  view
    column
      Wrapper(mode="live", label=`${count + 10}`)
      button press=inc testId="inc"
        text "Inc"

component Wrapper
  props
    mode: string
    label: string
  view
    if mode == "dead"
      Child(msg=`dead-${label}`)
    else
      Child(msg=`live-${label}`)

component Child
  props
    msg: string
  derive shown = `${msg}!`
  view
    text shown testId="shown"
"##;
    let plan = contract::compile(src).expect("compile");
    let shared = contract::lean::sharing_context(src, None).expect("sharing_context");
    assert_eq!(shared.regions.len(), plan.regions.len());
    assert!(shared
        .regions
        .iter()
        .enumerate()
        .all(|(i, r)| r.matches(&plan, i)));

    let mut r = boot(src);
    assert_eq!(text_of(&r, "shown"), "live-11!");
    tap(&mut r, "inc");
    assert_eq!(text_of(&r, "shown"), "live-12!");
}
