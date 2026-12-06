use super::Manifest;

fn app(name: &str) -> crate::TempDir {
    let dir = std::env::temp_dir().join(format!("exact-compat-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/src")).unwrap();
    std::fs::write(dir.join("data/src/lib.rs"), "pub struct App;\n").unwrap();
    std::fs::write(
        dir.join("data/Cargo.toml"),
        "[package]\nname = \"app-data\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app.json"),
        r#"{"name":"App","icons":[{"src":"assets/a.png"}],"app":{"id":"com.example.app","name":"App"},"host":{"ios":{"minimumOS":"17.0","backgroundModes":["fetch"]}},"deploy":{"origin":"continuous","bundles":"continuous"}}"#,
    )
    .unwrap();
    crate::TempDir(dir)
}

#[test]
fn viewport_fullscreen_moves_compat_id_only_when_read() {
    let dir = app("viewport-fullscreen");
    let manifest = Manifest::read(&dir).unwrap();
    let compat_for = |src: &str| {
        std::fs::write(dir.join("app.contract"), src).unwrap();
        super::compatibility_id(
            &dir,
            "macos",
            "aarch64-apple-darwin",
            &manifest,
            Some(""),
            false,
        )
        .unwrap()
    };
    let without = compat_for("shape V\n  width: number\ncomponent App\n  resource v = exactViewport() as shape V\n  view\n    text `${v.width}`\n");
    assert!(without.inputs.get("viewportFullscreen").is_none());
    assert_eq!(without.id, super::compatibility_digest(&without.inputs));

    let with = compat_for("shape V\n  width: number\n  fullscreen: bool\ncomponent App\n  resource v = exactViewport() as shape V\n  view\n    text (v.fullscreen ? \"f\" : \"w\")\n");
    assert_eq!(with.inputs["viewportFullscreen"], serde_json::json!(true));
    assert_ne!(with.id, without.id);
    let mut stripped = with.inputs.clone();
    stripped
        .as_object_mut()
        .unwrap()
        .remove("viewportFullscreen");
    assert_eq!(stripped, without.inputs);
    assert_eq!(super::compatibility_digest(&stripped), without.id);
    std::fs::remove_dir_all(dir).unwrap();
}
