//! @ref LLP 1038 §3 (a traversal's `go`), D7 — a Back or Forward of the
//! web's session history reaches the runner with its entry's stamp
//! (`Event::Traversal`, `Runner::host_go`), which only the input's own action
//! takes.
use exact_kernel::Kernel;
use exact_plan::Value;
use exact_route::{Traversal, Traversed};
use exact_runner::{DataError, DataSource, Event, InputCommit, Runner};

#[derive(Default)]
struct Data;
impl DataSource for Data {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        Ok(Value::Unit)
    }
}

const APP: &str = r#"routes nav
  home "/"
    a "/a"
    b "/b"
    c "/c"

component App
  state armed = false
  task soon when armed
    after(1000, jump)
  action arm
    armed = true
  action jump
    armed = false
    nav = go(nav, "/a")
  action follow(url: string)
    nav = go(nav, url)
  action open(url: string)
    nav = push(nav, url)
  action back
    nav = go(nav, "/a")
  action cover(url: string)
    nav = push(replace(nav, url), "/b")
  action coverDeep(url: string)
    nav = push(push(replace(nav, url), "/b"), "/a")
  view
    main navigationKey=`${top(nav).id}` navigationBack="back" navigate=follow testId="navigation"
      for e in stack(nav) key=e.id
        column navigationKey=`${e.id}`
          button "Back" id="back" press=back testId=`back-${e.id}`
          button "arm" press=arm testId=`arm-${e.id}`
"#;

