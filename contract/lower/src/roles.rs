//! Literal role results checked against the schema (LLP 1166.002 D3).
use crate::{err, spelling, LowerError, Lowerer, Profile};
use contract_syntax::{Attr, Expr, Span};
use exact_kernel::{props::ARIA_SET_NATIVE_REFUSAL, PropId, ARIA_ROLES};
use std::collections::BTreeMap;

/// Pre-expansion `(in_virtualized_list, has_literal_option_role, literal_value_error)` by attr span.
pub(crate) type AuthoredSetNumbers = BTreeMap<Span, (bool, bool, Option<LowerError>)>;

fn set_numbers(checked: &contract_types::Checked<'_>) -> AuthoredSetNumbers {
    let checking = contract_checking::Checking::new(checked);
    let scope = Default::default();
    let ctx = crate::keyframes::Context::new(&checked.file.fns, &scope, &checked.types.shapes);
    let mut map = AuthoredSetNumbers::new();
    let fold = |e: &Expr, s| ctx.template_constant(e, s);
    for i in 0..checked.file.components.len() {
        for (_, _, attrs) in checking.authored(i).walk().filter_map(|v| v.element()) {
            let role = attrs.iter().rev().find(|r| r.name == "role");
            let opt = role.is_some_and(|r| matches!(&r.value, Expr::Str(s, _) if s == "option"));
            for a in attrs {
                if let Some(crate::tags::AttrTarget::Prop(p)) = crate::tags::attr(&a.name) {
                    if p.aria_set_number().is_some() {
                        let mut one = std::borrow::Cow::Borrowed(std::slice::from_ref(a));
                        super::values::fold_attr_templates(&mut one, &fold);
                        let err = check_set_number_value(p, &one[0]).err();
                        map.insert(a.span, (false, opt, err));
                    }
                }
            }
        }
    }
    let is_v = |a: &Attr| a.name == "virtualized" && matches!(a.value, Expr::Bool(true, _));
    for (v, virt) in checking.expanded().walk_with(Vec::new(), |v, in_v| {
        let mut next = in_v.clone();
        let list = matches!(v.element(), Some(("list", _, a)) if a.iter().any(is_v));
        next.extend(v.instance().filter(|_| list));
        next
    }) {
        if let (Some((_, _, attrs)), Some(i)) = (v.element(), v.instance()) {
            for a in attrs.iter().filter(|_| virt.contains(&i)) {
                map.entry(a.span).and_modify(|e| e.0 = true);
            }
        }
    }
    map
}

pub(crate) fn check_set_number_value(prop: PropId, attr: &Attr) -> Result<(), LowerError> {
    let Some((name, min)) = prop.aria_set_number() else {
        return Ok(());
    };
    let (max, range) = (i32::MAX, f64::from(min)..=f64::from(i32::MAX));
    for v in contract_checking::value_leaves(&attr.value) {
        let at = [v.span(), attr.span][usize::from(std::ptr::eq(v, &attr.value))];
        if let Some(n) = super::values::numeric_literal(v) {
            if !n.is_finite() || n.fract() != 0.0 || !range.contains(&n) {
                let msg = format!("`{name}` takes a whole number from {min} to {max}; given {n}");
                return err("lower-attr-value", msg, at);
            }
        } else if let Some(ty) = match v {
            Expr::Str(..) | Expr::Template(..) => Some("string"),
            Expr::Bool(..) => Some("bool"),
            Expr::None(..) | Expr::Some(..) => Some("option"),
            Expr::List(..) => Some("list"),
            _ => None,
        } {
            let msg = format!("`{name}` takes a whole number; this expression is `{ty}`");
            return err("lower-attr-type", msg, at);
        }
    }
    Ok(())
}

pub(crate) fn check_set_number(l: &Lowerer<'_>, p: PropId, a: &Attr) -> Result<(), LowerError> {
    let Some((name, _)) = p.aria_set_number() else {
        return Ok(());
    };
    let map = l.set_numbers.get_or_init(|| set_numbers(l.checked));
    let Some(&(virt, opt, ref val_err)) = map.get(&a.span) else {
        debug_assert!(l.errors.iter().any(|e| e.span == a.span));
        return Ok(());
    };
    let (id, msg) = match l.profile {
        Profile::Terminal => ("lower-set-position-host", format!("`{name}` is refused on terminal: {ARIA_SET_NATIVE_REFUSAL}")),
        Profile::Watch => ("lower-set-position-host", format!("`{name}` is refused on watchOS: {ARIA_SET_NATIVE_REFUSAL}")),
        _ if virt => ("lower-set-position-virtualized", format!("`{name}` is refused inside `list virtualized=true`, which numbers its own rows; write it only on an element with literal `role=\"option\"` outside a virtualized list")),
        _ if !opt => ("lower-set-position-role", format!("`{name}` is admitted only on an element with literal `role=\"option\"` outside a `list virtualized=true`")),
        _ => return val_err.clone().map_or(Ok(()), Err),
    };
    err(id, msg, a.span)
}

pub(crate) fn check(value: &Expr) -> Result<(), LowerError> {
    for value in contract_checking::value_leaves(value) {
        check_leaf(value)?;
    }
    Ok(())
}

/// The role that applies to a written `role` (WAI-ARIA 1.3 §5.4: the first
/// token that names a concrete role, matched ASCII case-insensitively, as the
/// web host's `role_is` reads one), in ARIA's own spelling.
pub(crate) fn applied(written: &str) -> Option<&'static str> {
    written.split_ascii_whitespace().find_map(|token| {
        ARIA_ROLES
            .iter()
            .find(|role| role.eq_ignore_ascii_case(token))
            .copied()
    })
}

fn check_leaf(value: &Expr) -> Result<(), LowerError> {
    match value {
        Expr::Str(text, span) => {
            let known = |word: &str| {
                ARIA_ROLES
                    .iter()
                    .any(|role| role.eq_ignore_ascii_case(word))
            };
            // An empty role is no role, as in HTML: one arm of a computed role.
            if text.trim().is_empty() || text.split_ascii_whitespace().any(known) {
                return Ok(());
            }
            const ABSTRACT: &[&str] = &[
                "command",
                "composite",
                "input",
                "landmark",
                "range",
                "roletype",
                "section",
                "sectionhead",
                "select",
                "structure",
                "widget",
                "window",
            ];
            if let Some(role) = text
                .split_ascii_whitespace()
                .find(|word| ABSTRACT.iter().any(|role| role.eq_ignore_ascii_case(word)))
            {
                return err("lower-unknown-role", format!("`role=\"{text}\"`: `{role}` is an abstract role; ARIA forbids authors to write an abstract role"), *span);
            }
            let lower = text.to_ascii_lowercase();
            let hint = spelling::similar_in(lower.split_ascii_whitespace(), |word| {
                ARIA_ROLES.contains(&word)
            })
            .map(|role| format!("; did you mean `{role}`?"))
            .unwrap_or_default();
            err(
                "lower-unknown-role",
                format!("`role=\"{text}\"` has no concrete ARIA role{hint}"),
                *span,
            )
        }
        _ => Ok(()),
    }
}
