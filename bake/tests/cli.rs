//! `exact-bake compat`, the compatibility id on the command line (LLP 1030 D3a).
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

struct App(PathBuf);
impl App {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("exact-bake-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, source).unwrap();
        path
    }
}
impl Drop for App {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn cargo_rebakes_the_watch_entry_and_its_import_for_generated_hosts() {
    check_watch_rebake(
        "cargo_rebakes_the_watch_entry_and_its_import_for_generated_hosts",
        true,
    );
}

#[test]
fn cargo_rebakes_the_watch_entry_and_its_import_for_handwritten_hosts() {
    check_watch_rebake(
        "cargo_rebakes_the_watch_entry_and_its_import_for_handwritten_hosts",
        false,
    );
}

fn check_watch_rebake(test: &str, generated: bool) {
    if std::env::var_os("EXACT_TEST_WATCH_BAKE").is_some() {
        println!(); // Start the first Cargo directive on its own line after libtest's output.
        if generated {
            exact_bake::host::bake(
                "ios",
                "",
                &exact_bake::host::Shape::APP,
                (),
                false,
                "()",
                "()",
                |_| Some(String::new()),
            );
        } else {
            let app = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
            let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            let target = std::env::var("TARGET").unwrap();
            println!("cargo:rerun-if-changed=app.json");
            let source = app.join("app.contract");
            let plan = if source.exists() {
                contract::compile_path(&source).unwrap()
            } else {
                contract::compile("component App\n  view\n    text \"PREBUILT\"\n").unwrap()
            };
            let baked = contract::bake(plan, ()).unwrap();
            std::fs::write(out.join("app.plan"), baked.encode()).unwrap();
            let manifest = contract::Manifest::read(&app).unwrap();
            exact_bake::compatibility_id(&app, "ios", &target, &manifest, Some(""), false).unwrap();
        }
        return;
    }

    let mut app = App::new(test);
    app.0 = app.0.canonicalize().unwrap();
    app.write(
        "Cargo.toml",
        "[workspace]\n[package]\nname = 'watch-fixture'\nversion = '0.0.0'\nedition = '2021'\n[lib]\npath = 'lib.rs'\n",
    );
    app.write("lib.rs", "");
    // Reuse this binary as the baker so the fixture only compiles its own crate.
    app.write(
        "build.rs",
        &format!(
            r#"fn main() {{
                let status = std::process::Command::new({:?})
                    .args(["--exact", "{test}", "--nocapture"])
                    .env("EXACT_TEST_WATCH_BAKE", "1")
                    .status().unwrap();
                assert!(status.success());
            }}"#,
            std::env::current_exe().unwrap(),
        ),
    );
    let manifest = r#"{"app":{"id":"com.exact.watch-fixture","name":"Watch fixture"},"rust":false,"deploy":{"store":{"ios":"0"}}}"#;
    let mut with_watch: Value = serde_json::from_str(manifest).unwrap();
    with_watch["watch"] = serde_json::json!({"source":"wrist.contract","component":"Watch"});
    app.write("app.json", &with_watch.to_string());
    let main = app.write(
        "app.contract",
        "component App\n  view\n    text \"PHONE\"\n",
    );
    std::fs::create_dir_all(app.0.join("node_modules/@fixture/caption")).unwrap();
    let package = app.write(
        "node_modules/@fixture/caption/package.json",
        r#"{"name":"@fixture/caption","exports":"./caption.contract"}"#,
    );
    let watch_source = |text: &str| {
        format!("use Caption from \"@fixture/caption\"\ncomponent Watch\n  view\n    view\n      text \"{text}\"\n      Caption()\n")
    };
    let caption_source = |text: &str| format!("component Caption\n  view\n    text \"{text}\"\n");
    let watch = app.write("wrist.contract", &watch_source("WATCH_BEFORE"));
    let caption = "node_modules/@fixture/caption/caption.contract";
    app.write(caption, &caption_source("CAPTION_BEFORE"));

    let build = || {
        let output = Command::new(env!("CARGO"))
            .args(["build", "--offline", "-vv", "--message-format=json"])
            .current_dir(&app.0)
            .env("CARGO_TARGET_DIR", app.0.join("target"))
            .env("EXACT_ASSET_ROOTS", "")
            .env("EXACT_UPDATE_TRUST", "development")
            .env_remove("EXACT_BAKE_OUTPUT")
            .env_remove("EXACT_RUST_BUNDLE")
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let out = stdout
            .lines()
            .filter(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|line| line["reason"] == "build-script-executed")
            .expect("Cargo must report the build script's output directory");
        let directives = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("[watch-fixture 0.0.0] cargo:"))
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>();
        (PathBuf::from(out["out_dir"].as_str().unwrap()), directives)
    };
    let assert_text = |out: &Path, expected: &str| {
        let plan = exact_plan::Plan::decode(&std::fs::read(out.join("plans/watch.plan")).unwrap())
            .unwrap();
        assert!(
            plan.strings.iter().any(|text| text == expected),
            "watch plan lacks {expected}"
        );
    };
    let changed = |path: &Path| format!("rerun-if-changed={}", path.display());
    let (out, mut watch_directives) = build();
    assert_text(&out, "WATCH_BEFORE");
    assert_text(&out, "CAPTION_BEFORE");
    app.write("wrist.contract", &watch_source("WATCH_AFTER"));
    assert_text(&build().0, "WATCH_AFTER");
    app.write(caption, &caption_source("CAPTION_AFTER"));
    assert_text(&build().0, "CAPTION_AFTER");
    for _ in 0..2 {
        assert!(build().1.is_empty(), "Cargo reran the unchanged bake");
    }

    assert!(watch_directives.contains(&changed(&watch)));
    assert!(watch_directives.contains(&changed(&app.0.join(caption))));
    assert!(watch_directives.contains(&changed(&package)));
    let graph: Value =
        serde_json::from_slice(&std::fs::read(out.join("artifacts.json")).unwrap()).unwrap();
    assert_eq!(graph["contractSources"], serde_json::json!([main]));
    assert_eq!(
        graph["watchContractSources"],
        serde_json::json!([app.0.join(caption), watch])
    );
    assert!(graph["contractSourceNames"].is_null());
    assert_eq!(
        graph["watchContractSourceNames"],
        serde_json::json!({
            app.0.join(caption).to_string_lossy(): caption,
        })
    );
    app.write("app.json", manifest);
    app.write("app.contract", &watch_source("WATCH_AFTER"));
    let (_, app_directives) = build();
    assert!(app_directives.contains(&changed(&main)));
    watch_directives.remove(&changed(&watch));
    assert_eq!(watch_directives, app_directives);

    if !generated {
        std::fs::remove_file(&main).unwrap();
        assert!(
            !build().1.is_empty(),
            "removing app.contract must trigger a bake"
        );
        assert!(
            build().1.is_empty(),
            "Cargo reran the bake without app.contract"
        );
    }
}

