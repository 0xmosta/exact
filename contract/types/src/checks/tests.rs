use super::{can_unify, Ty};

#[test]
fn compatibility_preserves_unknowns_nested_types_and_action_wildcards() {
    let atoms = vec![
        Ty::Number,
        Ty::String,
        Ty::Bool,
        Ty::Unit,
        Ty::Unknown,
        Ty::Record("A".into()),
        Ty::Record("B".into()),
        Ty::Action(vec![]),
    ];
    let mut types = atoms.clone();
    for t in &atoms {
        types.push(Ty::Option(Box::new(t.clone())));
        types.push(Ty::List(Box::new(t.clone())));
        types.push(Ty::Action(vec![t.clone()]));
        types.push(Ty::Option(Box::new(Ty::List(Box::new(t.clone())))));
        for u in &atoms {
            types.push(Ty::Action(vec![t.clone(), u.clone()]));
        }
    }
    for a in &types {
        for b in &types {
            assert_eq!(can_unify(a, b), a.unify(b).is_some(), "{a:?} / {b:?}");
        }
    }
}

#[test]
fn scroll_by_accepts_two_numbers_or_id_and_two_numbers() {
    let check = |call: &str| {
        let src = format!(
            "component A\n  state dx = 10\n  state dy = 20\n  action go\n    {call}\n  view\n    text \"hi\"\n"
        );
        let file = contract_syntax::parse(&src).expect("parses");
        crate::check(&file, |_| false).map(|_| ())
    };
    assert!(check("scrollBy(0, 200)").is_ok());
    assert!(check("scrollBy(dx, dy)").is_ok());
    assert!(check("scrollBy(\"port\", 0, 200)").is_ok());
    for bad in [
        "scrollBy()",
        "scrollBy(0)",
        "scrollBy(\"port\", 0)",
        "scrollBy(0, \"y\")",
        "scrollBy(0, 1, 2)",
        "scrollBy(\"port\", 0, \"y\")",
        "scrollBy(\"port\", 0, 1, 2)",
    ] {
        let err = check(bad).expect_err(bad);
        assert_eq!(err.id, "type-scroll-by", "{bad}: {err:?}");
    }
}
