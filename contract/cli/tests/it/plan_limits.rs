//! Plans that cross `exact_plan::bytes::MAX_COUNT` fail lowering with
//! `lower-plan-too-large`, naming the table, the limit, and how to bring the
//! plan under it.

use exact_plan::{bytes::MAX_COUNT, PlanError};

#[test]
fn over_limit_string_fails_lowering_with_lower_plan_too_large() {
    let mut source = String::with_capacity(MAX_COUNT + 64);
    source.push_str("component App\n  view\n    text \"");
    for _ in 0..=MAX_COUNT {
        source.push('a');
    }
    source.push_str("\"\n");

    let error = contract::compile(&source).unwrap_err();
    assert_eq!(error.id, "lower-plan-too-large", "{error}");
    assert_eq!(error.span.line, 1);
    assert!(
        error
            .message
            .contains("a string in the plan's string pool comes to 67,108,865 bytes"),
        "{error}"
    );
    assert!(
        error
            .message
            .contains("over the plan format's limit of 67,108,864 bytes (MAX_COUNT)"),
        "{error}"
    );
    assert!(
        error.message.contains("Shorten the string literal"),
        "{error}"
    );
}

#[test]
fn over_limit_qualified_member_name_identifies_generated_member_and_declaration() {
    // Qualifying a child state name appends `#<64-hex>` (+65 bytes), putting a
    // 67,108,800-byte state name one byte past MAX_COUNT with no string literals.
    let mut source = String::with_capacity(MAX_COUNT + 128);
    source.push_str("component App\n  view\n    Child()\n\ncomponent Child\n  state ");
    for _ in 0..(MAX_COUNT - 64) {
        source.push('a');
    }
    source.push_str(" = 0\n  view\n    box\n");

    let error = contract::compile(&source).unwrap_err();
    assert_eq!(error.id, "lower-plan-too-large", "{error}");
    assert_eq!(error.span.line, 1);
    assert!(
        error.message.contains(
            "a generated member name in the plan's string pool comes to 67,108,865 bytes"
        ),
        "{error}"
    );
    assert!(
        error
            .message
            .contains("over the plan format's limit of 67,108,864 bytes (MAX_COUNT)"),
        "{error}"
    );
    assert!(
        error.message.contains("shorten that declaration's name"),
        "{error}"
    );
    assert!(
        !error.message.contains("string literal"),
        "must not misattribute a member name to a string literal: {error}"
    );
}

#[test]
fn over_limit_root_declaration_name_suggests_shortening_declaration() {
    let mut source = String::with_capacity(MAX_COUNT + 64);
    source.push_str("component App\n  state ");
    for _ in 0..=MAX_COUNT {
        source.push('a');
    }
    source.push_str(" = 0\n  view\n    box\n");

    let error = contract::compile(&source).unwrap_err();
    assert_eq!(error.id, "lower-plan-too-large", "{error}");
    assert_eq!(error.span.line, 1);
    assert!(
        error
            .message
            .contains("a declaration name in the plan's string pool comes to 67,108,865 bytes"),
        "{error}"
    );
    assert!(
        error.message.contains("Shorten that declaration's name"),
        "{error}"
    );
    assert!(
        !error.message.contains("string literal"),
        "must not misattribute a declaration name to a string literal: {error}"
    );
}

#[test]
fn bake_error_display_uses_plan_error_display_for_bad_count() {
    let error = contract::BakeError::Runner(exact_runner::RunnerError::Plan(PlanError::BadCount {
        table: "data",
        count: MAX_COUNT + 1,
    }));
    assert_eq!(
        error.to_string(),
        "the plan's data pool comes to 67,108,865 bytes, over the plan format's limit of 67,108,864 bytes (MAX_COUNT)"
    );
}
