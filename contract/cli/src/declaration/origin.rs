//! Validation of a declared module name's `origin` setting (LLP 1133.002 D14,
//! LLP 1133.035 D16).

use serde_json::{Map, Value};

pub(super) fn checked(
    name: &str,
    v: Option<&Value>,
    opts: &Map<String, Value>,
) -> Result<(), String> {
    let Some(v) = v else { return Ok(()) };
    let has = |o: &Value| {
        o.as_str()
            .is_some_and(|k| opts.get(k).is_some_and(|v| !v.is_null()))
    };
    let word = |w: &Value| matches!(w.as_str(), Some("device" | "wake" | "tool" | "action"));
    let when = v.as_object().is_some_and(|o| o.len() == 2)
        && v["is"] == "app"
        && v["whenAny"].as_array().is_some_and(|a| a.iter().all(has));
    let none = v.as_object().is_some_and(|o| o.len() == 1)
        && v["none"]
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(word));
    if matches!(v.as_str(), Some("app" | "person" | "input")) || when || none {
        return Ok(());
    }
    Err(format!(
        "`{name}`'s `origin` is \"app\", \"person\", \"input\", {{\"whenAny\": [its options], \"is\": \"app\"}}, or {{\"none\": [\"device\", \"wake\", \"tool\" or \"action\"]}}"
    ))
}