/// Both of a native bake's compiles, the plain one and the one that also
/// projects Forma's Swift names, print the compiler's warnings.
#[test]
fn cargo_bake_prints_the_compilers_warnings() {
    const TEST: &str = "cargo_bake_prints_the_compilers_warnings";
    if std::env::var_os("EXACT_TEST_WARNING_BAKE").is_some() {
        println!(); // Start the first Cargo directive on its own line after libtest's output.
        exact_bake::host::bake(
            "ios",
            "",
            &exact_bake::host::Shape::APP,
            (),
            false,
            "()",
            "()",
            |_| Some(String::new()),
        );
        return;
    }

    let mut app = App::new(TEST);
    app.0 = app.0.canonicalize().unwrap();
    app.write(
        "Cargo.toml",
        "[workspace]\n[package]\nname = 'warning-fixture'\nversion = '0.0.0'\nedition = '2021'\n[lib]\npath = 'lib.rs'\n",
    );
    app.write("lib.rs", "");
    app.write(
        "build.rs",
        &format!(
            r#"fn main() {{
                let status = std::process::Command::new({:?})
                    .args(["--exact", "{TEST}", "--nocapture"])
                    .env("EXACT_TEST_WARNING_BAKE", "1")
                    .status().unwrap();
                assert!(status.success());
            }}"#,
            std::env::current_exe().unwrap(),
        ),
    );
    app.write(
        "app.json",
        r#"{"app":{"id":"com.exact.warning-fixture","name":"Warning fixture"},"rust":false,"host":{"ios":{},"linux":{}}}"#,
    );
    app.write(
        "app.contract",
        "style Press\n  transition = \"translate 280ms ease\"\n  :active\n    translate = \"0px 5px\"\n    transition = \"translate 60ms ease-out\"\n\ncomponent App\n  state n = 0\n  action hit\n    n = n + 1\n  view\n    button class=Press press=hit\n      text \"Press me\"\n",
    );
    for swift in ["0", "1"] {
        let output = Command::new(env!("CARGO"))
            .args(["build", "--offline", "-vv"])
            .current_dir(&app.0)
            .env("CARGO_TARGET_DIR", app.0.join("target"))
            .env("EXACT_ASSET_ROOTS", "")
            .env("EXACT_UPDATE_TRUST", "development")
            .env("EXACT_FORMA_SWIFT", swift)
            .env_remove("EXACT_BAKE_OUTPUT")
            .env_remove("EXACT_RUST_BUNDLE")
            .output()
            .unwrap();
        let said =
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{said}");
        let warned: Vec<&str> = said
            .lines()
            .filter_map(|line| line.strip_prefix("[warning-fixture 0.0.0] cargo:warning="))
            .filter(|line| line.contains(" warning [active-transition-host] "))
            .collect();
        assert_eq!(warned.len(), 1, "EXACT_FORMA_SWIFT={swift}: {said}");
        assert!(
            warned[0].starts_with(&format!("{}:5:", app.0.join("app.contract").display()))
                && warned[0].contains("on ios (")
                && warned[0].contains("on linux ("),
            "{}",
            warned[0]
        );
    }
}

