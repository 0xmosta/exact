//! Validation of a declared module name's `origin` setting (LLP 1133.002 D14, LLP 1133.035 D16).

use crate::CompileError;
use contract_syntax::{File, ModuleKind, Span};
use exact_plan::{builder::PlanBuilder, Plan, TypeKind};
use serde_json::{Map, Value};
use std::path::Path;

pub(super) fn checked(
    name: &str,
    v: Option<&Value>,
    opts: &Map<String, Value>,
    allow_listed: bool,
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
    let listed = allow_listed && v.as_object().is_some_and(|o| o.contains_key("input"));
    if matches!(v.as_str(), Some("app" | "person" | "input")) || when || none || listed {
        return Ok(());
    }
    Err(format!(
        "`{name}`'s `origin` is \"app\", \"person\", \"input\"{}, {{\"whenAny\": [its options], \"is\": \"app\"}}, or {{\"none\": [\"device\", \"wake\", \"tool\" or \"action\"]}}",
        if allow_listed { ", {\"input\": [\"window\", \"shortcut\" or \"pointer\"]}" } else { "" }
    ))
}

pub(super) fn check_listed(file: &File) -> Result<(), String> {
    if !file
        .modules
        .iter()
        .any(|m| m.substitute.contains("\"input\""))
    {
        return Ok(());
    }
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 0);
    let ty = b.primitive(TypeKind::String);
    for m in file.modules.iter().filter(|m| m.kind != ModuleKind::Event) {
        let id = b.source(&m.name, &[], ty);
        b.module(
            id,
            (&m.extension, &m.package),
            &m.declared,
            m.kind == ModuleKind::Send,
            m.live,
            &m.request,
            m.sync.as_deref().unwrap_or(""),
            &m.substitute,
        );
    }
    exact_runner::runner::scan_listed(b.plan()).map(|_| ())
}

pub(crate) fn check_plan(path: Option<&Path>, plan: &Plan) -> Result<(), Vec<CompileError>> {
    let Err(msg) = exact_runner::runner::scan_listed(plan) else {
        return Ok(());
    };
    let mut e = crate::sources::name_error("contract-use-declaration", msg, Span::default());
    e.file = path.map(Into::into);
    Err(vec![e])
}
