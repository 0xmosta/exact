#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use super::*;
use ed25519_dalek::{Signer as _, SigningKey as Ed25519SigningKey};
use ml_dsa::{Keypair as _, Seed, SigningKey as MlDsaSigningKey};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/it/fixtures/trust")
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2), "odd hex length: {}", hex.len());
    let mut out = Vec::with_capacity(hex.len() / 2);
    for &[hi_b, lo_b] in hex.as_bytes().as_chunks::<2>().0 {
        let hi = (hi_b as char).to_digit(16).expect("hex") as u8;
        let lo = (lo_b as char).to_digit(16).expect("hex") as u8;
        out.push((hi << 4) | lo);
    }
    out
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn composite_root(key: CompositePublicKey) -> TrustRoot {
    TrustRoot(TrustRootInner::Composite(vec![("c1".into(), key)]))
}

fn verify_ml_dsa_65_through_production(case: &DiffCase) -> bool {
    let mut comp_pk = Vec::with_capacity(case.pk.len() + ED25519_PUBLIC_KEY_BYTES);
    comp_pk.extend_from_slice(&case.pk);
    comp_pk.extend_from_slice(&[0u8; ED25519_PUBLIC_KEY_BYTES]);
    let mut comp_sig = Vec::with_capacity(case.sig.len() + ED25519_SIGNATURE_BYTES);
    comp_sig.extend_from_slice(&case.sig);
    comp_sig.extend_from_slice(&[0u8; ED25519_SIGNATURE_BYTES]);

    let direct = verify_ml_dsa_65_raw(&case.pk, &case.msg, &case.ctx, &case.sig);
    let framed = match (
        CompositePublicKey::from_bytes(&comp_pk, "the public key"),
        CompositeSignature::from_bytes(&comp_sig),
    ) {
        (Ok(pk), Ok(sig)) => verify_ml_dsa_65_raw(
            pk.ml_dsa_65.as_slice(),
            &case.msg,
            &case.ctx,
            sig.ml_dsa_65.as_slice(),
        ),
        _ => false,
    };
    assert_eq!(direct, framed, "production length checks must agree");
    framed
}

struct TestCompositeKeyPair {
    ml_dsa: MlDsaSigningKey<MlDsa65>,
    ed25519: Ed25519SigningKey,
    public: CompositePublicKey,
}

impl TestCompositeKeyPair {
    fn from_seed(seed_byte: u8) -> Self {
        let pq_seed = Seed::try_from([seed_byte; 32].as_slice()).unwrap();
        let ml_dsa = MlDsaSigningKey::<MlDsa65>::from_seed(&pq_seed);
        let ed25519 = Ed25519SigningKey::from_bytes(&[seed_byte.wrapping_add(1); 32]);
        let pk_encoded = ml_dsa.verifying_key().encode();
        let ml_dsa_65: Box<[u8; ML_DSA_65_PUBLIC_KEY_BYTES]> = pk_encoded
            .as_slice()
            .to_vec()
            .into_boxed_slice()
            .try_into()
            .unwrap();
        let public = CompositePublicKey {
            ml_dsa_65,
            ed25519: ed25519.verifying_key().to_bytes(),
        };
        Self {
            ml_dsa,
            ed25519,
            public,
        }
    }

    fn sign_composite(&self, msg: &[u8], app_ctx: &[u8]) -> CompositeSignature {
        let m_prime = &build_composite_m_prime(msg, app_ctx).unwrap();
        let pq_sig = self
            .ml_dsa
            .expanded_key()
            .sign_deterministic(m_prime, COMPOSITE_LABEL)
            .unwrap()
            .encode();
        let ml_dsa_65: Box<[u8; ML_DSA_65_SIGNATURE_BYTES]> = pq_sig
            .as_slice()
            .to_vec()
            .into_boxed_slice()
            .try_into()
            .unwrap();
        let ed_sig = self.ed25519.sign(m_prime).to_bytes();
        CompositeSignature {
            ml_dsa_65,
            ed25519: ed_sig,
        }
    }
}

fn composite_pk_to_bytes(pk: &CompositePublicKey) -> Vec<u8> {
    let mut out = Vec::with_capacity(COMPOSITE_PUBLIC_KEY_BYTES);
    out.extend_from_slice(pk.ml_dsa_65.as_slice());
    out.extend_from_slice(&pk.ed25519);
    out
}

fn composite_sig_to_bytes(sig: &CompositeSignature) -> Vec<u8> {
    let mut out = Vec::with_capacity(COMPOSITE_SIGNATURE_BYTES);
    out.extend_from_slice(sig.ml_dsa_65.as_slice());
    out.extend_from_slice(&sig.ed25519);
    out
}

fn canonical_unsigned_head() -> String {
    let plan = b"composite plan";
    let sha = crate::envelope::sha256_hex(plan);
    format!(
        r#"{{"app":{{"id":"com.exact.test","name":"Test"}},"exact":1,"plan":{{"bytes":{},"sha256":"{sha}","url":"./app.plan"}},"release":"r-1","stream":{{"app":"com.exact.test","channel":"prod","compatibilityId":"0123456789abcdef0123456789abcdef","seq":1}}}}"#,
        plan.len()
    )
}

fn canonical_signed_composite_head(key_id: &str, sig_b64: &str) -> String {
    let unsigned = canonical_unsigned_head();
    let mut value: Value = serde_json::from_str(&unsigned).unwrap();
    value["signature"] = json!({
        "keyId": key_id,
        COMPOSITE_ALGORITHM: sig_b64,
    });
    crate::envelope::canonical_value(&value).unwrap()
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
}

