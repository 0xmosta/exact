use super::*;

// LLP 1144 D10: a budget on what can cost the render server an offscreen pass, in iOS tests only.
#[test]
fn expect_render_parses_each_part_to_the_drivers_step() {
    let src = "test \"budgets\" on ios\n  expect render corner <= 6\n  expect render corner pixels <= 1035162\n  expect render corner in \"status\" except \"avatar\" \"thumb\" == 0\n  expect render mask in \"page\" pixels == 0\n  expect render group except \"fade\" == 1\n";
    let tests = contract::tests(src).unwrap();
    let steps = &tests[0].steps;
    assert!(
        matches!(&steps[0], Step::ExpectRender { kind, scroller: None, except, pixels: false, at_most: true, value: 6, .. } if kind == "corner" && except.is_empty())
    );
    assert!(matches!(
        &steps[1],
        Step::ExpectRender {
            pixels: true,
            value: 1035162,
            ..
        }
    ));
    assert!(
        matches!(&steps[2], Step::ExpectRender { scroller: Some(s), except, at_most: false, value: 0, .. } if s == "status" && except == &["avatar", "thumb"])
    );
    let json = contract::tests_json(&tests);
    for step in [
        "{\"op\":\"expect-render\",\"kind\":\"corner\",\"compare\":\"<=\",\"value\":6,\"line\":2}",
        "{\"op\":\"expect-render\",\"kind\":\"corner\",\"pixels\":true,\"compare\":\"<=\",\"value\":1035162,\"line\":3}",
        "{\"op\":\"expect-render\",\"kind\":\"corner\",\"scroller\":\"status\",\"except\":[\"avatar\",\"thumb\"],\"compare\":\"==\",\"value\":0,\"line\":4}",
        "{\"op\":\"expect-render\",\"kind\":\"mask\",\"scroller\":\"page\",\"pixels\":true,\"compare\":\"==\",\"value\":0,\"line\":5}",
        "{\"op\":\"expect-render\",\"kind\":\"group\",\"except\":[\"fade\"],\"compare\":\"==\",\"value\":1,\"line\":6}",
    ] {
        assert!(json.contains(step), "{step}\n{json}");
    }
}

#[test]
fn expect_render_refuses_what_it_cannot_read_and_tests_off_ios() {
    for (step, says) in [
        ("expect render blur <= 1", "counts one of `mask`"),
        (
            "expect render corner pixels in \"feed\" <= 1",
            "its parts in that order",
        ),
        (
            "expect render corner except avatar == 0",
            "a node's name (as `perf render` prints it) in quotes",
        ),
        (
            "expect render corner in feed == 0",
            "a scroller (a target, or \"page\") in quotes",
        ),
        ("expect render corner >= 1", "its parts in that order"),
        ("expect render corner <= 1.5", "whole number"),
        ("expect render corner <= -1", "whole number"),
        ("expect render corner <= 9007199254740992", "whole number"),
    ] {
        let e = contract::tests(&format!("test \"t\" on ios\n  {step}\n")).unwrap_err();
        assert!(e.message.contains(says), "{step}: {e}");
    }
    for header in ["test \"t\"", "test \"t\" on web", "test \"t\" on ios, web"] {
        let e = contract::tests(&format!(
            "{header}\n  clock settle\n  expect render corner == 0\n"
        ))
        .unwrap_err();
        assert!(e.message.contains("write `on ios`"), "{header}: {e}");
        assert_eq!(e.span.line, 3, "{header}: {e}");
    }
    let e =
        contract::tests("test \"t\" on ios\n  perf\n    expect render corner == 0\n").unwrap_err();
    assert!(e.message.contains("cannot run in a `perf` block"), "{e}");
    assert_eq!(e.span.line, 3, "{e}");
}
