//! HTML's four `popover` values checked on literals, visible expression leaves,
//! and enum-typed expressions (LLP 1021 D1/D2).
use crate::{err, vocab, LowerError};
use contract_syntax::{Expr, Span};
use contract_types::Ty;
use exact_kernel::PropId;

const VALUES: [&str; 4] = ["", "auto", "hint", "manual"];

fn is_valid(word: &str) -> bool {
    VALUES.contains(&word)
}

fn refuse(word: &str, span: Span) -> Result<(), LowerError> {
    debug_assert!(!is_valid(word));
    let accepts = vocab::accepts(PropId::Popover).expect("popover accepts text");
    err(
        "lower-attr-value",
        format!("`popover` accepts {accepts}; given {word:?}"),
        span,
    )
}

/// Check a `popover` attribute's value before the optional-string early return:
/// (1) a string literal, (2) a string literal among `value_leaves` or a
/// `some(…)` leaf's payload leaves, and (3) every member when the inferred type
/// is an `enum` or `option<enum>`.
pub(super) fn check(value: &Expr, ty: &Ty) -> Result<(), LowerError> {
    for leaf in contract_checking::value_leaves(value) {
        match leaf {
            Expr::Str(word, at) if !is_valid(word) => return refuse(word, *at),
            Expr::Some(payload, _) => {
                for inner in contract_checking::value_leaves(payload) {
                    if let Expr::Str(word, at) = inner {
                        if !is_valid(word) {
                            return refuse(word, *at);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let members = match ty {
        Ty::Enum(e) => Some(&e.values),
        Ty::Option(inner) => match inner.as_ref() {
            Ty::Enum(e) => Some(&e.values),
            _ => None,
        },
        _ => None,
    };
    if let Some(members) = members {
        debug_assert!(
            !members.is_empty(),
            "enum type must declare at least one member"
        );
        if let Some(word) = members.iter().find(|w| !is_valid(w)) {
            return refuse(word, value.span());
        }
    }
    Ok(())
}