#[test]
fn help_succeeds_without_reading_or_changing_files() {
    let app = App::new("help");
    for command in [None, Some("compat")] {
        for flag in ["--help", "-h"] {
            let mut process = Command::new(env!("CARGO_BIN_EXE_exact-bake"));
            process
                .args(command)
                .arg(flag)
                .current_dir(Path::new(&app.0));
            let output = process.output().unwrap();
            assert!(output.status.success(), "{command:?} {flag}: {output:?}");
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.starts_with("usage:"), "{text}");
            assert!(text.contains("exact-bake compat"), "{text}");
        }
    }
    assert_eq!(std::fs::read_dir(&app.0).unwrap().count(), 0);
}

#[test]
fn compat_cli_validates_all_options_before_reading_the_manifest() {
    let app = App::new("compat-args");
    let manifest = r#"{"app":{"id":"com.exact.cli-args","name":"CLI args"},"deploy":{"store":{"ios":"0","macos":"0","linux":"0","web":"0"}}}"#;
    app.write("app.json", manifest);
    std::fs::create_dir_all(app.0.join("gpu/shaders")).unwrap();
    app.write(
        "gpu/shaders/fixture.wgsl",
        "@compute @workgroup_size(1) fn main() {}",
    );
    // The filesystem helper this process checked, named to each child as the bake names it to
    // its own Bun calls: the children are about their options, not about checking the helper
    let helper = exact_bake::bun()
        .get_envs()
        .find(|(name, _)| *name == "EXACT_FILESYSTEM_HELPER")
        .and_then(|(_, value)| value.map(std::ffi::OsStr::to_owned));
    let run = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_exact-bake"));
        if let Some(helper) = &helper {
            command.env("EXACT_FILESYSTEM_HELPER", helper);
        }
        command
            .arg("compat")
            .args(args)
            .current_dir(&app.0)
            .env("EXACT_UPDATE_TRUST", "development")
            .env_remove("OUT_DIR")
            .output()
            .unwrap()
    };
    for (platform, target) in [
        ("web", "wasm32-unknown-unknown"),
        ("macos", "aarch64-apple-darwin"),
        ("ios", "aarch64-apple-ios"),
        ("linux", "x86_64-unknown-linux-gnu"),
    ] {
        let result = run(&[".", "--json", "--target", target, "--platform", platform]);
        assert!(result.status.success(), "{result:?}");
        assert!(result.stderr.is_empty());
        let json: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(json["inputs"]["platform"], platform);
        assert_eq!(json["target"], target);
        assert_eq!(json["inputs"]["gpuSurfaces"][0]["name"], "fixture");
        assert!(json["inputs"]["gpuSurfaces"][0]["interface"].is_string());
        let plain = run(&[".", "--platform", platform, "--target", target]);
        assert!(plain.status.success(), "{plain:?}");
        assert_eq!(
            String::from_utf8(plain.stdout).unwrap().trim(),
            json["id"].as_str().unwrap()
        );
    }
    let default = run(&[".", "--platform", "web", "--json"]);
    assert!(default.status.success(), "{default:?}");
    let json: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert_eq!(
        json["target"],
        format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
    );
    assert_eq!(
        std::fs::read_to_string(app.0.join("app.json")).unwrap(),
        manifest
    );
    for (javascript, rust) in [
        ("", ""),
        ("net.fetch https://api.example", "fs.read app:/data"),
    ] {
        let result = run(&[
            ".",
            "--platform",
            "ios",
            "--grants",
            javascript,
            "--rust-grants",
            rust,
            "--json",
        ]);
        assert!(result.status.success(), "{result:?}");
        let json: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(json["inputs"]["javascriptGrants"], javascript);
        assert_eq!(json["inputs"]["rustGrants"], rust);
        for grant in [javascript, rust] {
            assert!(json["inputs"]["grantCeiling"]
                .as_str()
                .unwrap()
                .contains(grant));
        }
    }

    app.write("app.json", "invalid JSON");
    for args in [
        vec![],
        vec![""],
        vec!["."],
        vec![".", "--platform"],
        vec![".", "--platform", "unknown"],
        vec![".", "--platform", "web", "--unknown"],
        vec![".", "--platform", "web", "extra"],
        vec![".", "--platform", "web", "--platform", "ios"],
        vec![".", "--platform", "web", "--target"],
        vec![".", "--platform", "web", "--target", "--json"],
        vec![".", "--platform", "web", "--target", ""],
        vec![".", "--platform", "web", "--target", "a", "--target", "b"],
        vec![".", "--platform", "web", "--json", "--json"],
        vec![".", "--platform", "web", "--grants"],
        vec![".", "--platform", "web", "--grants", "--json"],
        vec![".", "--platform", "web", "--grants", "", "--grants", ""],
        vec![".", "--platform", "web", "--rust-grants", ""],
        vec![".", "--platform", "web", "--grants", "", "--rust-grants"],
        vec![
            ".",
            "--platform",
            "web",
            "--grants",
            "",
            "--rust-grants",
            "--json",
        ],
    ] {
        let result = run(&args);
        assert_eq!(result.status.code(), Some(2), "{args:?}: {result:?}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).starts_with("usage: exact-bake compat "));
    }
    assert_eq!(
        std::fs::read_to_string(app.0.join("app.json")).unwrap(),
        "invalid JSON"
    );
    assert_eq!(std::fs::read_dir(&app.0).unwrap().count(), 2);
}

