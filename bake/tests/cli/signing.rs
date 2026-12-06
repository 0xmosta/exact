use super::App;
use serde_json::Value;
use std::process::Command;

const BUN_COMPOSITE_FIXTURE: &[u8] =
    include_bytes!("../../../update/tests/it/fixtures/trust/bun-composite-head.json");
const ED_SHELF: &str = "/dF36/m50wjVH0iDogmQB4FTDF6bx+qwAyD0seHMV70=";

fn run_appdrop_origin_raw(
    args: &[&str],
    stdin_bytes: &[u8],
    origin_override: Option<&str>,
) -> Result<String, String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_exact-bake"));
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match origin_override {
        Some(url) => cmd.env("EXACT_APPDROP_ORIGIN", url),
        None => cmd.env_remove("EXACT_APPDROP_ORIGIN"),
    };
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin_bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    if out.status.success() {
        Ok(String::from_utf8(out.stdout).unwrap().trim().to_owned())
    } else {
        Err(String::from_utf8(out.stderr).unwrap())
    }
}

fn run_appdrop_origin_args(
    args: &[&str],
    payload: &[u8],
    origin_override: Option<&str>,
) -> Result<String, String> {
    let len = u32::try_from(payload.len()).unwrap().to_be_bytes();
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&len);
    framed.extend_from_slice(payload);
    run_appdrop_origin_raw(args, &framed, origin_override)
}

fn run_appdrop_origin(payload: &[u8], origin_override: Option<&str>) -> Result<String, String> {
    run_appdrop_origin_args(&["appdrop-origin"], payload, origin_override)
}

fn run_compat(dir: &std::path::Path, trust: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_exact-bake"))
        .args([
            "compat",
            dir.to_str().unwrap(),
            "--platform",
            "linux",
            "--json",
        ])
        .env("EXACT_UPDATE_TRUST", trust)
        .output()
        .unwrap()
}

