//! Shared by reflection and the runtime, including wasm where there is no Naga.

use std::borrow::Cow;

// The shared frame prelude declares shading even in f32-only hooks. Only
// the first line of the assembled shader can opt into specialization.
pub(crate) fn optional_features(source: &str) -> bool {
    source
        .strip_prefix("// exact:optional-features")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(line_break))
}

/// Only the frame prelude's sentinel has a half-precision counterpart. Other
/// constants named SHADING_LIMIT belong to the shader.
const FRAME_LIMIT: &str = "const SHADING_LIMIT = 3.0e38;";

pub(crate) fn specialize_wgsl(source: &str, want_f16: bool, want_early: bool) -> Cow<'_, str> {
    let strip = !want_early && source.contains("early_depth_test");
    let promote = want_f16 && source.contains("shading");
    if !strip && !promote {
        return Cow::Borrowed(source);
    }

    let mut tokens = Tokens(source);
    let mut first = None;
    let mut shading = None;
    let mut shadowed = false;
    let mut early = Vec::new();
    while let Some(word) = tokens.next() {
        let start = source.len() - tokens.0.len() - word.len();
        first.get_or_insert(start);
        match word {
            // WGSL lets a shader name its own type f16. In that case the
            // promoted alias could silently select an unrelated type.
            "f16" => shadowed = true,
            "alias" if promote => {
                let mut look = tokens;
                match look.next() {
                    Some("f32") => shadowed = true,
                    Some("shading") if look.next() == Some("=") && look.next() == Some("f32") => {
                        let end = source.len() - look.0.len();
                        if look.next() == Some(";") {
                            shading = Some((end - 3..end, look.0.trim_start()));
                            // Packed forward modules start with the frame declaration.
                            // Skip their bodies when no later name can shadow the type.
                            if !strip && !look.0.contains("f16") && !look.0.contains("alias") {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            "@" if strip => {
                let mut look = tokens;
                if look.next() == Some("early_depth_test")
                    && look.next() == Some("(")
                    && look.next().is_some()
                    && look.next() == Some(")")
                {
                    early.push(start..source.len() - look.0.len());
                    tokens = look;
                }
            }
            _ => {}
        }
    }

    let shading = shading.filter(|_| !shadowed);
    if shading.is_none() && early.is_empty() {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len() + "enable f16; ".len());
    // Keep byte offsets and line breaks intact, even for non-ASCII comments.
    let mut cursor = 0;
    for span in early {
        out.push_str(&source[cursor..span.start]);
        cursor = span.end;
        for c in source[span].chars() {
            if line_break(c) {
                out.push(c);
            } else {
                out.push_str(&"    "[..c.len_utf8()]);
            }
        }
    }
    out.push_str(&source[cursor..]);
    if let Some((ty, tail)) = shading {
        out.replace_range(ty, "f16");
        if tail.starts_with(FRAME_LIMIT) {
            let at = source.len() - tail.len();
            out.replace_range(at..at + FRAME_LIMIT.len(), "const SHADING_LIMIT = 2048.0;");
        }
        out.insert_str(first.unwrap(), "enable f16; ");
    }
    Cow::Owned(out)
}

fn line_break(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// Only identifiers and punctuation matter. Skip line and nested block
/// comments without building a token list or changing WGSL line numbers.
#[derive(Clone, Copy)]
pub(super) struct Tokens<'a>(pub(super) &'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            self.0 = self.0.trim_start_matches(blank);
            if let Some(rest) = self.0.strip_prefix("//") {
                self.0 = &rest[rest.find(line_break)?..];
            } else if let Some(rest) = self.0.strip_prefix("/*") {
                self.0 = rest;
                let mut depth = 1;
                while depth > 0 {
                    self.0 = &self.0[self.0.find(['/', '*'])?..];
                    if let Some(rest) = self.0.strip_prefix("/*") {
                        depth += 1;
                        self.0 = rest;
                    } else if let Some(rest) = self.0.strip_prefix("*/") {
                        depth -= 1;
                        self.0 = rest;
                    } else {
                        self.0 = &self.0[1..];
                    }
                }
            } else {
                let c = self.0.chars().next()?;
                let n = if punctuation(c) {
                    c.len_utf8()
                } else {
                    self.0
                        .find(|c| blank(c) || punctuation(c))
                        .unwrap_or(self.0.len())
                };
                let (word, rest) = self.0.split_at(n);
                self.0 = rest;
                return Some(word);
            }
        }
    }
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{200e}' | '\u{200f}') || line_break(c)
}

fn punctuation(c: char) -> bool {
    c.is_ascii_punctuation() && c != '_'
}