#[test]
fn versions_default_only_when_unset_and_do_not_change_the_cohort() {
    let app = App::new("version");
    app.write(
        "app.json",
        r#"{"app":{"id":"com.exact.version","name":"Version"}}"#,
    );
    let run = |version: Option<&str>, build: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_exact-bake"));
        command
            .args(["compat", ".", "--platform", "web", "--json"])
            .current_dir(&app.0)
            .env("EXACT_UPDATE_TRUST", "development")
            .env_remove("OUT_DIR")
            .env_remove("EXACT_VERSION")
            .env_remove("EXACT_BUILD_NUMBER");
        if let Some(v) = version {
            command.env("EXACT_VERSION", v);
        }
        if let Some(v) = build {
            command.env("EXACT_BUILD_NUMBER", v);
        }
        let result = command.output().unwrap();
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let default = run(None, None);
    assert_eq!(default["embedded"]["version"], "0.1.0");
    assert_eq!(default["embedded"]["buildNumber"], "1");
    for (version, build) in [("2.3.4", "56"), ("", "")] {
        let changed = run(Some(version), Some(build));
        assert_eq!(changed["embedded"]["version"], version);
        assert_eq!(changed["embedded"]["buildNumber"], build);
        assert_eq!(changed["id"], default["id"]);
        assert_eq!(changed["inputs"], default["inputs"]);
    }
}