#[test]
fn compat_refuses_repeated_members_smuggling_and_storeless_mixed_keys() {
    let fixture: Value = serde_json::from_slice(BUN_COMPOSITE_FIXTURE).unwrap();
    let comp = fixture["publicKey"].as_str().unwrap();
    let dir = App::new("signing-cli");
    std::fs::create_dir_all(dir.0.join("data/src")).unwrap();
    std::fs::write(dir.0.join("data/src/lib.rs"), "pub struct App;\n").unwrap();
    std::fs::write(
        dir.0.join("data/Cargo.toml"),
        "[package]\nname = \"app-data\"\n\n[workspace]\n",
    )
    .unwrap();

    // Repeated key IDs (either order, escaped, or store-less) must fail via exact-update's reader.
    for (store, keys_raw) in [
        ("A", format!(r#"{{"k":"{comp}","k":"{ED_SHELF}"}}"#)),
        ("A", format!(r#"{{"k":"{ED_SHELF}","k":"{comp}"}}"#)),
        ("A", format!(r#"{{"k":"{comp}","\u006b":"{ED_SHELF}"}}"#)),
        ("0", format!(r#"{{"k":"{comp}","k":"{ED_SHELF}"}}"#)),
    ] {
        let raw = format!(
            r#"{{"name":"App","icons":[{{"src":"assets/a.png"}}],"app":{{"id":"com.example.cli","name":"App"}},"host":{{"linux":{{}}}},"deploy":{{"store":{{"linux":"{store}"}},"signing":{{"key":"k","keys":{keys_raw}}}}}}}"#
        );
        dir.write("app.json", &raw);
        let out = run_compat(&dir.0, "production");
        assert!(!out.status.success(), "{keys_raw} should be refused");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("repeats"), "{keys_raw}: {stderr}");
    }

    // A RawValue smuggling wrapper inside deploy.signing.keys must not unwrap to an Ed25519 key.
    let smuggled = format!(
        r#"{{"name":"App","icons":[{{"src":"assets/a.png"}}],"app":{{"id":"com.example.cli","name":"App"}},"host":{{"linux":{{}}}},"deploy":{{"store":{{"linux":"A"}},"signing":{{"key":"k","keys":{{"$serde_json::private::RawValue":"{{\"k\":\"{ED_SHELF}\"}}"}}}}}}}}"#
    );
    dir.write("app.json", &smuggled);
    let out = run_compat(&dir.0, "production");
    assert!(!out.status.success(), "smuggled keys should be refused");

    // Wrapping deploy.signing, deploy, or the manifest root in RawValue must never unwrap a
    // repeated/mixed key table into an Ed25519 key under either trust mode.
    let dup_signing = format!(r#"{{"key":"k","keys":{{"k":"{comp}","k":"{ED_SHELF}"}}}}"#);
    let dup_deploy = format!(r#"{{"store":{{"linux":"A"}},"signing":{dup_signing}}}"#);
    let dup_root = format!(
        r#"{{"name":"App","icons":[{{"src":"assets/a.png"}}],"app":{{"id":"com.example.cli","name":"App"}},"host":{{"linux":{{}}}},"deploy":{dup_deploy}}}"#
    );
    for (label, wrapped, dev_must_fail) in [
        (
            "signing",
            serde_json::json!({
                "name": "App",
                "icons": [{"src": "assets/a.png"}],
                "app": {"id": "com.example.cli", "name": "App"},
                "host": {"linux": {}},
                "deploy": {"store": {"linux": "A"}, "signing": {"$serde_json::private::RawValue": dup_signing}},
            })
            .to_string(),
            false,
        ),
        (
            "deploy",
            serde_json::json!({
                "name": "App",
                "icons": [{"src": "assets/a.png"}],
                "app": {"id": "com.example.cli", "name": "App"},
                "host": {"linux": {}},
                "deploy": {"$serde_json::private::RawValue": dup_deploy},
            })
            .to_string(),
            false,
        ),
        (
            "root",
            serde_json::json!({"$serde_json::private::RawValue": dup_root}).to_string(),
            true,
        ),
    ] {
        dir.write("app.json", &wrapped);
        let prod = run_compat(&dir.0, "production");
        assert!(
            !prod.status.success(),
            "RawValue-wrapped {label} must not bake in production"
        );
        let dev = run_compat(&dir.0, "development");
        if dev_must_fail {
            assert!(
                !dev.status.success(),
                "RawValue-wrapped {label} must fail in development"
            );
        } else {
            assert!(
                dev.status.success(),
                "{label} dev: {}",
                String::from_utf8_lossy(&dev.stderr)
            );
            let parsed = exact_update::document::read(&dev.stdout).unwrap();
            assert!(
                parsed["inputs"]["keys"].is_null(),
                "RawValue-wrapped {label} must not populate inputs.keys: {parsed}"
            );
        }
    }

    // Literal `$serde_json::private::RawValue` is an ordinary key ID (LLP 1026 D11):
    // composite alone bakes and loads; mixed with Ed25519 lists both IDs and kinds.
    let raw_id = "$serde_json::private::RawValue";
    dir.write(
        "app.json",
        &serde_json::json!({
            "name": "App",
            "icons": [{"src": "assets/a.png"}],
            "app": {"id": "com.example.cli", "name": "App"},
            "host": {"linux": {}},
            "deploy": {"store": {"linux": "A"}, "signing": {"key": raw_id, "keys": {raw_id: comp}}},
        })
        .to_string(),
    );
    let out = run_compat(&dir.0, "production");
    assert!(
        out.status.success(),
        "literal RawValue key ID must bake: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut compat = exact_update::document::read(&out.stdout).unwrap();
    assert_eq!(compat["inputs"]["keys"][raw_id], comp);
    compat["embedded"] = serde_json::json!({
        "seq": 0,
        "genesis": true,
        "entryDigest": null,
        "assets": [],
        "plan": {"sha256": exact_update::sha256_hex(b"plan"), "bytes": 4},
    });
    let loaded = exact_update::Baked::from_compat(&compat.to_string(), b"plan").unwrap();
    assert_eq!(
        loaded.embedded.verification_keys.algorithm(),
        Some(exact_update::Algorithm::MlDsa65Ed25519Sha512)
    );

    dir.write(
        "app.json",
        &serde_json::json!({
            "name": "App",
            "icons": [{"src": "assets/a.png"}],
            "app": {"id": "com.example.cli", "name": "App"},
            "host": {"linux": {}},
            "deploy": {"store": {"linux": "A"}, "signing": {"key": "ed", "keys": {raw_id: comp, "ed": ED_SHELF}}},
        })
        .to_string(),
    );
    let out = run_compat(&dir.0, "production");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "deploy.signing.keys holds keys of two kinds: {raw_id:?} is MLDSA65-Ed25519-SHA512, \"ed\" is Ed25519."
        )),
        "{stderr}"
    );

    // Explicit AppDrop URL with a composite key is refused at bake.
    dir.write(
        "app.json",
        &serde_json::json!({
            "name": "App",
            "icons": [{"src": "assets/a.png"}],
            "app": {"id": "com.example.cli", "name": "App"},
            "host": {"linux": {}},
            "deploy": {
                "store": {"linux": "A"},
                "channels": {"prod": "https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d"},
                "signing": {"key": "c1", "keys": {"c1": comp}},
            },
        })
        .to_string(),
    );
    let out = run_compat(&dir.0, "production");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Ed25519") && stderr.contains("MLDSA65-Ed25519-SHA512"),
        "{stderr}"
    );

    // Store-less builds (`deploy.store.linux = "0"`) still enforce the one-kind rule.
    dir.write(
        "app.json",
        &serde_json::json!({
            "name": "App",
            "icons": [{"src": "assets/a.png"}],
            "app": {"id": "com.example.cli", "name": "App"},
            "host": {"linux": {}},
            "deploy": {"store": {"linux": "0"}, "signing": {"keys": {"a": comp, "b": ED_SHELF}}},
        })
        .to_string(),
    );
    let out = run_compat(&dir.0, "production");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("deploy.signing.keys holds keys of two kinds: \"a\" is MLDSA65-Ed25519-SHA512, \"b\" is Ed25519."),
        "{stderr}"
    );
}

#[test]
fn appdrop_origin_cli_validates_whole_key_table() {
    let fixture: Value = serde_json::from_slice(BUN_COMPOSITE_FIXTURE).unwrap();
    let comp = fixture["publicKey"].as_str().unwrap();

    let ok = serde_json::json!({ "key": "shelf", "keys": { "shelf": ED_SHELF } }).to_string();
    assert_eq!(
        run_appdrop_origin(ok.as_bytes(), None).unwrap(),
        "https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d"
    );
    assert_eq!(
        run_appdrop_origin(ok.as_bytes(), Some("http://127.0.0.1:9999/")).unwrap(),
        "http://127.0.0.1:9999/u/832cad2da443ed7c9e8948f16e5b137d"
    );

    let mixed = serde_json::json!({ "key": "a", "keys": { "a": ED_SHELF, "b": comp } }).to_string();
    let mixed_err = run_appdrop_origin(mixed.as_bytes(), None).unwrap_err();
    assert!(
        mixed_err.contains("deploy.signing.keys holds keys of two kinds: \"a\" is Ed25519, \"b\" is MLDSA65-Ed25519-SHA512.")
            && mixed_err.contains("To move to the composite, keep only its keys"),
        "{mixed_err}"
    );

    let bad_sibling =
        serde_json::json!({ "key": "a", "keys": { "a": ED_SHELF, "b": "unknown:AAAA" } })
            .to_string();
    assert!(run_appdrop_origin(bad_sibling.as_bytes(), None)
        .unwrap_err()
        .contains("unsupported algorithm \"unknown\""));

    let comp_only = serde_json::json!({ "key": "c", "keys": { "c": comp } }).to_string();
    let comp_err = run_appdrop_origin(comp_only.as_bytes(), None).unwrap_err();
    assert!(comp_err.contains("Ed25519") && comp_err.contains("MLDSA65-Ed25519-SHA512"));

    let repeated_raw = format!(r#"{{"key":"k","keys":{{"k":"{comp}","k":"{ED_SHELF}"}}}}"#);
    assert!(run_appdrop_origin(repeated_raw.as_bytes(), None)
        .unwrap_err()
        .contains("repeats"));

    // `--check` validates the complete table for explicit AppDrop URLs without
    // requiring a single selected key, while refusing mixed, composite, and bad tables.
    let multi_ed = serde_json::json!({ "keys": { "a": ED_SHELF, "b": ED_SHELF } }).to_string();
    assert_eq!(
        run_appdrop_origin_args(&["appdrop-origin", "--check"], multi_ed.as_bytes(), None).unwrap(),
        ""
    );
    assert_eq!(
        run_appdrop_origin_args(&["appdrop-origin", "--check"], b"null", None).unwrap(),
        ""
    );
    assert!(
        run_appdrop_origin_args(&["appdrop-origin", "--check"], mixed.as_bytes(), None)
            .unwrap_err()
            .contains("holds keys of two kinds")
    );
    assert!(
        run_appdrop_origin_args(&["appdrop-origin", "--check"], comp_only.as_bytes(), None)
            .unwrap_err()
            .contains("Ed25519")
    );

    // Truncated and trailing frames are refused cleanly without eager allocation.
    assert!(
        run_appdrop_origin_raw(&["appdrop-origin"], &u32::MAX.to_be_bytes(), None)
            .unwrap_err()
            .contains("frame ended after 0 of 4294967295 bytes")
    );
    let mut with_trailing = (ok.len() as u32).to_be_bytes().to_vec();
    with_trailing.extend_from_slice(ok.as_bytes());
    with_trailing.push(b'\n');
    assert!(
        run_appdrop_origin_raw(&["appdrop-origin"], &with_trailing, None)
            .unwrap_err()
            .contains("trailing bytes")
    );
}
