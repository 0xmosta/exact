//! Width media rules (`@media`, LLP 1048.003 D3, reopened 2026-11-30, expo/exact#2256):
//! extract `@media <query> <prop>` rows from an element's attributes, validate that they
//! target literal CSS style properties without colliding with computed base bindings on the
//! same property, and lower them into `Plan.media` in source cascade order.

use crate::tags::{self, AttrTarget};
use crate::{err, FontUse, LowerError, Lowerer, Scope};
use contract_syntax::media::{media_of, WidthQuery};
use contract_syntax::{Attr, Expr, Span};
use exact_kernel::StyleId;
use exact_plan::{BindingKind, BindingsRow};
use std::collections::BTreeSet;

pub(crate) type LoweredMediaRule = (u8, f64, f64, Vec<BindingsRow>);

pub(crate) const CLASS_VALUE_DETAIL: &str = " differs across the arms of a conditional `class=`. \
    Differing rows become computed values, which are inline styles on the web and take precedence \
    over `@media` (LLP 1048.003 D3). Use a plain `class=Name` to keep the media rule, or move the \
    breakpoint into the class condition, as in `class=(cond and vp.width >= 900 ? A : B)`. \
    In an app component, declare `resource vp = exactViewport() as shape V`. In a snapshot, \
    write `inject` with `snapshot_viewport: V` and use `snapshot_viewport.width` in the condition.";
pub(crate) const AUTHORED_VALUE_DETAIL: &str = " must be a literal constant so static pages \
    (`render=build`) can emit CSS `@media` rules without JavaScript";

/// One `@media` block's normalized width query and its unwrapped style attributes.
pub(crate) struct MediaBlock {
    pub query: WidthQuery,
    pub canonical: String,
    pub attrs: Vec<Attr>,
}

/// Refusal when `prop` with `value` is not admitted inside `@media {query}`.
/// `style` names the enclosing `style` declaration when checked there.
pub(crate) fn refuse_attr(
    prop: &str,
    query: &str,
    value: &Expr,
    span: Span,
    style: Option<&str>,
) -> Option<LowerError> {
    let in_style = style.map_or(String::new(), |s| format!(" in `style {s}`"));
    if exact_kernel::style::safe_area_properties::is_author_name(prop) {
        return Some(LowerError {
            id: "lower-media-attr",
            message: format!(
                "`{prop}` cannot be declared inside `@media {query}`{in_style}: a node's custom property declarations are lowered as one row, which a `@media` block would replace; write the varying length in the reader's own `@media` row"
            ),
            span,
        });
    }
    if matches!(
        tags::attr_valued(prop, value),
        Some(AttrTarget::Styles(_) | AttrTarget::Flex | AttrTarget::Shorthand)
    ) {
        return None;
    }
    Some(LowerError {
        id: "lower-media-attr",
        message: format!(
            "`{prop}` cannot be used inside `@media {query}`{in_style}: `@media` sets CSS style properties only{}",
            crate::lint::css_hint(prop).unwrap_or_default()
        ),
        span,
    })
}

fn is_media_literal(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Number(..) | Expr::Str(..) | Expr::Bool(..) | Expr::None(_)
    )
}

/// Conditional `class=` ternary whose leaves are all `@media` literals or `none`.
fn is_literal_class_choice(e: &Expr, depth: usize) -> bool {
    let ok = |arm| is_media_literal(arm) || is_literal_class_choice(arm, depth - 1);
    matches!(e, Expr::Ternary(_, y, n, _) if depth > 0 && ok(y) && ok(n))
}

