//! What data can give the plan's elements (LLP 1047.003 D1).

use super::{decides_tag, literal};
use exact_kernel::{NodeType, PropId, StyleId};
use exact_plan::{BindingKind, Plan};
use exact_web::host::template::{attributes_by_data, tags_by_data};
use std::collections::BTreeSet;

/// A folded anchor query in a plain inset row, or a folded bare-node `outline: solid`,
/// still requires a runtime effect to journal its refusal.
pub(crate) fn binding_literal(
    plan: &Plan,
    b: &exact_plan::BindingsRow,
) -> Option<exact_plan::Value> {
    literal(plan, plan.code(b.expr)).filter(|v| {
        b.kind != BindingKind::Style
            || !StyleId::from_bit(b.id as u32)
                .zip(v.as_str())
                .is_some_and(|(row, text)| {
                    exact_kernel::position_try::anchor::refuses_bound(row, text)
                        || (row == StyleId::OutlineStyle
                            && text.trim().eq_ignore_ascii_case("solid"))
                })
    })
}

// A rejected computed declaration journals and returns `fallback` (`"unset"` or `null`).
fn invalid_value(row: &str, fallback: &str) -> String {
    format!("(()=>{{const e=globalThis.exact;e?.journal?.push(`t=${{e.now?.()??0}} invalid {row} value ${{JSON.stringify(v)}}; unset`);return {fallback}}})()")
}

// A rejected computed declaration uses CSS unset, while null removes it.
pub(super) fn invalid_unset(row: &str) -> String {
    invalid_value(row, "\"unset\"")
}

pub(super) static Z_INDEX_MAP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "v=>{{const z=({})(v);return Number.isNaN(z)?{}:z}}",
        crate::paint::Z_INDEX,
        invalid_unset("z-index")
    )
});

// The bounded cursor vocabulary is the schema's, including dynamic bindings.
pub(super) static CURSOR_MAP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "v=>{{if(v==null)return null;if(typeof v===\"string\"){{v=v.trim().toLowerCase();if({:?}.includes(v)||v===\"inherit\"||v===\"unset\")return v}}return {}}}",
        StyleId::Cursor.enum_names(),
        invalid_unset("cursor")
    )
});

// Bare-node `outline` / `outline-style` admits only `none` (and empty/`unset` to clear);
// `solid` belongs in `:focus-visible` looks alone (LLP 1104 D6). Clears and refusals return
// `null` so the inline property is removed rather than setting `outline-style: unset` (which
// computes to `none` and suppresses the UA `:focus-visible` ring).
pub(super) static OUTLINE_STYLE_MAP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        r#"v=>v==null?null:typeof v==="string"&&/^\s*(?:none|unset)?\s*$/i.test(v)?(/^\s*none\s*$/i.test(v)?"none":null):({})"#,
        invalid_value("outline-style", "null")
    )
});

pub(super) static SCHEME_MAP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        r#"v=>v==null?v:v==="light"||v==="dark"?v:/^\s*(normal|inherit|unset)\s*$/i.test(v)?"unset":{}"#,
        invalid_unset("color-scheme")
    )
});

pub(super) static CORNER_MAP: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        r#"v=>v==null?v:typeof v!=="string"||/-apple-continuous/i.test(v)?{}:v.replace(/-exact-continuous/gi,"superellipse(1.6)")"#,
        invalid_unset("corner-shape")
    )
});

/// Page-style tokens for every tag a bound prop can select and every attribute
/// the web host can derive from a bound row. The build keeps their CSS whether
/// the Bun renderer or the Rust renderer writes the page (LLP 1047.003 D1).
pub fn bound_tokens(plan: &Plan) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    for node in plan.nodes.iter() {
        let Some(node_type) = NodeType::from_wire(node.node_type) else {
            continue;
        };
        let mut bound = false;
        for row in node.bindings.iter().map(|b| plan.binding(b)) {
            if !matches!(row.kind, BindingKind::Prop | BindingKind::Style)
                || binding_literal(plan, &row).is_some()
            {
                continue;
            }
            bound = true;
            if row.kind != BindingKind::Prop {
                continue;
            }
            if let Some(prop) = PropId::from_wire(row.id).filter(|p| {
                decides_tag(plan, &node, *p)
                    || matches!(
                        p,
                        PropId::AccessibilityRole | PropId::AccessibilityHeadingLevel
                    )
            }) {
                tokens.extend(
                    tags_by_data(node_type, prop)
                        .iter()
                        .map(|t| format!("t:{t}")),
                );
            }
        }
        if bound {
            tokens.extend(
                attributes_by_data(node_type)
                    .into_iter()
                    .map(|a| format!("a:{}", a.to_lowercase())),
            );
        }
    }
    tokens
}

/// A bound `popover` is no prop of the static tree, where the node's implied
/// position is therefore written as any box's: `css` with it as a popover's
/// (exact-web `as_popover_position`). `positioned`: its author wrote one.
pub(super) fn popover_position(
    plan: &Plan,
    node: &exact_plan::NodesRow,
    positioned: bool,
    css: &mut String,
) {
    let binds = node.bindings.iter().map(|b| plan.binding(b)).any(|b| {
        b.kind == BindingKind::Prop
            && b.id == PropId::Popover as u16
            && literal(plan, plan.code(b.expr)).is_none()
    });
    if binds && !positioned {
        *css = exact_web::host::template::as_popover_position(css);
    }
}
