//! @ref LLP 1123 D17 — the forms the browser has no counterpart for, which the web writes no CSS for, as the web
//! host's `css.rs` skips them (`browserless_form`), and which the build warns for once per form.

use exact_kernel::StyleId;

/// Whether `id` is one of LLP 1123's rows the browser has no counterpart for.
pub(crate) fn unwritten(id: StyleId) -> bool {
    exact_web::css::browserless_form(id).is_some()
}

/// What marks a node's use of a form without a browser counterpart among the warnings, until `collapse` gathers them.
const USE: &str = "\u{0}browserless\u{1}";

/// The warning for node `i`'s use of the form `id` belongs to, which `collapse` gathers into one per form.
pub(crate) fn warning(i: usize, id: StyleId) -> Option<String> {
    exact_web::css::browserless_form(id).map(|form| format!("{USE}{form}\u{1}{i}"))
}

/// Whether `warning` is a use of a form without a browser counterpart, which `collapse` gathers.
pub(crate) fn is_use(warning: &str) -> bool {
    warning.starts_with(USE)
}

/// `warnings` with each form's uses gathered into one warning, in the order the forms were first used.
pub(crate) fn collapse(warnings: Vec<String>) -> Vec<String> {
    // Each form and the nodes that use it, the first in plan order named
    let mut forms: Vec<(String, Vec<usize>)> = Vec::new();
    let mut out = Vec::new();
    for w in warnings {
        let Some((form, node)) = w.strip_prefix(USE).and_then(|u| u.split_once('\u{1}')) else {
            out.push(w);
            continue;
        };
        let node = node.parse().unwrap_or_default();
        match forms.iter_mut().find(|(f, _)| f == form) {
            Some((_, nodes)) if !nodes.contains(&node) => nodes.push(node),
            Some(_) => {}
            None => forms.push((form.into(), vec![node])),
        }
    }
    for (form, nodes) in forms {
        let (first, n) = (*nodes.iter().min().expect("a form has a node"), nodes.len());
        let nodes = if n == 1 {
            "1 node".into()
        } else {
            format!("{n} nodes")
        };
        out.push(format!(
            "`{form}` on {nodes}, node {first} first: {}",
            exact_web::css::NO_BROWSER_FORM
        ));
    }
    out
}
