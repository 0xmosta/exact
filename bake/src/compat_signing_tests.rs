use super::{compatibility_with_trust, Manifest};
use exact_update::{sha256_hex, Algorithm, Baked};
use serde_json::{json, Value};

const ED_SHELF: &str = "/dF36/m50wjVH0iDogmQB4FTDF6bx+qwAyD0seHMV70=";
const ED_ZERO: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const COMPOSITE_ALG: &str = exact_update::signing::COMPOSITE_ALGORITHM;
const COMPOSITE_PREFIX: &str = exact_update::signing::COMPOSITE_KEY_PREFIX;
const LINUX: (&str, &str) = ("linux", "x86_64-unknown-linux-gnu");

fn app(name: &str) -> crate::TempDir {
    let dir = std::env::temp_dir().join(format!(
        "exact-compat-signing-{name}-{}",
        std::process::id()
    ));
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
        json!({
            "name": "App", "icons": [{"src": "assets/a.png"}],
            "app": {"id": "com.example.signing", "name": "App"},
            "host": {"linux": {}}, "deploy": {"store": {"linux": "A"}},
        })
        .to_string(),
    )
    .unwrap();
    crate::TempDir(dir)
}

fn encode_base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = ((c[0] as u32) << 16)
            | ((*c.get(1).unwrap_or(&0) as u32) << 8)
            | (*c.get(2).unwrap_or(&0) as u32);
        out.push(T[((n >> 18) & 0x3f) as usize] as char);
        out.push(T[((n >> 12) & 0x3f) as usize] as char);
        out.push(if c.len() > 1 {
            T[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn bun_composite_key() -> String {
    let fixture: Value = serde_json::from_slice(include_bytes!(
        "../../update/tests/it/fixtures/trust/bun-composite-head.json"
    ))
    .unwrap();
    fixture["publicKey"].as_str().unwrap().to_owned()
}

fn compat_json_with_keys(keys: &Value, trust: &str, plan: &[u8]) -> String {
    json!({
        "id": "9f1c0a2b3d4e5f60718293a4b5c6d7e8",
        "inputs": {"app": "com.example.signing", "trust": trust, "keys": keys, "store": {"L": "A"}},
        "delivery": {"activate": "next-launch", "channel": "prod", "origin": "https://updates.example"},
        "embedded": {"seq": 0, "genesis": true, "entryDigest": null, "assets": [],
            "plan": {"sha256": sha256_hex(plan), "bytes": plan.len()}},
    })
    .to_string()
}

fn bake_linux(
    dir: &std::path::Path,
    manifest: &Manifest,
    trust: &str,
) -> Result<super::Compat, String> {
    compatibility_with_trust(dir, LINUX.0, LINUX.1, manifest, None, trust)
}

#[test]
fn signing_key_fixture_table_agrees_at_bake_and_load() {
    let dir = app("table");
    let base = Manifest::read(&dir).unwrap();
    let comp1 = bun_composite_key();
    let comp2 = format!("{COMPOSITE_PREFIX}{}", encode_base64(&[0x11; 1984]));
    let comp_short = format!("{COMPOSITE_PREFIX}{}", encode_base64(&[0x22; 1983]));
    let mut comp_non_canon_bytes = comp1.as_bytes().to_vec();
    let pad_idx = comp_non_canon_bytes.len() - 3; // 1984 % 3 == 1 => ends in "=="
    comp_non_canon_bytes[pad_idx] = if comp_non_canon_bytes[pad_idx] == b'B' {
        b'C'
    } else {
        b'B'
    };
    let comp_non_canon = String::from_utf8(comp_non_canon_bytes).unwrap();
    let ed_non_canon = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAR=";

    enum Expected<'a> {
        Accept(Algorithm),
        RefuseBoth(&'a str, &'a str),
        RefuseBakeOnly(&'a str),
    }

    let mixed_tail = " A binary trusts one kind (LLP 1026 D11). To move to the composite, keep only its keys: the build is then a new cohort with its own stream, and installed binaries stay on theirs.";
    let mixed_ed_first = format!("\"a\" is Ed25519, \"b\" is MLDSA65-Ed25519-SHA512.{mixed_tail}");
    let mixed_comp_first =
        format!("\"a\" is MLDSA65-Ed25519-SHA512, \"b\" is Ed25519.{mixed_tail}");
    let cases = [
        (
            "all-ed25519",
            json!({"a": ED_SHELF, "b": ED_ZERO}),
            Expected::Accept(Algorithm::Ed25519),
        ),
        (
            "all-composite",
            json!({"c1": comp1, "c2": comp2}),
            Expected::Accept(Algorithm::MlDsa65Ed25519Sha512),
        ),
        (
            "mixed-ed-then-comp",
            json!({"a": ED_SHELF, "b": comp1}),
            Expected::RefuseBoth(&mixed_ed_first, &mixed_ed_first),
        ),
        (
            "mixed-comp-then-ed",
            json!({"a": comp1, "b": ED_SHELF}),
            Expected::RefuseBoth(&mixed_comp_first, &mixed_comp_first),
        ),
        (
            "mixed-three-keys",
            json!({"a": ED_SHELF, "b": comp1, "c": ED_ZERO}),
            Expected::RefuseBoth(
                "\"a\" is Ed25519, \"b\" is MLDSA65-Ed25519-SHA512, \"c\" is Ed25519",
                "\"a\" is Ed25519, \"b\" is MLDSA65-Ed25519-SHA512, \"c\" is Ed25519",
            ),
        ),
        (
            "unknown-prefix-mldsa87",
            json!({"k": format!("ml-dsa-87:{ED_ZERO}")}),
            Expected::RefuseBoth("unsupported algorithm \"ml-dsa-87\"", "not base64"),
        ),
        (
            "unknown-prefix-ed25519",
            json!({"k": format!("ed25519:{ED_ZERO}")}),
            Expected::RefuseBoth("unsupported algorithm \"ed25519\"", "not base64"),
        ),
        (
            "composite-one-byte-short",
            json!({"k": comp_short}),
            Expected::RefuseBoth("1983 bytes", "1983 bytes"),
        ),
        (
            "composite-non-canonical-base64",
            json!({"k": comp_non_canon}),
            Expected::RefuseBoth("canonical base64", "canonical base64"),
        ),
        (
            "ed25519-non-canonical-base64",
            json!({"k": ed_non_canon}),
            Expected::RefuseBakeOnly("canonical base64"),
        ),
        (
            "empty-key-id",
            json!({"": ED_ZERO}),
            Expected::RefuseBoth("empty verification key id", "empty"),
        ),
        (
            "non-string-value",
            json!({"k": 42}),
            Expected::RefuseBoth("not a string", "not a string"),
        ),
        (
            "ed25519-short",
            json!({"k": "AAAA"}),
            Expected::RefuseBoth("3 bytes", "3 bytes"),
        ),
    ];

    for (name, keys, expected) in cases {
        let mut manifest = base.clone();
        manifest.json["deploy"]["signing"] = json!({"keys": keys});
        let (prod, dev) = (
            bake_linux(&dir, &manifest, "production"),
            bake_linux(&dir, &manifest, "development"),
        );
        let loaded = Baked::from_compat(
            &compat_json_with_keys(&keys, "production", b"plan"),
            b"plan",
        );
        match expected {
            Expected::Accept(alg) => {
                assert_eq!(prod.unwrap().inputs["keys"], keys, "{name}");
                assert_eq!(dev.unwrap().inputs["keys"], keys, "{name}");
                assert_eq!(
                    loaded.unwrap().embedded.verification_keys.algorithm(),
                    Some(alg),
                    "{name}"
                );
            }
            Expected::RefuseBoth(bake, load) => {
                let (pe, de, le) = (prod.unwrap_err(), dev.unwrap_err(), loaded.unwrap_err());
                assert!(
                    pe.contains(bake) && de.contains(bake),
                    "{name}: prod={pe} dev={de}"
                );
                assert!(le.contains(load), "{name} load: {le}");
                if name.starts_with("mixed-") {
                    assert!(
                        pe.starts_with("deploy.signing.keys holds keys of two kinds: "),
                        "{pe}"
                    );
                    assert!(
                        le.starts_with("compat.inputs.keys holds keys of two kinds: "),
                        "{le}"
                    );
                }
            }
            Expected::RefuseBakeOnly(bake) => {
                assert!(prod.unwrap_err().contains(bake), "{name}");
                assert!(dev.unwrap_err().contains(bake), "{name}");
            }
        }
    }
}

#[test]
fn composite_manifest_bakes_and_moves_only_inputs_keys() {
    let dir = app("cohort");
    let comp = bun_composite_key();
    let mut ed_manifest = Manifest::read(&dir).unwrap();
    ed_manifest.json["deploy"]["signing"] = json!({"key": "k", "keys": {"k": ED_SHELF}});
    let mut comp_manifest = ed_manifest.clone();
    comp_manifest.json["deploy"]["signing"] = json!({"key": "k", "keys": {"k": comp}});

    for trust in ["production", "development"] {
        let ed = bake_linux(&dir, &ed_manifest, trust).unwrap();
        let mut composite = bake_linux(&dir, &comp_manifest, trust).unwrap();
        assert_ne!(
            ed.id, composite.id,
            "{trust}: moving key kind starts a new cohort"
        );
        let mut swapped = composite.inputs.clone();
        swapped["keys"] = ed.inputs["keys"].clone();
        assert_eq!(swapped, ed.inputs, "{trust}: only inputs.keys changed");

        composite.embedded = if trust == "production" {
            json!({"seq": 0, "genesis": true, "entryDigest": null, "assets": [],
                "plan": {"sha256": sha256_hex(b"plan"), "bytes": 4}})
        } else {
            Value::Null
        };
        let mut parsed: Value = serde_json::from_str(&composite.to_json()).unwrap();
        if trust == "development" {
            parsed.as_object_mut().unwrap().remove("embedded");
        }
        let loaded = Baked::from_compat(&parsed.to_string(), b"plan").unwrap();
        assert_eq!(
            loaded.embedded.verification_keys.algorithm(),
            Some(Algorithm::MlDsa65Ed25519Sha512),
            "{trust}"
        );
    }
}

#[test]
fn appdrop_channel_accepts_ed25519_and_refuses_composite_without_regressing_other_channels() {
    let dir = app("appdrop");
    let comp = bun_composite_key();

    // Ed25519 with explicit key id and sole key id match scripts/origin.mjs.
    for signing in [
        json!({"key": "shelf", "keys": {"shelf": ED_SHELF}}),
        json!({"keys": {"shelf": ED_SHELF}}),
    ] {
        let mut m = Manifest::read(&dir).unwrap();
        m.json["deploy"]["channels"] = json!({"dogfood": "appdrop"});
        m.json["deploy"]["signing"] = signing;
        let baked = bake_linux(&dir, &m, "production").unwrap();
        assert_eq!(baked.channel, "dogfood");
        assert!(baked
            .origin
            .as_deref()
            .unwrap()
            .ends_with("/u/832cad2da443ed7c9e8948f16e5b137d"));
    }

    // Selected "appdrop" still requires keys / disambiguation / valid key id.
    for (signing, expected) in [
        (json!({}), "deploy.signing.keys"),
        (
            json!({"keys": {"a": ED_SHELF, "b": ED_ZERO}}),
            "needs deploy.signing.key",
        ),
        (
            json!({"key": "missing", "keys": {"a": ED_SHELF}}),
            "which deploy.signing.keys lacks",
        ),
    ] {
        let mut m = Manifest::read(&dir).unwrap();
        m.json["deploy"]["channels"] = json!({"dogfood": "appdrop"});
        m.json["deploy"]["signing"] = signing;
        assert!(bake_linux(&dir, &m, "development")
            .unwrap_err()
            .contains(expected));
    }

    // Regression: multi-key Ed25519 with no deploy.signing.key and an unselected "appdrop" channel bakes.
    let mut multi_https = Manifest::read(&dir).unwrap();
    multi_https.json["deploy"]["channel"] = json!("prod");
    multi_https.json["deploy"]["channels"] =
        json!({"prod": "https://updates.example", "canary": "appdrop"});
    multi_https.json["deploy"]["signing"] = json!({"keys": {"a": ED_SHELF, "b": ED_ZERO}});
    let linux_prod = bake_linux(&dir, &multi_https, "production").unwrap();
    assert_eq!(
        linux_prod.origin.as_deref(),
        Some("https://updates.example")
    );
    assert!(compatibility_with_trust(
        &dir,
        "web",
        "wasm32-unknown-unknown",
        &multi_https,
        None,
        "production"
    )
    .is_ok());

    // Regression: unsigned manifests declaring "appdrop" still bake on web, Android (store 0), store-less linux, and non-appdrop channels.
    for via_app_origin in [false, true] {
        let mut unsigned = Manifest::read(&dir).unwrap();
        if via_app_origin {
            unsigned.json["app"]["origin"] = json!("appdrop");
        } else {
            unsigned.json["deploy"]["channels"] = json!({"dogfood": "appdrop"});
        }
        assert!(compatibility_with_trust(
            &dir,
            "web",
            "wasm32-unknown-unknown",
            &unsigned,
            None,
            "development"
        )
        .is_ok());
        assert!(compatibility_with_trust(
            &dir,
            "android",
            "aarch64-linux-android",
            &unsigned,
            None,
            "development"
        )
        .is_ok());
        let mut storeless = unsigned.clone();
        storeless.json["deploy"]["store"] = json!({"linux": "0"});
        assert!(bake_linux(&dir, &storeless, "development").is_ok());
    }
    let mut unsigned_https = Manifest::read(&dir).unwrap();
    unsigned_https.json["deploy"]["channel"] = json!("prod");
    unsigned_https.json["deploy"]["channels"] =
        json!({"prod": "https://updates.example", "canary": "appdrop"});
    assert_eq!(
        bake_linux(&dir, &unsigned_https, "development")
            .unwrap()
            .origin
            .as_deref(),
        Some("https://updates.example")
    );

    // Composite trust roots with any declared AppDrop origin — shorthand `"appdrop"` or an
    // explicit `<base>/u/<32 hex>` URL matching `scripts/origin.mjs` `APPDROP_PATH` — are refused
    // whether selected, unselected, in `app.origin`, or on a store `"0"` build.
    let comp2 = format!("{COMPOSITE_PREFIX}{}", encode_base64(&[0x11; 1984]));
    let appdrop_url = "https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d";
    let local_appdrop_url = "http://127.0.0.1:4321/u/832cad2da443ed7c9e8948f16e5b137d/";
    for (spec, via_app_origin, store_zero, unselected, signing) in [
        (
            "appdrop",
            false,
            false,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            "appdrop",
            false,
            false,
            false,
            json!({"keys": {"c1": comp, "c2": comp2}}),
        ),
        (
            "appdrop",
            true,
            false,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            "appdrop",
            false,
            true,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            "appdrop",
            true,
            true,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            "appdrop",
            false,
            false,
            true,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            appdrop_url,
            false,
            false,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            appdrop_url,
            true,
            false,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            appdrop_url,
            false,
            true,
            false,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
        (
            local_appdrop_url,
            false,
            false,
            true,
            json!({"key": "c1", "keys": {"c1": comp}}),
        ),
    ] {
        for trust in ["production", "development"] {
            let mut m = Manifest::read(&dir).unwrap();
            if store_zero {
                m.json["deploy"]["store"] = json!({"linux": "0"});
            }
            if unselected {
                m.json["deploy"]["channel"] = json!("prod");
                m.json["deploy"]["channels"] =
                    json!({"prod": "https://updates.example", "canary": spec});
            } else if via_app_origin {
                m.json["app"]["origin"] = json!(spec);
            } else {
                m.json["deploy"]["channels"] = json!({"dogfood": spec});
            }
            m.json["deploy"]["signing"] = signing.clone();
            let err = bake_linux(&dir, &m, trust).unwrap_err();
            assert!(
                err.contains("appdrop") && err.contains("Ed25519") && err.contains(COMPOSITE_ALG),
                "{spec} ({trust}): {err}"
            );
        }
    }

    // Explicit AppDrop URL still bakes with Ed25519; non-AppDrop URLs still bake with composite.
    let mut ed_url = Manifest::read(&dir).unwrap();
    ed_url.json["deploy"]["channels"] = json!({"prod": appdrop_url});
    ed_url.json["deploy"]["signing"] = json!({"key": "shelf", "keys": {"shelf": ED_SHELF}});
    assert_eq!(
        bake_linux(&dir, &ed_url, "production")
            .unwrap()
            .origin
            .as_deref(),
        Some(appdrop_url)
    );
    for non_appdrop in [
        "https://updates.example/u/not-32-hex",
        "https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d/extra",
        "https://appdrop.app/u/832CAD2DA443ED7C9E8948F16E5B137D",
        "https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d//",
        "https:///u/832cad2da443ed7c9e8948f16e5b137d",
    ] {
        let mut m = Manifest::read(&dir).unwrap();
        m.json["deploy"]["channels"] = json!({"prod": non_appdrop});
        m.json["deploy"]["signing"] = json!({"key": "c1", "keys": {"c1": comp}});
        assert_eq!(
            bake_linux(&dir, &m, "production")
                .unwrap()
                .origin
                .as_deref(),
            Some(non_appdrop),
            "{non_appdrop}"
        );
    }

    // Mixed keys with "appdrop" fail on the one-kind rule.
    let mut mixed = Manifest::read(&dir).unwrap();
    mixed.json["deploy"]["channels"] = json!({"dogfood": "appdrop"});
    mixed.json["deploy"]["signing"] = json!({"key": "a", "keys": {"a": ED_SHELF, "b": comp}});
    assert!(bake_linux(&dir, &mixed, "production")
        .unwrap_err()
        .contains("holds keys of two kinds"));
}

#[test]
fn storeless_builds_validate_declared_keys_and_keep_null_compat_keys() {
    let dir = app("storeless");
    let comp = bun_composite_key();
    let mut base = Manifest::read(&dir).unwrap();
    base.json["deploy"]["store"] = json!({"linux": "0"});

    let baseline = bake_linux(&dir, &base, "production").unwrap();
    assert!(baseline.inputs["keys"].is_null());
    for valid_keys in [json!({"k": ED_SHELF}), json!({"k": comp})] {
        for trust in ["production", "development"] {
            let mut m = base.clone();
            m.json["deploy"]["signing"] = json!({"keys": valid_keys});
            let baked = bake_linux(&dir, &m, trust).unwrap();
            assert!(baked.inputs["keys"].is_null(), "{trust}");
            assert_eq!(baked.id, baseline.id, "{trust}");
        }
    }
    for (bad_keys, expected) in [
        (json!({"a": comp, "b": ED_SHELF}), "deploy.signing.keys holds keys of two kinds: \"a\" is MLDSA65-Ed25519-SHA512, \"b\" is Ed25519."),
        (json!({"a": ED_SHELF, "b": "unknown:AAAA"}), "unsupported algorithm \"unknown\""),
    ] {
        for trust in ["production", "development"] {
            let mut m = base.clone();
            m.json["deploy"]["signing"] = json!({"keys": bad_keys});
            assert!(bake_linux(&dir, &m, trust).unwrap_err().contains(expected));
        }
    }
}

#[test]
fn large_composite_key_table_bakes_shaders_and_assets_without_argv_overflow() {
    let dir = app("large-composite");
    std::fs::create_dir_all(dir.join("gpu/shaders")).unwrap();
    std::fs::write(
        dir.join("gpu/shaders/demo.wgsl"),
        "@vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }\n",
    )
    .unwrap();
    let comp = bun_composite_key();
    let keys: serde_json::Map<String, Value> =
        (0..50).map(|i| (format!("k{i:02}"), json!(comp))).collect();
    let mut manifest = Manifest::read(&dir).unwrap();
    manifest.json["deploy"]["signing"] = json!({"key": "k00", "keys": keys});

    let baked = bake_linux(&dir, &manifest, "production").unwrap();
    assert_eq!(
        baked.inputs["gpuSurfaces"].as_array().unwrap()[0]["name"],
        "demo"
    );
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (cards, _) = crate::receipt::asset_cards(&dir, &out, &manifest, "linux").unwrap();
    assert!(
        cards.iter().any(|c| c["name"] == "shaders/demo.wgsl"),
        "{cards:?}"
    );
}
