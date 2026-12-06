use super::*;

#[test]
fn realm_secret_reads_record_name_without_tripping_locked_read_failure() {
    let mut module = Module::new(
        "test",
        "secret.keep token user-presence optional",
        "revision",
    );
    module
        .signatures
        .insert("source".into(), (vec![], Shape::Unit));
    let mut store = Store::new(
        "secret.keep token user-presence optional",
        [("exact.presence.token".into(), b"locked".to_vec())],
    );
    assert!(module
        .step(
            &mut store,
            "source",
            "key".into(),
            br#"{"tag":0,"value":null,"reads":["token"]}"#,
        )
        .is_ok());
    assert_eq!(store.reads(), 1);
    assert_eq!(
        store.take_secret_reads(),
        exact_runner::StoreReadSet::Names(vec!["token".into()])
    );
    assert_eq!(
        store.take_locked_read(),
        None,
        "occupancy reads from the browser realm must not trip Store::get's locked-read error"
    );
}
