//! @ref LLP 1123 D16 — tvOS's `overscan` is read on the app's first root, as `viewport-fit` is, and
//! names one of the modes of `UIScreen.overscanCompensation` Exact offers.

use crate::error::err;
use crate::LowerError;
use contract_syntax::{Attr, Expr};

/// The modes it takes, the deprecated application-frame mode not among them.
const MODES: [&str; 3] = ["scale", "inset-bounds", "none"];

/// Refuses `overscan` anywhere but on the app's first root (`first`), and a literal that names no mode.
pub(crate) fn check(first: bool, attrs: &[Attr]) -> Result<(), LowerError> {
    let Some(a) = attrs.iter().rev().find(|a| a.name == "overscan") else {
        return Ok(());
    };
    if !first {
        return err(
            "lower-attr-value",
            "`overscan` is read only on the app's first root, as `viewport-fit` is: tvOS keeps one compensation for the screen. Write it on the view's first element".to_string(),
            a.span,
        );
    }
    match &a.value {
        Expr::Str(word, _) if !MODES.contains(&word.as_str()) => err(
            "lower-attr-value",
            format!("`overscan=\"{word}\"` names no overscan mode: write `scale`, `inset-bounds` or `none`, the modes of tvOS's `UIScreen.overscanCompensation`, or leave it unsaid for the screen's own"),
            a.span,
        ),
        _ => Ok(()),
    }
}
