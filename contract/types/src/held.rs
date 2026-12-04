//! Where an action may be held. A prop or an inject of type `action` is an
//! action reference the use site supplies (LLP 1006 §2); nothing else holds
//! one, the plan has no type for an action as a value, and none is compared.

use crate::{ComponentTypes, Shapes, Sink, Ty, TypeError};
use contract_syntax::{Component, Expr, Span, TypeExpr};

impl Shapes {
    /// Resolve a written type that holds a value (a shape's field, a state,
    /// a resource's or mutation's shape, a parameter), refusing `action`
    /// anywhere in it. `holder` names the declaration for the refusal.
    pub fn resolve_value(&self, t: &TypeExpr, holder: &str) -> Result<Ty, TypeError> {
        match self.action_in(t) {
            Some(span) => Err(refusal(&format!("{holder} cannot hold an action"), span)),
            None => self.resolve(t),
        }
    }

    fn action_in(&self, mut t: &TypeExpr) -> Option<Span> {
        loop {
            match t {
                TypeExpr::Named(n, span) => {
                    return (n == "action" && !self.map.contains_key(n)).then_some(*span);
                }
                TypeExpr::Option(inner, _) | TypeExpr::List(inner, _) => t = inner,
                TypeExpr::Enum(..) => return None,
            }
        }
    }
}

/// Whether `t` is an action or holds one, in an option or a list at any
/// depth. A record holds none: [`Shapes::resolve_value`] resolves a shape's
/// fields.
pub(crate) fn holds_action(mut t: &Ty) -> bool {
    loop {
        match t {
            Ty::Action(_) => return true,
            Ty::Option(inner) | Ty::List(inner) => t = inner,
            Ty::Enum(_)
            | Ty::Number
            | Ty::String
            | Ty::Bool
            | Ty::Unit
            | Ty::Record(_)
            | Ty::Unknown => return false,
        }
    }
}

/// What `holder` would hold, `x` of type `t` (`[…]`'s item, `some(…)`'s
/// value, a `map` callback's result, a root derive's value), refused when
/// it is or holds an action.
pub(crate) fn value(t: &Ty, x: &Expr, holder: &str) -> Result<(), TypeError> {
    if !holds_action(t) {
        return Ok(());
    }
    Err(match (t, x) {
        (Ty::Action(_), Expr::Ident(name, span)) => refusal(
            &format!("`{name}` is an action, which {holder} cannot hold"),
            *span,
        ),
        _ => refusal(&format!("{holder} cannot hold an action"), x.span()),
    })
}

/// The expanded root's derives, of types `types`, each refused where it
/// holds an action. Lowering keeps a derive of the root as a value, which
/// the plan has no type for; a used child's derive that holds one is
/// substituted where it binds it and is not checked here.
pub(crate) fn root_derives(root: &Component, types: &ComponentTypes, sink: &mut Sink) {
    for (d, t) in root.derives.iter().zip(&types.derives) {
        sink.keep_unit(value(t, &d.expr, "a derive of the root"));
    }
}

/// `==` or `!=` on operands of types `ta` and `tb`, refused when either is
/// or holds an action: an action is code, not a value, so it has no
/// equality.
pub(crate) fn compared(ta: &Ty, tb: &Ty, span: Span) -> Result<(), TypeError> {
    if !(holds_action(ta) || holds_action(tb)) {
        return Ok(());
    }
    Err(TypeError {
        id: "type-operand",
        message: format!(
            "cannot compare `{ta}` with `{tb}`: an action is code, not a value, and has no equality"
        ),
        span,
    })
}

fn refusal(lead: &str, span: Span) -> TypeError {
    TypeError {
        id: "type-action-held",
        message: format!(
            "{lead}: an action is passed to a component only as a prop or an inject (`run: action` under `props`) and bound by a handler (`press=run`); to act on a row, write one action that takes the row's id (`press=open(item.id)`)"
        ),
        span,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An option or a list holds an action however deep it is nested, and
    /// is then no more held or compared than the action is.
    #[test]
    fn an_action_inside_an_option_or_a_list_is_neither_held_nor_compared() {
        let b = |t: Ty| Box::new(t);
        let span = Span::default();
        let x = Expr::Number(0.0, span);
        let action = Ty::Action(vec![Ty::Number]);
        for t in [
            action.clone(),
            Ty::Option(b(action.clone())),
            Ty::List(b(Ty::Option(b(action)))),
        ] {
            let held = value(&t, &x, "a list").unwrap_err();
            assert_eq!(held.id, "type-action-held", "{t}");
            for (ta, tb) in [(&t, &t), (&t, &Ty::Number), (&Ty::Unknown, &t)] {
                let e = compared(ta, tb, span).unwrap_err();
                assert_eq!(e.id, "type-operand", "{ta} == {tb}");
            }
        }
        for t in [
            Ty::Number,
            Ty::Unknown,
            Ty::Record("Item".into()),
            Ty::List(b(Ty::Option(b(Ty::Unknown)))),
        ] {
            assert!(value(&t, &x, "a list").is_ok(), "{t}");
            assert!(compared(&t, &t, span).is_ok(), "{t}");
        }
    }
}
