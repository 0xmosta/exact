//! The panic hook is process-wide, so this test has its own process.

#[test]
fn a_panic_notes_its_message_and_location() {
    let path = std::env::temp_dir().join(format!("exact-panic-note-{}.json", std::process::id()));
    exact_apple::panic_note::note_panics(path.clone());
    let line = line!() + 1;
    let _ = std::panic::catch_unwind(|| panic!("the {} panic", "formatted"));
    let note: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(note["message"], "the formatted panic");
    assert_eq!(note["location"], format!("{}:{line}", file!()));
}
