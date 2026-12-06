use super::{compatibility_id_pinned, Manifest};
use serde_json::json;

/// The compatibility inputs of an app that replicates `liked` to its watch.
fn sync(name: &str, liked: &str, other: &str) -> serde_json::Value {
    let dir = std::env::temp_dir().join(format!(
        "exact-compat-watch-sync-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/src")).unwrap();
    let dir = crate::TempDir(dir);
    std::fs::write(dir.join("data/src/lib.rs"), "pub struct App;\n").unwrap();
    std::fs::write(
        dir.join("data/Cargo.toml"),
        "[package]\nname = \"app-data\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app.json"),
        r#"{"name":"App","icons":[{"src":"assets/a.png"}],"app":{"id":"com.example.app","name":"App"},"watch":{"source":"watch.contract","component":"AppWatch","sync":{"state":["liked"]}},"deploy":{"origin":"continuous","bundles":"continuous"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("app.contract"),
        format!("component A\n  state liked = {liked} persist\n  state other = {other} persist\n  view\n    text \"hello\"\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("watch.contract"),
        format!(
            "component AppWatch\n  state liked = {liked} persist\n  view\n    text \"watch\"\n"
        ),
    )
    .unwrap();
    let manifest = Manifest::read(&dir).unwrap();
    compatibility_id_pinned(
        &dir,
        "ios",
        "aarch64-apple-ios",
        &manifest,
        Some(""),
        None,
        None,
        None,
        &serde_json::Value::Null,
        false,
    )
    .unwrap()
    .inputs["watchSync"]
        .clone()
}

/// The installed watch plan refuses a snapshot whose selected state is of
/// another type, so a plan that changes the type cannot reach that binary.
#[test]
fn a_selected_states_type_requires_a_new_binary() {
    let boolean = sync("boolean", "false", "false");
    assert_eq!(boolean["state"], json!(["liked"]));
    assert!(boolean["types"]["liked"].is_string(), "{boolean}");
    assert_ne!(boolean, sync("number", "0", "false"));
    assert_eq!(boolean, sync("unselected", "true", "0"));
}

