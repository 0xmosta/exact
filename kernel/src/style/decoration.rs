//! CSS text-decoration-line and text-decoration-thickness grammars (LLP 1001).
use crate::style::{parse_css_number, parse_pixel_length};

impl crate::generated::TextDecorationLine {
    /// CSS's `text-decoration-line`: one keyword, or `underline` and
    /// `line-through` in either order. The pair's name is CSS's two
    /// keywords, which the web writes as it is (LLP 1081 D2).
    pub fn from_css(text: &str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        let mut words: Vec<&str> = lower.split_ascii_whitespace().collect();
        words.sort_unstable();
        match words[..] {
            ["line-through", "underline"] => Some(Self::UnderlineLineThrough),
            [one] => Self::from_name(one),
            _ => None,
        }
    }

    /// Whether `underline` is present.
    pub const fn has_underline(self) -> bool {
        matches!(self, Self::Underline | Self::UnderlineLineThrough)
    }

    /// Whether `line-through` is present.
    pub const fn has_line_through(self) -> bool {
        matches!(self, Self::LineThrough | Self::UnderlineLineThrough)
    }
}

/// CSS Text Decoration 4 §2.4 `text-decoration-thickness`: `auto`, `from-font`,
/// a non-negative `<length>` in points (`px`), or a non-negative `<percentage>`
/// of the decorating box's `font-size`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TextDecorationThickness {
    /// Host default thickness.
    #[default]
    Auto,
    /// Font's underline thickness metric, falling back to `Auto` when absent.
    FromFont,
    /// Fixed non-negative stroke width in points (`px`).
    Length(f32),
    /// Non-negative percentage of the decorating box's `font-size`.
    Percent(f32),
}

impl TextDecorationThickness {
    /// Parses `auto`, `from-font`, a non-negative `<length>` in `px`, a bare
    /// non-negative finite number, or a non-negative `<percentage>`.
    pub fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim_matches(['\t', '\n', '\u{c}', '\r', ' ']);
        if t.is_empty() {
            return None;
        }
        if t.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        if t.eq_ignore_ascii_case("from-font") {
            return Some(Self::FromFont);
        }
        if let Some(num) = t.strip_suffix('%') {
            let n = parse_css_number(num)? as f32;
            return (n.is_finite() && n >= 0.0).then_some(Self::Percent(if n == 0.0 {
                0.0
            } else {
                n
            }));
        }
        if let Some(px) = parse_pixel_length(t) {
            return (px.is_finite() && px >= 0.0).then_some(Self::Length(if px == 0.0 {
                0.0
            } else {
                px
            }));
        }
        // Bare finite non-negative number (from `StyleValue::Number(px)` or relative resolution).
        let n = parse_css_number(t)? as f32;
        (n.is_finite() && n >= 0.0).then_some(Self::Length(if n == 0.0 { 0.0 } else { n }))
    }

    /// Formats the thickness as canonical CSS text.
    pub fn css(&self) -> String {
        match *self {
            Self::Auto => "auto".into(),
            Self::FromFont => "from-font".into(),
            Self::Length(px) => format!("{}px", exact_num::Shortest(f64::from(px))),
            Self::Percent(p) => format!("{}%", exact_num::Shortest(f64::from(p))),
        }
    }

    /// Whether the thickness holds only finite, non-negative numbers.
    pub fn is_finite(&self) -> bool {
        match *self {
            Self::Auto | Self::FromFont => true,
            Self::Length(n) | Self::Percent(n) => n.is_finite() && n >= 0.0,
        }
    }
}

#[cfg(test)]
#[path = "decoration_tests.rs"]
mod tests;
