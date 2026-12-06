//! Right to left, a padding or margin pair whose two sides different hands
//! say: a side its author binds keeps the sheet's other side physical while
//! it is declared, and absent, neither side is the author's and the sheet's
//! pair mirrors, as the kernel's `StyleProps::inline_relative` and css.rs's
//! `inline_side` have it. Logical sides, inline, outrank the class's
//! physical ones. A pair its author writes logically is logical whoever
//! binds a side, in the class and inline alike.

use super::Em;
use crate::code::Scope;
use crate::style;
use exact_kernel::style::sides::Pair;
use exact_kernel::{NodeType, StyleId};
use exact_plan::{BindingKind, BindingsRow, NodesId, Plan};

/// Whether node `i` writes the pair whose side is `id` as its inline start
/// and end: the compiler binds the pair's sides row beside a logical name.
pub(super) fn logical(plan: &Plan, i: u32, id: StyleId) -> bool {
    Pair::of(id).is_some_and(|pair| {
        let sides = pair.rows()[2] as u16;
        plan.node(NodesId(i))
            .bindings
            .iter()
            .any(|b| plan.binding(b).kind == BindingKind::Style && plan.binding(b).id == sides)
    })
}

/// A style write: (CSS property, unit, map), as rows.rs writes them.
type Write = (String, String, Option<String>);

impl Em<'_> {
    /// What binding `b`, a side of a pair, writes beside its own `writes`:
    /// an author's side beside the sheet's static other side (in `css`, the
    /// class) mirrors that pair while it is absent; a side only the sheet
    /// binds, beside an author's bound other side, is physical while the
    /// author's is declared and logical while it is absent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn side_writes(
        &mut self,
        i: u32,
        e: &str,
        scope: &Scope,
        b: &BindingsRow,
        other: Option<&BindingsRow>,
        css: &str,
        timeline: bool,
        writes: &mut Vec<Write>,
    ) -> Result<(), String> {
        let plan = self.plan;
        let Some(id) = StyleId::from_bit(b.id as u32).filter(|id| style::other_side(*id).is_some())
        else {
            return Ok(());
        };
        let fixed = |o: &BindingsRow| style::binding_literal(plan, o).is_some();
        'pair: {
            if logical(plan, i, id) {
                break 'pair;
            }
            if b.written && other.is_none_or(fixed) {
                let getter = self.bound(i, e, b, scope)?;
                writes.extend(style::unset_mirrors(
                    id,
                    css,
                    &format!("({getter})()==null"),
                ));
                break 'pair;
            }
            let Some(theirs) = other.filter(|o| !b.written && o.written && !fixed(o)) else {
                break 'pair;
            };
            let getter = self.bound(i, e, theirs, scope)?;
            let unset = format!("({getter})()==null");
            let gate = |map: Option<String>, shown: bool| {
                let inner = map.unwrap_or_else(|| "v=>v".into());
                let (on, off) = if shown {
                    (format!("({inner})(v)"), "null".to_string())
                } else {
                    ("null".to_string(), format!("({inner})(v)"))
                };
                Some(format!("v=>{unset}?{on}:{off}"))
            };
            for w in writes.iter_mut() {
                w.2 = gate(w.2.take(), false);
            }
            for w in style::style_writes(b.id, timeline, false)? {
                writes.push((w.name, w.unit, gate(w.map.map(str::to_string), true)));
            }
        }
        // A bare button's inline-start padding, copied where a checked menu's
        // mark column adds to it, as exact_web's button_css.rs `face` copies a
        // static one.
        if NodeType::from_wire(plan.node(NodesId(i)).node_type) == Some(NodeType::Pressable) {
            let copies: Vec<Write> = writes
                .iter()
                .filter(|w| {
                    matches!(
                        w.0.as_str(),
                        "padding-left" | "padding-right" | "padding-inline-start"
                    )
                })
                .map(|w| (format!("--exact-{}", w.0), w.1.clone(), w.2.clone()))
                .collect();
            writes.extend(copies);
        }
        Ok(())
    }
}
