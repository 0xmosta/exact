use super::*;

fn canonical(markup: &str) -> Canonical {
    canonical_html(
        markup,
        &["assets/fuji.jpg", "app:/data/rainier.jpg"],
        &["assets/card.jpg"],
        false,
    )
}

fn piece(parts: &[Part]) -> Result<(), String> {
    read_piece(parts, Around::default(), &mut |_, _| Ok(()))
}

#[test]
fn escape_html_writes_the_five_characters_html_reads_as_markup() {
    assert_eq!(
        escape_html(r#"Fuji & "Rainier" <3 it's"#),
        "Fuji &amp; &quot;Rainier&quot; &lt;3 it&#39;s"
    );
    assert_eq!(escape_html("富士山 \u{1F5FB}"), "富士山 \u{1F5FB}");
}

#[test]
fn the_canonical_form_keeps_the_subset_and_collapses_whitespace() {
    let c = canonical(
        "  <p> <strong>Fuji</strong>\n\n and <em>Rainier</em> </p>\n <p>Two<br>  lines </p>",
    );
    assert_eq!(
        c,
        Canonical {
            html: "<p><b>Fuji</b> and <i>Rainier</i></p><p>Two<br>lines</p>".into(),
            refused: vec![]
        }
    );
    // An inline run at the top is a paragraph of its own; text escapes; non-ASCII stays UTF-8
    assert_eq!(
        canonical("Fuji &amp; <b>富士</b> &lt;3<p>next</p>").html,
        "<p>Fuji &amp; <b>富士</b> &lt;3</p><p>next</p>"
    );
    // Empty paragraphs go, C0 controls and DEL go, references read
    assert_eq!(
        canonical("<p> </p><p>a\u{1}b\u{7f}c &#x41;&#66;&nbsp;</p>").html,
        "<p>abc AB\u{a0}</p>"
    );
    assert_eq!(
        canonical("<P>Case <B>insensitive</B></P>").html,
        "<p>Case <b>insensitive</b></p>"
    );
}

#[test]
fn the_commit_admits_pictures_and_links() {
    let c = canonical(
        r#"<p>Fuji</p><img src="assets/fuji.jpg" alt="Mount &quot;Fuji&quot;"><a href="https://example.com/fuji">a link</a>"#,
    );
    assert_eq!(
        c.html,
        r#"<p>Fuji</p><p><img src="assets/fuji.jpg" alt="Mount &quot;Fuji&quot;"><a href="https://example.com/fuji">a link</a></p>"#
    );
    // A picture of no file, and one of `pictures` while the drag has files, are left out; a refused link keeps its text
    let c = canonical(
        r#"<img src="assets/card.jpg"><img src="assets/other.jpg"><a href="javascript:alert(1)">kept</a>"#,
    );
    assert_eq!(c.html, "<p>kept</p>");
    assert_eq!(c.refused.len(), 3, "{:?}", c.refused);
    assert!(
        c.refused[2].contains("not an absolute http: or https: URL"),
        "{:?}",
        c.refused
    );
    // With no files, `pictures` counts
    let c = canonical_html(
        r#"<p>Card</p><img src="assets/card.jpg">"#,
        &[],
        &["assets/card.jpg"],
        true,
    );
    assert_eq!(c.html, r#"<p>Card</p><p><img src="assets/card.jpg"></p>"#);
}

#[test]
fn pictures_of_the_files_follow_their_order_once_each() {
    let ordered = canonical(r#"<img src="assets/fuji.jpg"><img src="app:/data/rainier.jpg">"#);
    assert!(ordered.refused.is_empty());
    for markup in [
        r#"<img src="app:/data/rainier.jpg"><img src="assets/fuji.jpg">"#,
        r#"<img src="assets/fuji.jpg"><img src="assets/fuji.jpg">"#,
    ] {
        let c = canonical(markup);
        assert_eq!(c.html, "", "{markup}");
        assert!(
            c.refused[0].ends_with("the drag carries no formatted text"),
            "{:?}",
            c.refused
        );
    }
}

#[test]
fn markup_outside_the_subset_or_the_nesting_rule_refuses_the_whole() {
    for (markup, why) in [
        ("<div>x</div>", "has a `div`"),
        ("<p><p>x</p></p>", "a `p` stands only at the top"),
        ("<b><p>x</p></b>", "a `p` stands only at the top"),
        (
            "<a href=\"https://example.com\"><a href=\"https://example.com\">x</a></a>",
            "an `a` inside an `a`",
        ),
        ("<b>x", "opens a `b` it does not close"),
        ("<b><i>x</b></i>", "closes a `b` while a `i` is open"),
        (
            "<img width=\"2\" src=\"assets/fuji.jpg\">",
            "gives a `img` a `width`",
        ),
        ("&copy;", "writes `&copy;`"),
        ("<!-- note -->", "has a comment"),
    ] {
        let c = canonical(markup);
        assert_eq!(c.html, "", "{markup}");
        assert!(c.refused[0].contains(why), "{markup}: {:?}", c.refused);
    }
    // A lone `&` and a `<` that starts no tag are text, but not a `<` that ends the markup
    assert_eq!(
        canonical("Fuji & Rainier < Hood").html,
        "<p>Fuji &amp; Rainier &lt; Hood</p>"
    );
    assert!(canonical("Fuji <").refused[0].contains("ends a piece of markup with `<`"));
}

#[test]
fn a_piece_lets_data_stand_only_in_text_or_a_quoted_href_src_or_alt() {
    use Part::{Hole as H, Text as T};
    assert_eq!(piece(&[T("<p>"), H(Hole::Text), T("</p>")]), Ok(()));
    assert_eq!(
        piece(&[
            T("<img src=\""),
            H(Hole::Text),
            T("\" alt='"),
            H(Hole::Text),
            T("'>")
        ]),
        Ok(())
    );
    assert_eq!(
        piece(&[
            T("<a href=\"https://example.com/"),
            H(Hole::Text),
            T("\">x</a>")
        ]),
        Ok(())
    );
    for (parts, why) in [
        (
            vec![T("<img src="), H(Hole::Text), T(">")],
            "without quotes",
        ),
        (
            vec![T("<img "), H(Hole::Text), T(">")],
            "where an interpolation stands",
        ),
        (
            vec![T("<"), H(Hole::Text), T(">")],
            "ends a piece of markup with `<`",
        ),
        (
            vec![T("<img alt=\""), H(Hole::Markup(0)), T("\" src=\"a\">")],
            "puts markup in `alt`",
        ),
        (
            vec![T("<b>"), H(Hole::Text)],
            "opens a `b` it does not close",
        ),
        (
            vec![H(Hole::Text), T("</b>")],
            "closes a `b` it did not open",
        ),
    ] {
        let result = piece(&parts);
        assert!(
            result.as_ref().is_err_and(|e| e.contains(why)),
            "{parts:?}: {result:?}"
        );
    }
}

#[test]
fn a_piece_of_markup_inside_another_is_read_with_the_elements_around_it() {
    use Part::{Hole as H, Text as T};
    let mut seen = Vec::new();
    let read = read_piece(
        &[T("<p><b>"), H(Hole::Markup(7)), T("</b></p>")],
        Around::default(),
        &mut |at, around| {
            seen.push((at, around));
            Ok(())
        },
    );
    assert_eq!(read, Ok(()));
    assert_eq!(
        seen,
        vec![(
            7,
            Around {
                p: true,
                inline: true,
                a: false
            }
        )]
    );
    // So the inner piece's `p` is refused there
    let inner = read_piece(&[T("<p>x</p>")], seen[0].1, &mut |_, _| Ok(()));
    assert!(inner.is_err_and(|e| e.contains("a `p` stands only at the top")));
}
