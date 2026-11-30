//! A route's sides (LLP 1123 D3, D4). Backgrounds and pictures reach the
//! display's edges; text and controls stay inside the safe area. Beside an
//! iPhone Duo's side bar, or with a phone on its side, the safe area is
//! inset on the left or the right, where a route written on an upright
//! phone has only ever had zero.
//!
//! `lower-safe-area-unpadded`: a content owner turns its clearance of a
//! side off with `-exact-safe-area` and nothing in it reads that side's
//! inset, so its text and controls are drawn under the bar there. A spacing
//! the compiler cannot read is given the benefit.

use super::{computed, literal};
use crate::LowerError;
use contract_checking::Visit;
use contract_syntax::{Attr, Expr, StyleDecl, TemplatePart};

const SIDES: [&str; 2] = ["left", "right"];

/// The sides, left then right, whose clearance `-exact-safe-area` turns off.
/// `None` when the value is computed.
fn opted_out(attrs: &[Attr]) -> Option<[bool; 2]> {
    if computed(attrs, "-exact-safe-area") {
        return None;
    }
    let value = literal(attrs, "-exact-safe-area").unwrap_or("auto");
    let off = |side: &str| value.split_whitespace().any(|w| w == "none" || w == side);
    Some(SIDES.map(off))
}

/// Warns for a content owner that turns a side's clearance off where
/// nothing in it reads that side's inset. A dialog's or a popover's subtree
/// is the document's.
pub(super) fn unpadded(owner: Visit<'_>, styles: &[StyleDecl], out: &mut Vec<LowerError>) {
    let Some((_, _, attrs)) = owner.element() else {
        return;
    };
    let Some(row) = attrs.iter().rev().find(|a| a.name == "-exact-safe-area") else {
        return;
    };
    let Some(off) = opted_out(attrs).filter(|off| off.contains(&true)) else {
        return;
    };
    let documents = |node: Visit<'_>| {
        node.element().is_some_and(|(tag, _, attrs)| {
            tag == "dialog" || attrs.iter().any(|a| a.name == "popover")
        })
    };
    let rows = owner.subtree().walk_regions_with((), |node, _| {
        let descend = (!documents(node)).then_some(());
        [descend, descend]
    });
    let mut read = [false; 2];
    for (node, ()) in rows {
        let Some((_, _, attrs)) = node.element().filter(|_| !documents(node)) else {
            continue;
        };
        let classes = attrs
            .iter()
            .filter(|a| a.name == "class")
            .filter_map(|a| match &a.value {
                Expr::Ident(name, _) => styles.iter().find(|s| &s.name == name),
                _ => None,
            });
        for row in attrs.iter().chain(classes.flat_map(|s| &s.attrs)) {
            if spacing(&row.name) && unread(&row.value) {
                return;
            }
            texts(&row.value, &mut |text| {
                // A bar beside the route is on its start or its end, whichever side that is.
                let bar = text.contains("bar-inset-");
                read[0] |= bar || text.contains("inset-left");
                read[1] |= bar || text.contains("inset-right");
            });
        }
    }
    let missing: Vec<&str> = (0..2)
        .filter(|&i| off[i] && !read[i])
        .map(|i| SIDES[i])
        .collect();
    if missing.is_empty() {
        return;
    }
    let Expr::Str(value, _) = &row.value else {
        return;
    };
    let (sides, vars) = match missing[..] {
        [side] => (
            format!("{side} side"),
            format!("`var(--exact-safe-area-inset-{side})`"),
        ),
        _ => (
            "left and right sides".into(),
            "`var(--exact-safe-area-inset-left)` or `var(--exact-safe-area-inset-right)`".into(),
        ),
    };
    let side = missing[0];
    out.push(LowerError {
        id: "lower-safe-area-unpadded",
        message: format!("`-exact-safe-area=\"{value}\"` lets this route's content reach the display's {sides}, and nothing in it reads {vars}: beside an iPhone Duo's side bar, or with a phone on its side, its text and controls are drawn under the status bar and the tab bar. Leave backgrounds and pictures at the display's edge and pad the boxes that hold text and controls: `padding-{side}=\"var(--exact-safe-area-inset-{side})\"`"),
        span: row.span,
    });
}

/// Whether a row can inset a box from its container's side.
fn spacing(name: &str) -> bool {
    name.starts_with("padding")
        || name.starts_with("margin")
        || name.starts_with("inset")
        || matches!(name, "left" | "right")
}

/// Whether a value holds no text the compiler can read: a name, a field or
/// a call alone, which may carry an inset from the data or a prop.
fn unread(value: &Expr) -> bool {
    let mut any = false;
    texts(value, &mut |_| any = true);
    !any && !matches!(value, Expr::Number(..))
}

/// Calls `found` with each piece of literal text an expression can yield.
fn texts(e: &Expr, found: &mut impl FnMut(&str)) {
    match e {
        Expr::Str(text, _) => found(text),
        Expr::Template(parts, _) => {
            for part in parts {
                match part {
                    TemplatePart::Text(text) => found(text),
                    TemplatePart::Expr(inner) => texts(inner, found),
                }
            }
        }
        Expr::Ternary(_, a, b, _) => {
            texts(a, found);
            texts(b, found);
        }
        Expr::Match { some, none, .. } => {
            texts(some, found);
            texts(none, found);
        }
        Expr::Let { value, body, .. } => {
            texts(value, found);
            texts(body, found);
        }
        Expr::Typed(inner, ..) => texts(inner, found),
        _ => {}
    }
}
