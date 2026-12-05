//! Pure-Rust lexical WGSL specialization for optional `SHADER_F16` and
//! `SHADER_EARLY_DEPTH_TEST` device features.
//!
//! Kept free of `naga` and `wgpu` dependencies so `exact-gpu-reflect` (build
//! and native validation) and `exact-gpu` (native and `wasm32` runtime
//! specialization) share one implementation.

use std::borrow::Cow;
use std::ops::Range;

/// Specialize WGSL `source` for optional `f16` shading and early depth tests.
///
/// - When `want_f16` is true and `source` declares module-scope
///   `alias shading = f32;`, inserts `enable f16; ` before the first token
///   (unless a leading `enable` directive already enables `f16`), switches
///   `alias shading = f16;`, and clamps module-scope `const SHADING_LIMIT`
///   above `f16`'s finite range (`65504.0`) to `2048.0` (or `2048` for an
///   untyped integer literal).
/// - When `want_early` is false, blanks module-scope `@early_depth_test(...)`
///   attributes with spaces while preserving line breaks.
///
/// Rewrites operate on tokens outside comments (including nested block
/// comments) and preserve line numbers. Returns [`Cow::Borrowed`] when no
/// rewrite is needed.
pub(crate) fn specialize_wgsl(source: &str, want_f16: bool, want_early: bool) -> Cow<'_, str> {
    let tokens = tokenize(source);
    if tokens.is_empty() {
        return Cow::Borrowed(source);
    }

    let mut edits: Vec<(Range<usize>, Cow<'static, str>)> = Vec::new();
    let mut shading_limit_edits: Vec<(Range<usize>, Cow<'static, str>)> = Vec::new();
    let mut rewrote_shading = false;
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut idx = 0usize;

    while idx < tokens.len() {
        match tokens[idx].kind {
            TokenKind::Punct('{') => {
                brace_depth += 1;
                idx += 1;
            }
            TokenKind::Punct('}') => {
                brace_depth = brace_depth.saturating_sub(1);
                idx += 1;
            }
            TokenKind::Punct('(') => {
                paren_depth += 1;
                idx += 1;
            }
            TokenKind::Punct(')') => {
                paren_depth = paren_depth.saturating_sub(1);
                idx += 1;
            }
            TokenKind::Punct('@')
                if brace_depth == 0
                    && paren_depth == 0
                    && !want_early
                    && is_word(tokens.get(idx + 1), "early_depth_test")
                    && is_punct(tokens.get(idx + 2), '(') =>
            {
                let mut depth = 1usize;
                let mut j = idx + 3;
                while j < tokens.len() && depth > 0 {
                    match tokens[j].kind {
                        TokenKind::Punct('(') => depth += 1,
                        TokenKind::Punct(')') => depth -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                if depth == 0 {
                    let span = tokens[idx].start..tokens[j - 1].end;
                    edits.push((
                        span.clone(),
                        Cow::Owned(blank_preserving_lines(&source[span])),
                    ));
                    idx = j;
                } else {
                    idx += 1;
                }
            }
            TokenKind::Word
                if brace_depth == 0
                    && paren_depth == 0
                    && want_f16
                    && tokens[idx].text == "alias"
                    && is_word(tokens.get(idx + 1), "shading")
                    && is_punct(tokens.get(idx + 2), '=')
                    && is_word(tokens.get(idx + 3), "f32")
                    && is_punct(tokens.get(idx + 4), ';') =>
            {
                edits.push((
                    tokens[idx + 3].start..tokens[idx + 3].end,
                    Cow::Borrowed("f16"),
                ));
                rewrote_shading = true;
                idx += 5;
            }
            TokenKind::Word
                if brace_depth == 0
                    && paren_depth == 0
                    && want_f16
                    && tokens[idx].text == "const"
                    && is_word(tokens.get(idx + 1), "SHADING_LIMIT") =>
            {
                let mut j = idx + 2;
                let limit_type = if is_punct(tokens.get(j), ':') {
                    if is_word(tokens.get(j + 1), "f32") {
                        j += 2;
                        Some(LimitType::F32)
                    } else if is_word(tokens.get(j + 1), "shading") {
                        j += 2;
                        Some(LimitType::Shading)
                    } else {
                        None
                    }
                } else {
                    Some(LimitType::Untyped)
                };
                if let Some(limit_type) = limit_type {
                    if is_punct(tokens.get(j), '=') {
                        j += 1;
                        let val_first = j;
                        while j < tokens.len() && !is_punct(tokens.get(j), ';') {
                            if matches!(
                                tokens[j].kind,
                                TokenKind::Punct('{') | TokenKind::Punct('}')
                            ) {
                                break;
                            }
                            j += 1;
                        }
                        if j > val_first && is_punct(tokens.get(j), ';') {
                            let span = tokens[val_first].start..tokens[j - 1].end;
                            if let Some(replacement) =
                                clamp_shading_limit(&source[span.clone()], limit_type)
                            {
                                shading_limit_edits.push((span, Cow::Borrowed(replacement)));
                            }
                            idx = j + 1;
                            continue;
                        }
                    }
                }
                idx += 1;
            }
            _ => idx += 1,
        }
    }

    if rewrote_shading {
        edits.extend(shading_limit_edits);
        if !has_enable_f16(&tokens) {
            let insert_at = tokens[0].start;
            edits.push((insert_at..insert_at, Cow::Borrowed("enable f16; ")));
        }
    }

    if edits.is_empty() {
        return Cow::Borrowed(source);
    }

    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(source.len() + 16);
    let mut cursor = 0usize;
    for (range, replacement) in edits {
        debug_assert!(cursor <= range.start);
        out.push_str(&source[cursor..range.start]);
        out.push_str(&replacement);
        cursor = range.end;
    }
    out.push_str(&source[cursor..]);
    Cow::Owned(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Word,
    Punct(char),
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: TokenKind,
    text: &'a str,
    start: usize,
    end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LimitType {
    Untyped,
    F32,
    Shading,
}

fn is_word(token: Option<&Token<'_>>, expected: &str) -> bool {
    token.is_some_and(|t| t.kind == TokenKind::Word && t.text == expected)
}

fn is_punct(token: Option<&Token<'_>>, expected: char) -> bool {
    token.is_some_and(|t| t.kind == TokenKind::Punct(expected))
}

fn is_wgsl_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{000b}' | '\u{000c}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

fn is_wgsl_blankspace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}') || is_wgsl_line_break(c)
}

fn is_word_char(c: char) -> bool {
    c == '_' || (!c.is_ascii_punctuation() && !is_wgsl_blankspace(c))
}

/// Tokenize WGSL outside line comments and nested block comments.
/// WGSL has no string or character literals.
fn tokenize(source: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < source.len() {
        if source[i..].starts_with("//") {
            i += 2;
            while i < source.len() {
                let c = source[i..].chars().next().unwrap();
                if is_wgsl_line_break(c) {
                    break;
                }
                i += c.len_utf8();
            }
        } else if source[i..].starts_with("/*") {
            i += 2;
            let mut depth = 1usize;
            while depth > 0 && i < source.len() {
                if source[i..].starts_with("/*") {
                    depth += 1;
                    i += 2;
                } else if source[i..].starts_with("*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += source[i..].chars().next().unwrap().len_utf8();
                }
            }
        } else {
            let start = i;
            let c = source[i..].chars().next().unwrap();
            if is_wgsl_blankspace(c) {
                i += c.len_utf8();
            } else if is_word_char(c) {
                i += c.len_utf8();
                while i < source.len() {
                    let next = source[i..].chars().next().unwrap();
                    if !is_word_char(next) {
                        break;
                    }
                    i += next.len_utf8();
                }
                tokens.push(Token {
                    kind: TokenKind::Word,
                    text: &source[start..i],
                    start,
                    end: i,
                });
            } else {
                i += c.len_utf8();
                tokens.push(Token {
                    kind: TokenKind::Punct(c),
                    text: &source[start..i],
                    start,
                    end: i,
                });
            }
        }
    }
    tokens
}

/// Whether leading global directives (`enable`, `requires`, `diagnostic`)
/// already enable `f16`.
fn has_enable_f16(tokens: &[Token<'_>]) -> bool {
    let mut idx = 0usize;
    while idx < tokens.len() {
        if tokens[idx].kind != TokenKind::Word {
            break;
        }
        match tokens[idx].text {
            "enable" => {
                idx += 1;
                while idx < tokens.len() && !is_punct(tokens.get(idx), ';') {
                    if is_word(tokens.get(idx), "f16") {
                        return true;
                    }
                    idx += 1;
                }
                if is_punct(tokens.get(idx), ';') {
                    idx += 1;
                }
            }
            "requires" => {
                idx += 1;
                while idx < tokens.len() && !is_punct(tokens.get(idx), ';') {
                    idx += 1;
                }
                if is_punct(tokens.get(idx), ';') {
                    idx += 1;
                }
            }
            "diagnostic" => {
                idx += 1;
                if !is_punct(tokens.get(idx), '(') {
                    break;
                }
                let mut depth = 1usize;
                idx += 1;
                while idx < tokens.len() && depth > 0 {
                    match tokens[idx].kind {
                        TokenKind::Punct('(') => depth += 1,
                        TokenKind::Punct(')') => depth -= 1,
                        _ => {}
                    }
                    idx += 1;
                }
                if is_punct(tokens.get(idx), ';') {
                    idx += 1;
                }
            }
            _ => break,
        }
    }
    false
}

fn blank_preserving_lines(slice: &str) -> String {
    slice
        .chars()
        .map(|c| if is_wgsl_line_break(c) { c } else { ' ' })
        .collect()
}

fn clamp_shading_limit(raw: &str, limit_type: LimitType) -> Option<&'static str> {
    let (value, is_int, f_suffix) = parse_wgsl_positive_literal(raw)?;
    // Clamp every value above `f16`'s finite range (65504.0), including `+inf`
    // from oversized decimal/hex literals that overflow `f64`.
    if value.is_nan() || value <= 65504.0 {
        return None;
    }
    let replacement = match (limit_type, is_int, f_suffix) {
        (LimitType::Shading, _, _) => "2048.0",
        (LimitType::F32 | LimitType::Untyped, _, true) => "2048.0f",
        (LimitType::Untyped, true, false) => "2048",
        (LimitType::F32 | LimitType::Untyped, false, false) | (LimitType::F32, true, false) => {
            "2048.0"
        }
    };
    Some(replacement)
}

/// Parse a positive WGSL decimal or hex float/abstract-int literal.
/// Returns `(value, is_int, has_f_suffix)`. Rejects concrete integer suffixes
/// (`i`/`u`) and `f16`/`f64` suffixes (`h`/`lf`).
fn parse_wgsl_positive_literal(raw: &str) -> Option<(f64, bool, bool)> {
    if raw.ends_with(['h', 'i', 'u']) || raw.ends_with("lf") {
        return None;
    }
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        if let Some(p_pos) = hex.find(['p', 'P']) {
            let sig = &hex[..p_pos];
            let exp_part = &hex[p_pos + 1..];
            let (exp_str, f_suffix) = match exp_part.strip_suffix('f') {
                Some(s) => (s, true),
                None => (exp_part, false),
            };
            let value = parse_hex_float(sig, exp_str)?;
            return Some((value, false, f_suffix));
        }
        // Hex literal without `p`/`P`: a trailing `f` is hex digit 0xf, never an f32 suffix.
        let is_int = !hex.contains('.');
        let value = parse_hex_float(hex, "0")?;
        return Some((value, is_int, false));
    }

    let (num, f_suffix) = match raw.strip_suffix('f') {
        Some(s) => (s, true),
        None => (raw, false),
    };
    if !num
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_digit() || b == b'.')
    {
        return None;
    }
    let is_int = !f_suffix && !num.contains(['.', 'e', 'E']);
    if is_int && !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: f64 = num.parse().ok()?;
    Some((value, is_int, f_suffix))
}

fn parse_hex_float(sig: &str, exp_str: &str) -> Option<f64> {
    let (int_part, frac_part) = match sig.split_once('.') {
        Some((a, b)) if !b.contains('.') => (a, b),
        Some(_) => return None,
        None => (sig, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.bytes().all(|b| b.is_ascii_hexdigit())
        || !frac_part.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let exp_digits = exp_str
        .strip_prefix('+')
        .or_else(|| exp_str.strip_prefix('-'))
        .unwrap_or(exp_str);
    if exp_digits.is_empty() || !exp_digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let exp: i32 = match exp_str.parse::<i32>() {
        Ok(e) => e,
        Err(_) if exp_str.starts_with('-') => i32::MIN / 2,
        Err(_) => i32::MAX / 2,
    };

    let mut mantissa = 0u64;
    let mut sig_digits = 0u32;
    let mut exp_adjust = 0i32;
    for b in int_part.bytes() {
        let digit = hex_digit(b) as u64;
        if sig_digits == 0 && digit == 0 {
            continue;
        }
        if sig_digits < 15 {
            mantissa = (mantissa << 4) | digit;
            sig_digits += 1;
        } else {
            exp_adjust = exp_adjust.saturating_add(4);
        }
    }
    for b in frac_part.bytes() {
        let digit = hex_digit(b) as u64;
        if sig_digits == 0 && digit == 0 {
            exp_adjust = exp_adjust.saturating_sub(4);
            continue;
        }
        if sig_digits < 15 {
            mantissa = (mantissa << 4) | digit;
            sig_digits += 1;
            exp_adjust = exp_adjust.saturating_sub(4);
        }
    }
    if mantissa == 0 {
        return Some(0.0);
    }
    let total_exp = exp.saturating_add(exp_adjust);
    // `1 <= mantissa < 2^60`, so `total_exp > 16` guarantees `value >= 2^17 > 65504.0`
    // and `total_exp < -60` guarantees `value < 1.0`, avoiding `powi` overflow/underflow.
    if total_exp > 16 {
        return Some(f64::INFINITY);
    }
    if total_exp < -60 {
        return Some(0.0);
    }
    Some((mantissa as f64) * 2f64.powi(total_exp))
}

fn hex_digit(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => unreachable!(),
    }
}
