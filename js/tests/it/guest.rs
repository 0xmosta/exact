//! A guest app's TypeScript through the Apple host's guest boot (LLP 1217 G1, G8): admitted by its module receipt,
//! loaded at boot and answering its page's resources in the first frame; refused when it asks for grants.
#![cfg(all(exact_js_engine, target_os = "macos"))]

use exact_apple::abi::{Bridge, Hooks};
use exact_js::Module;
use exact_runner::HostedSource;
use sha2::{Digest, Sha256};

const GUEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest.hbc"));
const GRANTED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shared-load.hbc"));
const PAGE: &str = "shape Next\n  value: number\n\ncomponent App\n  resource next = nextPrime(5) as shape Next else empty()\n  view\n    text `Next ${next.value}` testId=\"next\"\n";

/// A guest booted from `module` under app `app`, as a bake would write its plan and receipt, and its first batch
fn boot(app: &str, module: &[u8]) -> (Bridge<HostedSource<Module>>, serde_json::Value) {
    // The host links the executor, as an app with TypeScript does
    let _ = Module::new(Vec::new(), "test.host", "");
    let mut plan = contract::compile(PAGE).unwrap();
    plan.app_id = app.into();
    let plan = plan.encode();
    let receipt = serde_json::json!({"version": 1, "abi": 1, "bytecodeVersion": exact_js::BYTECODE_VERSION,
        "appId": app, "grants": "",
        "module": {"file": "app.hbc", "bytes": module.len(), "sha256": format!("{:x}", Sha256::digest(module))},
        "plan": {"file": "app.plan", "bytes": plan.len(), "sha256": format!("{:x}", Sha256::digest(&plan))}})
    .to_string();
    let mut bridge = Bridge::<HostedSource<Module>>::new();
    bridge.input_write(&[&plan, receipt.as_bytes(), module].concat());
    let out = bridge.boot_guest(
        [plan.len(), receipt.len(), module.len()],
        Hooks::none(),
        320.0,
        200.0,
    );
    let batch = serde_json::from_slice(bridge.output_bytes(out as usize)).unwrap();
    (bridge, batch)
}

#[test]
fn a_guest_s_typescript_answers_its_page_in_the_first_frame() {
    let (mut bridge, batch) = boot("test.guest", GUEST);
    assert!(batch["error"].is_null(), "{batch}");
    let n = bridge.input_write(br#"{"op":"tree"}"#);
    let len = bridge.agent(n) as usize;
    let tree = String::from_utf8_lossy(bridge.output_bytes(len)).into_owned();
    assert!(tree.contains("Next 7"), "{tree}");
}

/// A module with grants would fetch, store or keep secrets for a page that did not grant them
#[test]
fn a_guest_whose_module_asks_for_grants_is_refused() {
    let (_, batch) = boot("test.shared-load", GRANTED);
    assert!(
        batch["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("guest logic:")),
        "{batch}"
    );
}
