//! `-exact-control-size` eligibility and devolved-field enforcement
//! (LLP 1069.011.001 D8, LLP 1104 D3, LLP 1139 D2/D6).

use crate::LowerError;
use contract_syntax::{Attr, Expr, Span};
use std::collections::{BTreeMap, BTreeSet};

/// Class-branch context for checking `-exact-control-size` and `-exact-corner-style`
/// against `appearance` on each reachable arm of a conditional `class=`.
pub(crate) struct ClassBranches<'a> {
    raw_attrs: &'a [Attr],
    class_spans: &'a BTreeSet<Span>,
    styles: &'a BTreeMap<String, Vec<Attr>>,
}

impl<'a> ClassBranches<'a> {
    pub(crate) fn new(
        raw_attrs: &'a [Attr],
        class_spans: &'a BTreeSet<Span>,
        styles: &'a BTreeMap<String, Vec<Attr>>,
    ) -> Self {
        Self {
            raw_attrs,
            class_spans,
            styles,
        }
    }
}

/// Run `check` over each reachable class branch of `expanded` in cascade order
/// (`sheet` + branch style rows + element's own rows + synthetic `added` rows).
/// Without a multi-arm `class=`, calls `check` once with `expanded`.
pub(crate) fn each_branch(
    expanded: &[Attr],
    branches: &ClassBranches<'_>,
    mut check: impl FnMut(&[&Attr]) -> Result<(), LowerError>,
) -> Result<(), LowerError> {
    let Some(class_attr) = branches.raw_attrs.iter().find(|a| a.name == "class") else {
        let all: Vec<&Attr> = expanded.iter().collect();
        return check(&all);
    };
    let folded = contract_syntax::class::fold_expr(&class_attr.value);
    if !matches!(folded, Expr::Ternary(..)) {
        let all: Vec<&Attr> = expanded.iter().collect();
        return check(&all);
    }
    let leaves = contract_syntax::class::leaves(&folded).expect("validated class tree");
    debug_assert!(leaves.len() <= contract_syntax::class::MAX_CLASS_LEAVES);
    let mut unique: Vec<Option<&str>> = Vec::with_capacity(leaves.len());
    for leaf in leaves {
        let key = match leaf {
            contract_syntax::class::ClassLeaf::Style(name, _) => Some(name),
            contract_syntax::class::ClassLeaf::None(_) => None,
        };
        if !unique.contains(&key) {
            unique.push(key);
        }
    }
    let own_sets = |name: &str| {
        branches
            .raw_attrs
            .iter()
            .any(|a| a.name != "class" && a.name == name)
    };
    let sheet_len = expanded.iter().take_while(|a| !a.written).count();
    let sheet = &expanded[..sheet_len];
    let tail: Vec<&Attr> = expanded[sheet_len..]
        .iter()
        .filter(|a| !(a.written && branches.class_spans.contains(&a.span)))
        .collect();
    let mut branch = Vec::with_capacity(expanded.len());
    for key in unique {
        branch.clear();
        branch.extend(sheet.iter());
        if let Some(name) = key {
            if let Some(style_attrs) = branches.styles.get(name) {
                branch.extend(style_attrs.iter().filter(|s| {
                    !own_sets(&s.name) && contract_syntax::media::media_of(&s.name).is_none()
                }));
            }
        }
        branch.extend(tail.iter().copied());
        check(&branch)?;
    }
    Ok(())
}

fn eval_bool_in(cond: &Expr, lets: &[(&str, &Expr)]) -> Option<bool> {
    if lets.is_empty() {
        return contract_syntax::class::eval_const_bool(cond);
    }
    let wrapped = lets
        .iter()
        .rev()
        .fold(cond.clone(), |body, &(name, value)| {
            let span = body.span();
            Expr::Let {
                name: name.to_string(),
                value: Box::new(value.clone()),
                body: Box::new(body),
                span,
            }
        });
    contract_syntax::class::eval_const_bool(&wrapped)
}

/// Whether `match subject` statically takes its `none` arm (`Some(true)`),
/// its `some` arm (`Some(false)`), or either (`None`).
fn match_subject_is_none(subject: &Expr, lets: &[(&str, &Expr)]) -> Option<bool> {
    match subject {
        Expr::None(_) => Some(true),
        Expr::Some(..) => Some(false),
        Expr::Typed(inner, _, _) => match_subject_is_none(inner, lets),
        Expr::Ident(name, _) => lets
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (k, _))| k == name)
            .and_then(|(idx, (_, bound))| match_subject_is_none(bound, &lets[..idx])),
        Expr::Let {
            name, value, body, ..
        } => {
            let mut next = lets.to_vec();
            next.push((name.as_str(), value.as_ref()));
            match_subject_is_none(body, &next)
        }
        Expr::Ternary(cond, yes, no, _) => match eval_bool_in(cond, lets) {
            Some(true) => match_subject_is_none(yes, lets),
            Some(false) => match_subject_is_none(no, lets),
            None => None,
        },
        _ => None,
    }
}

