use crate::css;
use crate::fold::{FoldError, Half, Named, Names};
use crate::syntax::DialKind;
use std::collections::HashMap;

/// The same colour, whatever its form: `#ffffff` is `color(srgb 1 1 1)`.
pub(super) fn same(a: Half, b: Half) -> bool {
    let (a, b) = (a.wide(), b.wide());
    let (x, y) = (a.linear_srgb(), b.linear_srgb());
    (a.alpha - b.alpha).abs() < 1e-9 && x.iter().zip(&y).all(|(p, q)| (p - q).abs() < 1e-9)
}

/// `1.5` for a number dial, `12px` for a length one (`0` too), in px.
pub(super) fn number(text: &str, kind: DialKind) -> Option<f64> {
    match (css::parse(text).ok()?.as_slice(), kind) {
        ([css::Item::Number(n)], DialKind::Number) => Some(*n),
        ([css::Item::Dim(n, unit)], DialKind::Length) if unit == "px" => Some(*n),
        ([css::Item::Number(n)], DialKind::Length) if *n == 0.0 => Some(0.0),
        _ => None,
    }
}

/// A dial's default: literals only.
pub(super) struct Literal<'r> {
    pub(super) roles: &'r HashMap<String, (String, String)>,
}

impl Names for Literal<'_> {
    fn named(&mut self, name: &str) -> Result<Named, FoldError> {
        if exact_color::parse(name).is_some() {
            return Ok(Named::Unknown);
        }
        if let Some((_, row)) = self.roles.get(&name.to_ascii_lowercase()) {
            return Ok(Named::Role(row.clone()));
        }
        Err(FoldError {
            id: "forma-dial",
            message: format!("`{name}`: a dial's value is a literal"),
        })
    }
}