/// `/ → /a → /b → /a → /c`, each by `push`
fn boot() -> Runner<Data> {
    let plan = contract::compile(APP).unwrap();
    let mut r = Runner::boot(
        plan,
        Data,
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    for url in ["/a", "/b", "/a", "/c"] {
        r.act("open", vec![Value::str(url)]).unwrap();
    }
    r.take_router_change();
    r
}

fn ids(r: &Runner<Data>) -> Vec<u64> {
    let router = r.carry().router.unwrap().1;
    exact_route::stack(&router).iter().map(|e| e.id).collect()
}

fn view(r: &Runner<Data>, id: &str) -> exact_kernel::ViewId {
    let key = r.kernel().find_first_by_test_id(id).unwrap();
    r.kernel().node_by_key(key).unwrap().id
}

/// The first `/a`'s entry, delivered from `/c`'s
fn to_first(delivery: u64) -> Traversal {
    Traversal {
        delivery,
        source: 4,
        visit: Some(1),
        tab: "home".into(),
        location: "/a".into(),
        beneath: vec![(0, Some("/".into()))],
    }
}

fn traverse(r: &mut Runner<Data>, view: exact_kernel::ViewId, event: Event, t: Traversal) {
    let event = Event::Traversal(Box::new((event, t)));
    let a = r.dispatch_at_with_receipt(view, event, 0.0, |c| {
        assert!(matches!(c, InputCommit::Committed { .. }), "{c:?}");
    });
    assert!(a.error.is_none(), "{:?}", a.error);
}

#[test]
fn a_back_returns_to_the_entrys_visit_through_navigate_a_press_or_the_runners_own_go() {
    // Unstamped, `go(nav, "/a")` returns to the nearest `/a`
    let mut r = boot();
    assert_eq!(ids(&r), [0, 1, 2, 3, 4]);
    let nav = view(&r, "navigation");
    r.dispatch_at(nav, Event::Navigate("/a".into()), 0.0);
    assert_eq!(ids(&r), [0, 1, 2, 3]);
    assert_eq!(r.take_router_change().unwrap().traversed, None);
    // An entry this document did not write names no visit: the `go` is an
    // ordinary one, and its change is still that delivery's
    let mut r = boot();
    let unowned = Traversal {
        visit: None,
        ..to_first(3)
    };
    let nav = view(&r, "navigation");
    traverse(&mut r, nav, Event::Navigate("/a".into()), unowned);
    assert_eq!(ids(&r), [0, 1, 2, 3]);
    let change = r.take_router_change().unwrap();
    assert_eq!((change.delivery, change.traversed), (Some(3), None));
    // The root's `navigate` with the first `/a`'s stamp, and the authored
    // Back control pressed with it, return to that visit
    for target in ["navigation", "back-4"] {
        let mut r = boot();
        let event = match target {
            "navigation" => Event::Navigate("/a".into()),
            _ => Event::Press,
        };
        let target_view = view(&r, target);
        traverse(&mut r, target_view, event, to_first(9));
        assert_eq!(ids(&r), [0, 1], "{target}");
        let change = r.take_router_change().unwrap();
        let receipt = Traversed {
            delivery: 9,
            top: 1,
            rebound: vec![],
        };
        assert_eq!(
            (change.top, change.traversed, change.delivery),
            (1, Some(receipt), Some(9)),
            "{target}"
        );
    }
    // The runner's own `go` (no `navigate` heard it): Forward to `/b`'s
    // entry makes the visit Back dropped again above the first `/a`
    let mut r = boot();
    assert!(r.host_go("/a", Some(&to_first(1))).unwrap().is_some());
    let forward = Traversal {
        delivery: 2,
        source: 1,
        visit: Some(2),
        tab: "home".into(),
        location: "/b".into(),
        beneath: vec![(0, Some("/".into())), (1, Some("/a".into()))],
    };
    r.take_router_change();
    assert!(r.host_go("/b", Some(&forward)).unwrap().is_some());
    assert_eq!(ids(&r), [0, 1, 5]);
    let receipt = Traversed {
        delivery: 2,
        top: 5,
        rebound: vec![(2, 5)],
    };
    assert_eq!(r.take_router_change().unwrap().traversed, Some(receipt));
    // A traversal to the visit shown changes no value, and still commits,
    // for its receipt
    let here = Traversal {
        delivery: 3,
        source: 5,
        visit: Some(5),
        ..forward
    };
    assert!(r.host_go("/b", Some(&here)).unwrap().is_some());
    assert_eq!(r.take_router_change().unwrap().traversed.unwrap().top, 5);
}

/// Work that falls due before the input runs without its stamp, and so
/// does any later input: an input that no action heard leaves none behind.
/// The input's own change says so, apart from the change before it.
#[test]
fn only_the_inputs_own_action_takes_the_traversal() {
    let mut r = boot();
    let arm = view(&r, "arm-4");
    assert!(r.dispatch_at(arm, Event::Press, 0.0).error.is_none());
    r.take_router_change();
    // The timer is overdue when the Back arrives: its `go(nav, "/a")` runs
    // first and returns to the nearest `/a`; the handler's `go` then finds
    // another top than the stamp's source, and is an ordinary one
    let nav = view(&r, "navigation");
    let event = Event::Traversal(Box::new((Event::Navigate("/b".into()), to_first(1))));
    let a = r.dispatch_at_with_receipt(nav, event, 1500.0, |_| {});
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(ids(&r), [0, 1, 2]);
    let changes: Vec<_> = std::iter::from_fn(|| r.take_router_change())
        .map(|c| (c.top, c.delivery, c.traversed.is_some()))
        .collect();
    assert_eq!(changes, [(3, None, false), (2, Some(1), false)]);
    // A stamped input whose view hears no `navigate` leaves no stamp for the
    // next input's action
    let mut r = boot();
    let row = view(&r, "arm-4");
    let event = Event::Traversal(Box::new((Event::Navigate("/a".into()), to_first(1))));
    r.dispatch_at_with_receipt(row, event, 0.0, |_| {});
    let nav = view(&r, "navigation");
    r.dispatch_at(nav, Event::Navigate("/a".into()), 0.0);
    assert_eq!(ids(&r), [0, 1, 2, 3]);
}

/// A push over a `replace` of the visit shown names that visit at its whole location, its fragment included, however
/// deep it now stands, so the web's history moves the visit's entry there before it pushes (LLP 1038 D7), and a path
/// change while covered asks for a first-display scroll when back reveals it, once (LLP 1153 D5, D5.1).
#[test]
fn a_push_over_a_replace_names_the_shown_visits_whole_location() {
    let mut r = boot();
    // `/c` takes a fragment; the visit pushed over it takes another path and a fragment; then that one's replace has two
    // pushes over it
    for (action, location, shown) in [
        ("cover", "/c#top", 4),
        ("cover", "/a#x", 5),
        ("coverDeep", "/c", 6),
    ] {
        r.act(action, vec![Value::str(location)]).unwrap();
        let change = r.take_router_change().unwrap();
        assert_eq!(change.previous, Some((shown, location.to_owned())));
    }
    // Pop back through 8 -> 7 -> 6 (path-replaced while covered -> first-display scroll) -> 5 (path+fragment replaced
    // while covered -> first-display fragment scroll), then push and pop back to 5 again (no second scroll).
    assert!(r.host_back(8).unwrap().is_some());
    assert!(!r.take_router_change().unwrap().scroll);
    assert!(r.host_back(7).unwrap().is_some());
    let first_c = r.take_router_change().unwrap();
    assert_eq!(
        (first_c.top, first_c.url.as_str(), first_c.scroll),
        (6, "/c", true)
    );
    assert!(r.host_back(6).unwrap().is_some());
    let first_a = r.take_router_change().unwrap();
    assert_eq!(
        (
            first_a.top,
            first_a.url.as_str(),
            first_a.fragment.as_str(),
            first_a.scroll
        ),
        (5, "/a", "x", true)
    );
    r.act("open", vec![Value::str("/b")]).unwrap();
    r.take_router_change();
    assert!(r.host_back(9).unwrap().is_some());
    let second_a = r.take_router_change().unwrap();
    assert_eq!((second_a.top, second_a.scroll), (5, false));
}
