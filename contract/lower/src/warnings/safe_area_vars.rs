//! CSS `var(--name[, fallback])` and shorthand-expression extraction for
//! [`super::safe_area_readers`].

use crate::platform_reach::{PlatformGuards, ALL_PLATFORMS};
use contract_syntax::{Expr, Span, TemplatePart};
use exact_kernel::style::sides as box_sides;

/// Parsed CSS `var(--name[, fallback])` call, with the host-reach mask where it evaluates.
#[derive(Clone)]
pub(super) struct VarCall {
    pub(super) name: String,
    pub(super) fallback: Option<String>,
    pub(super) reach: u16,
}

/// Host-reach mask and authored platform guards at the current expression site.
#[derive(Clone, Copy)]
pub(super) struct VarReach<'a> {
    pub(super) reach: u16,
    pub(super) guards: &'a PlatformGuards,
}

impl<'a> VarReach<'a> {
    pub(super) fn narrow(self, mask: u16) -> Self {
        Self {
            reach: self.reach & mask,
            ..self
        }
    }

    fn split(self, span: Span) -> (Self, Self) {
        let (yes, no) = self.guards.guard_for(span);
        (self.narrow(yes), self.narrow(no))
    }
}

pub(super) fn split_four_calls(expr: &Expr, ctx: VarReach<'_>) -> [Vec<VarCall>; 4] {
    let mut out: [Vec<VarCall>; 4] = Default::default();
    collect_side_calls(expr, ctx, &mut out);
    out
}

pub(super) fn split_two_calls(expr: &Expr, ctx: VarReach<'_>) -> [Vec<VarCall>; 2] {
    let mut out: [Vec<VarCall>; 2] = Default::default();
    collect_side_calls(expr, ctx, &mut out);
    out
}

fn collect_side_calls<const N: usize>(expr: &Expr, ctx: VarReach<'_>, out: &mut [Vec<VarCall>; N]) {
    debug_assert!(N == 2 || N == 4);
    match expr {
        Expr::Str(text, _) => {
            let parts = box_sides::values(text);
            if parts.is_empty() {
                return;
            }
            let count = parts.len().min(N);
            for (i, slot) in out.iter_mut().enumerate() {
                slot.extend(parse_vars_at(parts[box_sides::pick(count, i)], ctx.reach));
            }
        }
        Expr::Ternary(_, a, b, span) => {
            let (yes, no) = ctx.split(*span);
            collect_side_calls(a, yes, out);
            collect_side_calls(b, no, out);
        }
        Expr::Match {
            some: a, none: b, ..
        } => {
            collect_side_calls(a, ctx, out);
            collect_side_calls(b, ctx, out);
        }
        Expr::Let { body, .. } | Expr::Typed(body, ..) => collect_side_calls(body, ctx, out),
        Expr::Template(parts, _) => {
            let segs = split_template_segments(parts);
            collect_side_from_segs(&segs, ctx, out);
        }
        Expr::Binary(contract_syntax::BinOp::Add, ..) => {
            let segs = split_concat_segments(expr);
            collect_side_from_segs(&segs, ctx, out);
        }
        _ => {}
    }
}

fn collect_side_from_segs<const N: usize>(
    segs: &[Vec<SegPiece<'_>>],
    ctx: VarReach<'_>,
    out: &mut [Vec<VarCall>; N],
) {
    if segs.is_empty() {
        return;
    }
    if segs.len() == 1 {
        if let [SegPiece::Expr(inner)] = segs[0].as_slice() {
            collect_side_calls(inner, ctx, out);
            return;
        }
    }
    let count = segs.len().min(N);
    for (i, slot) in out.iter_mut().enumerate() {
        seg_calls(&segs[box_sides::pick(count, i)], ctx, slot);
    }
}

enum SegPiece<'a> {
    Text(&'a str),
    Expr(&'a Expr),
}

/// Split a template literal into top-level CSS whitespace-separated segments,
/// preserving embedded `TemplatePart::Expr` holes inside their own segments.
fn split_template_segments(parts: &[TemplatePart]) -> Vec<Vec<SegPiece<'_>>> {
    let mut segs: Vec<Vec<SegPiece<'_>>> = Vec::new();
    let mut cur: Vec<SegPiece<'_>> = Vec::new();
    let mut depth = 0usize;
    push_template_parts(parts, &mut segs, &mut cur, &mut depth);
    if !cur.is_empty() {
        segs.push(cur);
    }
    segs
}

fn split_concat_segments(expr: &Expr) -> Vec<Vec<SegPiece<'_>>> {
    let mut segs: Vec<Vec<SegPiece<'_>>> = Vec::new();
    let mut cur: Vec<SegPiece<'_>> = Vec::new();
    let mut depth = 0usize;
    push_concat_expr(expr, &mut segs, &mut cur, &mut depth);
    if !cur.is_empty() {
        segs.push(cur);
    }
    segs
}

