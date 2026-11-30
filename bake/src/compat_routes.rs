//! Route external-entry policy binding in the compatibility cohort
//! (LLP 1038 D8, expo/exact#2250).
//!
//! When a plan declares any external-entry restriction (`external=none` on the
//! `routes` header or any route, or any fallback), its external admission
//! surface enters `compat.inputs["externalRoutes"]` so an OTA update cannot
//! silently widen external admission on an installed binary cohort. Plans with
//! no restriction omit the field, leaving existing compatibility ids unchanged.

use exact_plan::{ExternalPolicy, Plan, RoutesId};
use serde_json::{json, Value};

pub(crate) fn apply(compat: &mut super::Compat, plan: &Plan) {
    let Some(policy) = external_routes_of(plan) else {
        return;
    };
    compat.inputs["externalRoutes"] = policy;
    compat.id = super::compatibility_digest(&compat.inputs);
}

pub(crate) fn external_routes_of(plan: &Plan) -> Option<Value> {
    let default_none = plan.routes_external == "none";
    let has_restriction = default_none
        || plan.routes_external_fallback.is_some()
        || plan
            .routes
            .iter()
            .any(|r| r.external == ExternalPolicy::None || r.external_fallback.is_some());
    if !has_restriction {
        return None;
    }
    let pattern_of = |id: RoutesId| -> String {
        let r = &plan.routes[id.0 as usize];
        plan.str(r.pattern).to_owned()
    };
    let table_fallback = plan.routes_external_fallback.map(pattern_of);
    let label = |r: &exact_plan::RoutesRow| -> String {
        if r.notfound {
            "*".into()
        } else {
            plan.str(r.pattern).to_owned()
        }
    };
    if default_none {
        let mut admitted: Vec<String> = plan
            .routes
            .iter()
            .filter(|r| r.external == ExternalPolicy::Link)
            .map(label)
            .collect();
        admitted.sort();
        let mut overrides: Vec<Value> = plan
            .routes
            .iter()
            .filter(|r| r.external == ExternalPolicy::None)
            .filter_map(|r| {
                let fb = r.external_fallback.map(pattern_of);
                (fb != table_fallback).then(|| json!({ "pattern": label(r), "fallback": fb }))
            })
            .collect();
        overrides.sort_by(|a, b| a["pattern"].as_str().cmp(&b["pattern"].as_str()));
        Some(json!({
            "default": "none",
            "fallback": table_fallback,
            "admitted": admitted,
            "overrides": overrides,
        }))
    } else {
        // Preserve declaration order under default-link so moving a parameter
        // route ahead of an `external=none` route also moves the cohort id.
        let routes: Vec<Value> = plan
            .routes
            .iter()
            .map(|r| {
                json!({
                    "pattern": label(r),
                    "external": r.external.name(),
                    "fallback": r.external_fallback.map(pattern_of),
                })
            })
            .collect();
        Some(json!({
            "default": "link",
            "fallback": table_fallback,
            "routes": routes,
        }))
    }
}
