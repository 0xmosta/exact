//! Finite strings: assignment admission differs from expression unification.
use super::{checks, err, infer, Ref, Scope, Shapes, Ty, TypeError};
use contract_syntax::{EnumDecl, Expr};

/// A finite string vocabulary, optionally carrying the declared `enum Name`
/// that introduced it (#2290).
///
/// Equality is structural over `values` so a named enum and an identical
/// inline `enum<...>` remain interchangeable everywhere in Contract typing.
#[derive(Debug, Clone)]
pub struct EnumTy {
    /// Declared top-level `enum Name`, or `None` for an inline `enum<...>`.
    pub name: Option<String>,
    /// Allowed string members in declaration order.
    pub values: Vec<String>,
}

impl EnumTy {
    /// An anonymous inline `enum<...>`.
    pub fn unnamed(values: Vec<String>) -> Self {
        Self { name: None, values }
    }

    /// A top-level named `enum Name`.
    pub fn named(name: String, values: Vec<String>) -> Self {
        Self {
            name: Some(name),
            values,
        }
    }
}

impl PartialEq for EnumTy {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

impl Eq for EnumTy {}

impl std::ops::Deref for EnumTy {
    type Target = Vec<String>;

    fn deref(&self) -> &Self::Target {
        &self.values
    }
}

/// Register top-level `enum` declarations into `shapes`, refusing duplicates
/// and collisions with shapes or compiler-declared types.
pub(super) fn declare(decls: &[EnumDecl], shapes: &mut Shapes) -> Result<(), TypeError> {
    for decl in decls {
        if shapes.map.contains_key(&decl.name) {
            let message = if shapes.declared.contains(&decl.name) {
                format!(
                    "`enum {}` has the same name as a declared `shape`",
                    decl.name
                )
            } else {
                format!(
                    "`{}` is a shape the compiler declares; name the app's enum another way",
                    decl.name
                )
            };
            return err("type-duplicate-enum", message, decl.span);
        }
        if shapes.enums.contains_key(&decl.name) {
            return err(
                "type-duplicate-enum",
                format!("enum `{}` declared twice", decl.name),
                decl.span,
            );
        }
        shapes.enums.insert(
            decl.name.clone(),
            decl.values.iter().map(|(v, _)| v.clone()).collect(),
        );
    }
    Ok(())
}

/// Unify two finite vocabularies, preserving the declared name only when both
/// sides carry the same name and member list.
pub(super) fn unify(a: &EnumTy, b: &EnumTy) -> EnumTy {
    if a.values == b.values && a.name == b.name {
        return a.clone();
    }
    let mut values = a.values.clone();
    for value in &b.values {
        if !values.contains(value) {
            values.push(value.clone());
        }
    }
    EnumTy::unnamed(values)
}

/// Format an enum type for diagnostics.
pub(super) fn fmt_ty(e: &EnumTy, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    if let Some(name) = &e.name {
        write!(f, "{name}")
    } else {
        write!(
            f,
            "enum<{}>",
            e.values
                .iter()
                .map(|s| format!("{s:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub(super) fn contains(ty: &Ty) -> bool {
    match ty {
        Ty::Enum(_) => true,
        Ty::Option(t) | Ty::List(t) => contains(t),
        Ty::Action(params) => params.iter().any(contains),
        _ => false,
    }
}

/// Check literal membership recursively, retaining declared constraints.
/// Each child is inferred in its own context: mixed enum/literal lists may
/// have widened during expression inference without becoming unsafe assignments.
pub(super) fn accepts_expr(
    want: &Ty,
    expr: &Expr,
    have: &Ty,
    scope: &Scope,
    shapes: &Shapes,
) -> bool {
    let child = |want: &Ty, expr: &Expr, scope: &Scope| {
        infer(expr, scope, shapes).is_ok_and(|have| accepts_expr(want, expr, &have, scope, shapes))
    };
    match (want, expr) {
        (Ty::Enum(values), Expr::Str(value, _)) => values.contains(value),
        (Ty::Option(inner), Expr::Some(value, _)) => child(inner, value, scope),
        (Ty::List(inner), Expr::List(values, _)) => values.iter().all(|v| child(inner, v, scope)),
        (_, Expr::Ternary(_, a, b, _)) if contains(want) => {
            child(want, a, scope) && child(want, b, scope)
        }
        (
            _,
            Expr::Match {
                subject,
                var,
                some,
                none,
                ..
            },
        ) if contains(want) => {
            let Ok(Ty::Option(inner)) = infer(subject, scope, shapes) else {
                return false;
            };
            let mut inner_scope = scope.clone();
            inner_scope.push(vec![(var.clone(), Ref::Local(0), *inner)]);
            child(want, some, &inner_scope) && child(want, none, scope)
        }
        (
            _,
            Expr::Let {
                name, value, body, ..
            },
        ) if contains(want) => {
            let Ok(t) = infer(value, scope, shapes) else {
                return false;
            };
            let mut inner_scope = scope.clone();
            inner_scope.push(vec![(name.clone(), Ref::Local(0), t)]);
            child(want, body, &inner_scope)
        }
        _ => checks::can_unify(want, have),
    }
}

/// Infer a comparison operand before a list can widen its individual items.
pub(super) fn operand(
    e: &Expr,
    opposite: &Expr,
    scope: &Scope,
    shapes: &Shapes,
) -> Result<Ty, TypeError> {
    let ty = match (e, opposite) {
        (Expr::List(items, _), Expr::List(others, _)) => {
            super::lists::literal(items, shapes, |i, item| match others.get(i) {
                Some(other) => operand(item, other, scope, shapes),
                None => infer(item, scope, shapes),
            })?
        }
        (Expr::Some(value, _), Expr::Some(other, _)) => {
            let item = operand(value, other, scope, shapes)?;
            super::held::value(&item, value, "`some(…)`")?;
            Ty::Option(Box::new(item))
        }
        _ => {
            let ty = infer(e, scope, shapes)?;
            compare_literal(&ty, opposite, shapes)?;
            return Ok(ty);
        }
    };
    shapes.bounded(&ty, e.span())?;
    Ok(ty)
}

/// Equality with a dynamic string is valid even if its type is wider than the enum.
pub(super) fn compare_literal(ty: &Ty, expr: &Expr, shapes: &Shapes) -> Result<(), TypeError> {
    match (ty, expr) {
        (Ty::Option(item), Expr::Some(value, _)) => compare_literal(item, value, shapes),
        (Ty::List(item), Expr::List(values, _)) if item.contains_enum() => values
            .iter()
            .try_for_each(|value| compare_literal(item, value, shapes)),
        (Ty::Enum(members), Expr::Str(value, span)) if !members.contains(value) => {
            if let Some(candidate) = &shapes.expanded_comparison {
                candidate.store(true, std::sync::atomic::Ordering::Relaxed);
                return Ok(());
            }
            let nearest = members
                .iter()
                .min_by_key(|member| crate::literals::edit_distance(value, member))
                .expect("an enum has at least one member");
            err(
                "type-enum-comparison",
                format!("{value:?} is not a declared member of `{ty}`; did you mean {nearest:?}?"),
                *span,
            )
        }
        _ => Ok(()),
    }
}

/// A child's body was checked with its declared props. Substitution can turn
/// a string read into a literal, or narrow it to an enum. If that produced a
/// candidate, check the root as written, with the handler types its uses inferred.
pub(super) fn check_authored_root(
    file: &contract_syntax::File,
    expanded: &contract_syntax::Expanded,
    types: &mut super::Types,
    sink: &mut super::Sink,
) {
    let Some(candidate) = types.shapes.expanded_comparison.take() else {
        return;
    };
    if candidate.load(std::sync::atomic::Ordering::Relaxed) {
        let mut root = file.components[0].clone();
        if file.routes.is_some() {
            root.states.insert(0, expanded.root.states[0].clone());
        }
        let mut source = super::Sink::default();
        super::component::check_component(
            &root,
            types,
            &super::component::Expansion {
                owners: expanded.owners.get(..root.states.len()),
                ..Default::default()
            },
            &types.components[0].actions,
            &mut source,
        );
        let scope = types.component_scope(&expanded.root, &types.components[0]);
        super::uses::check_uses(&root.view, &scope, types, file, &mut source);
        for b in &root.provides {
            source.keep(infer(&b.expr, &scope, &types.shapes));
        }
        for error in source.errors {
            if error.id == "type-enum-comparison" {
                sink.push(error);
            }
        }
    }
    types.shapes.expanded_comparison = Some(candidate);
}

/// An assignment diagnostic keeps the rejected literal visible through wrappers.
pub(super) fn assignment_error(target: &str, want: &Ty, expr: &Expr, have: &Ty) -> String {
    format!(
        "`{target}` is `{want}`, cannot assign `{have}`{}",
        rejection(want, expr)
    )
}

/// A state's initializer that does not fit its declared type, worded as an
/// assignment's refusal is.
pub(super) fn initializer_error(state: &str, want: &Ty, expr: &Expr, have: &Ty) -> String {
    format!(
        "state `{state}` is declared `{want}`, and its initializer is `{have}`{}: start it from a value of the declared type, or declare the type it holds",
        rejection(want, expr)
    )
}

/// The literal in `expr` that `want`'s enum refuses, and the member it most
/// plausibly misspells, as a clause to append; empty when there is none.
pub(super) fn rejection(want: &Ty, expr: &Expr) -> String {
    let Some((value, members)) = rejected(want, expr) else {
        return String::new();
    };
    let mut clause = format!("; {value:?} is not a declared member");
    if let Some(meant) = contract_syntax::suggestion(value, members.iter().map(String::as_str)) {
        clause.push_str(&format!("; did you mean {meant:?}?"));
    }
    clause
}

fn rejected<'a>(want: &'a Ty, expr: &'a Expr) -> Option<(&'a str, &'a [String])> {
    match (want, expr) {
        (Ty::Enum(values), Expr::Str(value, _)) if !values.contains(value) => Some((value, values)),
        (Ty::Option(inner), Expr::Some(value, _)) => rejected(inner, value),
        (Ty::List(inner), Expr::List(values, _)) => values.iter().find_map(|v| rejected(inner, v)),
        (_, Expr::Ternary(_, a, b, _)) => rejected(want, a).or_else(|| rejected(want, b)),
        (_, Expr::Match { some, none, .. }) => {
            rejected(want, some).or_else(|| rejected(want, none))
        }
        (_, Expr::Let { body, .. }) => rejected(want, body),
        _ => None,
    }
}
