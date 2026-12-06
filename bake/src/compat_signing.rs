//! Signing key table validation and AppDrop origin resolution for bakes
//! (LLP 1026 D11; LLP 1030 D3a). Routes every check through `exact-update` so
//! the bake, binary load, and publisher share one parser and refusal set.

use contract::Manifest;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn selected_signing_key(value: Option<&Value>) -> Result<Option<&str>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id.as_str())),
        Some(_) => Err("deploy.signing.key must be a string".into()),
    }
}

/// Refuse a composite trust root whenever `"appdrop"` is declared: AppDrop
/// authenticates writes with a bare Ed25519 key, which a composite key's
/// Ed25519 half must never sign alone (LLP 1026 D11).
pub(super) fn refuse_composite_appdrop(root: &exact_update::TrustRoot) -> Result<(), String> {
    if root.algorithm() == Some(exact_update::Algorithm::MlDsa65Ed25519Sha512) {
        return Err(format!(
            "the origin \"appdrop\" takes an Ed25519 key; {} trust roots are not supported by AppDrop (LLP 1026 D11)",
            exact_update::signing::COMPOSITE_ALGORITHM
        ));
    }
    Ok(())
}

/// AppDrop's update origin for a parsed trust root: `<base>/u/<key id>`, the
/// key id being the first 32 hex digits of the SHA-256 of the raw Ed25519
/// public key `selected_key` names (or the only one in `root`).
fn appdrop_origin_for_root(
    selected_key: Option<&str>,
    root: &exact_update::TrustRoot,
) -> Result<String, String> {
    refuse_composite_appdrop(root)?;
    let keys = root
        .ed25519_keys()
        .ok_or("the origin \"appdrop\" is named after the update key: add deploy.signing.keys")?;
    debug_assert!(
        !keys.is_empty(),
        "an Ed25519 trust root holds at least one key"
    );
    let raw = match selected_key {
        Some(id) => keys
            .binary_search_by(|(k, _)| k.as_str().cmp(id))
            .ok()
            .map(|i| &keys[i].1)
            .ok_or_else(|| {
                format!("deploy.signing.key names {id:?}, which deploy.signing.keys lacks")
            })?,
        None if keys.len() == 1 => &keys[0].1,
        None => return Err(
            "the origin \"appdrop\" needs deploy.signing.key to pick one of deploy.signing.keys"
                .into(),
        ),
    };
    let digest = Sha256::digest(raw);
    let id: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    let base =
        std::env::var("EXACT_APPDROP_ORIGIN").unwrap_or_else(|_| "https://appdrop.app".into());
    Ok(format!("{}/u/{id}", base.trim_end_matches('/')))
}

/// Whether `spec` names an AppDrop origin: the shorthand `"appdrop"` or an
/// explicit `<base>/u/<32 hex>` URL, matching `APPDROP_PATH` in
/// `scripts/origin.mjs`.
fn is_appdrop_spec(spec: &str) -> bool {
    if spec == "appdrop" {
        return true;
    }
    let Some((authority, path)) = spec
        .strip_prefix("https://")
        .or_else(|| spec.strip_prefix("http://"))
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    !authority.is_empty()
        && path.strip_prefix("u/").is_some_and(|id| {
            id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

pub(super) fn declares_appdrop(manifest: &Manifest) -> bool {
    manifest
        .json
        .pointer("/app/origin")
        .and_then(Value::as_str)
        .is_some_and(is_appdrop_spec)
        || manifest
            .json
            .pointer("/deploy/channels")
            .and_then(Value::as_object)
            .is_some_and(|channels| {
                channels
                    .values()
                    .any(|value| value.as_str().is_some_and(is_appdrop_spec))
            })
}

pub(super) fn appdrop_origin(
    manifest: &Manifest,
    root: &exact_update::TrustRoot,
) -> Result<String, String> {
    let selected = selected_signing_key(manifest.json.pointer("/deploy/signing/key"))?;
    appdrop_origin_for_root(selected, root)
}

fn parse_appdrop_signing(
    signing_json: &[u8],
) -> Result<(Option<String>, exact_update::TrustRoot), String> {
    let value = exact_update::document::read(signing_json)
        .map_err(|error| format!("invalid deploy.signing JSON: {error}"))?;
    let signing = match &value {
        Value::Null => None,
        Value::Object(map) => Some(map),
        _ => return Err("deploy.signing must be an object".into()),
    };
    let root = match signing.and_then(|s| s.get("keys")) {
        None | Some(Value::Null) => exact_update::TrustRoot::empty(),
        Some(Value::Object(map)) => {
            exact_update::TrustRoot::parse_json_object("deploy.signing.keys", map)?
        }
        Some(_) => return Err("deploy.signing.keys must be an object".into()),
    };
    refuse_composite_appdrop(&root)?;
    let selected = selected_signing_key(signing.and_then(|s| s.get("key")))?.map(str::to_owned);
    Ok((selected, root))
}

/// Resolve AppDrop's update origin from raw `deploy.signing` JSON
/// (`exact-bake appdrop-origin`), validating the entire `keys` table through
/// `exact_update::TrustRoot` so the bake and publisher share one parser and
/// refusal set (LLP 1026 D11).
pub fn appdrop_origin_json(signing_json: &[u8]) -> Result<String, String> {
    let (selected, root) = parse_appdrop_signing(signing_json)?;
    appdrop_origin_for_root(selected.as_deref(), &root)
}

/// Validate raw `deploy.signing` JSON for an explicit AppDrop URL
/// (`exact-bake appdrop-origin --check`), refusing composite, mixed, or
/// malformed key tables without requiring a single selected key (LLP 1026 D11).
pub fn check_appdrop_signing_json(signing_json: &[u8]) -> Result<(), String> {
    parse_appdrop_signing(signing_json).map(|_| ())
}
