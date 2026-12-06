use exact_kernel::{Kernel, NodeType};
use exact_plan::{asm::Asm, builder::PlanBuilder, Plan, TypeKind, Value};
use exact_runner::{DataError, DataSource, Runner};

#[derive(Default)]
struct Source {
    ready: bool,
    private: Option<&'static str>,
}
impl DataSource for Source {
    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        panic!("surface reached data: {source}")
    }
    fn ready(&self) -> bool {
        self.ready
    }
    fn grants(&self) -> &str {
        if self.private.is_some() {
            "device.health-read purpose.p"
        } else {
            ""
        }
    }
}
fn boot(plan: Plan, source: Source, snapshot: Vec<(String, Vec<u8>)>) -> Runner<Source> {
    Runner::boot_stored(
        plan,
        source,
        Kernel::with_monospace(),
        snapshot,
        Default::default(),
        "/",
    )
    .unwrap()
}

#[test]
fn kept_surface_publications_seed_until_live_and_disposal_does_not_replace_them() {
    let make = |keep: bool, field: &str, surface: &str| {
        let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
        let number = b.primitive(TypeKind::Number);
        let hud = b.record("Hud", &[(field, number)]);
        let name = b.str(surface);
        let mut arg = Asm::new();
        arg.str(name);
        let arg = b.code(arg);
        let resource = b.resource("hud", "exactSurface", &[arg], hud, None);
        b.surface(surface, &[]);
        if keep {
            b.set_resource_keep(resource);
        }
        b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
        b.finish().unwrap()
    };
    let mut first = boot(make(true, "count", "world"), Source::default(), vec![]);
    first
        .set_surface_record("world", Some(r#"{"count":7}"#))
        .unwrap();
    let saved = first.carry().store;
    assert!(!saved.is_empty());
    first.set_surface_record("world", None).unwrap();
    assert_eq!(first.carry().store, saved);
    for ready in [true, false] {
        let mut next = boot(
            make(true, "count", "world"),
            Source {
                ready,
                ..Source::default()
            },
            saved.clone(),
        );
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![Value::Number(7.)]))
        );
        assert!(next
            .set_surface_record("world", Some(r#"{"count":"bad"}"#))
            .is_err());
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![Value::Number(7.)]))
        );
        next.set_surface_record("world", Some(r#"{"count":9}"#))
            .unwrap();
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![Value::Number(9.)]))
        );
        if !ready {
            assert!(next.journal().any(|line| line.ends_with(
                "hud did not use its kept answer: a live surface publication replaced it"
            )));
        }
        next.set_surface_record("world", None).unwrap();
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![Value::Number(0.)]))
        );
    }
    // The mark keeps it in an app whose grants keep no answers too (LLP
    // 1069.008.000 D7).
    let private = Source {
        private: Some("health-read"),
        ..Source::default()
    };
    let next = boot(make(true, "count", "world"), private, saved.clone());
    assert_eq!(
        next.resource("hud"),
        Some(&Value::record(vec![Value::Number(7.)]))
    );
    for (keep, field, surface, private) in [
        (false, "count", "world", None),
        (true, "renamed", "world", None),
        (false, "count", "world", Some("health-read")),
        (true, "count", "other", None),
    ] {
        let next = boot(
            make(keep, field, surface),
            Source {
                private,
                ..Source::default()
            },
            saved.clone(),
        );
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![Value::Number(0.)]))
        );
    }
}

