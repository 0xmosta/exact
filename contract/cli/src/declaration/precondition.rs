//! A `sequence` send's `precondition` (LLP 1133.006 D2, D8; expo/exact#1588): what a call may hold, asked when the
//! call is made and before it takes its place. The binding's: the generated binding answers it at bake for a target
//! or asks the source's synchronous form in a bake serving several hosts.
use serde_json::Value;

pub(super) const NEEDS: &str = "`precondition` is on a `sequence` send and names a source of the interface with a synchronous form, no options and an answer of `types` (string[]) and `promised` (bool)";

/// Whether `entry`'s precondition, `value`, names a source of `interface` the binding can ask.
pub(super) fn askable(entry: &Value, interface: &Value, value: &Value) -> bool {
    let named = value.as_str().and_then(|p| {
        (interface["names"].as_array()).and_then(|names| names.iter().find(|n| n["source"] == p))
    });
    let fields = named
        .and_then(|n| n["answers"].as_str())
        .map(|shape| &interface["shapes"][shape]);
    entry["send"].is_string()
        && entry["sequence"].is_string()
        && named.is_some_and(|n| {
            n["sync"]["name"].is_string() && n["options"].as_object().is_none_or(|o| o.is_empty())
        })
        && fields.is_some_and(|f| f["types"] == "string[]" && f["promised"] == "bool")
}