/// Whether an authored `appearance` expression can evaluate to `"none"`.
/// Folds pure constant conditions so unreachable arms do not reject a native
/// control, and fails closed on any non-literal expression (state, derive, prop)
/// so `-exact-control-size` requires a provably native appearance.
fn appearance_may_be_none(value: &Expr, lets: &[(&str, &Expr)]) -> bool {
    match value {
        Expr::None(_) => false,
        Expr::Str(v, _) => v.eq_ignore_ascii_case("none"),
        Expr::Ternary(cond, yes, no, _) => match eval_bool_in(cond, lets) {
            Some(true) => appearance_may_be_none(yes, lets),
            Some(false) => appearance_may_be_none(no, lets),
            None => appearance_may_be_none(yes, lets) || appearance_may_be_none(no, lets),
        },
        Expr::Match {
            subject,
            some: yes,
            none: no,
            ..
        } => match match_subject_is_none(subject, lets) {
            Some(true) => appearance_may_be_none(no, lets),
            Some(false) => appearance_may_be_none(yes, lets),
            None => appearance_may_be_none(yes, lets) || appearance_may_be_none(no, lets),
        },
        Expr::Let {
            name, value, body, ..
        } => {
            let mut next = lets.to_vec();
            next.push((name.as_str(), value.as_ref()));
            appearance_may_be_none(body, &next)
        }
        Expr::Ident(name, _) => lets
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (k, _))| k == name)
            .is_none_or(|(idx, (_, bound))| appearance_may_be_none(bound, &lets[..idx])),
        Expr::Typed(body, _, _) => appearance_may_be_none(body, lets),
        _ => true,
    }
}

/// Whether `value` has a reachable absent (`none`) arm that leaves an earlier row active.
fn expr_may_be_absent(value: &Expr, lets: &[(&str, &Expr)]) -> bool {
    match value {
        Expr::None(_) => true,
        Expr::Ternary(cond, yes, no, _) => match eval_bool_in(cond, lets) {
            Some(true) => expr_may_be_absent(yes, lets),
            Some(false) => expr_may_be_absent(no, lets),
            None => expr_may_be_absent(yes, lets) || expr_may_be_absent(no, lets),
        },
        Expr::Match {
            subject,
            some: yes,
            none: no,
            ..
        } => match match_subject_is_none(subject, lets) {
            Some(true) => expr_may_be_absent(no, lets),
            Some(false) => expr_may_be_absent(yes, lets),
            None => expr_may_be_absent(yes, lets) || expr_may_be_absent(no, lets),
        },
        Expr::Let {
            name, value, body, ..
        } => {
            let mut next = lets.to_vec();
            next.push((name.as_str(), value.as_ref()));
            expr_may_be_absent(body, &next)
        }
        Expr::Ident(name, _) => lets
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (k, _))| k == name)
            .is_some_and(|(idx, (_, bound))| expr_may_be_absent(bound, &lets[..idx])),
        Expr::Typed(body, _, _) => expr_may_be_absent(body, lets),
        _ => false,
    }
}

/// Whether the effective `appearance` across `attrs` (in cascade order) can be `"none"`.
pub(crate) fn appearance_may_be_none_in<'a>(attrs: impl IntoIterator<Item = &'a Attr>) -> bool {
    let mut may_be_none = false;
    for a in attrs {
        if a.name == "appearance" {
            may_be_none = appearance_may_be_none(&a.value, &[])
                || (may_be_none && expr_may_be_absent(&a.value, &[]));
        }
    }
    may_be_none
}

