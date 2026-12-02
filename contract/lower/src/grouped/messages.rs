//! The grouped list's refusals that name an edit (LLP 1116.014 D1, LLP 1116.018).

use super::{is, Stray};
use contract_syntax::{Attr, Expr, Node};

/// LLP 1116.014 D1: the edit that puts a `header` or `footer` where UIKit
/// draws one. Its words may change (`text (on ? "A" : "B")`); what comes and
/// goes is a section, since a section with a `header` is spaced as one.
pub(super) fn stray_message(stray: &Stray) -> String {
    let (tag, place) = (
        &stray.tag,
        if stray.tag == "header" {
            "first"
        } else {
            "last"
        },
    );
    match stray.flow {
        None => format!(
            "move `{tag}` to the section's {place} line: a section's `header` comes first and its `footer` last"
        ),
        Some("for") => format!(
            "move `{tag}` to the section's {place} line, outside `for`: a section has one `{tag}`"
        ),
        Some(flow) => format!(
            "move `{tag}` to the section's {place} line, outside `{flow}`: a {tag} that changes is `text (cond ? \"A\" : \"B\")` in it, and one that comes and goes means two `section`s under `{flow}`"
        ),
    }
}

/// How many texts an `if` / `else if` / `else` chain chooses between, when
/// every arm is one `text` and the chain has an `else`.
fn texts_chosen(node: &Node) -> Option<usize> {
    let Node::When {
        then, otherwise, ..
    } = node
    else {
        return None;
    };
    let arm = |nodes: &[Node]| match nodes {
        [only] if is(only, "text") => Some(1),
        [inner @ Node::When { .. }] => texts_chosen(inner),
        _ => None,
    };
    Some(arm(then)? + arm(otherwise)?)
}

/// LLP 1116.018: the edit for a `header` or `footer` lowering refuses, `None`
/// for one it takes. Either holds one `text`, the string UIKit draws. A
/// `header` may instead hold boxes of its author's (an image beside its
/// text): the list carries those views into UIKit's header, as it carries a
/// custom row's (`Kernel::grouped_list`). A repair told only the rule moved
/// or dropped the status a chain of texts showed; this names the edit that
/// keeps every arm.
pub(super) fn label(tag: &str, children: &[Node]) -> Option<String> {
    let holds = if tag == "header" {
        "one `text`, the words UIKit draws there, or boxes of your own (a `row` of an image and a text)"
    } else {
        "one `text`, the words UIKit draws there"
    };
    match children {
        [only] if is(only, "text") => None,
        [chain @ (Node::When { .. } | Node::Match { .. } | Node::Each { .. })] => {
            Some(match texts_chosen(chain) {
                Some(n) => format!(
                    "write this `{tag}`'s {n} texts as one `text` whose words the same conditions choose, in order: `text (first ? \"A\" : second ? \"B\" : \"C\")` for `if first` / `else if second` / `else`. UIKit draws a section's `{tag}` as one string"
                ),
                None if matches!(chain, Node::When { otherwise, .. } if otherwise.is_empty()) => format!(
                    "a `{tag}` shown only while a condition holds is two `section`s under that `if`, the same rows in each and the `{tag}` in one: UIKit draws a section's `{tag}` as one string, and a section with one is spaced differently"
                ),
                None => format!("a section's `{tag}` holds {holds}"),
            })
        }
        [_, ..] if tag == "header" && !children.iter().all(|c| is(c, "text")) => None,
        [] | [_] => Some(format!("a section's `{tag}` holds {holds}")),
        _ => {
            let own = if tag == "header" {
                ", lay them out in a `row` or a `column` of your own"
            } else {
                ""
            };
            Some(format!(
                "a section's `{tag}` holds {holds}: join its texts into one{own}, or move the others into the section's rows"
            ))
        }
    }
}

/// Whether `c` is a `header` or `footer` lowering folds into one text
/// ([`fold_label`]) when it labels a grouped list's section: the design
/// server's write check leaves its rows to the build (`theme::scan`).
pub(crate) fn folds(c: &Node) -> bool {
    matches!(c, Node::Element { tag, .. } if tag == "header" || tag == "footer")
        && fold_label(c).is_some()
}

/// LLP 1116.017 D3: a `header` or `footer` whose one child is an `if` /
/// `else if` / `else` chain, every arm one `text` with the same literal
/// attributes, is that one `text` with its words chosen by the same
/// conditions in order. A `match` among them is read as an `if` is, its
/// words chosen by a `match` expression. `None` leaves the label to its
/// refusal. A `text` that carries a tab panel's arm is not folded away:
/// the arm would go with it.
pub(super) fn fold_label(label: &Node) -> Option<Node> {
    let Node::Element {
        tag,
        positional,
        attrs,
        children,
        span,
        instance,
        place,
        panel,
    } = label
    else {
        return None;
    };
    let [chain] = children.as_slice() else {
        return None;
    };
    let (words, text_attrs, text_span) = fold(chain)?;
    Some(Node::Element {
        tag: tag.clone(),
        positional: positional.clone(),
        attrs: attrs.clone(),
        children: vec![Node::Element {
            tag: "text".into(),
            positional: vec![words],
            attrs: text_attrs,
            children: Vec::new(),
            span: text_span,
            instance: *instance,
            place: None,
            panel: None,
        }],
        span: *span,
        instance: *instance,
        place: *place,
        panel: *panel,
    })
}

/// The chain's words as one expression, with the attributes every arm shares.
fn fold(node: &Node) -> Option<(Expr, Vec<Attr>, contract_syntax::Span)> {
    let arm = |nodes: &[Node]| -> Option<(Expr, Vec<Attr>, contract_syntax::Span)> {
        match nodes {
            [Node::Element {
                tag,
                positional,
                attrs,
                children,
                span,
                panel: None,
                ..
            }] if tag == "text" && positional.len() == 1 && children.is_empty() => {
                Some((positional[0].clone(), attrs.clone(), *span))
            }
            [inner @ (Node::When { .. } | Node::Match { .. })] => fold(inner),
            _ => None,
        }
    };
    let [first, second] = match node {
        Node::When { .. } | Node::Match { .. } => node.child_lists(),
        _ => return None,
    };
    let (yes, yes_attrs, at) = arm(first)?;
    let (no, no_attrs, _) = arm(second)?;
    if !same_literals(&yes_attrs, &no_attrs) {
        return None;
    }
    let (yes, no) = (Box::new(yes), Box::new(no));
    // A `match`'s words are a `match` expression, its arm's name bound in
    // the `some` words as in the `some` arm.
    let words = match node {
        Node::Match {
            subject,
            some: (var, _),
            span,
            ..
        } => Expr::Match {
            subject: Box::new(subject.clone()),
            var: var.clone(),
            some: yes,
            none: no,
            span: *span,
        },
        Node::When { cond, span, .. } => Expr::Ternary(Box::new(cond.clone()), yes, no, *span),
        _ => return None,
    };
    Some((words, yes_attrs, at))
}

/// Whether two arms' attributes are the same names with the same literal
/// values, so the one text can carry them.
fn same_literals(a: &[Attr], b: &[Attr]) -> bool {
    let literal = |e: &Expr| match e {
        Expr::Str(s, _) => Some(format!("s{s}")),
        Expr::Number(n, _) => Some(format!("n{n}")),
        Expr::Bool(v, _) => Some(format!("b{v}")),
        _ => None,
    };
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name
                && literal(&x.value).is_some()
                && literal(&x.value) == literal(&y.value)
        })
}
