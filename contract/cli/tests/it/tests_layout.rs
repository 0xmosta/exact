//! Right-hand box-measure offsets on `expect layout` (`#3569`, LLP 1017 P7).

use contract_syntax::{LayoutOperand, Step};

#[test]
fn expect_layout_accepts_formats_and_serializes_box_measure_offsets() {
    let src = concat!(
        "test \"layout offsets\"\n",
        "  expect layout \"row\" top >= layout \"row-at\" top + 2\n",
        "  expect layout \"row\" top <= layout \"row-at\" top - 2\n",
        "  expect layout \"row\" centerY == layout \"row-at\" centerY + 1.5 within 0.5\n",
        "  expect layout \"row\" left == layout \"row-at\" left - 0.25 within 0.1\n",
        "  expect layout \"row\" top >= layout \"row-at\" top + 0\n",
        "  expect layout \"row\" top <= layout \"row-at\" top - 0\n",
        "  expect layout \"icon\" centerY == layout \"label\" centerY within 0.5\n",
        "  expect layout \"off\" left <= -10\n",
        "  expect layout \"a\" top == 10 within -0\n",
        "  expect layout \"a\" top == layout \"b\" top within -0\n",
        "  expect layout \"a\" top <= layout \"b\" top - 2 within -0\n",
        "  perf\n",
        "    expect layout \"row\" top <= layout \"row-at\" top - 2\n",
    );
    let tests = contract::tests(src).unwrap();
    let offsets: Vec<_> = tests[0].steps[..7]
        .iter()
        .map(|s| match s {
            Step::ExpectLayout {
                value: LayoutOperand::BoxMeasure { offset, .. },
                ..
            } => *offset,
            other => panic!("unexpected step: {other:?}"),
        })
        .collect();
    assert_eq!(
        offsets,
        vec![
            Some(2.0),
            Some(-2.0),
            Some(1.5),
            Some(-0.25),
            Some(0.0),
            Some(0.0),
            None,
        ]
    );
    let json = contract::tests_json(&tests);
    for step in [
        r#"{"op":"expect-layout","target":"row","dimension":"top","comparison":"at-least","value":{"target":"row-at","dimension":"top","offset":2},"line":2}"#,
        r#"{"op":"expect-layout","target":"row","dimension":"top","comparison":"at-most","value":{"target":"row-at","dimension":"top","offset":-2},"line":3}"#,
        r#"{"op":"expect-layout","target":"row","dimension":"centerY","comparison":"equal","value":{"target":"row-at","dimension":"centerY","offset":1.5},"tolerance":0.5,"line":4}"#,
        r#"{"op":"expect-layout","target":"row","dimension":"left","comparison":"equal","value":{"target":"row-at","dimension":"left","offset":-0.25},"tolerance":0.1,"line":5}"#,
        r#"{"op":"expect-layout","target":"row","dimension":"top","comparison":"at-least","value":{"target":"row-at","dimension":"top","offset":0},"line":6}"#,
        r#"{"op":"expect-layout","target":"row","dimension":"top","comparison":"at-most","value":{"target":"row-at","dimension":"top","offset":0},"line":7}"#,
        r#"{"op":"expect-layout","target":"icon","dimension":"centerY","comparison":"equal","value":{"target":"label","dimension":"centerY"},"tolerance":0.5,"line":8}"#,
        r#"{"op":"expect-layout","target":"off","dimension":"left","comparison":"at-most","value":-10,"line":9}"#,
        r#"{"op":"expect-layout","target":"a","dimension":"top","comparison":"equal","value":10,"tolerance":-0,"line":10}"#,
        r#"{"op":"expect-layout","target":"a","dimension":"top","comparison":"equal","value":{"target":"b","dimension":"top"},"tolerance":-0,"line":11}"#,
    ] {
        assert!(json.contains(step), "{step}\n{json}");
    }
    let formatted = contract_syntax::fmt::format(src).unwrap();
    assert_eq!(formatted, src);
    let tight = concat!(
        "test \"tight\"\n",
        "  expect layout \"row\" top <= layout \"row-at\" top-2 within 0.5\n",
        "  expect layout \"a\" top <= layout \"b\" top-2 within - 0\n",
    );
    assert_eq!(
        contract_syntax::fmt::format(tight).unwrap(),
        concat!(
            "test \"tight\"\n",
            "  expect layout \"row\" top <= layout \"row-at\" top - 2 within 0.5\n",
            "  expect layout \"a\" top <= layout \"b\" top - 2 within -0\n",
        )
    );
    assert_eq!(
        contract::tests_json(&contract::tests(&formatted).unwrap()),
        json
    );
}

#[test]
fn expect_layout_refuses_disallowed_operators_and_invalid_offsets_by_name() {
    let plus_form = "layout \"<id>\" <measure> + <points>";
    let minus_form = "layout \"<id>\" <measure> - <points>";
    for (rest, required) in [
        (
            "\"row\" top != layout \"row-at\" top",
            &["takes `==`, `<=` or `>=`", "`!=`", plus_form, minus_form][..],
        ),
        (
            "\"row\" top < layout \"row-at\" top",
            &["takes `==`, `<=` or `>=`", "`<`", plus_form, minus_form],
        ),
        (
            "\"row\" top > layout \"row-at\" top",
            &["takes `==`, `<=` or `>=`", "`>`", plus_form, minus_form],
        ),
        (
            "\"row\" top + 2 >= layout \"row-at\" top",
            &["takes `==`, `<=` or `>=`", "`+`", plus_form, minus_form],
        ),
        (
            "\"mark\" height <= 24 + 1",
            &["`+`", "bare number", plus_form, minus_form],
        ),
        (
            "\"mark\" height <= 24 - 1",
            &["`-`", "bare number", plus_form, minus_form],
        ),
        (
            "\"off\" left <= -10 + 1",
            &["`+`", "bare number", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + 2 - 1",
            &["at most one offset", "`-`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + 2 + 1",
            &["at most one offset", "`+`", plus_form, minus_form],
        ),
        (
            "\"row\" top <= layout \"row-at\" top - 2 - 1",
            &["at most one offset", "`-`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + -2",
            &["non-negative", "`+`", plus_form, minus_form],
        ),
        (
            "\"row\" top <= layout \"row-at\" top - -2",
            &["non-negative", "`-`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + -0",
            &["non-negative", "`+`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + two",
            &["`two`", "number", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + \"2\"",
            &["string", "number", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top +",
            &["end of line", "number", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + +2",
            &["`+`", "number", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + 2px",
            &["in points, written bare", "`px`", plus_form, minus_form],
        ),
        (
            "\"row\" top <= layout \"row-at\" top - 2pt within 0.5",
            &["in points, written bare", "`pt`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + 2%",
            &["in points, written bare", "`%`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top within 0.5 + 2",
            &["`+`", "before `within`", plus_form, minus_form],
        ),
        (
            "\"row\" top >= layout \"row-at\" top + 2 within 0.5 - 1",
            &["`-`", "before `within`", plus_form, minus_form],
        ),
    ] {
        let e = contract::tests(&format!("test \"t\"\n  expect layout {rest}\n")).unwrap_err();
        assert_eq!(e.id, "syntax-expected-step", "{rest}: {e}");
        assert_eq!(e.span.line, 2, "{rest}: {e}");
        for needle in required {
            assert!(
                e.message.contains(needle),
                "{rest}: expected {needle:?} in {:?}",
                e.message
            );
        }
    }
}