#[test]
fn fixture_sources_match_recorded_digests() {
    let dir = fixtures_dir();
    let sources: Value =
        serde_json::from_slice(&std::fs::read(dir.join("SOURCES.json")).unwrap()).unwrap();
    for (name, entry) in sources.as_object().unwrap() {
        let raw = std::fs::read(dir.join(name)).unwrap();
        let expected = entry["sha256"].as_str().unwrap();
        assert_eq!(
            crate::envelope::sha256_hex(&raw),
            expected,
            "fixture {name} digest mismatch"
        );
        assert!(!entry["source"].as_str().unwrap().is_empty());
        assert!(!entry["revision"].as_str().unwrap().is_empty());
    }
}

#[test]
fn nist_acvp_ml_dsa_65_sigver_external_pure_vectors() {
    let raw = std::fs::read(fixtures_dir().join("acvp-ml-dsa-65-sigver.json")).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(doc["parameterSet"], "ML-DSA-65");
    assert_eq!(doc["signatureInterface"], "external");
    assert_eq!(doc["preHash"], "pure");
    let tests = doc["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 15);

    let (mut passed_count, mut failed_count) = (0usize, 0usize);
    for case in tests {
        let tc_id = case["tcId"].as_u64().unwrap();
        let pk = decode_hex(case["pk"].as_str().unwrap());
        let msg = decode_hex(case["message"].as_str().unwrap());
        let ctx = decode_hex(case["context"].as_str().unwrap());
        let sig = decode_hex(case["signature"].as_str().unwrap());
        let expected = case["testPassed"].as_bool().unwrap();

        let actual = verify_ml_dsa_65_raw(&pk, &msg, &ctx, &sig);
        assert_eq!(
            actual, expected,
            "ACVP ML-DSA-65 tcId={tc_id}: expected {expected}, got {actual}"
        );
        if expected {
            passed_count += 1;
        } else {
            failed_count += 1;
        }
    }
    assert_eq!(passed_count, 3);
    assert_eq!(failed_count, 12);
}

#[test]
fn wycheproof_ml_dsa_65_verify_vectors() {
    let raw = std::fs::read(fixtures_dir().join("mldsa_65_verify_test.json")).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(doc["algorithm"], "ML-DSA-65");

    let mut cases = Vec::new();
    for group in doc["testGroups"].as_array().unwrap() {
        let pk = decode_hex(group["publicKey"].as_str().unwrap());
        for test in group["tests"].as_array().unwrap() {
            let tc_id = test["tcId"].as_u64().unwrap();
            let comment = test["comment"].as_str().unwrap().to_string();
            let msg = decode_hex(test["msg"].as_str().unwrap());
            let ctx = test
                .get("ctx")
                .and_then(Value::as_str)
                .map(decode_hex)
                .unwrap_or_default();
            let sig = decode_hex(test["sig"].as_str().unwrap());
            let expected = match test["result"].as_str().unwrap() {
                "valid" => true,
                "invalid" => false,
                other => panic!("unexpected Wycheproof result {other} on tcId={tc_id}"),
            };
            cases.push((tc_id, comment, pk.clone(), msg, ctx, sig, expected));
        }
    }
    assert_eq!(cases.len(), 210);

    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4);
    let chunk_size = cases.len().div_ceil(threads);
    let results: Vec<(usize, usize)> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    let (mut valid, mut invalid) = (0usize, 0usize);
                    for (tc_id, comment, pk, msg, ctx, sig, expected) in chunk {
                        let actual = verify_ml_dsa_65_raw(pk, msg, ctx, sig);
                        assert_eq!(
                            actual, *expected,
                            "Wycheproof ML-DSA-65 tcId={tc_id} ({comment}): expected {expected}, got {actual}"
                        );
                        if *expected {
                            valid += 1;
                        } else {
                            invalid += 1;
                        }
                    }
                    (valid, invalid)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let total_valid: usize = results.iter().map(|r| r.0).sum();
    let total_invalid: usize = results.iter().map(|r| r.1).sum();
    assert_eq!(total_valid, 79);
    assert_eq!(total_invalid, 131);
}

#[test]
fn rfc_10073_id_mldsa65_ed25519_sha512_vector() {
    let raw = std::fs::read(fixtures_dir().join("rfc10073-mldsa65-ed25519-sha512.json")).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(doc["tcId"], "id-MLDSA65-Ed25519-SHA512");

    let m = decode_base64(doc["m"].as_str().unwrap(), "m", true).unwrap();
    let ctx = decode_base64(doc["ctx"].as_str().unwrap(), "ctx", true).unwrap();
    let pk_bytes = decode_base64(doc["pk"].as_str().unwrap(), "pk", true).unwrap();
    let s_bytes = decode_base64(doc["s"].as_str().unwrap(), "s", true).unwrap();
    let s_ctx_bytes =
        decode_base64(doc["sWithContext"].as_str().unwrap(), "sWithContext", true).unwrap();

    assert_eq!(pk_bytes.len(), COMPOSITE_PUBLIC_KEY_BYTES);
    assert_eq!(s_bytes.len(), COMPOSITE_SIGNATURE_BYTES);
    assert_eq!(s_ctx_bytes.len(), COMPOSITE_SIGNATURE_BYTES);

    let pk = CompositePublicKey::from_bytes(&pk_bytes, "the public key").unwrap();
    let sig_empty = CompositeSignature::from_bytes(&s_bytes).unwrap();
    let sig_ctx = CompositeSignature::from_bytes(&s_ctx_bytes).unwrap();

    assert!(verify_composite_raw(&pk, &m, b"", &sig_empty));
    assert!(verify_composite_raw(&pk, &m, &ctx, &sig_ctx));

    // Wrong or swapped context must fail.
    assert!(!verify_composite_raw(&pk, &m, &ctx, &sig_empty));
    assert!(!verify_composite_raw(&pk, &m, b"", &sig_ctx));
    assert!(!verify_composite_raw(&pk, &m, &[0u8; 256], &sig_empty));

    // Single-bit flip in either half must fail.
    let mut bad_pq = sig_ctx.clone();
    bad_pq.ml_dsa_65[0] ^= 0x01;
    assert!(!verify_composite_raw(&pk, &m, &ctx, &bad_pq));

    let mut bad_ed = sig_ctx.clone();
    bad_ed.ed25519[0] ^= 0x01;
    assert!(!verify_composite_raw(&pk, &m, &ctx, &bad_ed));
}

