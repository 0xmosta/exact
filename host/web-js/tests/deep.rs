//! `exact-web-js` compiles a contract of the supported depth. A debug build needs more stack for
//! that than Windows gives a main thread.

use std::process::Command;

#[test]
fn js_takes_120_nested_columns() {
    let mut app = String::from("component App\n  view\n");
    for depth in 2..122 {
        app += &format!("{}column\n", "  ".repeat(depth));
    }
    app += &format!("{}text \"Deep\"\n", "  ".repeat(122));
    let dir = std::env::temp_dir().join(format!("exact-web-js-deep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("app.contract");
    std::fs::write(&file, app).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_exact-web-js"))
        .arg("js")
        .arg(&file)
        .arg("-o")
        .arg(dir.join("out"))
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{}: {said}", run.status);
}
