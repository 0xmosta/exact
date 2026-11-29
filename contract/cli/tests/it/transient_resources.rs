//! `resource … transient` (LLP 1156.005 D4).

/// `transient` after a resource's shape reaches its plan row (LLP 1156.005 D4).
#[test]
fn a_transient_resource_is_marked_in_the_plan() {
    let src = include_str!("../../../corpus/surface.contract");
    let line = src
        .lines()
        .find(|l| l.trim_start().starts_with("resource "))
        .expect("a resource");
    let plan = contract::compile(src).unwrap();
    assert!(!plan.resources[0].transient);
    let marked = src.replace(line, &format!("{line} transient"));
    assert!(contract::compile(&marked).unwrap().resources[0].transient);
}

#[test]
fn keep_marks_a_surface_reader_and_survives_formatting() {
    let src = include_str!("../../../corpus/surface.contract");
    let line = src
        .lines()
        .find(|l| l.trim_start().starts_with("resource "))
        .unwrap();
    let marked = src.replace(line, &format!("{line} keep"));
    assert!(contract::compile(&marked).unwrap().resources[0].keep);
    assert!(
        contract::compile(&contract_syntax::fmt::format(&marked).unwrap())
            .unwrap()
            .resources[0]
            .keep
    );
}

/// `keep` marks a resource whose answer a native host keeps (LLP
/// 1069.008.000 D7): a data source's, which keeps it when it reads the
/// store. A module source is `purchases.rs`'s.
#[test]
fn keep_marks_a_data_source_resource_and_is_refused_where_nothing_is_kept() {
    let app = |resource: &str| {
        format!(
            "shape S\n  n: number\nsource remote(n: number) as shape S\n  url \"https://api.example.test/s\"\ncomponent App\n  state ns = [1]\n  {resource}\n  view\n    text \"a\"\n"
        )
    };
    let plan = contract::compile(&app("resource r = readSummary() as shape S keep")).unwrap();
    assert!(plan.resources[0].keep);
    let plan = contract::compile(&app("resource r = readSummary() as shape S")).unwrap();
    assert!(!plan.resources[0].keep);
    for (resource, says) in [
        (
            "resource r = readSummary() as shape S transient keep",
            "exclude each other",
        ),
        (
            "resource r = remote(1) as shape S keep",
            "declared in Contract",
        ),
        (
            "resource r = exactCanvasPerformance(\"world\") as shape S keep",
            "the runner's",
        ),
        (
            "resource r = readOne(n) for n in ns as shape S keep",
            "over a list",
        ),
    ] {
        let error = contract::compile(&app(resource)).unwrap_err();
        assert_eq!(error.id, "lower-resource-keep", "{resource}: {error}");
        assert!(error.message.contains(says), "{resource}: {error}");
    }
}
