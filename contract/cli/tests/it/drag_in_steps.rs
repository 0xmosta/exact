//! LLP 1094.002 D6: a test drags custom items in from outside the app, holds the drag over a node with
//! `dragenter`, and expects the host to refuse a drop with `refused`.

use contract_syntax::{Step, TapForm};

/// LLP 1094.002 D6: a drag carries custom items after its files and words, `dragenter` holds the same offer over
/// the node, and `refused` expects the host to refuse the drop
#[test]
fn a_test_drags_custom_items_and_expects_a_refusal() {
    let src = "test \"items\"\n  tap \"zone\" dragenter item \"x-exact/landmark\" \"7\"\n  tap \"zone\" drop file \"a.png\" item \"x-exact/landmark\" \"7\" item \"x-exact/landmark\" \"8\" refused\n";
    let tests = contract::tests(src).unwrap();
    assert!(matches!(
        &tests[0].steps[1],
        Step::Tap { form: TapForm::Drop { files, items, refused: true, .. }, .. }
            if files == &["a.png"] && items.len() == 2 && items[1] == ("x-exact/landmark".to_string(), "8".to_string())
    ));
    let json = contract::tests_json(&tests);
    assert!(
        json.contains(r#"{"op":"tap","target":"zone","form":"dragenter","files":[],"items":[{"type":"x-exact/landmark","data":"7"}],"line":2}"#),
        "{json}"
    );
    assert!(
        json.contains(r#""form":"drop","files":["a.png"],"items":[{"type":"x-exact/landmark","data":"7"},{"type":"x-exact/landmark","data":"8"}],"refused":true,"line":3"#),
        "{json}"
    );
    let empty = contract::tests("test \"enter\"\n  tap \"zone\" dragenter\n").unwrap_err();
    assert!(
        format!("{empty:?}").contains("`dragenter` takes what the drag carries"),
        "{empty:?}"
    );
    // An empty path would name the test file's folder
    let blank =
        contract::tests("test \"blank\"\n  tap \"zone\" drop file \"\" text \"x\"\n").unwrap_err();
    assert!(
        format!("{blank:?}").contains("`drop file` takes a path, not an empty string"),
        "{blank:?}"
    );
}
