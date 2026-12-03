//! A bake made outside Cargo for an Apple link (`exact-js-bake --cargo`,
//! scripts/linked-plan.mjs): the archive's build script takes from it only
//! what Rust compiles, and the link carries the plan, `compat.json` and the
//! module's bytecode in the executable's `__TEXT` (`exact_apple::baked`).

use crate::replace_changed;
use std::path::Path;

/// compat.json with the module's identity beside its id (`"module"`: the app, its grants and its
/// Canvas 2D roster), outside the inputs the id digests: what a linked archive reads where it reads
/// the plan (`exact_apple::baked::identity`), so its Rust need not name them. The link carries
/// compat.json in the signed executable, as it does the plan.
pub(crate) fn with_module_identity(
    compat: &str,
    meta: &serde_json::Value,
) -> Result<String, String> {
    let surfaces: Vec<serde_json::Value> = meta["surfaces"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, arity)| serde_json::json!([name, arity.as_u64().unwrap_or(0)]))
        .collect();
    let identity = serde_json::json!({
        "app": meta["appId"].as_str().ok_or("missing appId")?,
        "grants": meta["grants"].as_str().ok_or("missing grants")?,
        "canvasSurfaces": surfaces,
    });
    let text = compat.trim_end();
    let body = text
        .strip_suffix('}')
        .ok_or("compat.json is not an object")?;
    Ok(format!(
        "{body},\"module\":{identity}}}{}",
        &compat[text.len()..]
    ))
}

/// Whether a production, non-updating native build's `app.ts` reaches no
/// TypeScript code at runtime, so `logic.rs` can bind `GrantsData` and let the
/// linker dead-strip the JS engine.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ts_unreached(
    platform: &str,
    rust_present: bool,
    updating: bool,
    compat: &exact_bake::Compat,
    mode: &str,
    has_native_slot: bool,
    plan: &exact_plan::Plan,
    entries: &std::collections::BTreeMap<String, contract::snapshot::Entry>,
    meta: &serde_json::Value,
) -> bool {
    let plan_clean = |p: &exact_plan::Plan| {
        p.application_source_rows().next().is_none() && p.tools.is_empty() && p.modules.is_empty()
    };
    platform != "web"
        && !rust_present
        && !updating
        && compat.embedded["trust"] == "production"
        && mode == "off"
        && !has_native_slot
        && meta["typescriptHostWork"] != true
        && compat.inputs["preload"]
            .as_array()
            .is_none_or(|preloads| preloads.is_empty())
        && plan_clean(plan)
        && entries.values().all(|entry| plan_clean(&entry.plan))
        && meta["surfaces"]
            .as_object()
            .is_none_or(|surfaces| surfaces.is_empty())
        && meta["env"]
            .as_object()
            .is_none_or(|env| env.values().all(|v| v["launch"] != true))
}

pub(crate) enum EntryIdentity {
    Embedded,
    AppleLink,
    AndroidImage,
}

/// `logic.rs`'s entry over `embedded_data()`, or `GrantsData` when the build
/// reaches no TypeScript code so the linker strips Hermes.
pub(crate) fn embedded_entry(
    mode: &str,
    inputs: &serde_json::Value,
    identity: EntryIdentity,
    unreached: bool,
) -> Result<String, String> {
    let (app, grants) = match identity {
        EntryIdentity::Embedded => (None, "GRANTS"),
        EntryIdentity::AppleLink => (Some(LINKED_APP), "GRANTS"),
        EntryIdentity::AndroidImage => (
            Some(exact_bake::host::ANDROID_MANIFEST_APP),
            r#"::exact_painted::android::baked_grants(::exact_painted::android_baked!("exact_app_module_json"))"#,
        ),
    };
    if unreached {
        let data = "exact_logic::exact_runner::GrantsData";
        let ctor = format!(
            "{data} {{ app: {}.into(), grants: {grants}.into() }}",
            app.unwrap_or("APP")
        );
        contract::rust_entry_composed(data, &ctor, mode, inputs, app)
    } else {
        contract::rust_entry_composed("ExactEmbeddedData", "embedded_data()", mode, inputs, app)
    }
}

