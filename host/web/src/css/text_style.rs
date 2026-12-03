//! Text-style fills for a page without a kernel (LLP 1115.000 D12.2).

use exact_kernel::style::metrics::Column;
use exact_kernel::style::relative::{text_style_leading, text_style_weight, Unit};
use exact_kernel::{NodeFacts, NodeType, PropId, StyleId, StyleProps};
use std::fmt::Write;

/// Presence, not the value: substituting an empty token makes the bare
/// fill inherit its parent's computed row. Forwarding a value such as
/// `2em` would resolve it again against the descendant's font size.
fn said_rows(style: &StyleProps, out: &mut String) {
    for (id, name) in ROWS {
        if style.mask.has(id) {
            write!(out, "--exact-said-{name}: ;").unwrap();
        } else if style.written.has(id) {
            // A clear bypasses this node's start, but says nothing itself.
            write!(out, "--exact-said-{name}:inherit;").unwrap();
        }
    }
}

/// The inherited rows a platform text style can fill.
pub const ROWS: [(StyleId, &str); 2] = [
    (StyleId::FontWeight, "font-weight"),
    (StyleId::LineHeight, "line-height"),
];

/// A shell-only control leading is conditional on an ancestor saying the row.
pub const SHELL_LEADING: &str = "--exact-shell-line-height";
/// The shell's leading when no text style or authored row applies.
pub const CONTROL_LEADING: &str = "--exact-control-line-height";

/// A node's facts that place a fill: whether its `font` shorthand set the size, whether it is a native button
/// or a field, and whether its leading is its shell's.
fn placing(node: &NodeFacts<'_>) -> (bool, bool, bool, bool) {
    use exact_kernel::ControlKind;
    let own = node.style;
    let kind = ControlKind::of(node.node_type, node.props);
    let shell_leading = kind == Some(ControlKind::Select)
        && node.props.bool(PropId::Multiple) != Some(true)
        || matches!(
            kind,
            Some(ControlKind::Date | ControlKind::Time | ControlKind::DateTimeLocal)
        ) && own.appearance == exact_kernel::Appearance::Auto;
    (
        node.props.bool(PropId::FontShorthand) == Some(true),
        kind == Some(ControlKind::Button),
        node.node_type == NodeType::TextInput && own.appearance != exact_kernel::Appearance::None,
        shell_leading,
    )
}

/// What text style `style` fills row `id` with, as the value of the declaration that fills it.
fn fill(style: u8, id: StyleId, name: &str, shorthand: bool, shell: bool) -> String {
    let value = match id {
        StyleId::FontWeight => text_style_weight(style, Column::Web).to_string(),
        _ => text_style_leading(style, Column::Web, exact_kernel::style::relative::MEDIUM).css(),
    };
    if shorthand {
        value
    } else if shell {
        format!("var({SHELL_LEADING},{value})")
    } else {
        format!("var(--exact-said-{name},{value})")
    }
}

/// The weight [`fills`] gives this node from its text style, and whether the
/// node says it (the `font` shorthand does). None where the node writes or
/// clears a weight, has no text style, or is a button without the shorthand,
/// whose start the stylesheet supplies.
pub(crate) fn weight_fill(node: &NodeFacts<'_>) -> Option<(u16, bool)> {
    let own = node.style;
    let (Unit::TextStyle(style), _) = own.relative.get(StyleId::FontSize)? else {
        return None;
    };
    let (shorthand, button, ..) = placing(node);
    (!own.mask.has(StyleId::FontWeight)
        && !own.written.has(StyleId::FontWeight)
        && (shorthand || !button))
        .then(|| (text_style_weight(style, Column::Web), shorthand))
}

/// Append the same declarations to a static class and its server document.
pub fn fills(node: &NodeFacts<'_>, out: &mut String) {
    let own = node.style;
    said_rows(own, out);
    let Some((Unit::TextStyle(style), _)) = own.relative.get(StyleId::FontSize) else {
        return;
    };
    let (shorthand, button, field, shell_leading) = placing(node);
    for (id, name) in ROWS {
        if own.mask.has(id) || own.written.has(id) {
            continue;
        }
        // The stylesheet supplies a control's start on this node. A bare
        // fill would otherwise inherit past it when its own marker is set.
        if !shorthand && (button || field && id == StyleId::LineHeight) {
            continue;
        }
        let value = fill(
            style,
            id,
            name,
            shorthand,
            id == StyleId::LineHeight && shell_leading,
        );
        write!(out, "{name}:{value};").unwrap();
        if shorthand {
            write!(out, "--exact-said-{name}: ;").unwrap();
        }
    }
}

/// The row `name` and the value of `--exact-style-<name>` on `node`: where the JavaScript runtime keeps what a
/// bound font size fills that row with while the row is bound as well, whatever the row holds (host/web-js
/// `text_style.rs` `font_size`). It is the fill [`fills`] writes, and the row's start where the size names
/// no text style. `shell` is the runtime's answer to whether the leading is the control's shell's: it reads
/// the node's literal rows, where [`placing`] reads the ones it holds. `None` for a name no text style fills.
pub fn bound_fill(node: &NodeFacts<'_>, name: &str, shell: bool) -> Option<(StyleId, String)> {
    let (id, _) = ROWS.into_iter().find(|(_, row)| *row == name)?;
    let (shorthand, ..) = placing(node);
    let value = match node.style.relative.get(StyleId::FontSize) {
        Some((Unit::TextStyle(style), _)) => fill(style, id, name, shorthand, shell),
        _ if shell => format!("var({CONTROL_LEADING})"),
        _ => "initial".into(),
    };
    Some((id, value))
}