/// Separate `@media` attributes from base/`:state`/`::part` attributes, grouping contiguous
/// runs of the same canonical query so `class=`'s media blocks precede the element's own
/// in CSS cascade order. Returns `(non_media, blocks, updated_class_len)`.
pub(crate) fn extract(
    attrs: &[Attr],
    class_len: usize,
    class_spans: &BTreeSet<Span>,
) -> Result<(Vec<Attr>, Vec<MediaBlock>, usize), LowerError> {
    let mut base = Vec::with_capacity(attrs.len());
    let mut blocks: Vec<MediaBlock> = Vec::new();
    let mut class_media = 0usize;
    for (idx, a) in attrs.iter().enumerate() {
        let Some((query_str, prop)) = media_of(&a.name) else {
            base.push(a.clone());
            continue;
        };
        if idx < class_len {
            class_media += 1;
        }
        let Some(query) = WidthQuery::parse_canonical(query_str) else {
            return err(
                "lower-media-query",
                format!("invalid `@media` query `{query_str}`"),
                a.span,
            );
        };
        if !is_media_literal(&a.value) {
            let (id, detail) = if a.written
                && class_spans.contains(&a.span)
                && is_literal_class_choice(&a.value, contract_syntax::class::MAX_CLASS_LEAVES)
            {
                ("lower-media-class", CLASS_VALUE_DETAIL)
            } else {
                ("lower-media-value", AUTHORED_VALUE_DETAIL)
            };
            return err(
                id,
                format!("`{prop}` inside `@media {query_str}`{detail}"),
                a.span,
            );
        }
        if let Some(e) = refuse_attr(prop, query_str, &a.value, a.span, None) {
            return Err(e);
        }
        let unwrapped = Attr {
            name: prop.to_string(),
            ..a.clone()
        };
        if let Some(last) = blocks.last_mut().filter(|b| b.canonical == query_str) {
            last.attrs.push(unwrapped);
        } else {
            blocks.push(MediaBlock {
                query,
                canonical: query_str.to_string(),
                attrs: vec![unwrapped],
            });
        }
    }
    Ok((base, blocks, class_len.saturating_sub(class_media)))
}

impl Lowerer<'_> {
    /// Lower an element's extracted `@media` blocks into `Plan.media` tuples, refusing
    /// any style property that is also dynamically computed on the same element's base.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn lower_media_blocks(
        &mut self,
        tag: &str,
        in_svg: bool,
        blocks: &[MediaBlock],
        base_bindings: &[BindingsRow],
        scope: &Scope,
        locals: u16,
        font: &[FontUse],
    ) -> Result<Vec<LoweredMediaRule>, LowerError> {
        if blocks.is_empty() {
            return Ok(Vec::new());
        }
        let computed_base: BTreeSet<u16> = base_bindings
            .iter()
            .filter(|b| b.kind == BindingKind::Style && !self.b.is_literal_code(b.expr))
            .map(|b| b.id)
            .collect();
        let mut out = Vec::with_capacity(blocks.len());
        for block in blocks {
            let mut m_bindings = Vec::new();
            for a in &block.attrs {
                let normalized;
                let a = if a.name == "transform" && !crate::box_transform::is_svg(tag, in_svg) {
                    if let Some(value) = crate::box_transform::normalize_box(&a.value, a.span)? {
                        normalized = Attr { value, ..a.clone() };
                        &normalized
                    } else {
                        a
                    }
                } else {
                    a
                };
                let before = m_bindings.len();
                let (mut handlers, mut surface) = (Vec::new(), None);
                self.attr(
                    tag,
                    None,
                    a,
                    scope,
                    locals,
                    &mut m_bindings,
                    &mut handlers,
                    &mut surface,
                    font,
                    true,
                )?;
                if !handlers.is_empty() || surface.is_some() {
                    return err(
                        "lower-media-attr",
                        format!(
                            "`{}` cannot be used inside `@media {}`: `@media` sets CSS style properties only",
                            a.name, block.canonical
                        ),
                        a.span,
                    );
                }
                for b in &m_bindings[before..] {
                    if b.kind != BindingKind::Style {
                        return err(
                            "lower-media-attr",
                            format!(
                                "`{}` cannot be used inside `@media {}`: `@media` sets CSS style properties only",
                                a.name, block.canonical
                            ),
                            a.span,
                        );
                    }
                    if computed_base.contains(&b.id) {
                        let css_name =
                            StyleId::from_bit(b.id as u32).map_or(a.name.as_str(), |s| s.name());
                        return err(
                            "lower-media-dynamic",
                            format!(
                                "`{css_name}` is both computed on this element and set in `@media {}`: in CSS an inline style beats `@media`, so make the base value static or compute the breakpoint with `exactViewport()`",
                                block.canonical
                            ),
                            a.span,
                        );
                    }
                }
            }
            if !m_bindings.is_empty() {
                let (flags, min_px, max_px) = block.query.to_flags();
                out.push((flags, min_px, max_px, m_bindings));
            }
        }
        Ok(out)
    }
}