/// The files of a bake the archive compiles: all but the plan, the module's
/// bytecode and their receipts, which the link carries.
pub(crate) const COMPILED: [&str; 4] = ["module.rs", "logic.rs", "linked.rs", "host.rs"];

/// The module's bytecode from the section the link added
/// (`exact_apple::baked::bytecode`), for `exact_js::Module::new`, which
/// takes it through `Into<exact_js::Bytecode>`.
pub(crate) const LINKED_BYTECODE: &str = r#"#[allow(dead_code)]
pub const APP_BYTECODE: ExactLinkedBytecode = ExactLinkedBytecode;
#[doc(hidden)]
pub struct ExactLinkedBytecode;
impl From<ExactLinkedBytecode> for ::exact_js::Bytecode {
    fn from(_: ExactLinkedBytecode) -> Self {
        ::exact_js::Bytecode::Linked(::exact_apple::baked::bytecode())
    }
}
"#;

pub(crate) const ANDROID_BYTECODE: &str = r#"#[allow(dead_code)]
pub const APP_BYTECODE: ExactLinkedBytecode = ExactLinkedBytecode;
#[doc(hidden)]
pub struct ExactLinkedBytecode;
impl From<ExactLinkedBytecode> for ::exact_js::Bytecode {
    fn from(_: ExactLinkedBytecode) -> Self {
        ::exact_js::Bytecode::Linked(::exact_painted::android_baked!("exact_app_hbc"))
    }
}
"#;

pub(crate) const ANDROID_APP: &str = r#"#[allow(dead_code)]
pub const APP: ExactAndroidApp = ExactAndroidApp;
#[doc(hidden)]
pub struct ExactAndroidApp;
impl std::ops::Deref for ExactAndroidApp {
    type Target = str;
    fn deref(&self) -> &str {
        ::exact_painted::android::baked_app(::exact_painted::android_baked!("exact_compat_json"))
    }
}
impl From<ExactAndroidApp> for String {
    fn from(app: ExactAndroidApp) -> Self {
        (*app).to_owned()
    }
}
"#;

pub(crate) const ANDROID_GRANTS: &str = r#"#[allow(dead_code)]
pub const GRANTS: ExactLinkedGrants = ExactLinkedGrants;
#[doc(hidden)]
pub struct ExactLinkedGrants;
impl std::ops::Deref for ExactLinkedGrants {
    type Target = str;
    fn deref(&self) -> &str {
        ::exact_painted::android::baked_grants(::exact_painted::android_baked!("exact_app_module_json"))
    }
}
impl From<ExactLinkedGrants> for String {
    fn from(grants: ExactLinkedGrants) -> Self {
        (*grants).to_owned()
    }
}
"#;

