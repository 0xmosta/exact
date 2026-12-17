use super::*;
use exact_runner::HostedSource;

/// A guest app boots from its plan alone: no data, no executor, its tree laid out at the size it is given
#[test]
fn a_guest_boots_its_plan_with_no_data_or_executor() {
    let plan = contract::compile(
        "component App\n  state taps = 0\n  action tap\n    taps = taps + 1\n  view\n    button press=tap testId=\"b\"\n      text `Taps ${taps}`\n",
    )
    .unwrap()
    .encode();
    let mut bridge = Bridge::<HostedSource<StorageModule>>::new();
    let len = bridge.input_write(&plan);
    let out = bridge.boot_guest([len, 0, 0], Hooks::none(), 320.0, 200.0);
    let batch: serde_json::Value =
        serde_json::from_slice(bridge.output_bytes(out as usize)).unwrap();
    assert!(batch["error"].is_null(), "{batch}");
    let kernel = bridge.host.as_ref().unwrap().runner().kernel();
    assert_eq!(kernel.find_by_test_id("b").len(), 1);
    assert!(bridge.executor.is_none());
}

/// Bytes that are no plan of this Exact, as an old message's plan after an update, are refused with the reason,
/// and nothing boots
#[test]
fn a_guest_refuses_bytes_that_are_no_plan_of_this_exact() {
    let mut bridge = Bridge::<HostedSource<StorageModule>>::new();
    let len = bridge.input_write(b"not a plan");
    let out = bridge.boot_guest([len, 0, 0], Hooks::none(), 320.0, 200.0);
    let batch: serde_json::Value =
        serde_json::from_slice(bridge.output_bytes(out as usize)).unwrap();
    assert!(
        batch["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("boot:")),
        "{batch}"
    );
    assert!(bridge.host.is_none());
}

/// A module receipt with no bytecode is a guest whose TypeScript did not arrive: refused, not run as Contract alone
#[test]
fn a_guest_refuses_a_module_receipt_without_its_bytecode() {
    let plan = contract::compile("component App\n  view\n    text \"Hi\"\n")
        .unwrap()
        .encode();
    let receipt = br#"{"abi":1}"#;
    let mut bridge = Bridge::<HostedSource<StorageModule>>::new();
    bridge.input_write(&[plan.as_slice(), receipt].concat());
    let out = bridge.boot_guest([plan.len(), receipt.len(), 0], Hooks::none(), 320.0, 200.0);
    let batch: serde_json::Value =
        serde_json::from_slice(bridge.output_bytes(out as usize)).unwrap();
    assert!(
        batch["error"]
            .as_str()
            .is_some_and(|e| e.contains("receipt with no bytecode")),
        "{batch}"
    );
    assert!(bridge.host.is_none());
}
