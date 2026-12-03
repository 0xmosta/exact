use crate::generated::TextDecorationLine;

#[test]
fn both_lines_are_css_two_keywords_in_either_order() {
    let both = TextDecorationLine::UnderlineLineThrough;
    assert_eq!(
        TextDecorationLine::from_css("underline line-through"),
        Some(both)
    );
    assert_eq!(
        TextDecorationLine::from_css(" line-through  underline "),
        Some(both)
    );
    assert_eq!(
        TextDecorationLine::from_css("underline"),
        Some(TextDecorationLine::Underline)
    );
    assert_eq!(
        TextDecorationLine::from_css("none"),
        Some(TextDecorationLine::None)
    );
    // CSS keywords ignore ASCII case, as the shorthand's already do.
    assert_eq!(
        TextDecorationLine::from_css("Line-Through UNDERLINE"),
        Some(both)
    );
    // The name the web writes as it is: CSS, not a joined token.
    assert_eq!(both.name(), "underline line-through");
    for refused in [
        "underline-line-through",
        "underline underline",
        "overline",
        "",
        "none underline",
    ] {
        assert_eq!(TextDecorationLine::from_css(refused), None, "{refused:?}");
    }
}

#[test]
fn thickness_parses_css_keywords_lengths_and_percentages() {
    use crate::style::TextDecorationThickness as T;

    assert_eq!(T::parse("auto"), Some(T::Auto));
    assert_eq!(T::parse(" FROM-FONT "), Some(T::FromFont));
    assert_eq!(T::parse("2px"), Some(T::Length(2.0)));
    assert_eq!(T::parse("0"), Some(T::Length(0.0)));
    assert_eq!(T::parse("1.5"), Some(T::Length(1.5)));
    assert_eq!(T::parse("12.5%"), Some(T::Percent(12.5)));
    assert_eq!(T::Auto.css(), "auto");
    assert_eq!(T::FromFont.css(), "from-font");
    assert_eq!(T::Length(2.0).css(), "2px");
    assert_eq!(T::Percent(12.5).css(), "12.5%");
    for bad in ["", "-1px", "-5%", "-1", "2em", "thin", "auto auto", "NaN"] {
        assert_eq!(T::parse(bad), None, "{bad:?}");
    }
}