const ANDROID_SURFACES: &str = r#"#[allow(dead_code)]
pub const CANVAS_SURFACES: ExactLinkedSurfaces = ExactLinkedSurfaces;
#[doc(hidden)]
pub struct ExactLinkedSurfaces;
impl AsRef<[(&'static str, usize)]> for ExactLinkedSurfaces {
    fn as_ref(&self) -> &[(&'static str, usize)] {
        ::exact_painted::android::baked_canvas_surfaces(::exact_painted::android_baked!("exact_app_module_json"))
    }
}
"#;

/// The app's identity and grants from the compat.json the link added
/// (`exact_apple::baked::identity`): `APP` and `GRANTS` read as `&str`
/// (`Deref`, `Display`) and convert `Into<String>` as the constants did.
pub(crate) const LINKED_IDENTITY: &str = r#"#[allow(dead_code)]
pub const APP: ::exact_apple::baked::Linked = ::exact_apple::baked::Linked::App;
#[allow(dead_code)]
pub const GRANTS: ::exact_apple::baked::Linked = ::exact_apple::baked::Linked::Grants;
"#;

/// The app id the entry names an unnamed data source by
/// (`contract::rust_entry_naming`), from the same compat.json.
pub(crate) const LINKED_APP: &str = "::exact_apple::baked::identity().app";

/// The module's Canvas 2D roster from the same compat.json; it is
/// `AsRef<[(&str, usize)]>`, as `with_canvas_surfaces` takes it.
const LINKED_SURFACES: &str = r#"#[allow(dead_code)]
pub const CANVAS_SURFACES: ::exact_apple::baked::LinkedSurfaces = ::exact_apple::baked::LinkedSurfaces;
"#;

/// The Canvas 2D roster (LLP 1056 D1), available before the module loads.
pub(crate) fn canvas_surfaces(meta: &serde_json::Value, apple: bool, android: bool) -> String {
    if android {
        return ANDROID_SURFACES.to_owned();
    }
    if apple {
        return LINKED_SURFACES.to_owned();
    }
    let mut source =
        String::from("#[allow(dead_code)]\npub const CANVAS_SURFACES: &[(&str, usize)] = &[");
    for (name, arity) in meta["surfaces"].as_object().into_iter().flatten() {
        source.push_str(&format!("({name:?}, {}), ", arity.as_u64().unwrap_or(0)));
    }
    source.push_str("];\n");
    source
}

/// The entry's plan and compatibility document, embedded from OUT_DIR.
pub(crate) const EMBEDDED: &str = r#"#[allow(dead_code)]
fn exact_plan() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/app.plan"))
}
#[allow(dead_code)]
fn exact_compat() -> &'static str {
    include_str!(concat!(env!("OUT_DIR"), "/compat.json"))
}
"#;

/// The entry's plan and compatibility document, from the sections the link added.
pub(crate) const LINKED: &str = r#"#[allow(dead_code)]
fn exact_plan() -> &'static [u8] {
    ::exact_apple::baked::plan()
}
#[allow(dead_code)]
fn exact_compat() -> &'static str {
    ::exact_apple::baked::compat()
}
"#;

/// The pair over an entry that declares `const PLAN` and `const COMPAT`
/// itself, as `exact new` wrote it before the plan was linked: such an app
/// builds as it did, its plan in the archive, until `bun exact.mjs update`
/// drops the two (`names_its_plan`).
pub(crate) const NAMED: &str = r#"#[allow(dead_code)]
fn exact_plan() -> &'static [u8] {
    PLAN
}
#[allow(dead_code)]
fn exact_compat() -> &'static str {
    COMPAT
}
"#;

/// Whether the crate's `src/lib.rs` declares the plan and compatibility
/// constants itself (see `NAMED`); watched, so `update` dropping them is
/// noticed. Outside a build script, or in a crate with no `src/lib.rs`, no.
pub(crate) fn names_its_plan() -> bool {
    let Some(dir) = std::env::var_os("CARGO_MANIFEST_DIR") else {
        return false;
    };
    let entry = Path::new(&dir).join("src/lib.rs");
    let Ok(source) = std::fs::read_to_string(&entry) else {
        return false;
    };
    println!("cargo:rerun-if-changed={}", entry.display());
    let declares = |name: &str| {
        source
            .lines()
            .any(|line| line.starts_with(&format!("const {name}:")))
    };
    declares("PLAN") && declares("COMPAT")
}

