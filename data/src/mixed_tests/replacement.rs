//! Replacement source-ownership tests for embedded-Rust mixed apps (#2249).

use super::{run, token, value_of, Proxy, Source};
use crate::{Mixed, Placed};
use exact_plan::builder::PlanBuilder;
use exact_plan::{TypeKind, Value};
use exact_runner::{Answer, DataError, DataSource, Placement, Store};
use serde_json::json;

#[derive(Clone)]
struct Versioned(u8);

impl DataSource for Versioned {
    fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, DataError> {
        Ok(Value::Number(f64::from(self.0)))
    }
    fn app_id(&self) -> &str {
        "com.exact.test"
    }
    fn grants(&self) -> &str {
        "secret.keep js\nsecret.keep shared"
    }
    fn replacement(&self, _: &[u8], _: &str, module: Vec<u8>) -> Result<Self, DataError> {
        Ok(Self(*module.first().unwrap_or(&self.0)))
    }
}

fn plan_with_sources(names: &[&str]) -> Vec<u8> {
    let mut b = PlanBuilder::new(0, 0);
    let ty = b.primitive(TypeKind::Number);
    for name in names {
        b.source(name, &[], ty);
    }
    b.finish().unwrap().encode()
}

#[test]
fn embedded_rust_replacement_rebuilds_javascript_sources_from_plan_including_worker() {
    let initial = plan_with_sources(&["oldFeed"]);
    let updated = plan_with_sources(&["newFeed", "exactDelivery"]);
    let receipt = json!({
        "version": 1,
        "rustSources": [],
        "plan": { "file": "app.plan" },
    })
    .to_string();

    for worker in [false, true] {
        let mut rust = Source::new("rust");
        rust.state = 41;
        let js = Placed::built(
            Versioned(1),
            if worker {
                Placement::Worker
            } else {
                Placement::Main
            },
            |template, _| {
                let v = template.clone();
                Box::new(move || Ok(v))
            },
        );
        let current = Mixed::new(js, rust, &["oldFeed"], &[])
            .unwrap()
            .with_embedded_rust(|source| Ok(source.clone()));
        assert_eq!(
            current.placement(),
            if worker {
                Placement::Worker
            } else {
                Placement::Main
            }
        );

        let mut next = current.replacement(&updated, &receipt, vec![2]).unwrap();
        assert_eq!(next.placement(), current.placement());
        next.activate().unwrap();
        let mut store = Store::new(next.grants(), []);
        if worker {
            let t = token(next.answer(&mut store, "newFeed", &[]).unwrap());
            let outcome = run(next.dispatch(t, &store));
            assert_eq!(
                value_of(next.parse(&mut store, "newFeed", &[], outcome)),
                Value::Number(2.0)
            );
        } else {
            assert_eq!(
                next.answer(&mut store, "newFeed", &[]).unwrap(),
                Answer::Now(Value::Number(2.0))
            );
        }
        assert!(matches!(
            next.answer(&mut store, "oldFeed", &[]),
            Err(DataError::UnknownSource(ref name)) if name == "oldFeed"
        ));
        assert!(matches!(
            next.answer(&mut store, "exactDelivery", &[]),
            Err(DataError::UnknownSource(ref name)) if name == "exactDelivery"
        ));

        // Corrupt plan bytes are refused when a real receipt carries a `plan` card.
        assert!(current.replacement(&[1, 2, 3], &receipt, vec![2]).is_err());

        // Returning to a plan with `oldFeed` switches back cleanly.
        let mut back = next.replacement(&initial, &receipt, vec![3]).unwrap();
        back.activate().unwrap();
        if worker {
            let t = token(back.answer(&mut store, "oldFeed", &[]).unwrap());
            let outcome = run(back.dispatch(t, &store));
            assert_eq!(
                value_of(back.parse(&mut store, "oldFeed", &[], outcome)),
                Value::Number(3.0)
            );
        } else {
            assert_eq!(
                back.answer(&mut store, "oldFeed", &[]).unwrap(),
                Answer::Now(Value::Number(3.0))
            );
        }
        assert!(matches!(
            back.answer(&mut store, "newFeed", &[]),
            Err(DataError::UnknownSource(ref name)) if name == "newFeed"
        ));
    }
}

#[test]
fn embedded_rust_replacement_refuses_rust_ownership_changes() {
    let plan = plan_with_sources(&["jsFeed", "rustFeed"]);
    let current_empty_rust = Mixed::new(
        Proxy::new(Source::new("js")),
        Source::new("rust"),
        &["jsFeed"],
        &[],
    )
    .unwrap()
    .with_embedded_rust(|source| Ok(source.clone()));
    // Receipt claims Rust owns a source when embedded Rust owns none.
    assert!(current_empty_rust
        .replacement(
            &plan,
            &json!({"version":1,"rustSources":["rustFeed"],"plan":{"file":"app.plan"}}).to_string(),
            vec![2]
        )
        .is_err());
    // Invalid non-string rustSources entry.
    assert!(current_empty_rust
        .replacement(
            &plan,
            &json!({"version":1,"rustSources":[123],"plan":{"file":"app.plan"}}).to_string(),
            vec![2]
        )
        .is_err());
    // Receipt tries to drop a fixed Rust-owned source.
    let current_with_rust = Mixed::new(
        Source::new("js"),
        Source::new("rust"),
        &["jsFeed"],
        &["rustFeed"],
    )
    .unwrap()
    .with_embedded_rust(|source| Ok(source.clone()));
    assert!(current_with_rust
        .replacement(
            &plan,
            &json!({"version":1,"rustSources":[],"plan":{"file":"app.plan"}}).to_string(),
            vec![2]
        )
        .is_err());
    // Matching fixed Rust-owned source preserves Rust ownership while picking up new JS sources.
    let expanded = plan_with_sources(&["rustFeed", "brandNewJs"]);
    let mut next = current_with_rust
        .replacement(
            &expanded,
            &json!({"version":1,"rustSources":["rustFeed"],"plan":{"file":"app.plan"}}).to_string(),
            vec![5],
        )
        .unwrap();
    next.activate().unwrap();
    assert_eq!(next.query("rustFeed", &[]).unwrap(), Value::Number(1.0));
    assert_eq!(next.query("brandNewJs", &[]).unwrap(), Value::Number(5.0));
}
