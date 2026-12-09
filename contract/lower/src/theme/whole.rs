//! Whole-value missing-token rewording on ordinary style rows (#3272).
//!
//! When an ordinary length or colour row written directly as one unmodified
//! string literal fails the kernel grammar and names an unknown declarable
//! dotted Forma token — or an unknown whole colour name without `app.forma` or
//! an inline `theme` — reword the refusal as `forma-unknown-token` at the
//! literal's span.

use super::{packages, role_named, scan, RESERVED};
use crate::{LowerError, Lowerer};
use contract_syntax::{Attr, Expr, File, Span};
use exact_forma as forma;
use std::collections::{BTreeSet, HashSet};

thread_local! {
    /// Design-presence state, pre-fold token/icon/dial/param names (`None` if
    /// `app.forma` failed to parse), unparsed package namespaces, and loaded
    /// library namespaces for the last design lowered on this thread.
    static KNOWN: std::cell::RefCell<KnownTokens> = std::cell::RefCell::new(KnownTokens {
        state: DesignState::NotLoaded,
        declared: None,
        unparsed_package_namespaces: HashSet::new(),
        library_namespaces: HashSet::new(),
    });
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DesignState {
    /// The app supplied `app.forma` or an inline `theme`.
    Present,
    /// Default discovery searched for `app.forma` (`app.contract`) and found none.
    MissingAppForma,
    /// This build loaded no app design (non-`app.contract` entry or in-memory text).
    #[default]
    NotLoaded,
}

#[derive(Default)]
pub(super) struct KnownTokens {
    pub(super) state: DesignState,
    pub(super) declared: Option<HashSet<String>>,
    pub(super) unparsed_package_namespaces: HashSet<String>,
    pub(super) library_namespaces: HashSet<String>,
}

pub(super) fn record_known(
    file: &File,
    params: &[crate::params::ParamToken],
    designed: Option<&forma::Design>,
) {
    let state = if file.design.is_some() || file.theme.is_some() {
        DesignState::Present
    } else if file.design_searched {
        DesignState::MissingAppForma
    } else {
        DesignState::NotLoaded
    };
    let mut library_namespaces = HashSet::new();
    let mut unparsed_package_namespaces = HashSet::new();
    let mut pre_declared: HashSet<String> = params.iter().map(|p| p.token.clone()).collect();
    if let Some(theme) = &file.theme {
        pre_declared.extend(theme.entries.iter().map(|e| e.name.clone()));
    }
    let mut app_unparsed = false;
    for source in &file.package_designs {
        let ns = source.package.as_deref().map(packages::namespace);
        if let (Some(pkg), Some(ns)) = (source.package.as_deref(), ns) {
            if file.library_packages.iter().any(|p| p == pkg) {
                library_namespaces.insert(ns.to_string());
            }
        }
        match forma::parse(&source.text) {
            Ok(pkg_design) => note_design_names(&mut pre_declared, &pkg_design),
            Err(_) => match ns {
                Some(ns) => {
                    unparsed_package_namespaces.insert(ns.to_string());
                }
                None => app_unparsed = true,
            },
        }
    }
    if designed.is_none() && file.design.is_some() {
        app_unparsed = true;
    }
    if let Some(design) = designed {
        note_design_names(&mut pre_declared, design);
    }
    set_known(KnownTokens {
        state,
        declared: (!app_unparsed).then_some(pre_declared),
        unparsed_package_namespaces,
        library_namespaces,
    });
}

pub(super) fn set_known(known: KnownTokens) {
    KNOWN.with(|k| *k.borrow_mut() = known);
}

pub(super) fn take_known() -> KnownTokens {
    KNOWN.with(|k| std::mem::take(&mut *k.borrow_mut()))
}

#[cfg(test)]
pub(super) fn with_known<R>(f: impl FnOnce(&KnownTokens) -> R) -> R {
    KNOWN.with(|k| f(&k.borrow()))
}

pub(super) fn note_design_names(out: &mut HashSet<String>, design: &forma::Design) {
    out.extend(design.tokens.iter().map(|t| t.name.value.clone()));
    out.extend(design.icons.iter().map(|i| i.name.value.clone()));
    out.extend(design.dials.iter().map(|d| d.name.value.clone()));
}

fn under_namespace(text: &str, namespaces: &HashSet<String>) -> bool {
    namespaces.iter().any(|ns| {
        text.strip_prefix(ns.as_str())
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WholeMode {
    None,
    Direct,
    StateFolded,
}

fn whole_base_name(raw_prop: &str) -> (bool, &str) {
    let stripped = contract_syntax::media::media_of(raw_prop).map_or(raw_prop, |(_, p)| p);
    match contract_syntax::state::state_of(stripped) {
        Some((_, p)) => (true, p),
        None => (false, stripped),
    }
}

/// Pre-inline authored whole string literals on ordinary style rows (`file`'s
/// elements and `style` declarations, including `:state` rows and excluding
/// `::part` rows and rows rewritten from `var(...)`, with `@media` and state
/// prefixes unwrapped), indexed for O(1) lookup without string clones.
pub(crate) struct WholeLiterals<'a> {
    entries: HashSet<(Span, &'a str, Span, &'a str)>,
    leaves: HashSet<(&'a str, Span, &'a str)>,
}

impl<'a> WholeLiterals<'a> {
    pub(crate) fn collect_file(file: &'a File) -> Self {
        fn push_whole_attrs<'a>(
            entries: &mut HashSet<(Span, &'a str, Span, &'a str)>,
            leaf_out: &mut HashSet<(&'a str, Span, &'a str)>,
            rows: &'a [Attr],
            rewritten: &BTreeSet<Span>,
        ) {
            for a in rows {
                if !a.written || a.name.starts_with("::") || rewritten.contains(&a.span) {
                    continue;
                }
                if let Expr::Str(raw, val_span) = &a.value {
                    let (from_state, base) = whole_base_name(&a.name);
                    entries.insert((a.span, base, *val_span, raw.as_str()));
                    leaf_out.insert((base, *val_span, raw.as_str()));
                    let trimmed = raw.trim();
                    if from_state
                        && base == "border-color"
                        && matches!(trimmed.as_bytes(), [_, ..])
                        && !trimmed.contains(char::is_whitespace)
                    {
                        for side in [
                            "border-top-color",
                            "border-right-color",
                            "border-bottom-color",
                            "border-left-color",
                        ] {
                            entries.insert((a.span, side, *val_span, raw.as_str()));
                            leaf_out.insert((side, *val_span, raw.as_str()));
                        }
                    }
                }
            }
        }
        // Avoid calling or passing bare names shared with other compiler functions
        // (`new`, `chain`, `attrs`): `contract-checking`'s walk census matches
        // call targets and bare identifier arguments by name across the crate.
        let mut whole_set = HashSet::from_iter([]);
        let mut leaf_set = HashSet::from_iter([]);
        let rewritten = &file.names.var_rewritten;
        for s in &file.styles {
            push_whole_attrs(&mut whole_set, &mut leaf_set, &s.attrs, rewritten);
        }
        for c in &file.components {
            for n in contract_syntax::Node::walk(&c.view) {
                if let contract_syntax::Node::Element {
                    attrs: own_attrs, ..
                } = n
                {
                    push_whole_attrs(&mut whole_set, &mut leaf_set, own_attrs, rewritten);
                }
            }
        }
        if let Some(c) = &file.members {
            for n in contract_syntax::Node::walk(&c.view) {
                if let contract_syntax::Node::Element {
                    attrs: own_attrs, ..
                } = n
                {
                    push_whole_attrs(&mut whole_set, &mut leaf_set, own_attrs, rewritten);
                }
            }
        }
        Self {
            entries: whole_set,
            leaves: leaf_set,
        }
    }

    pub(crate) fn has_whole(&self, a: &Attr) -> bool {
        if !a.written || a.name.starts_with("::") {
            return false;
        }
        let Expr::Str(raw, val_span) = &a.value else {
            return false;
        };
        let (_, base) = whole_base_name(&a.name);
        self.entries
            .contains(&(a.span, base, *val_span, raw.as_str()))
    }

    pub(crate) fn contains_leaf(&self, attr_name: &str, raw: &str, val_span: Span) -> bool {
        if attr_name.starts_with("::") {
            return false;
        }
        let (_, base) = whole_base_name(attr_name);
        self.leaves.contains(&(base, val_span, raw))
    }
}

impl Lowerer<'_> {
    pub(crate) fn is_authored_whole(&self, a: &Attr) -> bool {
        self.whole_literals
            .get_or_init(|| WholeLiterals::collect_file(self.file))
            .has_whole(a)
    }

    pub(crate) fn is_authored_whole_leaf(
        &self,
        attr_name: &str,
        raw: &str,
        val_span: Span,
    ) -> bool {
        self.whole_literals
            .get_or_init(|| WholeLiterals::collect_file(self.file))
            .contains_leaf(attr_name, raw, val_span)
    }
}

/// Whether `text` is a Forma token name an app's `app.forma` `theme` block may
/// declare (valid Forma name, not `param.…`, not a CSS/Forma reserved word, and
/// not a colour role).
fn declarable_token_name(text: &str) -> bool {
    if !forma::is_name(text)
        || text.starts_with(crate::params::PREFIX)
        || role_named(text).is_some()
    {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    !RESERVED.contains(&lower.as_str())
        && !matches!(
            lower.as_str(),
            "from"
                | "in"
                | "alpha"
                | "transparent"
                | "currentcolor"
                | "inherit"
                | "initial"
                | "unset"
                | "revert"
                | "revert-layer"
        )
}

const NO_APP_FORMA: &str = ". This app has no `app.forma`. Add the token to its `theme` block.";
const NO_DESIGN_LOADED: &str = ". No app design was loaded for this entry.";

fn design_tail(state: DesignState) -> (&'static str, &'static str) {
    match state {
        DesignState::Present => (" of this app's design", ""),
        DesignState::MissingAppForma => ("", NO_APP_FORMA),
        DesignState::NotLoaded => ("", NO_DESIGN_LOADED),
    }
}

fn absent_token_state(text: &str) -> Option<DesignState> {
    if !declarable_token_name(text) || exact_kernel::style::scale::is_base(text) {
        return None;
    }
    KNOWN.with(|k| {
        let k = k.borrow();
        let absent = k.declared.as_ref().is_some_and(|s| !s.contains(text));
        let suppressed_ns = under_namespace(text, &k.library_namespaces)
            || under_namespace(text, &k.unparsed_package_namespaces);
        (absent && !suppressed_ns).then_some(k.state)
    })
}

/// Reword an ordinary whole-value kernel grammar refusal as
/// `forma-unknown-token` when the authored literal is a declarable dotted token
/// name absent from the pre-fold design and outside any loaded library
/// namespace, or when a whole-value colour `forma-unknown-token` occurred with
/// no `app.forma` or inline `theme` (#3272). Every other form stays unchanged.
pub(crate) fn whole_token_error_leaf(
    attr_name: &str,
    raw: &str,
    span: Span,
    rows: &[exact_kernel::StyleId],
    e: LowerError,
) -> LowerError {
    use exact_kernel::{generated::StyleCodec as C, style, StyleProps, StyleValue};
    if attr_name.starts_with("::") || rows.is_empty() {
        return e;
    }
    let text = raw.trim();
    let Some(state) = absent_token_state(text) else {
        return e;
    };
    let colour = rows.iter().all(|r| {
        matches!(
            r.codec(),
            C::ColorValue | C::KeywordColor | C::SymbolPalette | C::Paint
        )
    });
    let as_colour = match e.id {
        "forma-unknown-token" if state != DesignState::Present && colour => true,
        "lower-attr-value" if scan::dotted_name(text) => {
            if colour && !style::theme::bound() {
                true
            } else if rows.iter().all(|r| {
                style::theme::admits(style::theme::Kind::Number, *r)
                    || (style::theme::admits(style::theme::Kind::Length, *r)
                        && StyleProps::default()
                            .set_dynamic(*r, &StyleValue::Text("1px".into()))
                            .is_ok())
            }) {
                false
            } else {
                return e;
            }
        }
        _ => return e,
    };
    debug_assert!(!text.is_empty() && !attr_name.starts_with("::"));
    let kind = if as_colour {
        ", no role and no CSS colour"
    } else {
        ""
    };
    let (tail, extra) = design_tail(state);
    LowerError {
        id: "forma-unknown-token",
        message: format!("`{attr_name}=\"{text}\"`: `{text}` is no token{tail}{kind}{extra}"),
        span,
    }
}

/// `forma-unknown-token` for an authored whole dotted length-token literal on a
/// custom property declaration (`--gutter="space.missing"`).
pub(crate) fn custom_prop_token_error(name: &str, raw: &str, span: Span) -> Option<LowerError> {
    let text = raw.trim();
    if !scan::dotted_name(text) {
        return None;
    }
    let state = absent_token_state(text)?;
    let (tail, extra) = design_tail(state);
    Some(LowerError {
        id: "forma-unknown-token",
        message: format!("`{name}=\"{text}\"`: `{text}` is no token{tail}{extra}"),
        span,
    })
}
