//! LLP 1123 D16: tvOS's `overscan` is read on the app's first root and names one of
//! `UIScreen.overscanCompensation`'s modes.

fn app(root: &str, child: &str) -> String {
    format!("component App\n  state mode = \"scale\"\n  view\n    column {root} width=\"100%\" height=\"100%\"\n      column {child}\n        text \"Feature\"\n")
}

#[test]
fn the_first_root_takes_a_mode() {
    for value in ["\"scale\"", "\"inset-bounds\"", "\"none\"", "(mode)"] {
        contract::compile(&app(&format!("overscan={value}"), ""))
            .unwrap_or_else(|e| panic!("{value}: {e}"));
    }
}

#[test]
fn a_word_that_is_no_mode_or_a_mode_off_the_first_root_is_refused() {
    let refused = |src: &str, says: &str| {
        let error = contract::compile(src).unwrap_err().to_string();
        assert!(error.contains(says), "{error}");
    };
    for word in ["inset", "inset-application-frame", "auto"] {
        refused(
            &app(&format!("overscan=\"{word}\""), ""),
            "names no overscan mode",
        );
    }
    refused(
        &app("", "overscan=\"scale\""),
        "is read only on the app's first root",
    );
}
