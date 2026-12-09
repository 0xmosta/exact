//! CSS's logical inline sides of `padding`, `margin` and `inset` (CSS Logical
//! Properties 1 §4.2, §4.3; LLP 1001 §1, "Logical inline sides"). A logical
//! name writes its pair's left and right rows, which then hold the inline start
//! and end, and the row that marks the pair so (`style::sides::Pair`); the
//! node's own `direction` places them on every host.

use crate::anatomy::rows_of;
use crate::LowerError;
use contract_syntax::class::{leaves, ClassLeaf};
use contract_syntax::{media::media_of, state::state_of, Attr, BinOp, Expr, TemplatePart};
use exact_kernel::style::sides::{reads_edge, Pair};

/// The pair a logical name writes, if `name`, without its `@media` part, is one.
pub(crate) fn pair(name: &str) -> Option<Pair> {
    let name = media_of(name).map_or(name, |(_, row)| row);
    match name
        .strip_suffix("-start")
        .or_else(|| name.strip_suffix("-end"))
        .unwrap_or(name)
    {
        "padding-inline" => Some(Pair::Padding),
        "margin-inline" => Some(Pair::Margin),
        "inset-inline" => Some(Pair::Inset),
        _ => None,
    }
}

fn property(pair: Pair) -> &'static str {
    match pair {
        Pair::Padding => "padding",
        Pair::Margin => "margin",
        Pair::Inset => "inset",
    }
}

/// The row name of a declaration, without its `@media` part.
fn row_name(a: &Attr) -> &str {
    media_of(&a.name).map_or(a.name.as_str(), |(_, row)| row)
}

/// Whether declaration `a` gives `pair`'s left and right sides values of
/// their own: `padding-left`/`left`, or a four-side shorthand whose right and
/// left differ.
fn physical(a: &Attr, pair: Pair) -> bool {
    let p = property(pair);
    let name = row_name(a);
    if name == p {
        return crate::shorthands::sides(p, &a.value)
            .is_ok_and(|s| s.is_some_and(|s| s[1] != s[3]));
    }
    match pair {
        Pair::Inset => name == "left" || name == "right",
        Pair::Padding | Pair::Margin => name
            .strip_prefix(p)
            .is_some_and(|side| side == "-left" || side == "-right"),
    }
}

/// The most texts a sequence (a template, a `+`) is spelled in whole.
const MOST_SPELLINGS: usize = 64;

/// The texts `e` can spell, one per way its choices go. A `none` arm spells
/// nothing, and a part that is no string the text `constant` folds it to,
/// or `0` where it is computed. A sequence that would spell more than
/// [`MOST_SPELLINGS`] texts spells each of its parts' instead, so a name
/// within one part is still read, and `e` spells at most that many texts
/// for each of its leaves.
fn spell(e: &Expr, constant: &dyn Fn(&Expr) -> Option<String>) -> Vec<String> {
    let sequence = |parts: Vec<Vec<String>>| {
        let whole = (parts.iter()).try_fold(1usize, |n, p| {
            n.checked_mul(p.len()).filter(|n| *n <= MOST_SPELLINGS)
        });
        match whole {
            Some(_) => parts
                .into_iter()
                .fold(vec![String::new()], |texts, pieces| {
                    (texts.iter())
                        .flat_map(|t| pieces.iter().map(move |p| format!("{t}{p}")))
                        .collect()
                }),
            None => parts.concat(),
        }
    };
    match e {
        Expr::Str(s, _) => vec![s.clone()],
        Expr::None(_) => Vec::new(),
        Expr::Ternary(_, yes, no, _)
        | Expr::Match {
            some: yes,
            none: no,
            ..
        } => [spell(yes, constant), spell(no, constant)].concat(),
        // A prop's argument that may be `none` comes typed.
        Expr::Let { body, .. } | Expr::Typed(body, ..) => spell(body, constant),
        Expr::Template(parts, _) => sequence(
            (parts.iter())
                .map(|part| match part {
                    TemplatePart::Text(t) => vec![t.clone()],
                    TemplatePart::Expr(e) => spell(e, constant),
                })
                .collect(),
        ),
        Expr::Binary(BinOp::Add, l, r, _) => sequence(vec![spell(l, constant), spell(r, constant)]),
        _ => vec![constant(e).unwrap_or_else(|| "0".into())],
    }
}

/// Whether an arm of `e` is `none`, which writes no declaration.
fn may_be_none(e: &Expr) -> bool {
    match e {
        Expr::None(_) => true,
        Expr::Ternary(_, yes, no, _)
        | Expr::Match {
            some: yes,
            none: no,
            ..
        } => may_be_none(yes) || may_be_none(no),
        Expr::Let { body, .. } | Expr::Typed(body, ..) => may_be_none(body),
        _ => false,
    }
}

