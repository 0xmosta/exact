//! Integration tests for typed single-kind trust roots and RFC 10073
//! `MLDSA65-Ed25519-SHA512` composite verification across `Baked::from_compat`,
//! `Envelope`, and `Store`.

use crate::repeated::repeated_member_spellings;
use crate::support::open_store;
use exact_update::{
    canonical_bytes, sha256_hex, Algorithm, Baked, Check, Client, Envelope, Outcome, ParsedKey,
    Trust, TrustRoot,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("exact-trust-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bun_composite_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/it/fixtures/trust/bun-composite-head.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn compat_json(
    app: &str,
    channel: &str,
    cohort: &str,
    trust: &str,
    keys: Value,
    plan: &[u8],
) -> String {
    json!({
        "id": cohort,
        "inputs": {
            "app": app,
            "trust": trust,
            "keys": keys,
            "store": { "L": "A" }
        },
        "delivery": { "channel": channel, "origin": "https://updates.example" },
        "embedded": {
            "seq": 0,
            "genesis": true,
            "entryDigest": null,
            "assets": [],
            "plan": { "sha256": sha256_hex(plan), "bytes": plan.len() }
        }
    })
    .to_string()
}

#[test]
fn bun_signed_composite_head_verifies_and_requires_signature_in_development() {
    let fixture = bun_composite_fixture();
    let key_id = fixture["keyId"].as_str().unwrap();
    let pub_spelling = fixture["publicKey"].as_str().unwrap();
    let head_str = fixture["head"].as_str().unwrap();
    let canonical_expected = fixture["canonicalBytes"].as_str().unwrap();

    assert_eq!(
        canonical_bytes(head_str).unwrap(),
        canonical_expected.as_bytes()
    );

    let root = TrustRoot::parse_table("compat.inputs.keys", [(key_id, pub_spelling)]).unwrap();
    assert_eq!(root.algorithm(), Some(Algorithm::MlDsa65Ed25519Sha512));

    let parsed = Envelope::parse_for(head_str.as_bytes(), &root).unwrap();
    parsed.verify(&root).unwrap();

    let embedded_plan = b"embedded";
    let compat = compat_json(
        &parsed.app_id,
        &parsed.stream.channel,
        &parsed.stream.compatibility_id,
        "production",
        json!({ key_id: pub_spelling }),
        embedded_plan,
    );
    let baked = Baked::from_compat(&compat, embedded_plan).unwrap();
    assert_eq!(
        baked.embedded.verification_keys.algorithm(),
        Some(Algorithm::MlDsa65Ed25519Sha512)
    );

    // Development trust with a composite root refuses an unsigned head; Ed25519 and empty roots admit it.
    let mut unsigned_val: Value = serde_json::from_str(head_str).unwrap();
    unsigned_val.as_object_mut().unwrap().remove("signature");
    let unsigned_bytes = unsigned_val.to_string();
    let unsigned_comp = Envelope::parse_for(unsigned_bytes.as_bytes(), &root).unwrap();
    let mut dev_comp = baked.embedded.clone();
    dev_comp.trust = Trust::Development;
    assert_eq!(
        dev_comp.verify(&unsigned_comp).unwrap_err(),
        "the head is unsigned and this binary carries keys"
    );
    assert!(dev_comp.verify(&parsed).is_ok());

    let mut dev_ed = dev_comp.clone();
    dev_ed.verification_keys = TrustRoot::ed25519([(key_id.to_string(), [0u8; 32])]);
    assert!(dev_ed.verify(&unsigned_comp).is_ok());
    let mut dev_empty = dev_comp;
    dev_empty.verification_keys = TrustRoot::empty();
    assert!(dev_empty.verify(&unsigned_comp).is_ok());
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows durable store is not qualified (LLP 1026 D11a)"
)]
fn bun_signed_composite_head_stages_and_reopens_in_store() {
    let fixture = bun_composite_fixture();
    let key_id = fixture["keyId"].as_str().unwrap();
    let pub_spelling = fixture["publicKey"].as_str().unwrap();
    let head_str = fixture["head"].as_str().unwrap();

    let root = TrustRoot::parse_table("compat.inputs.keys", [(key_id, pub_spelling)]).unwrap();
    let parsed = Envelope::parse_for(head_str.as_bytes(), &root).unwrap();
    let plan = b"composite plan payload";
    let compat = compat_json(
        &parsed.app_id,
        &parsed.stream.channel,
        &parsed.stream.compatibility_id,
        "production",
        json!({ key_id: pub_spelling }),
        b"embedded",
    );
    let baked = Baked::from_compat(&compat, b"embedded").unwrap();

    let temp = Temp::new("bun-composite");
    let mut store = open_store(&temp.0, baked.embedded.clone()).unwrap();
    let head_url = exact_update::head_url(
        "https://updates.example",
        &parsed.stream.channel,
        &parsed.stream.compatibility_id,
    );
    let plan_url = format!(
        "https://updates.example/.exact/{}/{}/app.plan",
        parsed.stream.channel, parsed.stream.compatibility_id
    );
    let mut fetch = |url: &str| -> Result<Vec<u8>, String> {
        if url == head_url {
            Ok(head_str.as_bytes().to_vec())
        } else if url == plan_url {
            Ok(plan.to_vec())
        } else {
            Err(format!("unexpected url {url}"))
        }
    };
    let check = store.check(&head_url, &mut fetch, &mut |_| None).unwrap();
    assert!(matches!(check, Check::Staged { seq: 1, .. }));
    drop(store);

    // Reopening verifies stored composite entries during `signed_floor`.
    let reopened = open_store(&temp.0, baked.embedded).unwrap();
    assert_eq!(reopened.select().seq, 1);
}