/// `build` over a bake made outside Cargo into `baked`, for OUT_DIR `out`.
pub(crate) fn take_baked(baked: &Path, out: &Path) -> Result<(), String> {
    if names_its_plan() {
        return Err("src/lib.rs declares `const PLAN` and `const COMPAT`, which read a plan this build links instead: run `bun exact.mjs update`, which drops them".into());
    }
    for name in COMPILED {
        let from = baked.join(name);
        println!("cargo:rerun-if-changed={}", from.display());
        let bytes = std::fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        replace_changed(&out.join(name), &bytes)?;
    }
    replace_changed(&out.join("baked.rs"), LINKED.as_bytes())?;
    // What an earlier bake in Cargo left here would be stale.
    for name in [
        "app.plan",
        "app.plan.map.json",
        "compat.json",
        "artifacts.json",
        "app.module.json",
        "app.js",
        "app.hbc",
    ] {
        match std::fs::remove_file(out.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}

impl crate::Baked {
    /// Publish the complete result to a *new* directory. Existing output is
    /// never replaced; a dev server selects an accepted generation separately.
    pub fn write_new(&self, output: &Path) -> Result<(), String> {
        let output = std::path::absolute(output).map_err(|e| e.to_string())?;
        if output.exists() {
            return Err(format!("output already exists: {}", output.display()));
        }
        // Reserve the destination before writing, so another producer cannot
        // be overwritten by a later rename. The receipt is written last; this
        // directory is not a candidate until that complete receipt exists.
        std::fs::create_dir(&output).map_err(|e| e.to_string())?;
        let result = (|| {
            contract::snapshot::write_entries(&self.entries, &output)?;
            if let Some(map) = &self.source_map {
                std::fs::write(output.join("app.plan.map.json"), map).map_err(|e| e.to_string())?;
            }
            for (name, bytes) in [
                ("app.plan", &self.plan[..]),
                ("app.js", &self.script),
                ("app.hbc", &self.bytecode),
                ("app.contract.d.ts", self.declarations.as_bytes()),
                ("app.sources.json", &self.source_inputs),
                ("app.module.json", self.receipt.as_bytes()),
            ] {
                std::fs::write(output.join(name), bytes).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&output);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn prod_compat() -> exact_bake::Compat {
        exact_bake::Compat {
            embedded: serde_json::json!({ "trust": "production" }),
            inputs: serde_json::json!({ "preload": [] }),
            ..Default::default()
        }
    }

    #[test]
    fn ts_unreached_only_for_production_declared_only_native_builds() {
        let declared = contract::compile(
            "shape Row\n  title: string\nsource feed() as shape Row[]\n  url \"https://example.invalid/feed\"\ncomponent App\n  resource data = feed() as shape Row[] else empty()\n  view\n    text \"ok\"\n",
        )
        .unwrap();
        let app_source = contract::compile(
            "shape Row\n  title: string\ncomponent App\n  resource data = feed() as shape Row[] else empty()\n  view\n    text \"ok\"\n",
        )
        .unwrap();
        let compat = prod_compat();
        let entries = BTreeMap::new();
        let meta = serde_json::json!({ "typescriptHostWork": false, "surfaces": {} });

        assert!(ts_unreached(
            "ios", false, false, &compat, "off", false, &declared, &entries, &meta
        ));
        assert!(ts_unreached(
            "android", false, false, &compat, "off", false, &declared, &entries, &meta
        ));
        assert!(!ts_unreached(
            "web", false, false, &compat, "off", false, &declared, &entries, &meta
        ));
        assert!(!ts_unreached(
            "ios", false, true, &compat, "off", false, &declared, &entries, &meta
        ));
        assert!(!ts_unreached(
            "ios",
            false,
            false,
            &compat,
            "off",
            false,
            &app_source,
            &entries,
            &meta
        ));
        let mut dev = prod_compat();
        dev.embedded["trust"] = serde_json::json!("development");
        assert!(!ts_unreached(
            "ios", false, false, &dev, "off", false, &declared, &entries, &meta
        ));
        let mut with_preload = prod_compat();
        with_preload.inputs["preload"] = serde_json::json!([{"name": "boot"}]);
        assert!(!ts_unreached(
            "ios",
            false,
            false,
            &with_preload,
            "off",
            false,
            &declared,
            &entries,
            &meta
        ));
        let with_surface =
            serde_json::json!({ "typescriptHostWork": false, "surfaces": { "chart": 1 } });
        assert!(!ts_unreached(
            "ios",
            false,
            false,
            &compat,
            "off",
            false,
            &declared,
            &entries,
            &with_surface
        ));
    }
}
