//! The cohort's widget and entity-kind inputs: the generated intents, widget
//! extension and Info.plist keys a binary carries for them (LLP 1126 D2,
//! LLP 1126.005 D3).

use contract::Manifest;
use serde_json::{json, Value};

pub(super) fn apply(
    inputs: &mut Value,
    manifest: &Manifest,
    module_platform: &str,
) -> Result<(), String> {
    let apple = matches!(module_platform, "ios" | "macos");
    if apple {
        let kinds = (manifest.json.pointer("/intents/entities")).and_then(Value::as_object);
        let hidden: Vec<&String> = (kinds.into_iter().flatten())
            .filter(|(_, kind)| kind.get("search") == Some(&Value::Bool(false)))
            .map(|(name, _)| name)
            .collect();
        if !hidden.is_empty() {
            inputs["searchHidden"] = json!(hidden);
        }
        // Spotlight may hold a declared kind's entries from an earlier build, so
        // the content index is linked to remove or restore them (LLP 1126.005 D3).
        if kinds.is_some_and(|kinds| !kinds.is_empty()) {
            inputs["declaresEntities"] = Value::Bool(true);
        }
    }
    let widgets = manifest.widgets()?;
    if !widgets.is_empty() {
        inputs["widgets"] = json!(widgets
            .iter()
            .map(|w| {
                let mut configuration = w.configuration.as_ref().map(contract::Configuration::json);
                // Only iOS and the Mac offer a row that follows another.
                let rows = (configuration.iter_mut())
                    .flat_map(|c| c["parameters"].as_array_mut())
                    .flatten();
                for row in rows.filter(|_| !apple) {
                    row.as_object_mut().map(|row| row.remove("within"));
                }
                json!({"kind":w.kind,"families":w.families,"watchFamilies":w.watch_families,"requiresSecrets":w.requires_secrets,"title":w.title,"description":w.description,"configuration":configuration})
            })
            .collect::<Vec<_>>());
    }
    Ok(())
}