/// Whether a written control-style value (`-exact-control-size` or `-exact-corner-style`)
/// has a reachable active (non-`none`, non-clear) value.
fn control_row_may_be_set(value: &Expr, lets: &[(&str, &Expr)]) -> bool {
    match value {
        Expr::None(_) => false,
        Expr::Str(v, _) => {
            let trimmed = v.trim();
            !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("unset")
        }
        Expr::Ternary(cond, yes, no, _) => match eval_bool_in(cond, lets) {
            Some(true) => control_row_may_be_set(yes, lets),
            Some(false) => control_row_may_be_set(no, lets),
            None => control_row_may_be_set(yes, lets) || control_row_may_be_set(no, lets),
        },
        Expr::Match {
            subject,
            some: yes,
            none: no,
            ..
        } => match match_subject_is_none(subject, lets) {
            Some(true) => control_row_may_be_set(no, lets),
            Some(false) => control_row_may_be_set(yes, lets),
            None => control_row_may_be_set(yes, lets) || control_row_may_be_set(no, lets),
        },
        Expr::Let {
            name, value, body, ..
        } => {
            let mut next = lets.to_vec();
            next.push((name.as_str(), value.as_ref()));
            control_row_may_be_set(body, &next)
        }
        Expr::Ident(name, _) => lets
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (k, _))| k == name)
            .is_none_or(|(idx, (_, bound))| control_row_may_be_set(bound, &lets[..idx])),
        Expr::Typed(body, _, _) => control_row_may_be_set(body, lets),
        _ => true,
    }
}

/// The last written declaration of `name` that remains effectively active across
/// `attrs` in cascade order, returning `None` when no declaration sets an active
/// value or a later guaranteed clear (`"unset"` / `""`) cancels earlier ones.
pub(crate) fn effective_control_row<'a>(
    attrs: impl IntoIterator<Item = &'a Attr>,
    name: &str,
) -> Option<&'a Attr> {
    let mut active = None;
    for a in attrs {
        if a.written && a.name == name {
            if control_row_may_be_set(&a.value, &[]) {
                active = Some(a);
            } else if !expr_may_be_absent(&a.value, &[]) {
                active = None;
            }
        }
    }
    active
}

/// Resolved HTML `input` type classification shared by field appearance
/// (`fields.rs`), control-size eligibility (`controls/size.rs`), and
/// devolved-field / `@media` checks (`media_rules.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolvedInputType {
    /// Absent `type`, a text-field literal, or a runtime choice whose reachable
    /// arms are all text-field literals (native `TextInput`).
    TextField,
    /// A single resolved non-text control type that admits `-exact-control-size`
    /// (`checkbox`, `radio`, `file`, `range`, `date`, `time`, `datetime-local`, `color`).
    OtherAdmitted,
    /// A resolved bare/unsupported type (`week`, `month`, `hidden`, or a runtime
    /// choice mixing a non-text type).
    Unsupported,
    /// Depends on an unresolved expression (e.g. a component prop before substitution).
    Deferred,
}

fn resolve_input_type_expr(
    value: &Expr,
    in_choice: bool,
    lets: &[(&str, &Expr)],
) -> ResolvedInputType {
    match value {
        Expr::Str(kind, span) => {
            if crate::fields::is_text_type(kind) {
                ResolvedInputType::TextField
            } else if !in_choice {
                let probe = Attr {
                    name: "type".into(),
                    value: Expr::Str(kind.clone(), *span),
                    span: *span,
                    written: true,
                };
                if kind.eq_ignore_ascii_case("color")
                    || contract_syntax::input_control("input", std::slice::from_ref(&probe))
                        .is_some()
                {
                    ResolvedInputType::OtherAdmitted
                } else {
                    ResolvedInputType::Unsupported
                }
            } else {
                ResolvedInputType::Unsupported
            }
        }
        Expr::Ternary(cond, a, b, _) => match eval_bool_in(cond, lets) {
            Some(true) => resolve_input_type_expr(a, in_choice, lets),
            Some(false) => resolve_input_type_expr(b, in_choice, lets),
            None => match (
                resolve_input_type_expr(a, true, lets),
                resolve_input_type_expr(b, true, lets),
            ) {
                (ResolvedInputType::TextField, ResolvedInputType::TextField) => {
                    ResolvedInputType::TextField
                }
                (ResolvedInputType::Unsupported, _) | (_, ResolvedInputType::Unsupported) => {
                    ResolvedInputType::Unsupported
                }
                _ => ResolvedInputType::Deferred,
            },
        },
        Expr::Let {
            name, value, body, ..
        } => {
            let mut next = lets.to_vec();
            next.push((name.as_str(), value.as_ref()));
            resolve_input_type_expr(body, in_choice, &next)
        }
        Expr::Ident(name, _) => lets
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (k, _))| k == name)
            .map_or(ResolvedInputType::Deferred, |(idx, (_, bound))| {
                resolve_input_type_expr(bound, in_choice, &lets[..idx])
            }),
        Expr::Typed(body, _, _) => resolve_input_type_expr(body, in_choice, lets),
        _ => ResolvedInputType::Deferred,
    }
}

