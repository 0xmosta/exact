//! The events the JS target binds.
/// @ref LLP 1057.001 §8.1 — the web has no swipe of the platform's: a `swipe`
/// is a plain listener of an event nothing fires, and links no motion.
#[test]
fn a_swipe_binds_an_event_nothing_fires() {
    let source = "component App\n  action hide\n    let n = 1\n  view\n    column swipe=hide swipe-flick=\"down\"\n      text \"bar\"\n";
    let emitted = crate::emit::emit(&contract::compile(source).unwrap(), false, false).unwrap();
    assert!(emitted.js.contains("\"swipe\""), "{}", emitted.js);
    assert!(!emitted.motion);
}

/// @ref LLP 1057.001 §4.1 — touch-web pinch stays silent (expo/exact#1804)
/// and emits no listener or motion dependency.
#[test]
fn pinch_and_pinchrelease_emit_no_web_listeners() {
    let source = "component App\n  state s = 1\n  action onPinch(scale: number, x: number, y: number)\n    s = scale\n  view\n    box pinch=onPinch pinchrelease=onPinch\n      text `${s}`\n";
    let emitted = crate::emit::emit(&contract::compile(source).unwrap(), false, false).unwrap();
    assert!(!emitted.js.contains("\"pinch\""), "{}", emitted.js);
    assert!(!emitted.js.contains("\"pinchrelease\""), "{}", emitted.js);
    assert!(!emitted.js.contains("$on("), "{}", emitted.js);
    assert!(!emitted.motion);
}

/// The root hears a key with nothing focused, so its `key` handler alone makes it no Tab stop; a `press` does, and
/// on any other node either does (`exact_web`'s `tab_stop`; docs/contract-grammar.md, "Keys").
#[test]
fn a_key_handler_makes_a_tab_stop_of_any_node_but_the_root() {
    let stops = |root: &str| {
        let source = format!(
            "component App\n  action heard(key: string)\n  action pressed\n  view\n    column {root}\n      column key=heard\n        text \"Inner\"\n"
        );
        let plan = contract::compile(&source).unwrap();
        let js = crate::emit::emit(&plan, false, false).unwrap().js;
        js.matches("tabindex").count()
    };
    assert_eq!(stops("testId=\"root\""), 1);
    assert_eq!(stops("key=heard keyup=heard"), 1);
    assert_eq!(stops("key=heard press=pressed"), 2);
}

/// A bound `tabindex` on a pressable/keyed element must not emit a static `"tabindex":"0"`
/// attribute first; it defers the `"0"` fallback to `P` so SSR and adoption write the bound
/// value directly while dynamic `null` values still fall back to `"0"`.
#[test]
fn a_bound_tabindex_omits_the_static_zero_default_and_passes_fallback() {
    let emit = |node: &str| {
        let source = format!(
            "component App\n  state stop = 0\n  action pick\n    stop = 1\n  view\n    column\n      {node}\n"
        );
        let plan = contract::compile(&source).unwrap();
        crate::emit::emit(&plan, false, false).unwrap().js
    };

    let bound_press = emit("text \"Cell\" tabindex=(stop == 0 ? 0 : -1) press=pick");
    assert!(
        !bound_press.contains("\"tabindex\":\"0\""),
        "must not emit static tabindex=0: {bound_press}"
    );
    assert!(
        bound_press.contains(",\"tabindex\",") && bound_press.contains(",\"0\");"),
        "must pass tab-stop fallback to P: {bound_press}"
    );

    let bound_plain = emit("text \"Plain\" tabindex=(stop == 0 ? 0 : -1)");
    assert!(bound_plain.contains(",\"tabindex\","), "{bound_plain}");
    assert!(
        !bound_plain.contains(",\"0\");"),
        "non-tab-stop must not get a 0 fallback: {bound_plain}"
    );

    let absent_press = emit("text \"Default\" press=pick");
    assert!(
        absent_press.contains("\"tabindex\":\"0\""),
        "absent tabindex keeps static tab-stop default: {absent_press}"
    );

    let literal_neg_press = emit("text \"Negative\" tabindex=-1 press=pick");
    assert!(
        literal_neg_press.contains("\"tabindex\":\"-1\""),
        "{literal_neg_press}"
    );
    assert!(
        !literal_neg_press.contains(",\"tabindex\","),
        "{literal_neg_press}"
    );
}