#[test]
fn composite_heads_one_part_wrong_and_strict_framing() {
    let key_a = TestCompositeKeyPair::from_seed(0x11);
    let key_b = TestCompositeKeyPair::from_seed(0x22);
    let root_a = composite_root(key_a.public.clone());
    let ed_root = TrustRoot::ed25519([("c1".into(), key_a.public.ed25519)]);

    let unsigned = canonical_unsigned_head();
    let valid_sig = key_a.sign_composite(unsigned.as_bytes(), UPDATE_HEAD_CONTEXT);
    let valid_sig_bytes = composite_sig_to_bytes(&valid_sig);
    let valid_sig_b64 = encode_base64(&valid_sig_bytes);
    let valid_head = canonical_signed_composite_head("c1", &valid_sig_b64);

    // Valid canonical head and valid canonical head with one trailing newline both accept.
    crate::Envelope::parse_for(valid_head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .unwrap();
    crate::Envelope::parse_for(format!("{valid_head}\n").as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .unwrap();

    // 1. Ed25519 part signed over C (not M'), ML-DSA part valid over M'.
    let mut ed_over_c = valid_sig.clone();
    ed_over_c.ed25519 = key_a.ed25519.sign(unsigned.as_bytes()).to_bytes();
    let head =
        canonical_signed_composite_head("c1", &encode_base64(&composite_sig_to_bytes(&ed_over_c)));
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .is_err());

    // 2. ML-DSA part signed with empty FIPS 204 context, Ed25519 part valid over M'.
    let m_prime = &build_composite_m_prime(unsigned.as_bytes(), UPDATE_HEAD_CONTEXT).unwrap();
    let mut mldsa_no_ctx = valid_sig.clone();
    mldsa_no_ctx.ml_dsa_65 = key_a
        .ml_dsa
        .expanded_key()
        .sign_deterministic(m_prime, b"")
        .unwrap()
        .encode()
        .as_slice()
        .to_vec()
        .into_boxed_slice()
        .try_into()
        .unwrap();
    let head = canonical_signed_composite_head(
        "c1",
        &encode_base64(&composite_sig_to_bytes(&mldsa_no_ctx)),
    );
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .is_err());

    // 3. ML-DSA part signed with another FIPS 204 context, Ed25519 part valid over M'.
    let mut mldsa_wrong_ctx = valid_sig.clone();
    mldsa_wrong_ctx.ml_dsa_65 = key_a
        .ml_dsa
        .expanded_key()
        .sign_deterministic(m_prime, UPDATE_HEAD_CONTEXT)
        .unwrap()
        .encode()
        .as_slice()
        .to_vec()
        .into_boxed_slice()
        .try_into()
        .unwrap();
    let head = canonical_signed_composite_head(
        "c1",
        &encode_base64(&composite_sig_to_bytes(&mldsa_wrong_ctx)),
    );
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .is_err());

    // 4. ML-DSA part with one flipped bit (start, z region, hint region).
    for offset in [0usize, 100, ML_DSA_65_SIGNATURE_BYTES - 1] {
        let mut flipped = valid_sig.clone();
        flipped.ml_dsa_65[offset] ^= 0x80;
        let head = canonical_signed_composite_head(
            "c1",
            &encode_base64(&composite_sig_to_bytes(&flipped)),
        );
        assert!(
            crate::Envelope::parse_for(head.as_bytes(), &root_a)
                .unwrap()
                .verify(&root_a)
                .is_err(),
            "flipped ML-DSA bit at {offset} must fail"
        );
    }

    // 5. Ed25519 part with one flipped bit.
    let mut flipped_ed = valid_sig.clone();
    flipped_ed.ed25519[31] ^= 0x01;
    let head =
        canonical_signed_composite_head("c1", &encode_base64(&composite_sig_to_bytes(&flipped_ed)));
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .is_err());

    // 6. Parts swapped in signature (Ed25519 then ML-DSA) and swapped in key.
    let mut swapped_sig = Vec::with_capacity(COMPOSITE_SIGNATURE_BYTES);
    swapped_sig.extend_from_slice(&valid_sig.ed25519);
    swapped_sig.extend_from_slice(valid_sig.ml_dsa_65.as_slice());
    let head = canonical_signed_composite_head("c1", &encode_base64(&swapped_sig));
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap()
        .verify(&root_a)
        .is_err());

    let mut swapped_pk = Vec::with_capacity(COMPOSITE_PUBLIC_KEY_BYTES);
    swapped_pk.extend_from_slice(&key_a.public.ed25519);
    swapped_pk.extend_from_slice(key_a.public.ml_dsa_65.as_slice());
    let swapped_root =
        composite_root(CompositePublicKey::from_bytes(&swapped_pk, "the public key").unwrap());
    assert!(
        crate::Envelope::parse_for(valid_head.as_bytes(), &swapped_root)
            .unwrap()
            .verify(&swapped_root)
            .is_err()
    );

    // 7. Parts from two different keys (both cross combinations).
    let sig_b = key_b.sign_composite(unsigned.as_bytes(), UPDATE_HEAD_CONTEXT);
    let mix1 = CompositeSignature {
        ml_dsa_65: valid_sig.ml_dsa_65.clone(),
        ed25519: sig_b.ed25519,
    };
    let mix2 = CompositeSignature {
        ml_dsa_65: sig_b.ml_dsa_65.clone(),
        ed25519: valid_sig.ed25519,
    };
    for mixed in [mix1, mix2] {
        let head =
            canonical_signed_composite_head("c1", &encode_base64(&composite_sig_to_bytes(&mixed)));
        assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
            .unwrap()
            .verify(&root_a)
            .is_err());
    }

    // 8. Each length one short and one long (key and signature).
    let pk_bytes = composite_pk_to_bytes(&key_a.public);
    assert!(ParsedKey::parse(
        "c1",
        &format!(
            "{COMPOSITE_KEY_PREFIX}{}",
            encode_base64(&pk_bytes[..COMPOSITE_PUBLIC_KEY_BYTES - 1])
        )
    )
    .is_err());
    let mut long_pk = pk_bytes.clone();
    long_pk.push(0);
    assert!(ParsedKey::parse(
        "c1",
        &format!("{COMPOSITE_KEY_PREFIX}{}", encode_base64(&long_pk))
    )
    .is_err());
    assert!(ParsedKey::parse("e1", &encode_base64(&[0u8; 31])).is_err());
    assert!(ParsedKey::parse("e1", &encode_base64(&[0u8; 33])).is_err());

    let short_sig_head = canonical_signed_composite_head(
        "c1",
        &encode_base64(&valid_sig_bytes[..COMPOSITE_SIGNATURE_BYTES - 1]),
    );
    assert!(crate::Envelope::parse_for(short_sig_head.as_bytes(), &root_a).is_err());
    let mut long_sig = valid_sig_bytes.clone();
    long_sig.push(0);
    let long_sig_head = canonical_signed_composite_head("c1", &encode_base64(&long_sig));
    assert!(crate::Envelope::parse_for(long_sig_head.as_bytes(), &root_a).is_err());

    // 9. Non-canonical base64 (non-zero unused trailing bits) on key and signature.
    let mut non_canon_sig = valid_sig_b64.clone().into_bytes();
    let idx = non_canon_sig.len() - 3; // 3373 % 3 == 1 => ends in ==; low 4 bits must be 0
    non_canon_sig[idx] = if non_canon_sig[idx] == b'A' {
        b'B'
    } else {
        b'A'
    };
    if (decode_base64(std::str::from_utf8(&non_canon_sig).unwrap(), "test", true)).is_ok() {
        non_canon_sig[idx] = b'B';
    }
    let non_canon_sig_str = std::str::from_utf8(&non_canon_sig).unwrap();
    let head = canonical_signed_composite_head("c1", non_canon_sig_str);
    assert!(crate::Envelope::parse_for(head.as_bytes(), &root_a)
        .unwrap_err()
        .contains("canonical base64"));

    let mut non_canon_pk = encode_base64(&pk_bytes).into_bytes();
    let pk_idx = non_canon_pk.len() - 3;
    non_canon_pk[pk_idx] = b'B';
    assert!(ParsedKey::parse(
        "c1",
        &format!(
            "{COMPOSITE_KEY_PREFIX}{}",
            std::str::from_utf8(&non_canon_pk).unwrap()
        )
    )
    .unwrap_err()
    .contains("canonical base64"));

    // 10. Repeated member (signature member, keyId, top-level signature, top-level release):
    // the reader refuses each before any signature work.
    let repeated = [
        valid_head.replacen(
            &format!("\"{COMPOSITE_ALGORITHM}\":\"{valid_sig_b64}\""),
            &format!("\"{COMPOSITE_ALGORITHM}\":\"bad\",\"{COMPOSITE_ALGORITHM}\":\"{valid_sig_b64}\""),
            1,
        ),
        valid_head.replacen("\"keyId\":\"c1\"", "\"keyId\":\"other\",\"keyId\":\"c1\"", 1),
        valid_head.replacen("\"release\":\"r-1\"", "\"release\":\"old\",\"release\":\"r-1\"", 1),
        valid_head.replacen(
            "\"signature\":{",
            "\"signature\":{\"keyId\":\"c1\",\"ed25519\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==\"},\"signature\":{",
            1,
        ),
    ];
    for head in repeated {
        let err = crate::Envelope::parse_for(head.as_bytes(), &root_a).unwrap_err();
        assert!(err.contains("repeats"), "{head}: {err}");
    }

    // 11. Third member in signature (extra member, and both ed25519 + composite).
    let third_member = valid_head.replacen("\"keyId\":\"c1\"", "\"extra\":1,\"keyId\":\"c1\"", 1);
    assert!(crate::Envelope::parse_for(third_member.as_bytes(), &root_a).is_err());

    let ed_sig_over_c = encode_base64(&key_a.ed25519.sign(unsigned.as_bytes()).to_bytes());
    let both_members = valid_head.replacen(
        "\"keyId\":\"c1\"",
        &format!("\"ed25519\":\"{ed_sig_over_c}\",\"keyId\":\"c1\""),
        1,
    );
    // Refused under composite root, still accepted under Ed25519 root (main's rule).
    assert!(crate::Envelope::parse_for(both_members.as_bytes(), &root_a).is_err());
    assert!(
        crate::Envelope::parse_for(both_members.as_bytes(), &ed_root)
            .unwrap()
            .verify(&ed_root)
            .is_ok()
    );

    // 12. Ed25519 member under composite root and composite member under Ed25519 root.
    let ed_only_head = format!(
        "{},\"signature\":{{\"keyId\":\"c1\",\"ed25519\":\"{ed_sig_over_c}\"}}}}",
        &unsigned[..unsigned.len() - 1]
    );
    let parsed_ed = crate::Envelope::parse_for(ed_only_head.as_bytes(), &ed_root).unwrap();
    assert!(parsed_ed.verify(&ed_root).is_ok());
    let err = crate::Envelope::parse_for(ed_only_head.as_bytes(), &root_a).unwrap_err();
    assert!(
        err.contains("signature") && err.contains(COMPOSITE_ALGORITHM),
        "{err}"
    );
    let err_verify = parsed_ed.verify(&root_a).unwrap_err();
    assert_eq!(err_verify, err);

    let err = crate::Envelope::parse_for(valid_head.as_bytes(), &ed_root).unwrap_err();
    assert_eq!(err, "the signature carries no ed25519 member");
    assert_eq!(
        crate::Envelope::parse(valid_head.as_bytes()).unwrap_err(),
        "the signature carries no ed25519 member"
    );

    // 13. Non-canonical head bytes (whitespace, reordered signature keys, escapes, \n\n, \r\n).
    let non_canonical_variants = [
        format!(" {valid_head}"),
        format!("{valid_head} "),
        format!("{valid_head}\n\n"),
        format!("{valid_head}\r\n"),
        valid_head.replacen("\":", "\": ", 1),
        valid_head.replacen(
            &format!("\"{COMPOSITE_ALGORITHM}\":\"{valid_sig_b64}\",\"keyId\":\"c1\""),
            &format!("\"keyId\":\"c1\",\"{COMPOSITE_ALGORITHM}\":\"{valid_sig_b64}\""),
            1,
        ),
        valid_head.replacen("\"release\"", "\"\\u0072elease\"", 1),
        valid_head.replacen("./app.plan", ".\\/app.plan", 1),
    ];
    for (idx, variant) in non_canonical_variants.iter().enumerate() {
        let parsed = crate::Envelope::parse_for(variant.as_bytes(), &root_a).unwrap();
        let err = parsed.verify(&root_a).unwrap_err();
        assert!(
            err.contains("canonical"),
            "non-canonical variant {idx} must be refused: {err}"
        );
    }
    // A member named like serde_json's raw-value token is an ordinary member, not a wrapper.
    let wrapped = json!({ "$serde_json::private::RawValue": valid_head }).to_string();
    assert_eq!(
        crate::Envelope::parse_for(wrapped.as_bytes(), &root_a).unwrap_err(),
        "the envelope declares no `exact` major"
    );
}

