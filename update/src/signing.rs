//! Update verification keys, head signatures, and composite verification
//! (LLP 1026 D11; LLP 1030 D3a; RFC 10073 `id-MLDSA65-Ed25519-SHA512`).
//!
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented,
    clippy::unreachable
)]

use ed25519_dalek::{Signature as Ed25519Signature, VerifyingKey as Ed25519VerifyingKey};
use ml_dsa::{
    EncodedSignature as MlDsaEncodedSignature, EncodedVerifyingKey as MlDsaEncodedVerifyingKey,
    MlDsa65, Signature as MlDsaSignature, VerifyingKey as MlDsaVerifyingKey,
};
use sha2::{Digest, Sha512};

/// Raw Ed25519 public key length in bytes (RFC 8032 §3).
pub const ED25519_PUBLIC_KEY_BYTES: usize = 32;
/// Raw Ed25519 signature length in bytes (RFC 8032 §3).
pub const ED25519_SIGNATURE_BYTES: usize = 64;
/// Raw FIPS 204 ML-DSA-65 public key length in bytes (RFC 10073 Table 1).
pub const ML_DSA_65_PUBLIC_KEY_BYTES: usize = 1952;
/// Raw FIPS 204 ML-DSA-65 signature length in bytes (RFC 10073 Table 1).
pub const ML_DSA_65_SIGNATURE_BYTES: usize = 3309;
/// Raw composite public key length in bytes (`mldsaPK || tradPK`, RFC 10073 §4.1).
pub const COMPOSITE_PUBLIC_KEY_BYTES: usize = ML_DSA_65_PUBLIC_KEY_BYTES + ED25519_PUBLIC_KEY_BYTES;
/// Raw composite signature length in bytes (`mldsaSig || tradSig`, RFC 10073 §4.3).
pub const COMPOSITE_SIGNATURE_BYTES: usize = ML_DSA_65_SIGNATURE_BYTES + ED25519_SIGNATURE_BYTES;
/// Wire identifier for RFC 10073 `id-MLDSA65-Ed25519-SHA512`.
pub const COMPOSITE_ALGORITHM: &str = "MLDSA65-Ed25519-SHA512";
/// Key prefix for composite public keys in `deploy.signing.keys` and `compat.inputs.keys`.
pub const COMPOSITE_KEY_PREFIX: &str = "MLDSA65-Ed25519-SHA512:";
/// Application context bound into `M'` for Exact update heads (LLP 1026 D11).
pub const UPDATE_HEAD_CONTEXT: &[u8; 21] = b"exact2 update head v1";

const COMPOSITE_PREFIX: &[u8; 32] = b"CompositeAlgorithmSignatures2025";
const COMPOSITE_LABEL: &[u8; 30] = b"COMPSIG-MLDSA65-Ed25519-SHA512";
const _: () = {
    assert!(ED25519_PUBLIC_KEY_BYTES == ed25519_dalek::PUBLIC_KEY_LENGTH);
    assert!(ED25519_SIGNATURE_BYTES == ed25519_dalek::SIGNATURE_LENGTH);
    assert!(ML_DSA_65_PUBLIC_KEY_BYTES == size_of::<MlDsaEncodedVerifyingKey<MlDsa65>>());
    assert!(ML_DSA_65_SIGNATURE_BYTES == size_of::<MlDsaEncodedSignature<MlDsa65>>());
    assert!(COMPOSITE_PUBLIC_KEY_BYTES == 1984 && COMPOSITE_SIGNATURE_BYTES == 3373);
    assert!(
        COMPOSITE_PREFIX.len() + COMPOSITE_LABEL.len() + 1 + UPDATE_HEAD_CONTEXT.len() + 64 == 148
    );
};

/// Closed set of update signing algorithms (LLP 1026 D11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Algorithm {
    /// Ed25519 over the head's canonical bytes.
    Ed25519,
    /// RFC 10073 `id-MLDSA65-Ed25519-SHA512` composite (ML-DSA-65 + Ed25519).
    MlDsa65Ed25519Sha512,
}