/// Refuses, once for all a component's uses (those `seen` has), the logical
/// sides of one node that it and each style its `class` names (every arm of
/// a choice) write, their `@media` rows included. On one node a pair's left
/// and right are written physically or logically: a physical declaration
/// stands beside a logical one only where it gives left and right one value
/// (`padding` with one, two or three values), since CSS's answer is then the
/// same in both directions; with any other, which of the two wins would
/// depend on it. Where both write a side, the later wins, so it may not be
/// `none`: CSS would give the side the earlier one's value, which the plan,
/// keeping one binding a side, cannot. A logical side whose value names an
/// edge's inset (`sides::reads_edge`) in a text the build can spell, its
/// constants folded (`constant`), is refused too: that inset is the edge's
/// in either direction. A computed string is placed where CSS places it.
pub(crate) fn refuse<'s>(
    attrs: &[Attr],
    style: &dyn Fn(&str) -> Option<&'s [Attr]>,
    constant: &dyn Fn(&Expr) -> Option<String>,
    seen: &[LowerError],
) -> Vec<LowerError> {
    let class = attrs.iter().find(|a| a.name == "class");
    let styles = class
        .and_then(|c| leaves(&c.value).ok())
        .unwrap_or_default();
    let classes = styles.iter().filter_map(|leaf| match leaf {
        ClassLeaf::Style(name, _) => style(name),
        ClassLeaf::None(_) => None,
    });
    let all: Vec<&Attr> = classes
        .flatten()
        .chain(attrs.iter().filter(|a| a.name != "class"))
        // A state part lays nothing out (`states`), and says so itself.
        .filter(|a| a.written && state_of(&a.name).is_none())
        .collect();
    let mut out = Vec::new();
    for (a, p) in all.iter().filter_map(|a| Some((a, pair(&a.name)?))) {
        if spell(&a.value, constant).iter().any(|t| reads_edge(t)) {
            let name = row_name(a);
            let target = match p {
                Pair::Inset => "offsets, `left` or `right`".into(),
                _ => {
                    let side = property(p);
                    format!("pads, `{side}-left` or `{side}-right`")
                }
            };
            out.push(LowerError {
                id: "lower-logical-sides",
                message: format!("`{name}` reads an edge's inset, which is that edge's in either direction: write it on the physical side it {target}"),
                span: a.span,
            });
        }
    }
    for p in Pair::ALL
        .into_iter()
        .filter(|p| all.iter().any(|a| pair(&a.name) == Some(*p)))
    {
        let [left, right, _] = p.rows();
        // A `@media` row is a binding of its own, which no other replaces.
        let sides = |a: &Attr| match media_of(&a.name) {
            Some(_) => Vec::new(),
            None => rows_of(a)
                .into_iter()
                .filter(|r| [left, right].contains(r))
                .collect(),
        };
        for (at, a) in all.iter().enumerate() {
            if !may_be_none(&a.value) {
                continue;
            }
            let shared = sides(a);
            if let Some(earlier) =
                (all[..at].iter().rev()).find(|e| sides(e).iter().any(|r| shared.contains(r)))
            {
                let (name, before) = (row_name(a), row_name(earlier));
                out.push(LowerError {
                    id: "lower-logical-sides",
                    message: format!("`{name}` may be `none` and comes after `{before}`, which writes the same side. Where it is `none`, CSS gives that side `{before}`'s value, which a node with a logical side cannot carry: write that value in place of `none`"),
                    span: a.span,
                });
            }
        }
    }
    for p in Pair::ALL {
        let logical = all.iter().position(|a| pair(&a.name) == Some(p));
        let (Some(l), Some(s)) = (logical, all.iter().position(|a| physical(a, p))) else {
            continue;
        };
        let (phys, logic, name) = (row_name(all[s]), row_name(all[l]), property(p));
        let repair = if phys == "left" || phys.ends_with("-left") {
            format!("`{name}-inline-start` for `{phys}`")
        } else if phys == "right" || phys.ends_with("-right") {
            format!("`{name}-inline-end` for `{phys}`")
        } else if p == Pair::Inset {
            "`top`, `bottom` and `inset-inline` for `inset`".into()
        } else {
            format!("`{name}-top`, `{name}-bottom` and `{name}-inline` for `{name}`")
        };
        let section = if p == Pair::Inset { "§4.3" } else { "§4.2" };
        out.push(LowerError {
            id: "lower-logical-sides",
            message: format!("`{phys}` and `{logic}` on one node: its left and right {name} are written either physically or logically, since which of the two wins would depend on the direction (CSS Logical Properties 1 {section}); write {repair}, which says the same left to right and follows the direction right to left"),
            span: all[l.max(s)].span,
        });
    }
    let mut new: Vec<LowerError> = Vec::new();
    for e in out {
        if !seen
            .iter()
            .chain(&new)
            .any(|x| x.id == e.id && x.span == e.span)
        {
            new.push(e);
        }
    }
    new
}