/// Resolve an `input`'s merged `type` attribute once, folding pure constant
/// conditions, for both field appearance and `-exact-control-size` eligibility.
pub(crate) fn resolve_input_type<'a>(
    attrs: impl IntoIterator<Item = &'a Attr>,
) -> ResolvedInputType {
    match attrs.into_iter().filter(|a| a.name == "type").last() {
        None => ResolvedInputType::TextField,
        Some(a) => resolve_input_type_expr(&a.value, false, &[]),
    }
}

/// Static eligibility of a control tag and its `type`/`role` attributes for
/// `-exact-control-size`. `Deferred` means an `input`'s `type` depends on a
/// non-literal expression (e.g. a component prop before substitution) and must
/// be checked once instance lowering resolves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlSizeSupport {
    Admitted,
    Refused,
    Deferred,
}

/// Whether `tag` (with its HTML `type` / `role` attributes) is a control kind
/// that supports `-exact-control-size` when native (LLP 1069.011.001 D8,
/// LLP 1104 D3, LLP 1139 D2/D6). Checks native control tags before the
/// segmented-container role exception so `textarea`, `progress`, and unsupported
/// `input` types cannot bypass refusal with `role="tablist"` or `"radiogroup"`.
pub(crate) fn tag_control_size_support<'a>(
    tag: &str,
    attrs: impl IntoIterator<Item = &'a Attr> + Clone,
    native_button: bool,
) -> ControlSizeSupport {
    let admitted = match tag {
        "button" => native_button,
        "select" => true,
        "input" => {
            return match resolve_input_type(attrs) {
                ResolvedInputType::TextField | ResolvedInputType::OtherAdmitted => {
                    ControlSizeSupport::Admitted
                }
                ResolvedInputType::Unsupported => ControlSizeSupport::Refused,
                ResolvedInputType::Deferred => ControlSizeSupport::Deferred,
            };
        }
        "textarea" | "progress" => false,
        _ => attrs
            .into_iter()
            .filter(|a| a.name == "role")
            .last()
            .is_some_and(
                |a| matches!(&a.value, Expr::Str(v, _) if v == "tablist" || v == "radiogroup"),
            ),
    };
    if admitted {
        ControlSizeSupport::Admitted
    } else {
        ControlSizeSupport::Refused
    }
}

/// Whether `tag` (with its resolved `type` / `role` attributes) admits
/// `-exact-control-size` when native. Treats unresolved `Deferred` types as false.
pub(crate) fn tag_admits_control_size<'a>(
    tag: &str,
    attrs: impl IntoIterator<Item = &'a Attr> + Clone,
    native_button: bool,
) -> bool {
    tag_control_size_support(tag, attrs, native_button) == ControlSizeSupport::Admitted
}

/// Whether `tag` with merged `attrs` admits `-exact-control-size` (LLP 1069.011.001 D8,
/// LLP 1104 D3, LLP 1139 D2/D6): an eligible control kind with a provably native
/// appearance. Devolved text fields are enforced from `field_appearance` in `nodes.rs`.
pub(crate) fn admits_control_size<'a>(
    tag: &str,
    attrs: impl IntoIterator<Item = &'a Attr> + Clone,
    native_button: bool,
) -> bool {
    !appearance_may_be_none_in(attrs.clone()) && tag_admits_control_size(tag, attrs, native_button)
}

pub(crate) fn button_style_attr_error(name: &str, span: Span) -> LowerError {
    let owners = match name {
        "-exact-control-size" => "a native button (`button appearance=\"auto\"`), a native `select` or single-line `input`, or a segmented control (`role=\"tablist\"` or `role=\"radiogroup\"`)",
        _ => "a native button: `button appearance=\"auto\"`",
    };
    LowerError {
        id: "lower-button-style-attr",
        message: format!("`{name}` belongs to {owners}"),
        span,
    }
}

/// Refuse written `-exact-control-size` on a text `input` that `field_appearance`
/// devolved to a bare box (including via folded `:disabled`/`:checked` paint rows).
pub(crate) fn check_devolved_control_size(
    tag: &str,
    attrs: &[Attr],
    media: &[crate::media_rules::MediaBlock],
    native_font: Option<bool>,
) -> Result<(), LowerError> {
    if tag == "input" && crate::fields::is_text_input(attrs) && native_font == Some(false) {
        if let Some(a) = attrs
            .iter()
            .chain(media.iter().flat_map(|b| &b.attrs))
            .find(|a| a.written && a.name == "-exact-control-size")
        {
            return Err(button_style_attr_error(&a.name, a.span));
        }
    }
    Ok(())
}
