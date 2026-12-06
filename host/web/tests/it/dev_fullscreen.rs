//! Web wasm `fullscreen` (bit 25 of the web facts word) integration tests.

use exact_runner::{DataError, DataSource, Value};

#[derive(Default)]
struct NoData;
impl DataSource for NoData {
    fn query(&mut self, s: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::UnknownSource(s.into()))
    }
}

/// LLP 1039 D7: bit 25 of the web facts word carries `fullscreen` through
/// `set_preferences` (separate from `set_view` on the web per Option A), asks
/// only readers that declare `fullscreen`, and updates `state.device.fullscreen`
/// without a reader.
#[test]
fn fullscreen_bit_25_updates_preferences_and_device_without_collapsing_into_resize() {
    let source = "shape Viewport\n  width: number\n  fullscreen: bool\n  displayMode: string\nshape SizeOnly\n  width: number\ncomponent App\n  resource viewport = exactViewport() as shape Viewport\n  resource sizeOnly = exactViewport() as shape SizeOnly\n  view\n    text `${viewport.width}:${viewport.fullscreen}:${sizeOnly.width}`\n";
    let plan = contract::bake(contract::compile(source).unwrap(), NoData)
        .unwrap()
        .encode();
    let mut bridge = exact_web::abi::Bridge::new();
    bridge.set_links(exact_web::HostLinks::ALL);
    let browser_bits = (1 << 29) | (1 << 9) | (1 << 17);
    bridge.set_preferences(browser_bits);
    bridge.boot(&plan, NoData, 800.0, 600.0, "/");
    let agent = |bridge: &mut exact_web::abi::Bridge<NoData>, op: &[u8]| {
        let n = bridge.input_write(op);
        let len = bridge.agent(n);
        serde_json::from_slice::<serde_json::Value>(bridge.output_bytes(len as usize)).unwrap()
    };
    let state = agent(&mut bridge, br#"{"op":"state"}"#);
    assert_eq!(state["resources"]["viewport"]["fullscreen"], false);
    assert_eq!(state["device"]["fullscreen"], false);
    assert_eq!(state["device"]["displayMode"], "browser");
    // Resize with unchanged fullscreen bit asks both viewport readers once (`viewport`).
    let since = agent(&mut bridge, br#"{"op":"logs"}"#)["next"].clone();
    bridge.resize(1920.0, 1080.0, browser_bits, 0.0);
    let logs = agent(
        &mut bridge,
        format!(r#"{{"op":"logs","since":{since}}}"#).as_bytes(),
    )
    .to_string();
    assert!(logs.contains("viewport (2 asked again)"), "{logs}");
    assert!(!logs.contains("preferences ("), "{logs}");
    assert_eq!(
        agent(&mut bridge, br#"{"op":"state"}"#)["resources"]["viewport"]["fullscreen"],
        false
    );
    // Subsequent fullscreen bit flip at fixed size commits once (`preferences`) asking only `viewport`.
    let since = agent(&mut bridge, br#"{"op":"logs"}"#)["next"].clone();
    let full_bits = browser_bits | (1 << 25);
    bridge.resize(1920.0, 1080.0, full_bits, 0.0);
    let logs = agent(
        &mut bridge,
        format!(r#"{{"op":"logs","since":{since}}}"#).as_bytes(),
    )
    .to_string();
    assert!(logs.contains("preferences (1 asked again)"), "{logs}");
    assert!(!logs.contains("viewport ("), "{logs}");
    let state = agent(&mut bridge, br#"{"op":"state"}"#);
    assert_eq!(state["resources"]["viewport"]["fullscreen"], true);
    assert_eq!(state["resources"]["viewport"]["displayMode"], "browser");
    assert_eq!(state["device"]["fullscreen"], true);
    // Repeated report commits nothing.
    let len = bridge.resize(1920.0, 1080.0, full_bits, 0.0);
    assert_eq!(
        std::str::from_utf8(bridge.output_bytes(len as usize))
            .unwrap()
            .matches("\"op\"")
            .count(),
        0
    );
    // Simultaneous size and bit 25 change keeps two separate commits (viewport, then preferences).
    let since = agent(&mut bridge, br#"{"op":"logs"}"#)["next"].clone();
    bridge.resize(800.0, 600.0, browser_bits, 0.0);
    let logs = agent(
        &mut bridge,
        format!(r#"{{"op":"logs","since":{since}}}"#).as_bytes(),
    )
    .to_string();
    assert!(logs.contains("viewport (2 asked again)"), "{logs}");
    assert!(logs.contains("preferences (1 asked again)"), "{logs}");
    // Without an app reader, `state.device.fullscreen` still updates.
    let bare = contract::bake(
        contract::compile("component App\n  view\n    text \"hi\"\n").unwrap(),
        NoData,
    )
    .unwrap()
    .encode();
    let mut bare_bridge = exact_web::abi::Bridge::new();
    bare_bridge.set_links(exact_web::HostLinks::ALL);
    bare_bridge.boot(&bare, NoData, 800.0, 600.0, "/");
    assert_eq!(
        agent(&mut bare_bridge, br#"{"op":"state"}"#)["device"]["fullscreen"],
        false
    );
    bare_bridge.resize(800.0, 600.0, 1 << 25, 0.0);
    assert_eq!(
        agent(&mut bare_bridge, br#"{"op":"state"}"#)["device"]["fullscreen"],
        true
    );

    // A plan whose `exactViewport()` reader omits `fullscreen` preserves main's
    // journal causes and commit count for preferences, fold, combined size+preferences,
    // and fullscreen-only reports.
    let plain_src = "shape Viewport\n  width: number\n  prefersColorScheme: string\n  devicePosture: string\ncomponent App\n  resource viewport = exactViewport() as shape Viewport\n  view\n    text `${viewport.width}:${viewport.prefersColorScheme}:${viewport.devicePosture}`\n";
    let plain = contract::bake(contract::compile(plain_src).unwrap(), NoData)
        .unwrap()
        .encode();
    let mut plain_bridge = exact_web::abi::Bridge::new();
    plain_bridge.set_links(exact_web::HostLinks::ALL);
    plain_bridge.set_preferences(browser_bits);
    plain_bridge.boot(&plain, NoData, 800.0, 600.0, "/");
    let logs_since = |b: &mut exact_web::abi::Bridge<NoData>, since: &serde_json::Value| {
        agent(b, format!(r#"{{"op":"logs","since":{since}}}"#).as_bytes())
    };
    // Color-scheme change alone journals `preferences`, not `viewport`.
    let since = agent(&mut plain_bridge, br#"{"op":"logs"}"#)["next"].clone();
    plain_bridge.resize(800.0, 600.0, browser_bits | 16, 0.0);
    let dark_logs = logs_since(&mut plain_bridge, &since).to_string();
    assert!(
        dark_logs.contains("preferences (1 asked again)"),
        "{dark_logs}"
    );
    assert!(!dark_logs.contains("viewport ("), "{dark_logs}");
    // Fold change alone journals `fold`, not `viewport`.
    let since = agent(&mut plain_bridge, br#"{"op":"logs"}"#)["next"].clone();
    let folded_bits = (1 << 29) | 16 | 256 | (2 << 9) | (1 << 17);
    plain_bridge.resize(800.0, 600.0, folded_bits, 0.0);
    let fold_logs = logs_since(&mut plain_bridge, &since).to_string();
    assert!(fold_logs.contains("fold (1 asked again)"), "{fold_logs}");
    assert!(!fold_logs.contains("viewport ("), "{fold_logs}");
    // Simultaneous size and color-scheme change keeps two separate commits.
    let since = agent(&mut plain_bridge, br#"{"op":"logs"}"#)["next"].clone();
    plain_bridge.resize(1000.0, 700.0, folded_bits & !16, 0.0);
    let both_logs = logs_since(&mut plain_bridge, &since).to_string();
    assert!(
        both_logs.contains("viewport (1 asked again)"),
        "{both_logs}"
    );
    assert!(
        both_logs.contains("preferences (1 asked again)"),
        "{both_logs}"
    );
    // Fullscreen-only toggle at fixed size commits nothing and updates `state.device.fullscreen`.
    let since = agent(&mut plain_bridge, br#"{"op":"logs"}"#)["next"].clone();
    let len = plain_bridge.resize(1000.0, 700.0, (folded_bits & !16) | (1 << 25), 0.0);
    let batch = std::str::from_utf8(plain_bridge.output_bytes(len as usize)).unwrap();
    assert_eq!(batch.matches("\"op\"").count(), 0, "{batch}");
    let fs_logs = logs_since(&mut plain_bridge, &since);
    assert_eq!(fs_logs["lines"].as_array().unwrap().len(), 0, "{fs_logs}");
    assert_eq!(
        agent(&mut plain_bridge, br#"{"op":"state"}"#)["device"]["fullscreen"],
        true
    );

    // A refused fullscreen change rolls back `fullscreen` cleanly without losing size.
    let guard_source = "shape V\n  height: number\n  fullscreen: bool\ncomponent App\n  resource v = exactViewport() as shape V\n  derive guard = 1 / (v.fullscreen ? 0 : 1)\n  view\n    text `${guard} ${v.height} ${v.fullscreen}`\n";
    let guard_plan = contract::bake(contract::compile(guard_source).unwrap(), NoData)
        .unwrap()
        .encode();
    let mut guard_bridge = exact_web::abi::Bridge::new();
    guard_bridge.set_links(exact_web::HostLinks::ALL);
    guard_bridge.boot(&guard_plan, NoData, 800.0, 400.0, "/");
    let len = guard_bridge.resize(800.0, 400.0, 1 << 25, 0.0);
    let refused = std::str::from_utf8(guard_bridge.output_bytes(len as usize)).unwrap();
    assert!(refused.contains("NonFiniteValue"), "{refused}");
    let after = agent(&mut guard_bridge, br#"{"op":"state"}"#);
    assert_eq!(after["resources"]["v"]["height"], 400);
    assert_eq!(after["resources"]["v"]["fullscreen"], false);
    assert_eq!(after["device"]["fullscreen"], false);
}
