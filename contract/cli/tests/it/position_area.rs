//! CSS `position-area` and `position-try-fallbacks` compilation and diagnostics (LLP 1021 D2).

use crate::source::{boxed, NoData};
use exact_kernel::{Kernel, PositionArea};
use exact_runner::Runner;

#[test]
fn position_area_places_a_popover_in_the_admitted_subset_only() {
    let popover = |value: &str| {
        format!("component App\n  view\n    column\n      button \"Open\" popovertarget=\"p\"\n      column id=\"p\" popover=\"auto\" position-area=\"{value}\"\n        text \"x\"\n")
    };
    let physical = [
        "none",
        "bottom",
        "bottom span-right",
        "bottom span-all",
        "top",
        "top span-right",
        "top span-all",
        "center",
        "right span-bottom",
        "bottom span-left",
        "top span-left",
        "left",
        "right",
        "left span-top",
        "left span-bottom",
        "left span-all",
        "right span-top",
        "right span-all",
        "top left",
        "top right",
        "bottom left",
        "bottom right",
    ];
    let logical = [
        "block-end span-inline-end",
        "block-end",
        "block-end span-all",
        "block-start span-inline-end",
        "block-start",
        "block-start span-all",
        "inline-end span-block-end",
        "block-end span-inline-start",
        "block-start span-inline-start",
        "inline-start",
        "inline-end",
        "inline-start span-block-start",
        "inline-start span-block-end",
        "inline-start span-all",
        "inline-end span-block-start",
        "inline-end span-all",
        "block-start inline-start",
        "block-start inline-end",
        "block-end inline-start",
        "block-end inline-end",
    ];
    for value in physical.into_iter().chain(logical) {
        contract::compile(&popover(value)).unwrap_or_else(|e| panic!("{value}: {e}"));
    }
    for (variant, expected) in [
        (
            "block-end span-inline-end",
            PositionArea::BlockEndSpanInlineEnd,
        ),
        (
            "block-end  span-inline-end",
            PositionArea::BlockEndSpanInlineEnd,
        ),
        (
            "BLOCK-END span-inline-end",
            PositionArea::BlockEndSpanInlineEnd,
        ),
        (
            "\tBlock-End  Span-Inline-End ",
            PositionArea::BlockEndSpanInlineEnd,
        ),
        ("  BOTTOM   SPAN-RIGHT ", PositionArea::BottomSpanRight),
    ] {
        let plan =
            contract::bake(contract::compile(&popover(variant)).unwrap(), boxed(NoData)).unwrap();
        let runner = Runner::boot(
            plan,
            boxed(NoData),
            Kernel::with_monospace(),
            Default::default(),
            "/",
        )
        .unwrap();
        let k = runner.kernel();
        let pop = k.node_by_key(k.find_by_id("p")[0]).unwrap();
        assert_eq!(pop.style.position_area, expected, "{variant:?}");
    }
    // Refused keywords are each refused by name, and the diagnostic lists physical and logical spellings.
    for value in [
        "x-start",
        "y-end",
        "span-x-end",
        "self-x-start",
        "span-self-y-end",
        "self-start",
        "self-end",
        "self-block-end",
        "self-inline-end",
        "span-self-inline-end",
        "block-end span-self-inline-end",
        "start",
        "end",
        "span-start",
        "span-end",
        "block-end span-end",
        "start end",
        "span-inline-end",
        "inline-end center",
        "span-all",
        "span-inline-end block-end",
        "SPAN-INLINE-END  BLOCK-END",
        "bottom span-inline-end",
        "span-bottom right",
        "span-all top",
        "nonsense",
    ] {
        let error = contract::compile(&popover(value)).unwrap_err().to_string();
        assert!(
            error.contains(&format!("position-area=\"{value}\""))
                && error.contains("top span-all")
                && error.contains("block-end span-inline-end"),
            "{value}: {error}"
        );
    }
    let branch_err = contract::compile(
        "component App\n  state flip = false\n  view\n    column popover=\"auto\" position-area=(flip ? \"block-end span-inline-end\" : \"self-inline-end\")\n",
    )
    .unwrap_err()
    .to_string();
    assert!(
        branch_err.contains("position-area=\"self-inline-end\""),
        "{branch_err}"
    );
    let error = contract::compile("component App\n  view\n    column position-area=\"top\"\n")
        .unwrap_err()
        .to_string();
    assert!(error.contains("on a `popover` only"), "{error}");
    let logical_non_popover = contract::compile(
        "component App\n  view\n    column position-area=\"block-end span-inline-end\"\n",
    )
    .unwrap_err()
    .to_string();
    assert!(
        logical_non_popover.contains("on a `popover` only"),
        "{logical_non_popover}"
    );
}

#[test]
fn popover_flip_fallbacks_compile_in_authored_order() {
    let source = "component App\n  view\n    column popover=\"auto\" position-area=\"bottom span-right\" position-try-fallbacks=\"flip-block, flip-inline, flip-start flip-block\"\n";
    let plan = contract::bake(contract::compile(source).unwrap(), boxed(NoData)).unwrap();
    let runner = Runner::boot(
        plan,
        boxed(NoData),
        Kernel::with_monospace(),
        Default::default(),
        "/",
    )
    .unwrap();
    let node = runner.kernel().node(runner.roots()[0]).unwrap();
    assert_eq!(
        node.style.position_try_fallbacks.css(),
        "flip-block, flip-inline, flip-start flip-block"
    );
    for invalid in [
        "flip-x",
        "flip-block flip-block",
        "flip-inline,",
        "none, flip-block",
        "--custom",
    ] {
        let bad = source.replace("flip-block, flip-inline, flip-start flip-block", invalid);
        let error = contract::compile(&bad).unwrap_err().to_string();
        assert!(
            error.contains("flip-block, flip-inline and flip-start"),
            "{invalid}: {error}"
        );
    }
    let error = contract::compile(
        &source.replace("popover=\"auto\" position-area=\"bottom span-right\" ", ""),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("on a `popover` only"), "{error}");
}