fn split_composite<const PQ: usize, const TRAD: usize>(
    bytes: &[u8],
    what: &str,
) -> Result<(Box<[u8; PQ]>, [u8; TRAD]), String> {
    let err = || {
        format!(
            "{what} is {} bytes; an {COMPOSITE_ALGORITHM} value is {}",
            bytes.len(),
            PQ + TRAD
        )
    };
    let (pq, trad) = bytes.split_at_checked(PQ).ok_or_else(err)?;
    let trad = <[u8; TRAD]>::try_from(trad).map_err(|_| err())?;
    let pq = Box::<[u8; PQ]>::try_from(pq.to_vec().into_boxed_slice()).map_err(|_| err())?;
    Ok((pq, trad))
}

/// Raw RFC 10073 `id-MLDSA65-Ed25519-SHA512` public key (`mldsaPK || tradPK`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositePublicKey {
    /// Raw 1,952-byte FIPS 204 ML-DSA-65 public key.
    pub ml_dsa_65: Box<[u8; ML_DSA_65_PUBLIC_KEY_BYTES]>,
    /// Raw 32-byte RFC 8032 Ed25519 public key.
    pub ed25519: [u8; ED25519_PUBLIC_KEY_BYTES],
}

impl CompositePublicKey {
    fn from_bytes(bytes: &[u8], label: &str) -> Result<Self, String> {
        let (ml_dsa_65, ed25519) = split_composite(bytes, label)?;
        Ok(Self { ml_dsa_65, ed25519 })
    }
}

/// Raw RFC 10073 `id-MLDSA65-Ed25519-SHA512` signature (`mldsaSig || tradSig`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeSignature {
    /// Raw 3,309-byte FIPS 204 ML-DSA-65 signature.
    pub ml_dsa_65: Box<[u8; ML_DSA_65_SIGNATURE_BYTES]>,
    /// Raw 64-byte RFC 8032 Ed25519 signature.
    pub ed25519: [u8; ED25519_SIGNATURE_BYTES],
}

impl CompositeSignature {
    /// Split 3,373 raw composite signature bytes into ML-DSA-65 then Ed25519.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (ml_dsa_65, ed25519) = split_composite(bytes, "the signature")?;
        Ok(Self { ml_dsa_65, ed25519 })
    }
}

/// One parsed verification key before trust-root assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedKey {
    /// Bare 32-byte Ed25519 public key.
    Ed25519([u8; ED25519_PUBLIC_KEY_BYTES]),
    /// `MLDSA65-Ed25519-SHA512:<base64>` 1,984-byte composite public key.
    Composite(CompositePublicKey),
}

fn parse_key(id: &str, encoded: &str, canonical_ed25519: bool) -> Result<ParsedKey, String> {
    let label = format!("the verification key {id}");
    if let Some(rest) = encoded.strip_prefix(COMPOSITE_KEY_PREFIX) {
        let bytes = decode_base64(rest, &label, true)?;
        return CompositePublicKey::from_bytes(&bytes, &label).map(ParsedKey::Composite);
    }
    let bytes = if canonical_ed25519 {
        if let Some((prefix, _)) = encoded.split_once(':') {
            return Err(format!(
                "{label} names unsupported algorithm {prefix:?}; expected bare Ed25519 base64 or {COMPOSITE_KEY_PREFIX}<base64>"
            ));
        }
        decode_base64(encoded, &label, true)?
    } else {
        decode_base64(encoded, "the signature", false)
            .map_err(|e| format!("{label} is not base64: {e}"))?
    };
    let Ok(key) = <[u8; ED25519_PUBLIC_KEY_BYTES]>::try_from(bytes.as_slice()) else {
        return Err(format!(
            "{label} is {} bytes; an Ed25519 public key is {ED25519_PUBLIC_KEY_BYTES}",
            bytes.len()
        ));
    };
    Ok(ParsedKey::Ed25519(key))
}