#[test]
fn from_compat_refuses_mixed_keys_naming_each_id_and_kind() {
    let fixture = bun_composite_fixture();
    let comp_key = fixture["publicKey"].as_str().unwrap();
    let ed_key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    let compat = compat_json(
        "com.exact.mixed",
        "prod",
        "9f1c0a2b3d4e5f60718293a4b5c6d7e8",
        "production",
        json!({ "a": ed_key, "b": comp_key }),
        b"plan",
    );
    let err = Baked::from_compat(&compat, b"plan").unwrap_err();
    assert!(err.contains("holds keys of two kinds"), "{err}");
    assert!(err.contains("\"a\" is Ed25519"), "{err}");
    assert!(err.contains("\"b\" is MLDSA65-Ed25519-SHA512"), "{err}");
    assert!(err.contains("LLP 1026 D11"), "{err}");
}

#[test]
fn a_key_table_with_a_repeated_or_wrapper_named_id_does_not_load() {
    let fixture = bun_composite_fixture();
    let comp_key = fixture["publicKey"].as_str().unwrap();
    let ed_zero = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let caltrain_head = include_bytes!("fixtures/publisher/exact.json");
    let caltrain_key = include_str!("fixtures/publisher/caltrain-2026.pub").trim();
    let parsed_caltrain = Envelope::parse(caltrain_head).unwrap();

    let raw_compat = |keys_json: &str| {
        format!(
            r#"{{"id":"{}","inputs":{{"app":"{}","trust":"production","keys":{keys_json},"store":{{"L":"A"}}}},"delivery":{{"channel":"{}","origin":"https://updates.example"}},"embedded":{{"seq":0,"genesis":true,"entryDigest":null,"assets":[],"plan":{{"sha256":"{}","bytes":4}}}}}}"#,
            parsed_caltrain.stream.compatibility_id,
            parsed_caltrain.app_id,
            parsed_caltrain.stream.channel,
            sha256_hex(b"plan"),
        )
    };
    let loads_and_authenticates = |compat: &str| {
        Baked::from_compat(compat, b"plan")
            .and_then(|baked| baked.embedded.verify(&parsed_caltrain))
    };
    let id = "caltrain-2026";
    assert!(loads_and_authenticates(&raw_compat(&json!({ id: caltrain_key }).to_string())).is_ok());

    // A wrapper-named id holding a composite and then an Ed25519 key under one id is an
    // ordinary id whose value is not a key, so the table does not load.
    let inner = format!(r#"{{"{id}":"{comp_key}","{id}":"{caltrain_key}"}}"#);
    let wrapped = json!({ "$serde_json::private::RawValue": inner }).to_string();
    let err = loads_and_authenticates(&raw_compat(&wrapped)).unwrap_err();
    assert_eq!(
        err,
        "the verification key $serde_json::private::RawValue is not base64: the signature is not padded base64"
    );

    // A repeated id is refused whatever the kinds and however it is spelled.
    for keys_json in [
        format!(r#"{{"{id}":"{comp_key}","{id}":"{caltrain_key}"}}"#),
        format!(r#"{{"{id}":"{caltrain_key}","{id}":"{comp_key}"}}"#),
        format!(r#"{{"{id}":"{comp_key}","\u0063altrain-2026":"{caltrain_key}"}}"#),
        format!(r#"{{"{id}":"{comp_key}","{id}":"{comp_key}"}}"#),
        format!(r#"{{"{id}":"{ed_zero}","{id}":"{caltrain_key}"}}"#),
        format!(r#"{{"{id}":0,"{id}":"{caltrain_key}"}}"#),
    ] {
        let err = loads_and_authenticates(&raw_compat(&keys_json)).unwrap_err();
        assert!(
            err.starts_with(&format!(
                "compat.json is not JSON: the member name \"{id}\" repeats"
            )),
            "{keys_json} -> {err}"
        );
    }

    // So is a repeated `inputs.keys` or `inputs`, which could otherwise hide a table.
    for compat in [
        raw_compat(&format!(
            r#"{{"{id}":"{comp_key}"}},"keys":{{"{id}":"{caltrain_key}"}}"#
        )),
        format!(
            r#"{{"id":"abc","inputs":{{"keys":{{"{id}":"{comp_key}"}}}},"inputs":{{"app":"x","trust":"development","keys":null}}}}"#
        ),
    ] {
        let err = loads_and_authenticates(&compat).unwrap_err();
        assert!(err.contains("repeats"), "{compat} -> {err}");
    }

    // A table given as pairs, not read from a document, refuses a repeated id itself.
    let err =
        TrustRoot::parse_table("deploy.signing.keys", [(id, comp_key), (id, ed_zero)]).unwrap_err();
    assert!(err.contains("holds keys of two kinds"), "{err}");
    assert!(
        TrustRoot::parse_table("deploy.signing.keys", [(id, ed_zero), (id, caltrain_key)])
            .unwrap_err()
            .contains("repeats verification key id \"caltrain-2026\"")
    );
}

#[test]
fn from_compat_validates_each_key_entry_before_advancing() {
    let raw_compat = |keys_json: &str| {
        format!(r#"{{"id":"abc","inputs":{{"app":"x","trust":"production","keys":{keys_json}}}}}"#)
    };
    assert_eq!(
        Baked::from_compat(&raw_compat(r#"{"a":"AAAA","b":0}"#), b"").unwrap_err(),
        "the verification key a is 3 bytes; an Ed25519 public key is 32"
    );
    assert_eq!(
        Baked::from_compat(&raw_compat(r#"{"b":0,"a":"AAAA"}"#), b"").unwrap_err(),
        "the verification key a is 3 bytes; an Ed25519 public key is 32"
    );
    assert_eq!(
        Baked::from_compat(&raw_compat(r#"{"a":0,"b":"AAAA"}"#), b"").unwrap_err(),
        "the verification key a is not a string"
    );
    assert_eq!(
        Baked::from_compat(&raw_compat(r#"{"":0,"a":"AAAA"}"#), b"").unwrap_err(),
        "compat.json verification key id is empty"
    );
    assert_eq!(
        Baked::from_compat(&raw_compat(r#"{"a":"AAAA:AAA"}"#), b"").unwrap_err(),
        "the verification key a is not base64: the signature is not base64"
    );
    let mut map = serde_json::Map::new();
    map.insert("a".into(), json!("AAAA"));
    map.insert("b".into(), json!(0));
    assert_eq!(
        TrustRoot::parse_json_object("deploy.signing.keys", &map).unwrap_err(),
        "the verification key a is 3 bytes; an Ed25519 public key is 32"
    );
}

#[test]
fn from_compat_preserves_ed25519_key_padding_and_enforces_composite_padding() {
    let caltrain_head = include_bytes!("fixtures/publisher/exact.json");
    let caltrain_key = include_str!("fixtures/publisher/caltrain-2026.pub").trim();
    assert!(caltrain_key.ends_with("mKQ="), "{caltrain_key}");
    let non_canon_caltrain = format!("{}mKR=", &caltrain_key[..caltrain_key.len() - 4]);
    let parsed_caltrain = Envelope::parse(caltrain_head).unwrap();
    let compat = compat_json(
        &parsed_caltrain.app_id,
        &parsed_caltrain.stream.channel,
        &parsed_caltrain.stream.compatibility_id,
        "production",
        json!({ "caltrain-2026": non_canon_caltrain }),
        b"plan",
    );
    let baked = Baked::from_compat(&compat, b"plan").unwrap();
    baked.embedded.verify(&parsed_caltrain).unwrap();

    // Composite keys in compat.inputs.keys still enforce canonical base64 padding.
    let fixture = bun_composite_fixture();
    let mut comp_key = fixture["publicKey"].as_str().unwrap().as_bytes().to_vec();
    let idx = comp_key.len() - 3; // 1984 % 3 == 1 => ends in ==
    comp_key[idx] = if comp_key[idx] == b'B' { b'C' } else { b'B' };
    let bad_comp = std::str::from_utf8(&comp_key).unwrap();
    let bad_compat = compat_json(
        "com.exact.comp",
        "prod",
        "9f1c0a2b3d4e5f60718293a4b5c6d7e8",
        "production",
        json!({ "c1": bad_comp }),
        b"plan",
    );
    assert!(Baked::from_compat(&bad_compat, b"plan")
        .unwrap_err()
        .contains("canonical base64"));
}

#[test]
fn key_parser_refuses_unknown_prefixes_including_ed25519_colon() {
    let ed_key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    for bad in [
        format!("ed25519:{ed_key}"),
        format!("ml-dsa-87:{ed_key}"),
        format!("rsa:{ed_key}"),
        format!(":{ed_key}"),
    ] {
        let err = ParsedKey::parse("k1", &bad).unwrap_err();
        assert!(err.contains("unsupported algorithm"), "{bad} -> {err}");
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows durable store is not qualified (LLP 1026 D11a)"
)]
fn client_check_classifies_wrong_kind_and_unsigned_composite_refusals() {
    let fixture = bun_composite_fixture();
    let key_id = fixture["keyId"].as_str().unwrap();
    let pub_spelling = fixture["publicKey"].as_str().unwrap();
    let head_str = fixture["head"].as_str().unwrap();
    let root = TrustRoot::parse_table("compat.inputs.keys", [(key_id, pub_spelling)]).unwrap();
    let parsed = Envelope::parse_for(head_str.as_bytes(), &root).unwrap();
    let plan = b"embedded";

    // Ed25519 trust root refuses a composite head at parse time: corrupt at seq 0 (origin/main).
    let temp = Temp::new("wrong-kind-ed");
    let compat_ed = compat_json(
        &parsed.app_id,
        &parsed.stream.channel,
        &parsed.stream.compatibility_id,
        "production",
        json!({ key_id: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }),
        plan,
    );
    let mut client = Client::open_at(&temp.0, &temp.0, &compat_ed, plan, None).unwrap();
    let outcome = client.check(&mut |_url| Ok(head_str.as_bytes().to_vec()));
    match outcome {
        Outcome::Refused(err) => assert_eq!(err, "the signature carries no ed25519 member"),
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(client.status().refused_reason, "corrupt");
    assert_eq!(client.status().refused_seq, 0);

    // Composite trust root refuses an Ed25519 head at parse time: corrupt at seq 0.
    let ed_head = include_bytes!("fixtures/publisher/exact.json");
    let parsed_ed = Envelope::parse(ed_head).unwrap();
    let temp2 = Temp::new("wrong-kind-comp");
    let compat_comp = compat_json(
        &parsed_ed.app_id,
        &parsed_ed.stream.channel,
        &parsed_ed.stream.compatibility_id,
        "production",
        json!({ key_id: pub_spelling }),
        plan,
    );
    let mut client2 = Client::open_at(&temp2.0, &temp2.0, &compat_comp, plan, None).unwrap();
    let outcome2 = client2.check(&mut |_url| Ok(ed_head.to_vec()));
    match outcome2 {
        Outcome::Refused(err) => assert!(err.contains("MLDSA65-Ed25519-SHA512"), "{err}"),
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(client2.status().refused_reason, "corrupt");
    assert_eq!(client2.status().refused_seq, 0);

    // Development binary with a composite root refuses an unsigned head as a signature refusal.
    let mut unsigned_val: Value = serde_json::from_str(head_str).unwrap();
    unsigned_val.as_object_mut().unwrap().remove("signature");
    let unsigned_bytes = unsigned_val.to_string().into_bytes();
    let temp3 = Temp::new("dev-unsigned-comp");
    let compat_dev_comp = compat_json(
        &parsed.app_id,
        &parsed.stream.channel,
        &parsed.stream.compatibility_id,
        "development",
        json!({ key_id: pub_spelling }),
        plan,
    );
    let mut client3 = Client::open_at(
        &temp3.0,
        &temp3.0,
        &compat_dev_comp,
        plan,
        Some("https://updates.example"),
    )
    .unwrap();
    let outcome3 = client3.check(&mut |_url| Ok(unsigned_bytes.clone()));
    match outcome3 {
        Outcome::Refused(err) => {
            assert_eq!(err, "the head is unsigned and this binary carries keys")
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(client3.status().refused_reason, "signature");
    assert_eq!(client3.status().refused_seq, 1);
    assert!(!client3.status().staged);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows durable store is not qualified (LLP 1026 D11a)"
)]
fn every_entry_point_refuses_a_repeated_member_name_anywhere() {
    let fixture = bun_composite_fixture();
    let key_id = fixture["keyId"].as_str().unwrap();
    let comp_key = fixture["publicKey"].as_str().unwrap();
    let comp_head = fixture["head"].as_str().unwrap().as_bytes();
    let ed_head = include_bytes!("fixtures/publisher/exact.json");
    let ed_key = include_str!("fixtures/publisher/caltrain-2026.pub").trim();
    let roots = [
        TrustRoot::parse_table("compat.inputs.keys", [(key_id, comp_key)]).unwrap(),
        TrustRoot::parse_table("compat.inputs.keys", [("caltrain-2026", ed_key)]).unwrap(),
    ];
    let refuses = |refused: Result<(), String>, spelling: &str| {
        let err = refused.unwrap_err();
        assert!(err.contains("repeats"), "{spelling}: {err}");
    };

    // The head, through every reader of it.
    for (head, root) in [comp_head, &ed_head[..]].into_iter().zip(&roots) {
        Envelope::parse_for(head, root)
            .unwrap()
            .verify(root)
            .unwrap();
        for spelling in repeated_member_spellings(&serde_json::from_slice(head).unwrap()) {
            let bytes = spelling.as_bytes();
            refuses(Envelope::parse_for(bytes, root).map(drop), &spelling);
            refuses(Envelope::parse(bytes).map(drop), &spelling);
            refuses(canonical_bytes(&spelling).map(drop), &spelling);
        }
    }

    // The key table, and the compat.json around it.
    let plan = b"plan";
    let parsed = Envelope::parse(ed_head).unwrap();
    for keys in [
        json!({ key_id: comp_key }),
        json!({ "caltrain-2026": ed_key }),
    ] {
        let compat = compat_json(
            &parsed.app_id,
            &parsed.stream.channel,
            &parsed.stream.compatibility_id,
            "production",
            keys,
            plan,
        );
        Baked::from_compat(&compat, plan).unwrap();
        for spelling in repeated_member_spellings(&serde_json::from_str(&compat).unwrap()) {
            refuses(Baked::from_compat(&spelling, plan).map(drop), &spelling);
        }
    }

    // The installed check refuses it as corrupt and stages nothing, though the signature a
    // reader keeping the last value would take is good.
    let repeated = std::str::from_utf8(comp_head).unwrap().replacen(
        "\"signature\":{",
        "\"signature\":{\"MLDSA65-Ed25519-SHA512\":\"\",",
        1,
    );
    let comp = Envelope::parse_for(comp_head, &roots[0]).unwrap();
    let compat = compat_json(
        &comp.app_id,
        &comp.stream.channel,
        &comp.stream.compatibility_id,
        "production",
        json!({ key_id: comp_key }),
        plan,
    );
    let temp = Temp::new("repeated-member");
    let mut client = Client::open_at(&temp.0, &temp.0, &compat, plan, None).unwrap();
    match client.check(&mut |_url| Ok(repeated.clone().into_bytes())) {
        Outcome::Refused(err) => assert!(err.contains("repeats"), "{err}"),
        other => panic!("expected refusal, got {other:?}"),
    }
    assert_eq!(client.status().refused_reason, "corrupt");
    assert!(!client.status().staged);
}