/// Enum members in a selected state's `watchSync` identity are sorted so
/// reordering them keeps both `inputs.watchSync` and the compatibility id,
/// while adding a member or swapping record field order still moves them.
#[test]
fn reordering_enum_members_keeps_watch_sync_compat_ids() {
    let dir = std::env::temp_dir().join(format!(
        "exact-compat-watch-sync-enum-order-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/src")).unwrap();
    let dir = crate::TempDir(dir);
    std::fs::write(dir.join("data/src/lib.rs"), "pub struct App;\n").unwrap();
    std::fs::write(
        dir.join("data/Cargo.toml"),
        "[package]\nname = \"app-data\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app.json"),
        r#"{"name":"App","icons":[{"src":"assets/a.png"}],"app":{"id":"com.example.app","name":"App"},"watch":{"source":"watch.contract","component":"AppWatch","sync":{"state":["last"]}},"deploy":{"origin":"continuous","bundles":"continuous"}}"#,
    )
    .unwrap();
    let compat = |phone: &str, watch: &str, grants: &str| {
        std::fs::write(dir.join("app.contract"), phone).unwrap();
        std::fs::write(dir.join("watch.contract"), watch).unwrap();
        let manifest = Manifest::read(&dir).unwrap();
        compatibility_id_pinned(
            &dir,
            "ios",
            "aarch64-apple-ios",
            &manifest,
            Some(grants),
            None,
            None,
            None,
            &serde_json::Value::Null,
            false,
        )
        .unwrap()
    };

    // Moving the first member (pre-reorder vs post-reorder LocalAuthStatus.state)
    // produces the same watchSync identity and compatibility id.
    let app_enum = |members: &str| {
        format!(
            "component A\n  state last: option<enum<{members}>> = none persist\n  view\n    text \"hello\"\n"
        )
    };
    let watch_enum = |members: &str| {
        format!(
            "component AppWatch\n  state last: option<enum<{members}>> = none persist\n  view\n    text \"watch\"\n"
        )
    };
    let old_order = r#""granted", "prompt", "denied", "unknown""#;
    let new_order = r#""unknown", "granted", "prompt", "denied""#;
    let widened_order = r#""unknown", "granted", "prompt", "denied", "other""#;
    let before = compat(&app_enum(old_order), &watch_enum(old_order), "");
    let after = compat(&app_enum(new_order), &watch_enum(new_order), "");
    assert_eq!(before.inputs["watchSync"], after.inputs["watchSync"]);
    assert_eq!(before.id, after.id);
    let last_ty = after.inputs["watchSync"]["types"]["last"].as_str().unwrap();
    assert!(
        last_ty.find("\"denied\"").unwrap() < last_ty.find("\"granted\"").unwrap()
            && last_ty.find("\"granted\"").unwrap() < last_ty.find("\"prompt\"").unwrap()
            && last_ty.find("\"prompt\"").unwrap() < last_ty.find("\"unknown\"").unwrap(),
        "watchSync identity should list enum members sorted: {last_ty}"
    );
    let widened = compat(&app_enum(widened_order), &watch_enum(widened_order), "");
    assert_ne!(after.inputs["watchSync"], widened.inputs["watchSync"]);
    assert_ne!(after.id, widened.id);

    // List-wrapped enums also keep their watchSync identity and compatibility id across reorders.
    let list_phone = |members: &str| {
        format!(
            "component A\n  state last: enum<{members}>[] = [] persist\n  view\n    text \"hello\"\n"
        )
    };
    let list_watch = |members: &str| {
        format!(
            "component AppWatch\n  state last: enum<{members}>[] = [] persist\n  view\n    text \"watch\"\n"
        )
    };
    let list_za = compat(&list_phone(r#""z", "a""#), &list_watch(r#""z", "a""#), "");
    let list_az = compat(&list_phone(r#""a", "z""#), &list_watch(r#""a", "z""#), "");
    let list_zam = compat(
        &list_phone(r#""z", "a", "m""#),
        &list_watch(r#""z", "a", "m""#),
        "",
    );
    assert_eq!(list_za.inputs["watchSync"], list_az.inputs["watchSync"]);
    assert_eq!(list_za.id, list_az.id);
    assert_ne!(list_za.id, list_zam.id);

    // A phone syncing `last = some(auth.state)` from `@exact/local-auth` keeps
    // its compatibility id across package enum member reorders, and validates
    // against a watch entry spelling origin/main's member order.
    std::fs::create_dir_all(dir.join("strings")).unwrap();
    std::fs::write(dir.join("strings/en.json"), r#"{"lock":"Unlock."}"#).unwrap();
    let src_pkg = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../packages/local-auth");
    let dst_pkg = dir.join("node_modules/@exact/local-auth");
    std::fs::create_dir_all(&dst_pkg).unwrap();
    for file in ["package.json", "exact.json"] {
        std::fs::copy(src_pkg.join(file), dst_pkg.join(file)).unwrap();
    }
    for platform in ["apple", "android", "web"] {
        std::fs::create_dir_all(dst_pkg.join(platform)).unwrap();
        std::fs::copy(
            src_pkg.join(platform).join("exact.json"),
            dst_pkg.join(platform).join("exact.json"),
        )
        .unwrap();
    }
    let phone_auth = "use localAuthStatus, LocalAuthStatus from \"@exact/local-auth\"\n\ncomponent A\n  resource auth = localAuthStatus() as shape LocalAuthStatus\n  state last = none persist\n  action record\n    last = some(auth.state)\n  view\n    button \"Record\" press=record\n";
    let watch_old = watch_enum(old_order);
    let pkg_a = compat(phone_auth, &watch_old, "device.local-auth lock");
    let pkg_json = dst_pkg.join("exact.json");
    let mut decl: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&pkg_json).unwrap()).unwrap();
    decl["shapes"]["LocalAuthStatus"]["state"] = "enum<unknown|denied|prompt|granted>".into();
    std::fs::write(&pkg_json, decl.to_string()).unwrap();
    let pkg_b = compat(phone_auth, &watch_old, "device.local-auth lock");
    assert_eq!(pkg_a.inputs["watchSync"], pkg_b.inputs["watchSync"]);
    assert_eq!(pkg_a.id, pkg_b.id);

    let manifest = Manifest::read(&dir).unwrap();
    let watch = manifest.watch().unwrap().unwrap();
    let phone = contract::compile_path(&dir.join("app.contract")).unwrap();
    let watch_plan = contract::compile_path(&dir.join("watch.contract")).unwrap();
    contract::watch_sync::plans(&watch.sync, &phone, &watch_plan).unwrap();
}