impl ParsedKey {
    /// Parse one verification key spelling with canonical padded base64 (LLP 1026 D11).
    pub fn parse(id: &str, encoded: &str) -> Result<Self, String> {
        parse_key(id, encoded, true)
    }
}

/// Embedded update trust root holding keys of at most one kind (LLP 1026 D11).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustRoot(TrustRootInner);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum TrustRootInner {
    #[default]
    Empty,
    Ed25519(Vec<(String, [u8; ED25519_PUBLIC_KEY_BYTES])>),
    Composite(Vec<(String, CompositePublicKey)>),
}

impl TrustRoot {
    /// Empty trust root (admits unsigned heads only under development trust).
    pub const fn empty() -> Self {
        Self(TrustRootInner::Empty)
    }

    /// Build an Ed25519 trust root, sorted ascending by key id.
    pub fn ed25519(
        keys: impl IntoIterator<Item = (String, [u8; ED25519_PUBLIC_KEY_BYTES])>,
    ) -> Self {
        let mut keys: Vec<_> = keys.into_iter().collect();
        if keys.is_empty() {
            return Self::empty();
        }
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        Self(TrustRootInner::Ed25519(keys))
    }

    /// Whether this trust root holds no verification keys.
    pub const fn is_empty(&self) -> bool {
        matches!(self.0, TrustRootInner::Empty)
    }

    /// Algorithm kind of every key in this root, or `None` when empty.
    pub const fn algorithm(&self) -> Option<Algorithm> {
        match self.0 {
            TrustRootInner::Empty => None,
            TrustRootInner::Ed25519(_) => Some(Algorithm::Ed25519),
            TrustRootInner::Composite(_) => Some(Algorithm::MlDsa65Ed25519Sha512),
        }
    }

    /// Raw 32-byte Ed25519 public keys sorted by key id, or `None` when empty or composite.
    pub fn ed25519_keys(&self) -> Option<&[(String, [u8; ED25519_PUBLIC_KEY_BYTES])]> {
        match &self.0 {
            TrustRootInner::Ed25519(keys) => Some(keys),
            TrustRootInner::Empty | TrustRootInner::Composite(_) => None,
        }
    }

    pub(crate) const fn admits_unsigned(&self, trust: crate::store::Trust) -> bool {
        matches!(trust, crate::store::Trust::Development)
            && !matches!(self.0, TrustRootInner::Composite(_))
    }

    pub(crate) const fn signature_mode(&self) -> SignatureMode {
        match self.0 {
            TrustRootInner::Empty | TrustRootInner::Ed25519(_) => SignatureMode::Ed25519,
            TrustRootInner::Composite(_) => SignatureMode::Composite,
        }
    }