fn push_concat_expr<'a>(
    expr: &'a Expr,
    segs: &mut Vec<Vec<SegPiece<'a>>>,
    cur: &mut Vec<SegPiece<'a>>,
    depth: &mut usize,
) {
    match expr {
        Expr::Binary(contract_syntax::BinOp::Add, a, b, _) => {
            push_concat_expr(a, segs, cur, depth);
            push_concat_expr(b, segs, cur, depth);
        }
        Expr::Str(text, _) => push_text_segments(text, segs, cur, depth),
        Expr::Template(parts, _) => push_template_parts(parts, segs, cur, depth),
        Expr::Let { body, .. } | Expr::Typed(body, ..) => {
            push_concat_expr(body, segs, cur, depth);
        }
        other => cur.push(SegPiece::Expr(other)),
    }
}

fn push_template_parts<'a>(
    parts: &'a [TemplatePart],
    segs: &mut Vec<Vec<SegPiece<'a>>>,
    cur: &mut Vec<SegPiece<'a>>,
    depth: &mut usize,
) {
    for part in parts {
        match part {
            TemplatePart::Expr(e) => cur.push(SegPiece::Expr(e)),
            TemplatePart::Text(text) => push_text_segments(text, segs, cur, depth),
        }
    }
}

fn push_text_segments<'a>(
    text: &'a str,
    segs: &mut Vec<Vec<SegPiece<'a>>>,
    cur: &mut Vec<SegPiece<'a>>,
    depth: &mut usize,
) {
    let mut start = None;
    for (i, c) in text.char_indices() {
        match c {
            '(' => *depth += 1,
            ')' => *depth = depth.saturating_sub(1),
            ' ' | '\t' | '\n' | '\r' | '\u{c}' if *depth == 0 => {
                if let Some(s) = start.take() {
                    cur.push(SegPiece::Text(&text[s..i]));
                }
                if !cur.is_empty() {
                    segs.push(std::mem::take(cur));
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(i);
    }
    if let Some(s) = start {
        cur.push(SegPiece::Text(&text[s..]));
    }
}

fn seg_calls(pieces: &[SegPiece<'_>], ctx: VarReach<'_>, out: &mut Vec<VarCall>) {
    for p in pieces {
        match p {
            SegPiece::Text(t) => out.extend(parse_vars_at(t, ctx.reach)),
            SegPiece::Expr(e) => expr_var_calls(e, ctx, out),
        }
    }
}

pub(super) fn expr_var_calls(expr: &Expr, ctx: VarReach<'_>, out: &mut Vec<VarCall>) {
    match expr {
        Expr::Str(text, _) => out.extend(parse_vars_at(text, ctx.reach)),
        Expr::Template(parts, _) => {
            for p in parts {
                match p {
                    TemplatePart::Text(text) => out.extend(parse_vars_at(text, ctx.reach)),
                    TemplatePart::Expr(inner) => expr_var_calls(inner, ctx, out),
                }
            }
        }
        Expr::Ternary(_, a, b, span) => {
            let (yes, no) = ctx.split(*span);
            expr_var_calls(a, yes, out);
            expr_var_calls(b, no, out);
        }
        Expr::Match {
            some: a, none: b, ..
        } => {
            expr_var_calls(a, ctx, out);
            expr_var_calls(b, ctx, out);
        }
        Expr::Let { body, .. } | Expr::Typed(body, ..) => expr_var_calls(body, ctx, out),
        Expr::Binary(contract_syntax::BinOp::Add, a, b, _) => {
            expr_var_calls(a, ctx, out);
            expr_var_calls(b, ctx, out);
        }
        _ => {}
    }
}

fn skip_ws_and_comments(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if bytes[i..].starts_with(b"/*") {
            i = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| i + 2 + end + 2);
        } else {
            break;
        }
    }
    i
}

/// Find the closing `)` matching the `var(` opened before `start`, skipping
/// quoted strings, `/* ... */` comments, and nested parentheses.
fn find_close_paren(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start;
    let mut depth = 1usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1 + text[i + 1..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| i + 2 + end + 2);
            continue;
        }
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parse top-level CSS `var(--name[, fallback])` calls in `text`, skipping
/// quoted strings and `/* ... */` comments, supporting non-ASCII custom
/// property names and comments inside `var(...)`.
pub(super) fn parse_vars(text: &str) -> Vec<VarCall> {
    parse_vars_at(text, ALL_PLATFORMS)
}

pub(super) fn parse_vars_at(text: &str, reach: u16) -> Vec<VarCall> {
    let ident_prev = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let name_char = |c: char| {
        !c.is_ascii_control()
            && !c.is_whitespace()
            && !matches!(c, '(' | ')' | ',' | ';' | ':' | '"' | '\'' | '/' | '\\')
    };
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1 + text[i + 1..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| i + 2 + end + 2);
            continue;
        }
        let opens = text
            .get(i..i + 4)
            .is_some_and(|s| s.eq_ignore_ascii_case("var("))
            && !text[..i].chars().next_back().is_some_and(ident_prev);
        if !opens {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let after_open = skip_ws_and_comments(text, i + 4);
        let Some(rest) = text[after_open..].strip_prefix("--") else {
            i += 4;
            continue;
        };
        let name_start = text.len() - rest.len();
        let name_end = name_start + rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
        let name = &text[name_start..name_end];
        let tail = skip_ws_and_comments(text, name_end);
        if name.is_empty() {
            i += 4;
            continue;
        }
        match bytes.get(tail) {
            Some(b')') => {
                out.push(VarCall {
                    name: format!("--{name}"),
                    fallback: None,
                    reach,
                });
                i = tail + 1;
            }
            Some(b',') => match find_close_paren(text, tail + 1) {
                Some(end) => {
                    out.push(VarCall {
                        name: format!("--{name}"),
                        fallback: Some(text[tail + 1..end].to_owned()),
                        reach,
                    });
                    i = end + 1;
                }
                None => {
                    out.push(VarCall {
                        name: format!("--{name}"),
                        fallback: Some(text[tail + 1..].to_owned()),
                        reach,
                    });
                    i = bytes.len();
                }
            },
            _ => i += 4,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use contract_syntax::Span;

    #[test]
    fn parse_vars_handles_comments_non_ascii_quotes_and_fallbacks() {
        let calls = parse_vars(
            r#"calc(var(/* a */ --café /* b */, var(--exact-safe-area-inset-top)) + '\é' + "var(--ignored)")"#,
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "--café");
        assert_eq!(
            calls[0].fallback.as_deref().map(str::trim),
            Some("var(--exact-safe-area-inset-top)")
        );
    }

    #[test]
    fn collect_four_calls_ignores_let_binding_value() {
        let span = Span::default();
        let expr = Expr::Let {
            name: "unused".into(),
            value: Box::new(Expr::Str("var(--exact-safe-area-inset-top)".into(), span)),
            body: Box::new(Expr::Str("0px".into(), span)),
            span,
        };
        let guards = PlatformGuards::default();
        let ctx = VarReach {
            reach: ALL_PLATFORMS,
            guards: &guards,
        };
        let mut slots: [Vec<VarCall>; 4] = Default::default();
        collect_side_calls(&expr, ctx, &mut slots);
        assert!(slots.iter().all(Vec::is_empty));
    }

    #[test]
    fn split_four_calls_splits_string_concatenation_sides() {
        let span = Span::default();
        let expr = Expr::Binary(
            contract_syntax::BinOp::Add,
            std::sync::Arc::new(Expr::Str("0px ".into(), span)),
            std::sync::Arc::new(Expr::Str("var(--exact-safe-area-inset-top)".into(), span)),
            span,
        );
        let guards = PlatformGuards::default();
        let ctx = VarReach {
            reach: ALL_PLATFORMS,
            guards: &guards,
        };
        let slots = split_four_calls(&expr, ctx);
        assert!(slots[0].is_empty() && slots[2].is_empty());
        assert_eq!(slots[1].len(), 1);
        assert_eq!(slots[3].len(), 1);
    }
}
