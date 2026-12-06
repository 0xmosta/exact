//! LLP 1017.000 P7 (#3366): `expect name` requires a non-empty expected name.

#[test]
fn expect_name_refuses_empty_and_whitespace_names_at_the_literal_span() {
    for literal in [r#""""#, r#""   ""#, r#"" \t ""#, "\"\u{feff}\""] {
        let prefix = "  expect name \"remove\" == ";
        let src = format!("test \"empty\"\n{prefix}{literal}\n");
        let error = contract::tests(&src).unwrap_err();
        assert_eq!(error.id, "syntax-expected-step", "{literal}: {error:?}");
        assert_eq!(
            error.message,
            "`expect name` takes a non-empty name: a node with an empty accessible name always fails this step",
            "{literal}: {error:?}"
        );
        let col = (prefix.len() + 1) as u32;
        assert_eq!(
            (error.span.line, error.span.col, error.span.end_col),
            (2, col, col + literal.len() as u32),
            "{literal}: {error:?}"
        );
    }
    assert!(contract::tests("test \"ok\"\n  expect name \"remove\" == \"Remove item\"\n").is_ok());
    assert!(contract::tests("test \"ok\"\n  expect name \"remove\" == \"\u{0085}\"\n").is_ok());
}