    fn parse_entries<'a>(
        table_name: &str,
        entries: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
        compat: bool,
    ) -> Result<Self, String> {
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_by_key(|(id, _)| *id);
        let (mut ed_keys, mut comp_keys, mut seen) = (Vec::new(), Vec::new(), Vec::new());
        let mut repeated_id = None;
        let mut previous_id = None;
        for (id, value) in entries {
            if id.is_empty() {
                return Err(if compat {
                    "compat.json verification key id is empty".into()
                } else {
                    format!("{table_name} contains an empty verification key id")
                });
            }
            if previous_id == Some(id) {
                repeated_id.get_or_insert(id);
            }
            previous_id = Some(id);
            let encoded =
                value.ok_or_else(|| format!("the verification key {id} is not a string"))?;
            let kind = match parse_key(id, encoded, !compat)? {
                ParsedKey::Ed25519(key) => {
                    ed_keys.push((id.to_string(), key));
                    "Ed25519"
                }
                ParsedKey::Composite(key) => {
                    comp_keys.push((id.to_string(), key));
                    COMPOSITE_ALGORITHM
                }
            };
            seen.push((id, kind));
        }
        if !ed_keys.is_empty() && !comp_keys.is_empty() {
            let kinds: Vec<String> = seen
                .into_iter()
                .map(|(id, kind)| format!("{id:?} is {kind}"))
                .collect();
            return Err(format!(
                "{table_name} holds keys of two kinds: {}. A binary trusts one kind (LLP 1026 D11). To move to the composite, keep only its keys: the build is then a new cohort with its own stream, and installed binaries stay on theirs.",
                kinds.join(", ")
            ));
        }
        if let Some(id) = repeated_id {
            return Err(format!("{table_name} repeats verification key id {id:?}"));
        }
        Ok(if !ed_keys.is_empty() {
            Self(TrustRootInner::Ed25519(ed_keys))
        } else if !comp_keys.is_empty() {
            Self(TrustRootInner::Composite(comp_keys))
        } else {
            Self::empty()
        })
    }

    /// Parse `(key_id, encoded_key)` entries into a single-kind trust root.
    pub fn parse_table<'a>(
        table_name: &str,
        entries: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, String> {
        let iter = entries.into_iter().map(|(id, encoded)| (id, Some(encoded)));
        Self::parse_entries(table_name, iter, false)
    }

    /// Parse a JSON object mapping key ids to encoded key strings.
    pub fn parse_json_object(
        table_name: &str,
        object: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, String> {
        let iter = object.iter().map(|(id, v)| (id.as_str(), v.as_str()));
        Self::parse_entries(table_name, iter, false)
    }

    pub(crate) fn parse_compat_entries<'a>(
        entries: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    ) -> Result<Self, String> {
        Self::parse_entries("compat.inputs.keys", entries, true)
    }
}

/// Raw cryptographic signature carried by an envelope (LLP 1026 D11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureValue {
    /// 64 raw Ed25519 signature bytes.
    Ed25519([u8; ED25519_SIGNATURE_BYTES]),
    /// 3,373 raw RFC 10073 `id-MLDSA65-Ed25519-SHA512` signature bytes.
    Composite(CompositeSignature),
}

/// Signature over the envelope's canonical bytes (LLP 1026 D11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// Which embedded key signed the head.
    pub key_id: String,
    /// Decoded algorithm-specific signature bytes.
    pub value: SignatureValue,
}

