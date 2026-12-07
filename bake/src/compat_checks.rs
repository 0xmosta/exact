//! Plan-level compatibility checks shared across `bake` (scroll commands, listed inputs,
//! and Mac App Store store-level selection).

use contract::Manifest;
use std::path::Path;

/// Refuses `-exact-control-size` on `select` / `input` for native hosts until
/// their native slices honour it (#3641).
pub(crate) fn check_control_size<'a>(
    app: &Path,
    platform: &str,
    plans: impl IntoIterator<Item = &'a exact_plan::Plan>,
) -> Result<(), String> {
    if platform != "web" {
        let controls: std::collections::BTreeSet<_> = plans
            .into_iter()
            .flat_map(exact_runner::uses::non_button_control_size_controls)
            .collect();
        if !controls.is_empty() {
            return Err(format!(
                "{}: {platform} does not support `-exact-control-size` on {}",
                app.display(),
                controls.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    Ok(())
}

/// Refuses a plan that runs `scrollBy(x, y)` for a host that does not run it
/// (LLP 1010 §6.5).
pub(crate) fn refuse_unrun_commands<'a>(
    plans: impl IntoIterator<Item = &'a exact_plan::Plan>,
    platform: &str,
) -> Result<(), String> {
    if matches!(platform, "ios" | "macos" | "tvos" | "watchos" | "apple")
        && plans
            .into_iter()
            .any(exact_runner::uses::runs_document_scroll_by)
    {
        return Err("`scrollBy(x, y)` is unavailable on Apple hosts".into());
    }
    Ok(())
}

/// Whether a plan that ships lists the input kinds that admit a name (LLP 1133.002 D14). Each
/// plan comes with the file a refusal names. The web has no listed input, so a web build that
/// is not a snapshot bake refuses one.
pub(crate) fn check_listed_input<'a>(
    platform: &str,
    plans: impl IntoIterator<Item = (impl std::fmt::Display, &'a exact_plan::Plan)>,
) -> Result<bool, String> {
    let web = platform == "web" && std::env::var("EXACT_BAKE_SNAPSHOT").as_deref() != Ok("1");
    let mut listed = false;
    for (file, plan) in plans {
        let Some(m) =
            exact_runner::runner::scan_listed(plan).map_err(|e| format!("{file}: {e}"))?
        else {
            continue;
        };
        if web {
            return Err(format!(
                "{file}: [web-listed-input] `{m}` declares a listed `origin.input`, which is unavailable on the web"
            ));
        }
        listed = true;
    }
    Ok(listed)
}

/// `deploy.store.<platform>`, but `"0"` for a Mac App Store build (`EXACT_APPSTORE`,
/// which `host/apple/build.mjs --appstore` sets): App Review Guideline 2.4.5(vii)
/// allows updates only through the store, so it links no update store and app.json
/// keeps its value for the Developer ID build (LLP 1030.005 D3).
pub(crate) fn store_level(manifest: &Manifest, platform: &str) -> String {
    let appstore = std::env::var_os("EXACT_APPSTORE").is_some_and(|v| v == "1");
    store_level_of(manifest, platform, appstore)
}

/// [`store_level`] with the Mac App Store build's switch given.
pub(crate) fn store_level_of(manifest: &Manifest, platform: &str, appstore: bool) -> String {
    if appstore && platform == "macos" {
        return "0".into();
    }
    manifest.store(platform)
}