#[test]
fn compat_uses_recorded_settings_instead_of_its_own_environment() {
    let app = App::new("preload-settings");
    app.write("app.json", r#"{"app":{"id":"test.preload-settings","name":"Settings"},"deploy":{"store":{"ios":"0","linux":"0","web":"0"}},"env":[{"name":"EONE_API","launch":true},"EONE_NOTE"],"preload":{"feed":{"url":"{env:EONE_API}/feed","headers":{"X-Note":"{env:EONE_NOTE}"}}}}"#);
    let settings = serde_json::json!({
        "EONE_API":{"value":"https://built.example","source":"default","launch":true},
        "EONE_NOTE":{"value":"built","source":"environment"}
    })
    .to_string();
    for platform in ["ios", "linux", "web"] {
        let output = Command::new(env!("CARGO_BIN_EXE_exact-bake"))
            .args([
                "compat",
                ".",
                "--platform",
                platform,
                "--grants",
                "net.fetch https:",
                "--settings",
                &settings,
                "--json",
            ])
            .current_dir(&app.0)
            .env("EXACT_UPDATE_TRUST", "development")
            .env("EONE_API", "https://unrelated.example")
            .env_remove("OUT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let compat: Value = serde_json::from_slice(&output.stdout).unwrap();
        let preload = &compat["inputs"]["preload"][0];
        assert_eq!(
            preload["headers"][0][1],
            serde_json::json!([["literal", "built"]])
        );
        assert_eq!(
            preload["url"],
            if platform == "web" {
                serde_json::json!([["literal", "https://built.example/feed"]])
            } else {
                serde_json::json!([
                    ["env", "EONE_API", "https://built.example"],
                    ["literal", "/feed"]
                ])
            }
        );
    }
}

#[test]
fn android_compat_uses_the_merged_permissions_after_package_resolution() {
    let app = App::new("merged-permissions");
    let network = "android.permission.ACCESS_NETWORK_STATE";
    let capture = "android.permission.DETECT_SCREEN_CAPTURE";
    let installed = [network, capture];
    let device = app.0.join("node_modules/@exact/device");
    std::fs::create_dir_all(&device).unwrap();
    std::fs::write(device.join("exact.json"), r#"{"kind":"interface","name":"@exact/device","version":"1.0.0","grants":[],"shapes":{"BatteryManager":{"level":"number"}},"names":[{"source":"getBattery","live":true,"answers":"BatteryManager","substitute":{"default":{"level":1}}}],"views":[],"hatches":[]}"#).unwrap();
    std::fs::write(device.join("package.json"), r#"{"name":"@exact/device","exports":{"contract":"./exact.json","default":"./exact.json"}}"#).unwrap();
    let provider = app.0.join("node_modules/@fixture/provider/android");
    std::fs::create_dir_all(&provider).unwrap();
    std::fs::write(
        provider.join("../package.json"),
        r#"{"name":"@fixture/provider","exports":{"./android":"./android/exact.json"}}"#,
    )
    .unwrap();
    std::fs::write(provider.join("exact.json"), serde_json::json!({"kind":"implementation","implements":"@exact/device@^1.0","platform":"android","targets":["android"],"sources":{"kotlin":["."]},"class":"capture.Module","manifest":{"permissions":installed}}).to_string()).unwrap();
    app.write(
        "package.json",
        r#"{"dependencies":{"@exact/device":"1.0.0"}}"#,
    );
    let bake = |imports: bool, declared: &[&str], merged: &[&str]| {
        app.write("app.json", &serde_json::json!({"app":{"id":"com.example.capture","name":"Capture"},"implementations":{"@exact/device":{"android":"@fixture/provider/android"}},"host":{"android":{"permissions":declared}}}).to_string());
        let view = if imports {
            "use getBattery, BatteryManager from \"@exact/device\"\ncomponent App\n  resource battery = getBattery() as shape BatteryManager else empty(level=-1)\n  view\n    text \"battery\"\n"
        } else {
            "component App\n  view\n    text \"battery\"\n"
        };
        app.write("app.contract", view);
        let result = Command::new(env!("CARGO_BIN_EXE_exact-bake"))
            .arg("compat")
            .arg(&app.0)
            .args([
                "--target",
                "aarch64-linux-android",
                "--platform",
                "android",
                "--json",
            ])
            .env(
                "EXACT_ANDROID_MANIFEST_PERMISSIONS",
                serde_json::to_string(merged).unwrap(),
            )
            .env_remove("OUT_DIR")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let implicit = bake(true, &[], &installed);
    let repeated = bake(true, &installed, &installed);
    std::fs::write(
        device.join("package.json"),
        r#"{"name":"@exact/device","exports":{".":"./exact.json"}}"#,
    )
    .unwrap();
    let bound = bake(true, &installed, &installed);
    let dropped = bake(false, &installed, &installed);
    assert_eq!(
        bound["inputs"]["capabilities"],
        dropped["inputs"]["capabilities"]
    );
    let removed = bake(false, &[network], &[network]);
    assert_ne!(removed["id"], dropped["id"]);
    assert_eq!(
        removed["inputs"]["androidLinked"]["permissions"],
        serde_json::json!([network])
    );
    assert_eq!(implicit["id"], repeated["id"]);
    for compat in [&implicit, &repeated, &dropped] {
        assert_eq!(
            compat["inputs"]["androidLinked"]["permissions"],
            serde_json::json!(installed)
        );
        assert_eq!(
            compat["inputs"]["capabilities"],
            implicit["inputs"]["capabilities"]
        );
    }
}

#[test]
fn android_bake_output_uses_android_stem_for_linux_and_android_platform_flags() {
    let app = App::new("android-stem");
    app.write(
        "app.json",
        r#"{"app":{"id":"com.example.stem","name":"Stem"}}"#,
    );
    app.write("app.contract", "component App\n  view\n    text \"ok\"\n");
    let plan = contract::compile_path(&app.0.join("app.contract"))
        .unwrap()
        .encode();
    let target = "aarch64-linux-android";
    let mut outputs = Vec::new();
    for platform in ["linux", "android"] {
        let out = app.0.join(format!("out-{platform}"));
        let bake_out = app.0.join(format!("bake-{platform}"));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("app.plan"), &plan).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_exact-bake"))
            .arg("compat")
            .arg(&app.0)
            .args(["--platform", platform, "--target", target, "--json"])
            .env("OUT_DIR", &out)
            .env("EXACT_BAKE_OUTPUT", &bake_out)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{platform}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        for suffix in [".json", ".plan", ".artifacts.json"] {
            assert!(
                bake_out.join(format!("android-{target}{suffix}")).is_file(),
                "{platform}: missing android-{target}{suffix}"
            );
            assert!(
                !bake_out.join(format!("linux-{target}{suffix}")).exists(),
                "{platform}: unexpected linux-{target}{suffix}"
            );
        }
        let written: Value = serde_json::from_slice(
            &std::fs::read(bake_out.join(format!("android-{target}.json"))).unwrap(),
        )
        .unwrap();
        assert!(written["embedded"].get("displayName").is_none());
        outputs.push(written);
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn android_plan_graph_requires_bound_package_manifest_and_app_permissions() {
    let app = App::new("android-graph-permissions");
    let network = "android.permission.ACCESS_NETWORK_STATE";
    let capture = "android.permission.DETECT_SCREEN_CAPTURE";
    let device = app.0.join("node_modules/@exact/device");
    std::fs::create_dir_all(&device).unwrap();
    std::fs::write(
        device.join("exact.json"),
        r#"{"kind":"interface","name":"@exact/device","version":"1.0.0","grants":[],"shapes":{"BatteryManager":{"level":"number"}},"names":[{"source":"getBattery","live":true,"answers":"BatteryManager","substitute":{"default":{"level":1}}}],"views":[],"hatches":[]}"#,
    )
    .unwrap();
    std::fs::write(
        device.join("package.json"),
        r#"{"name":"@exact/device","exports":{"contract":"./exact.json","default":"./exact.json"}}"#,
    )
    .unwrap();
    let provider = app.0.join("node_modules/@fixture/provider/android");
    std::fs::create_dir_all(&provider).unwrap();
    std::fs::write(
        provider.join("../package.json"),
        r#"{"name":"@fixture/provider","exports":{"./android":"./android/exact.json"}}"#,
    )
    .unwrap();
    app.write(
        "package.json",
        r#"{"dependencies":{"@exact/device":"1.0.0"}}"#,
    );
    let target = "aarch64-linux-android";
    let run_graph = |imports: bool,
                     provider_manifest: Value,
                     app_permissions: &[&str],
                     override_impl: bool| {
        std::fs::write(
            provider.join("exact.json"),
            serde_json::json!({
                "kind": "implementation",
                "implements": "@exact/device@^1.0",
                "platform": "android",
                "targets": ["android"],
                "sources": { "kotlin": ["."] },
                "class": "capture.Module",
                "manifest": provider_manifest,
            })
            .to_string(),
        )
        .unwrap();
        let mut manifest = serde_json::json!({
            "app": { "id": "com.example.perms", "name": "Perms" },
            "host": { "android": { "permissions": app_permissions } },
        });
        if override_impl {
            manifest["implementations"] = serde_json::json!({
                "@exact/device": { "android": "@fixture/provider/android" }
            });
        }
        app.write("app.json", &manifest.to_string());
        let contract = if imports {
            "use getBattery, BatteryManager from \"@exact/device\"\ncomponent App\n  resource battery = getBattery() as shape BatteryManager else empty(level=-1)\n  view\n    text \"battery\"\n"
        } else {
            "component App\n  view\n    text \"battery\"\n"
        };
        app.write("app.contract", contract);
        let plan = contract::compile_path(&app.0.join("app.contract"))
            .unwrap()
            .encode();
        let plan_path = app.0.join("out.plan");
        let compat_path = app.0.join("compat.json");
        std::fs::write(&plan_path, &plan).unwrap();
        std::fs::write(
            &compat_path,
            serde_json::json!({
                "inputs": {
                    "app": "com.example.perms",
                    "platform": "android",
                    "grantCeiling": "",
                    "androidLinked": { "uses": [], "extensions": ["device"], "permissions": [] }
                }
            })
            .to_string(),
        )
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_exact-bake"))
            .arg("graph")
            .arg(&plan_path)
            .arg(&compat_path)
            .arg(target)
            .arg(&app.0)
            .env_remove("OUT_DIR")
            .output()
            .unwrap()
    };

    // Initially no manifest permissions on the bound package or app.
    let initial = run_graph(true, serde_json::json!({}), &[], true);
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stderr)
    );
    let initial_graph: Value = serde_json::from_slice(&initial.stdout).unwrap();
    assert_eq!(
        initial_graph["artifacts"][0]["requires"]["androidPermissions"],
        serde_json::json!([])
    );

    // Adding ACCESS_NETWORK_STATE only to the bound package's Android exact.json requires it on app.plan.
    let added = run_graph(
        true,
        serde_json::json!({ "permissions": [network] }),
        &[],
        true,
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added_graph: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(
        added_graph["artifacts"][0]["requires"]["androidPermissions"],
        serde_json::json!([network])
    );

    // App-declared host.android.permissions merges and deduplicates with the bound package's permissions.
    let both = run_graph(
        true,
        serde_json::json!({ "permissions": [network] }),
        &[capture, network],
        true,
    );
    assert!(
        both.status.success(),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    let both_graph: Value = serde_json::from_slice(&both.stdout).unwrap();
    assert_eq!(
        both_graph["artifacts"][0]["requires"]["androidPermissions"],
        serde_json::json!([network, capture])
    );

    // Dropping the package import drops the bound package's permission while keeping host.android.permissions.
    let unbound = run_graph(
        false,
        serde_json::json!({ "permissions": [network] }),
        &[capture],
        true,
    );
    assert!(
        unbound.status.success(),
        "{}",
        String::from_utf8_lossy(&unbound.stderr)
    );
    let unbound_graph: Value = serde_json::from_slice(&unbound.stdout).unwrap();
    assert_eq!(
        unbound_graph["artifacts"][0]["requires"]["androidPermissions"],
        serde_json::json!([capture])
    );

    // Tier-3 carried Android implementation inside the interface package itself is also resolved.
    std::fs::create_dir_all(device.join("android")).unwrap();
    std::fs::write(
        device.join("package.json"),
        r#"{"name":"@exact/device","exports":{".":"./exact.json","./android":"./android/exact.json"}}"#,
    )
    .unwrap();
    std::fs::write(
        device.join("android/exact.json"),
        serde_json::json!({
            "kind": "implementation",
            "implements": "@exact/device",
            "platform": "android",
            "targets": ["android"],
            "sources": { "kotlin": ["."] },
            "class": "exact.device.DeviceModule",
            "manifest": { "permissions": [network] }
        })
        .to_string(),
    )
    .unwrap();
    let carried = run_graph(true, serde_json::json!({}), &[], false);
    assert!(
        carried.status.success(),
        "{}",
        String::from_utf8_lossy(&carried.stderr)
    );
    let carried_graph: Value = serde_json::from_slice(&carried.stdout).unwrap();
    assert_eq!(
        carried_graph["artifacts"][0]["requires"]["androidPermissions"],
        serde_json::json!([network])
    );

    // Malformed manifest.permissions refuses loudly instead of silently dropping permissions.
    let bad = run_graph(
        true,
        serde_json::json!({ "permissions": "android.permission.ACCESS_NETWORK_STATE" }),
        &[],
        true,
    );
    assert!(
        !bad.status.success(),
        "expected non-array permissions to fail"
    );
}

#[test]
fn graph_validates_named_live_activity_entries_and_rejects_mismatched_entries() {
    let dir = App::new("activity-graph");
    let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps/activity-fixture");
    let manifest = contract::Manifest::read(&app).unwrap();
    let entries = contract::snapshot::compile_entries(&app, &manifest).unwrap();
    let departure_path = dir.0.join("departure.plan");
    std::fs::write(&departure_path, entries["departure"].plan.encode()).unwrap();

    let compat_out = Command::new(env!("CARGO_BIN_EXE_exact-bake"))
        .args([
            "compat",
            app.to_str().unwrap(),
            "--platform",
            "ios",
            "--target",
            "aarch64-apple-ios",
            "--json",
        ])
        .env_remove("OUT_DIR")
        .output()
        .unwrap();
    assert!(
        compat_out.status.success(),
        "{}",
        String::from_utf8_lossy(&compat_out.stderr)
    );
    let compat_path = dir.0.join("compat.json");
    std::fs::write(&compat_path, &compat_out.stdout).unwrap();

    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_exact-bake"))
            .arg("graph")
            .arg(&departure_path)
            .arg(&compat_path)
            .arg("aarch64-apple-ios")
            .arg(&app)
            .args(extra)
            .env_remove("OUT_DIR")
            .output()
            .unwrap()
    };

    for extra in [&[][..], &["--entry", "departure"][..]] {
        let out = run(extra);
        assert!(
            out.status.success(),
            "extra={extra:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let graph: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(graph["entry"], "departure");
        assert_eq!(
            graph["artifacts"][0]["requires"]["app"],
            "com.exact.activityfixture"
        );
    }

    // Main-app check and mismatched/undeclared entries must still refuse.
    for (extra, needle) in [
        (&["--entry", ""][..], "WrongEntry"),
        (&["--entry", "alert"][..], "WrongEntry"),
        (&["--entry", "unknown"][..], "unknown entry"),
    ] {
        let out = run(extra);
        assert!(!out.status.success(), "expected failure for {extra:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(needle), "extra={extra:?}: {stderr}");
    }
}