/// Standard padded base64 decoder without indexing or panics.
///
/// Preserves `origin/main`'s chunk validation order (padding count and placement
/// before character decoding). `canonical = true` also refuses non-zero unused bits.
pub(crate) fn decode_base64(text: &str, what: &str, canonical: bool) -> Result<Vec<u8>, String> {
    let sextet = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes = text.as_bytes();
    let (chunks, remainder) = bytes.as_chunks::<4>();
    if bytes.is_empty() || !remainder.is_empty() {
        return Err(format!("{what} is not padded base64"));
    }
    let total = chunks.len();
    let mut out = Vec::with_capacity(total.saturating_mul(3));
    for (index, chunk) in chunks.iter().enumerate() {
        let padding = chunk.iter().filter(|&&b| b == b'=').count();
        if padding > 2 || (padding > 0 && index + 1 != total) {
            return Err(format!("{what} is not padded base64"));
        }
        let mut acc: u32 = 0;
        for (i, &b) in chunk.iter().enumerate() {
            let value = if b == b'=' {
                if i < 4usize.saturating_sub(padding) {
                    return Err(format!("{what} is not padded base64"));
                }
                0
            } else {
                sextet(b).ok_or_else(|| format!("{what} is not base64"))?
            };
            acc = (acc << 6) | u32::from(value);
        }
        let [_, d0, d1, d2] = acc.to_be_bytes();
        match padding {
            0 => out.extend_from_slice(&[d0, d1, d2]),
            1 if canonical && d2 != 0 => return Err(format!("{what} is not canonical base64")),
            1 => out.extend_from_slice(&[d0, d1]),
            2 if canonical && d1 != 0 => return Err(format!("{what} is not canonical base64")),
            2 => out.push(d0),
            _ => return Err(format!("{what} is not padded base64")),
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignatureMode {
    Ed25519,
    Composite,
    Any,
}

/// Parse the envelope's optional `signature` member under `mode` (LLP 1026 D11).
pub(crate) fn parse_signature(
    root: &serde_json::Map<String, serde_json::Value>,
    mode: SignatureMode,
) -> Result<Option<Signature>, String> {
    let Some(value) = root.get("signature") else {
        return Ok(None);
    };
    let object = value
        .as_object()
        .ok_or_else(|| "the signature is not an object".to_string())?;
    let key_id = object
        .get("keyId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "the signature names no key id".to_string())?
        .to_string();
    let parse_composite = match mode {
        SignatureMode::Ed25519 => false,
        SignatureMode::Composite => true,
        SignatureMode::Any => {
            !object.contains_key("ed25519") && object.contains_key(COMPOSITE_ALGORITHM)
        }
    };
    if !parse_composite {
        let encoded = object
            .get("ed25519")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "the signature carries no ed25519 member".to_string())?;
        let decoded = decode_base64(encoded, "the signature", false)?;
        let bytes =
            <[u8; ED25519_SIGNATURE_BYTES]>::try_from(decoded.as_slice()).map_err(|_| {
                format!(
                    "the signature is {} bytes; an Ed25519 signature is {ED25519_SIGNATURE_BYTES}",
                    decoded.len()
                )
            })?;
        return Ok(Some(Signature {
            key_id,
            value: SignatureValue::Ed25519(bytes),
        }));
    }
    let Some(comp_value) = object.get(COMPOSITE_ALGORITHM) else {
        return Err(if object.contains_key("ed25519") {
            format!("the head's ed25519 signature by {key_id} is refused; this binary trusts {COMPOSITE_ALGORITHM} keys")
        } else {
            format!("the signature carries no {COMPOSITE_ALGORITHM} member")
        });
    };
    if object.len() != 2 {
        return Err(format!(
            "the {COMPOSITE_ALGORITHM} signature may carry only keyId and {COMPOSITE_ALGORITHM}"
        ));
    }
    let encoded = comp_value
        .as_str()
        .ok_or_else(|| format!("the signature's {COMPOSITE_ALGORITHM} member is not a string"))?;
    let decoded = decode_base64(encoded, "the signature", true)?;
    Ok(Some(Signature {
        key_id,
        value: SignatureValue::Composite(CompositeSignature::from_bytes(&decoded)?),
    }))
}

fn build_composite_m_prime(message: &[u8], context: &[u8]) -> Option<Vec<u8>> {
    let ctx_len = u8::try_from(context.len()).ok()?;
    let digest = Sha512::digest(message);
    Some(
        [
            COMPOSITE_PREFIX.as_slice(),
            COMPOSITE_LABEL.as_slice(),
            &[ctx_len],
            context,
            digest.as_slice(),
        ]
        .concat(),
    )
}

#[inline(never)]
fn decode_ml_dsa_65_key(public: &[u8]) -> Option<MlDsaVerifyingKey<MlDsa65>> {
    let encoded = MlDsaEncodedVerifyingKey::<MlDsa65>::try_from(public).ok()?;
    Some(MlDsaVerifyingKey::<MlDsa65>::decode(&encoded))
}

/// Separate frames keep Ed25519 off ML-DSA temporaries and prevent key decode
/// locals from stacking with verification on small host threads.
#[inline(never)]
fn verify_ml_dsa_65_raw(public: &[u8], message: &[u8], context: &[u8], sig: &[u8]) -> bool {
    if public.len() != ML_DSA_65_PUBLIC_KEY_BYTES || sig.len() != ML_DSA_65_SIGNATURE_BYTES {
        return false;
    }
    let Some(verifying) = decode_ml_dsa_65_key(public) else {
        return false;
    };
    let Ok(parsed) = MlDsaSignature::<MlDsa65>::try_from(sig) else {
        return false;
    };
    verifying.verify_with_context(message, context, &parsed)
}

fn verify_composite_raw(
    public: &CompositePublicKey,
    message: &[u8],
    context: &[u8],
    signature: &CompositeSignature,
) -> bool {
    let Ok(ed_vk) = Ed25519VerifyingKey::from_bytes(&public.ed25519) else {
        return false;
    };
    let Some(m_prime) = build_composite_m_prime(message, context) else {
        return false;
    };
    // Ed25519 verifies first so ML-DSA never parses untrusted bytes without a
    // valid Ed25519 signature over M' (LLP 1026 D11).
    if ed_vk
        .verify_strict(&m_prime, &Ed25519Signature::from_bytes(&signature.ed25519))
        .is_err()
    {
        return false;
    }
    verify_ml_dsa_65_raw(
        public.ml_dsa_65.as_slice(),
        &m_prime,
        COMPOSITE_LABEL,
        signature.ml_dsa_65.as_slice(),
    )
}

fn lookup_key<'a, T>(keys: &'a [(String, T)], key_id: &str) -> Result<(&'a str, &'a T), String> {
    keys.iter()
        .find(|(id, _)| id == key_id)
        .map(|(id, key)| (id.as_str(), key))
        .ok_or_else(|| format!("the head is signed by {key_id}, which this binary does not carry"))
}

/// Verify an envelope's raw wire bytes and parsed signature against a typed trust root (LLP 1026 D11).
pub(crate) fn verify_envelope(
    raw: &[u8],
    signature: Option<&Signature>,
    root: &TrustRoot,
) -> Result<(), String> {
    match (&root.0, signature) {
        (TrustRootInner::Empty, _) => Err("this binary carries no verification keys".into()),
        (_, None) => Err("the head is unsigned and this binary carries keys".into()),
        (TrustRootInner::Ed25519(keys), Some(signature)) => {
            let SignatureValue::Ed25519(sig_bytes) = &signature.value else {
                return Err("the signature carries no ed25519 member".into());
            };
            let (key_id, public) = lookup_key(keys, &signature.key_id)?;
            let verifying = Ed25519VerifyingKey::from_bytes(public)
                .map_err(|e| format!("the embedded key {key_id} is not a key: {e}"))?;
            let text =
                std::str::from_utf8(raw).map_err(|e| format!("the envelope is not UTF-8: {e}"))?;
            let canonical = crate::envelope::canonical_bytes(text)?;
            verifying
                .verify_strict(&canonical, &Ed25519Signature::from_bytes(sig_bytes))
                .map_err(|_| format!("the head's signature by {key_id} does not verify"))
        }
        (TrustRootInner::Composite(keys), Some(signature)) => {
            let SignatureValue::Composite(sig_bytes) = &signature.value else {
                return Err(format!(
                    "the head's ed25519 signature by {} is refused; this binary trusts {COMPOSITE_ALGORITHM} keys",
                    signature.key_id
                ));
            };
            // Compare the served composite head against its canonical form before any
            // signature work: reordered keys, whitespace, escapes and floats all fail it.
            let text =
                std::str::from_utf8(raw).map_err(|e| format!("the envelope is not UTF-8: {e}"))?;
            let body = text.strip_suffix('\n').unwrap_or(text);
            let value = crate::document::read(body.as_bytes())
                .map_err(|e| format!("the envelope is not JSON: {e}"))?;
            if body != crate::envelope::canonical_value(&value)? {
                return Err(format!(
                    "the {COMPOSITE_ALGORITHM} head signature requires canonical envelope bytes"
                ));
            }
            let object = value
                .as_object()
                .ok_or_else(|| "the envelope is not a JSON object".to_string())?;
            let canonical = crate::envelope::canonical_head(object)?;
            let (key_id, public) = lookup_key(keys, &signature.key_id)?;
            verify_composite_raw(public, canonical.as_bytes(), UPDATE_HEAD_CONTEXT, sig_bytes)
                .then_some(())
                .ok_or_else(|| format!("the head's signature by {key_id} does not verify"))
        }
    }
}

#[cfg(test)]
#[path = "signing_tests.rs"]
mod tests;