#[test]
fn ed25519_base64_validation_order_and_table_errors() {
    // Excess or misplaced padding is refused before character checks, matching origin/main.
    for padded_err in [
        "!===", "!A==AAAA", "A==!", "AA=!", "=!=A", "A=!=", "AAA", "",
    ] {
        assert_eq!(
            decode_base64(padded_err, "the signature", false).unwrap_err(),
            "the signature is not padded base64",
            "input={padded_err:?}"
        );
    }
    for char_err in ["!!==", "!=A=", "AA!="] {
        assert_eq!(
            decode_base64(char_err, "the signature", false).unwrap_err(),
            "the signature is not base64",
            "input={char_err:?}"
        );
    }
    let unsigned = canonical_unsigned_head();
    let head = format!(
        "{},\"signature\":{{\"keyId\":\"k1\",\"ed25519\":\"!===\"}}}}",
        &unsigned[..unsigned.len() - 1]
    );
    assert_eq!(
        crate::Envelope::parse(head.as_bytes()).unwrap_err(),
        "the signature is not padded base64"
    );

    // parse_json_object names the caller's table on empty key ids; compat keeps origin/main text.
    let mut map = serde_json::Map::new();
    map.insert(
        String::new(),
        json!("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
    );
    assert_eq!(
        TrustRoot::parse_json_object("deploy.signing.keys", &map).unwrap_err(),
        "deploy.signing.keys contains an empty verification key id"
    );
    assert_eq!(
        TrustRoot::parse_compat_entries(map.iter().map(|(id, v)| (id.as_str(), v.as_str())))
            .unwrap_err(),
        "compat.json verification key id is empty"
    );

    // Bare Ed25519 non-canonical padding bits: refused by strict parser, accepted by compat load.
    let canon = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAQ=";
    let non_canon = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAR=";
    assert!(ParsedKey::parse("k1", canon).is_ok());
    assert!(ParsedKey::parse("k1", non_canon)
        .unwrap_err()
        .contains("canonical base64"));
    let mut compat_map = serde_json::Map::new();
    compat_map.insert("k1".into(), json!(non_canon));
    assert!(
        TrustRoot::parse_json_object("deploy.signing.keys", &compat_map)
            .unwrap_err()
            .contains("canonical base64")
    );
    assert_eq!(
        TrustRoot::parse_compat_entries(compat_map.iter().map(|(id, v)| (id.as_str(), v.as_str())))
            .unwrap(),
        TrustRoot::parse_table("compat.inputs.keys", [("k1", canon)]).unwrap()
    );

    assert_eq!(TrustRoot::empty().ed25519_keys(), None);
    let comp = format!("{COMPOSITE_KEY_PREFIX}{}", encode_base64(&[0x11; 1984]));
    assert_eq!(
        TrustRoot::parse_table("deploy.signing.keys", [("c1", comp.as_str())])
            .unwrap()
            .ed25519_keys(),
        None
    );
    let ed_root =
        TrustRoot::parse_table("deploy.signing.keys", [("b", canon), ("a", canon)]).unwrap();
    let ed_keys = ed_root.ed25519_keys().unwrap();
    assert_eq!(ed_keys.len(), 2);
    assert_eq!(ed_keys[0].0, "a");
    assert_eq!(ed_keys[1].0, "b");
}

struct DiffCase {
    pk: Vec<u8>,
    msg: Vec<u8>,
    ctx: Vec<u8>,
    sig: Vec<u8>,
}

fn generate_diff_cases(seed: u64, count: usize) -> Vec<DiffCase> {
    let mut rng = SplitMix64(seed);
    let key = TestCompositeKeyPair::from_seed(0x42);
    let base_pk = key.public.ml_dsa_65.to_vec();
    let base_msg = b"differential fuzz message for exact2 ML-DSA-65".to_vec();
    let base_ctx = COMPOSITE_LABEL.to_vec();
    let base_sig = key
        .ml_dsa
        .expanded_key()
        .sign_deterministic(&base_msg, &base_ctx)
        .unwrap()
        .encode()
        .as_slice()
        .to_vec();

    // ML-DSA-65 signature layout (3309 bytes):
    // c_tilde: [0..48] (48 bytes)
    // z: [48..3248] (5 * 640 = 3200 bytes; 20 bits per coefficient, gamma1 = 2^19, beta = 196)
    // hint: [3248..3309] (omega = 55 index bytes + K = 6 cut bytes = 61 bytes)
    const C_LEN: usize = 48;
    const Z_START: usize = 48;
    const Z_END: usize = 3248;
    const HINT_START: usize = 3248;
    const CUTS_START: usize = 3303;

    let mut cases = Vec::with_capacity(count);
    // Always include the unmodified valid baseline first.
    cases.push(DiffCase {
        pk: base_pk.clone(),
        msg: base_msg.clone(),
        ctx: base_ctx.clone(),
        sig: base_sig.clone(),
    });

    for i in 1..count {
        let mut pk = base_pk.clone();
        let mut msg = base_msg.clone();
        let mut ctx = base_ctx.clone();
        let mut sig = base_sig.clone();

        match i % 8 {
            // Hint region: cuts, ordering, omega=55 boundary, trailing non-zero padding.
            0 => {
                let sub = rng.next_usize(6);
                match sub {
                    0 => {
                        let pos = CUTS_START + rng.next_usize(6);
                        sig[pos] = (rng.next_u64() & 0xff) as u8;
                    }
                    1 => {
                        // Force non-zero padding byte past final cut.
                        let end = usize::from(sig[ML_DSA_65_SIGNATURE_BYTES - 1]).min(54);
                        sig[HINT_START + end] ^= 1;
                    }
                    2 => {
                        // Repeat or swap hint indices inside a polynomial.
                        let c0 = usize::from(sig[CUTS_START]);
                        if c0 >= 2 {
                            sig[HINT_START + 1] = sig[HINT_START];
                        } else {
                            sig[CUTS_START] = 2;
                            for c in &mut sig[CUTS_START + 1..ML_DSA_65_SIGNATURE_BYTES] {
                                *c = (*c).max(2);
                            }
                            sig[HINT_START] = 10;
                            sig[HINT_START + 1] = 10;
                        }
                    }
                    3 => {
                        // Decreasing indices.
                        sig[CUTS_START] = 2;
                        for c in &mut sig[CUTS_START + 1..ML_DSA_65_SIGNATURE_BYTES] {
                            *c = (*c).max(2);
                        }
                        sig[HINT_START] = 20;
                        sig[HINT_START + 1] = 19;
                    }
                    4 => {
                        // Cut at exact omega=55 or omega+1=56.
                        sig[ML_DSA_65_SIGNATURE_BYTES - 1] = 55 + (rng.next_usize(2) as u8);
                    }
                    _ => {
                        let pos =
                            HINT_START + rng.next_usize(ML_DSA_65_SIGNATURE_BYTES - HINT_START);
                        sig[pos] ^= 1u8 << (rng.next_usize(8));
                    }
                }
            }
            // z region at the infinity-norm bound (gamma1 - beta = 524092; encoded as gamma1 - z_i).
            1 => {
                let coeff_idx = rng.next_usize(5 * 256);
                let boundary_vals: [u32; 8] = [
                    0,               // z = +gamma1 (out of bound)
                    195,             // z = +(gamma1 - 195) (out of bound)
                    196,             // z = +(gamma1 - 196) = gamma1 - beta (out of bound, >=)
                    197,             // z = +(gamma1 - 197) (in bound)
                    (1 << 20) - 197, // z = -(gamma1 - 197) (in bound)
                    (1 << 20) - 196, // z = -(gamma1 - 196) (out of bound)
                    (1 << 20) - 195, // z = -(gamma1 - 195) (out of bound)
                    (1 << 20) - 1,   // z = -(gamma1 - 1) (out of bound)
                ];
                let val = boundary_vals[rng.next_usize(boundary_vals.len())];
                // Pack 20-bit coefficient at coeff_idx (2 coeffs per 5 bytes).
                let pair = coeff_idx / 2;
                let base = Z_START + pair * 5;
                if coeff_idx.is_multiple_of(2) {
                    sig[base] = (val & 0xff) as u8;
                    sig[base + 1] = ((val >> 8) & 0xff) as u8;
                    sig[base + 2] = (sig[base + 2] & 0xf0) | (((val >> 16) & 0x0f) as u8);
                } else {
                    sig[base + 2] = (sig[base + 2] & 0x0f) | (((val & 0x0f) as u8) << 4);
                    sig[base + 3] = ((val >> 4) & 0xff) as u8;
                    sig[base + 4] = ((val >> 12) & 0xff) as u8;
                }
            }
            // c_tilde region.
            2 => {
                let pos = rng.next_usize(C_LEN);
                sig[pos] ^= 1u8 << rng.next_usize(8);
            }
            // Random bit flip in z.
            3 => {
                let pos = Z_START + rng.next_usize(Z_END - Z_START);
                sig[pos] ^= 1u8 << rng.next_usize(8);
            }
            // Truncation / extension of key or signature.
            4 => match rng.next_usize(6) {
                0 => sig.truncate(ML_DSA_65_SIGNATURE_BYTES - 1),
                1 => sig.push(0),
                2 => sig.truncate(rng.next_usize(ML_DSA_65_SIGNATURE_BYTES)),
                3 => pk.truncate(ML_DSA_65_PUBLIC_KEY_BYTES - 1),
                4 => pk.push(0),
                _ => pk.truncate(rng.next_usize(ML_DSA_65_PUBLIC_KEY_BYTES)),
            },
            // Public key mutation.
            5 => {
                let pos = rng.next_usize(pk.len());
                pk[pos] ^= 1u8 << rng.next_usize(8);
            }
            // Message and context mutations (including empty and 256-byte contexts).
            6 => match rng.next_usize(4) {
                0 => {
                    let pos = rng.next_usize(msg.len());
                    msg[pos] ^= 1;
                }
                1 => ctx.clear(),
                2 => ctx = vec![0x61; 255],
                _ => ctx = vec![0x61; 256],
            },
            // Fresh valid signature with varying message and context length (0..=255).
            _ => {
                let mlen = rng.next_usize(65);
                msg = (0..mlen).map(|_| rng.next_u64() as u8).collect();
                let clen = rng.next_usize(256);
                ctx = (0..clen).map(|_| rng.next_u64() as u8).collect();
                sig = key
                    .ml_dsa
                    .expanded_key()
                    .sign_deterministic(&msg, &ctx)
                    .unwrap()
                    .encode()
                    .as_slice()
                    .to_vec();
            }
        }
        cases.push(DiffCase { pk, msg, ctx, sig });
    }
    cases
}

#[test]
fn differential_fuzz_against_bun_webcrypto() {
    const SEED: u64 = 0x3024_65ED_2551_9512;
    let count: usize = std::env::var("EXACT_DIFF_FUZZ_COUNT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(256);
    let cases = generate_diff_cases(SEED, count);

    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4);
    let chunk_size = cases.len().div_ceil(threads);
    let rust_results: Vec<bool> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(verify_ml_dsa_65_through_production)
                        .collect::<Vec<bool>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(rust_results[0], "baseline valid case must verify");

    let bun_script = r#"
import crypto from "node:crypto";
const lines = (await Bun.stdin.text()).trim().split("\n");
const keyCache = new Map();
const out = [];
let keyErrors = 0;
let verifyErrors = 0;
let badSigLenCalls = 0;
for (const line of lines) {
  const [pkHex, msgHex, ctxHex, sigHex] = line.split(" ");
  const pk = Buffer.from(pkHex, "hex");
  const msg = Buffer.from(msgHex, "hex");
  const ctx = Buffer.from(ctxHex, "hex");
  const sig = Buffer.from(sigHex, "hex");
  let key = keyCache.get(pkHex);
  if (key === undefined) {
    try {
      key = await crypto.subtle.importKey("raw-public", pk, { name: "ML-DSA-65" }, false, ["verify"]);
    } catch (err) {
      if (err?.name !== "DataError") throw err;
      key = null;
      keyErrors += 1;
    }
    keyCache.set(pkHex, key);
  }
  let ok = false;
  if (key !== null) {
    if (sig.length !== 3309) badSigLenCalls += 1;
    try {
      ok = await crypto.subtle.verify({ name: "ML-DSA-65", context: ctx }, key, sig, msg);
    } catch (err) {
      if (err?.name !== "OperationError" && err?.name !== "DataError") throw err;
      verifyErrors += 1;
      ok = false;
    }
  }
  out.push(ok ? "1" : "0");
}
process.stdout.write(`${out.join("")}\n${keyErrors} ${verifyErrors} ${badSigLenCalls}\n`);
"#;
    let bun = std::env::var_os("BUN").unwrap_or_else(|| "bun".into());
    let mut child = Command::new(bun)
        .args(["--input-type=module", "-e", bun_script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bun for differential fuzz");
    {
        let mut stdin = child.stdin.take().unwrap();
        for c in &cases {
            writeln!(
                stdin,
                "{} {} {} {}",
                encode_hex(&c.pk),
                encode_hex(&c.msg),
                encode_hex(&c.ctx),
                encode_hex(&c.sig)
            )
            .unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "bun differential failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    let bun_results = lines.next().expect("bun results line");
    let stats: Vec<usize> = lines
        .next()
        .expect("bun stats line")
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect();
    assert!(
        stats[0] > 0 && stats[1] > 0 && stats[2] > 0,
        "WebCrypto must exercise invalid key lengths, invalid contexts, and invalid sig lengths: {stats:?}"
    );
    assert_eq!(bun_results.len(), cases.len());
    for (idx, (rust_ok, bun_ch)) in rust_results.iter().zip(bun_results.bytes()).enumerate() {
        let bun_ok = bun_ch == b'1';
        assert_eq!(
            *rust_ok, bun_ok,
            "differential disagreement at seed={SEED:#x} case={idx}: rust={rust_ok}, bun={bun_ok}"
        );
    }
}

fn run_no_panic_sweep() {
    let key = TestCompositeKeyPair::from_seed(0x77);
    let valid_pk = key.public.ml_dsa_65;
    let valid_sig = key
        .ml_dsa
        .expanded_key()
        .sign_deterministic(b"sweep", COMPOSITE_LABEL)
        .unwrap()
        .encode();
    let valid_sig_arr: [u8; ML_DSA_65_SIGNATURE_BYTES] = valid_sig.as_slice().try_into().unwrap();

    // Every key length 0..=1985 and signature length 0..=3374.
    let mut buf = vec![0x5au8; COMPOSITE_SIGNATURE_BYTES + 1];
    for len in 0..=COMPOSITE_PUBLIC_KEY_BYTES + 1 {
        let slice = &buf[..len];
        let _ = CompositePublicKey::from_bytes(slice, "the public key");
        let _ = verify_ml_dsa_65_raw(slice, b"m", COMPOSITE_LABEL, &valid_sig_arr);
        let encoded = format!("{COMPOSITE_KEY_PREFIX}{}", encode_base64(slice));
        let _ = ParsedKey::parse("k", &encoded);
    }
    for len in 0..=COMPOSITE_SIGNATURE_BYTES + 1 {
        let slice = &buf[..len];
        let _ = CompositeSignature::from_bytes(slice);
        let _ = verify_ml_dsa_65_raw(&*valid_pk, b"m", COMPOSITE_LABEL, slice);
    }

    // All-zero and all-ones bodies for keys and signatures.
    for fill in [0x00u8, 0xffu8] {
        let pk_arr = [fill; ML_DSA_65_PUBLIC_KEY_BYTES];
        let sig_arr = [fill; ML_DSA_65_SIGNATURE_BYTES];
        let _ = verify_ml_dsa_65_raw(&pk_arr, b"", b"", &sig_arr);
        let _ = verify_ml_dsa_65_raw(&pk_arr, &[fill; 128], &[fill; 255], &sig_arr);
        let _ = verify_ml_dsa_65_raw(&pk_arr, &[fill; 128], &[fill; 256], &sig_arr);
        let comp_pk = CompositePublicKey {
            ml_dsa_65: Box::new(pk_arr),
            ed25519: [fill; ED25519_PUBLIC_KEY_BYTES],
        };
        let comp_sig = CompositeSignature {
            ml_dsa_65: Box::new(sig_arr),
            ed25519: [fill; ED25519_SIGNATURE_BYTES],
        };
        let _ = verify_composite_raw(&comp_pk, &[fill; 64], UPDATE_HEAD_CONTEXT, &comp_sig);
    }

    // Every hint count (0..=255) at every cut position (0..6) on zero, ones, and valid bases.
    const CUTS_START: usize = ML_DSA_65_SIGNATURE_BYTES - 6;
    const HINT_START: usize = ML_DSA_65_SIGNATURE_BYTES - 61;
    let verifying = decode_ml_dsa_65_key(valid_pk.as_slice()).unwrap();
    let check_hint_sig = |sig: &[u8; ML_DSA_65_SIGNATURE_BYTES]| {
        if let Ok(parsed) = MlDsaSignature::<MlDsa65>::try_from(sig.as_slice()) {
            let _ = verifying.verify_with_context(b"sweep", COMPOSITE_LABEL, &parsed);
        }
    };
    for base in [
        [0x00u8; ML_DSA_65_SIGNATURE_BYTES],
        [0xffu8; ML_DSA_65_SIGNATURE_BYTES],
        valid_sig_arr,
    ] {
        for cut_pos in 0..6 {
            for val in 0u8..=255 {
                let mut sig = base;
                sig[CUTS_START + cut_pos] = val;
                check_hint_sig(&sig);
            }
        }
    }
    // Every hint index byte value at every position with valid cuts.
    let mut hint_base = valid_sig_arr;
    for c in &mut hint_base[CUTS_START..ML_DSA_65_SIGNATURE_BYTES] {
        *c = 55;
    }
    for pos in 0..55 {
        for val in 0u8..=255 {
            let mut sig = hint_base;
            sig[HINT_START + pos] = val;
            check_hint_sig(&sig);
        }
    }

    // Fuzz corpus through the verifier.
    for case in generate_diff_cases(0x3024_65ED_2551_9512, 256) {
        let _ = verify_ml_dsa_65_raw(&case.pk, &case.msg, &case.ctx, &case.sig);
    }
    buf.clear();
}

#[test]
fn no_panic_sweep_in_aborting_process() {
    if std::env::var_os("EXACT_ABORT_ON_PANIC").is_some() {
        std::panic::set_hook(Box::new(|info| {
            eprintln!("ABORT ON PANIC: {info}");
            std::process::abort();
        }));
        run_no_panic_sweep();
        return;
    }
    let exe = std::env::current_exe().expect("current test binary");
    let output = Command::new(exe)
        .args([
            "--exact",
            "signing::tests::no_panic_sweep_in_aborting_process",
        ])
        .env("EXACT_ABORT_ON_PANIC", "1")
        .output()
        .expect("spawn abort-on-panic child");
    assert!(
        output.status.success(),
        "no-panic sweep child failed ({:?}):\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn composite_verify_passes_on_smallest_host_thread_stack() {
    // Hosts spawn `exact-update` on Rust's default 2 MiB thread (`host/apple-update`,
    // `host/painted-update`), iOS main is 1 MiB, and Apple's smallest secondary pthread
    // stack is 512 KiB. Verify on 512 KiB even in unoptimized test builds.
    const SMALLEST_HOST_STACK_BYTES: usize = 512 * 1024;
    let key = TestCompositeKeyPair::from_seed(0x33);
    let unsigned = canonical_unsigned_head();
    let sig = key.sign_composite(unsigned.as_bytes(), UPDATE_HEAD_CONTEXT);
    let head = canonical_signed_composite_head("c1", &encode_base64(&composite_sig_to_bytes(&sig)));
    let root = composite_root(key.public.clone());

    std::thread::Builder::new()
        .name("composite-small-stack".into())
        .stack_size(SMALLEST_HOST_STACK_BYTES)
        .spawn(move || {
            let envelope = crate::Envelope::parse_for(head.as_bytes(), &root).unwrap();
            envelope.verify(&root).unwrap();
            let mut bad_sig = sig;
            bad_sig.ml_dsa_65[0] ^= 0x01;
            assert!(!verify_composite_raw(
                &key.public,
                unsigned.as_bytes(),
                UPDATE_HEAD_CONTEXT,
                &bad_sig
            ));
        })
        .expect("spawn 512 KiB stack worker")
        .join()
        .expect("512 KiB stack verification must not overflow or panic");
}