#[test]
fn kept_shape_metadata_preserves_a_deep_public_record() {
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
    let mut ty = b.primitive(TypeKind::Number);
    let mut value = Value::Number(7.);
    let mut json = "7".to_owned();
    for depth in 0..25 {
        ty = b.record(&format!("Layer{depth}"), &[("child", ty)]);
        value = Value::record(vec![value]);
        json = format!(r#"{{"child":{json}}}"#);
    }
    let name = b.str("world");
    let mut arg = Asm::new();
    arg.str(name);
    let arg = b.code(arg);
    let resource = b.resource("hud", "exactSurface", &[arg], ty, None);
    b.set_resource_keep(resource);
    b.surface("world", &[]);
    b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
    let plan = b.finish().unwrap();
    let mut first = boot(plan.clone(), Source::default(), vec![]);
    first.set_surface_record("world", Some(&json)).unwrap();
    let next = boot(plan, Source::default(), first.carry().store);
    assert_eq!(next.resource("hud"), Some(&value));
}

/// A canvas's `presented` is the host's fact of this launch (LLP 1009 D9): a
/// kept record never carries it, so a loader waiting on it at the next launch
/// waits for a frame of that launch.
#[test]
fn a_kept_record_never_keeps_the_hosts_presented() {
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
    let number = b.primitive(TypeKind::Number);
    let boolean = b.primitive(TypeKind::Bool);
    let hud = b.record("Hud", &[("count", number), ("presented", boolean)]);
    let name = b.str("world");
    let mut arg = Asm::new();
    arg.str(name);
    let arg = b.code(arg);
    let resource = b.resource("hud", "exactSurface", &[arg], hud, None);
    b.set_resource_keep(resource);
    b.surface("world", &[]);
    b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
    let plan = b.finish().unwrap();
    let hud = |count: f64, presented: bool| {
        Some(Value::record(vec![
            Value::Number(count),
            Value::Bool(presented),
        ]))
    };
    let mut first = boot(plan.clone(), Source::default(), vec![]);
    first
        .set_surface_record("world", Some(r#"{"count":7,"presented":true}"#))
        .unwrap();
    assert_eq!(first.resource("hud").cloned(), hud(7., true));
    let next = boot(plan, Source::default(), first.carry().store);
    assert_eq!(next.resource("hud").cloned(), hud(7., false));
}

#[test]
fn kept_surface_restores_across_enum_member_reorders_and_preserves_record_field_order() {
    let make = |members: &[&str], swap_fields: bool| {
        let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
        let boolean = b.primitive(TypeKind::Bool);
        let values: Vec<String> = members.iter().map(|s| (*s).to_owned()).collect();
        let state = b.string_enum(&values);
        let fields = if swap_fields {
            [("state", state), ("available", boolean)]
        } else {
            [("available", boolean), ("state", state)]
        };
        let status = b.record("PushPermissionStatus", &fields);
        let name = b.str("world");
        let mut arg = Asm::new();
        arg.str(name);
        let arg = b.code(arg);
        let resource = b.resource("hud", "exactSurface", &[arg], status, None);
        b.set_resource_keep(resource);
        b.surface("world", &[]);
        b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
        b.finish().unwrap()
    };

    // Unsorted signature as saved by a build before enum sorting.
    let unsorted_signature = |plan: &Plan, ty: exact_plan::TypesId| {
        fn walk(plan: &Plan, ty: exact_plan::TypesId, out: &mut Vec<Value>) {
            let row = plan.type_(ty);
            out.push(Value::Number(row.kind as u8 as f64));
            out.push(Value::str(plan.str(row.name)));
            out.push(Value::Bool(row.elem.is_some()));
            if let Some(elem) = row.elem {
                walk(plan, elem, out);
            }
            out.push(Value::Number(row.fields.len as f64));
            for f in row.fields.iter() {
                let f = plan.field(f);
                out.push(Value::str(plan.str(f.name)));
                walk(plan, f.ty, out);
            }
        }
        let mut out = Vec::new();
        walk(plan, ty, &mut out);
        Value::list(out)
    };

    let old_members = ["granted", "prompt", "denied", "unknown"];
    let new_members = ["unknown", "granted", "prompt", "denied"];
    let old_plan = make(&old_members, false);
    let new_plan = make(&new_members, false);

    let mut first = boot(old_plan.clone(), Source::default(), vec![]);
    first
        .set_surface_record("world", Some(r#"{"available":true,"state":"denied"}"#))
        .unwrap();
    let saved = first.carry().store;

    // Rewriting the kept entry's signature to the pre-reorder unsorted layout
    // tests restoring a real entry saved before this change.
    let pre_reorder_sig = unsorted_signature(&old_plan, old_plan.resources[0].ty);
    let pre_reorder_saved: Vec<(String, Vec<u8>)> = saved
        .iter()
        .map(|(k, bytes)| {
            let mut r = exact_plan::bytes::Reader::new(bytes);
            let _old_args = Value::decode(&mut r).unwrap();
            let rest = &bytes[r.position()..];
            let mut rebuilt =
                Value::list(vec![Value::str("world"), pre_reorder_sig.clone()]).to_bytes();
            rebuilt.extend_from_slice(rest);
            (k.clone(), rebuilt)
        })
        .collect();

    let expected = Some(Value::record(vec![Value::Bool(true), Value::str("denied")]));
    // Both a newly saved old-order entry and an authentic pre-reorder unsorted
    // entry restore `{available: true, state: "denied"}` under the new order.
    for snapshot in [&saved, &pre_reorder_saved] {
        let next = boot(new_plan.clone(), Source::default(), snapshot.clone());
        assert_eq!(next.resource("hud").cloned(), expected);
    }

    // Adding or removing an enum member discards the kept entry.
    for changed in [
        &["unknown", "granted", "prompt", "denied", "other"][..],
        &["unknown", "granted", "denied"][..],
    ] {
        let next = boot(
            make(changed, false),
            Source::default(),
            pre_reorder_saved.clone(),
        );
        assert_eq!(
            next.resource("hud"),
            Some(&Value::record(vec![
                Value::Bool(false),
                Value::str("unknown"),
            ]))
        );
    }

    // Swapping record field order discards the kept entry.
    let swapped = boot(
        make(&new_members, true),
        Source::default(),
        pre_reorder_saved.clone(),
    );
    assert_eq!(
        swapped.resource("hud"),
        Some(&Value::record(vec![
            Value::str("unknown"),
            Value::Bool(false),
        ]))
    );

    // Nested enums inside option, list, and nested records also restore across
    // reorders while keeping nested record field order significant.
    let make_nested = |members: &[&str], swap_inner: bool| {
        let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
        let values: Vec<String> = members.iter().map(|s| (*s).to_owned()).collect();
        let e = b.string_enum(&values);
        let opt = b.option(e);
        let list = b.list(e);
        let text = b.primitive(TypeKind::String);
        let inner_fields = if swap_inner {
            [("tag", text), ("state", e)]
        } else {
            [("state", e), ("tag", text)]
        };
        let inner = b.record("Inner", &inner_fields);
        let outer = b.record("Outer", &[("opt", opt), ("items", list), ("inner", inner)]);
        let name = b.str("world");
        let mut arg = Asm::new();
        arg.str(name);
        let arg = b.code(arg);
        let resource = b.resource("hud", "exactSurface", &[arg], outer, None);
        b.set_resource_keep(resource);
        b.surface("world", &[]);
        b.node(NodeType::View as u8, None, None, 0, &[], &[], None);
        b.finish().unwrap()
    };
    let nested_old = make_nested(&old_members, false);
    let mut nested_first = boot(nested_old.clone(), Source::default(), vec![]);
    nested_first
        .set_surface_record(
            "world",
            Some(r#"{"opt":"denied","items":["prompt"],"inner":{"state":"granted","tag":"ok"}}"#),
        )
        .unwrap();
    let nested_pre_sig = unsorted_signature(&nested_old, nested_old.resources[0].ty);
    let nested_saved: Vec<(String, Vec<u8>)> = nested_first
        .carry()
        .store
        .into_iter()
        .map(|(k, bytes)| {
            let mut r = exact_plan::bytes::Reader::new(&bytes);
            let _old_args = Value::decode(&mut r).unwrap();
            let rest = &bytes[r.position()..];
            let mut rebuilt =
                Value::list(vec![Value::str("world"), nested_pre_sig.clone()]).to_bytes();
            rebuilt.extend_from_slice(rest);
            (k, rebuilt)
        })
        .collect();
    let nested_restored = boot(
        make_nested(&new_members, false),
        Source::default(),
        nested_saved.clone(),
    );
    assert_eq!(
        nested_restored.resource("hud"),
        Some(&Value::record(vec![
            Value::some(Value::str("denied")),
            Value::list(vec![Value::str("prompt")]),
            Value::record(vec![Value::str("granted"), Value::str("ok")]),
        ]))
    );
    let nested_swapped = boot(
        make_nested(&new_members, true),
        Source::default(),
        nested_saved,
    );
    assert_eq!(
        nested_swapped.resource("hud"),
        Some(&Value::record(vec![
            Value::NONE,
            Value::list(vec![]),
            Value::record(vec![Value::str(""), Value::str("unknown")]),
        ]))
    );

    // Malformed saved signatures are rejected by `keep_signature_matches`.
    let valid =
        exact_runner::surface_record::keep_signature(&new_plan, new_plan.resources[0].ty).unwrap();
    for bad in [
        Value::Number(1.),
        Value::list(vec![]),
        Value::list(vec![
            Value::Number(-0.0),
            Value::str("x"),
            Value::Bool(false),
            Value::Number(0.),
        ]),
        Value::list(vec![
            Value::Number(99.),
            Value::str("x"),
            Value::Bool(false),
            Value::Number(0.),
        ]),
    ] {
        assert!(!exact_runner::surface_record::keep_signature_matches(
            &bad, &valid
        ));
    }
}
