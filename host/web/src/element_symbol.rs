//! Symbol image attributes (LLP 1121 D10, stage 14 C2): moved out of
//! element.rs under its line cap.

use exact_kernel::{PropId, SortedMap, StyleId};

/// The source of a raster image with a `-exact-tint-color`, a template
/// (LLP 1011 §3): its alpha masks the tint. The page's sheet holds what every
/// such picture shares, keyed on `data-exact-tinted` (neutral.css), and the
/// picture's style holds its file as `mask-image`.
pub(super) fn tinted_raster<'a>(node: &super::NodeFacts<'a>) -> Option<&'a str> {
    (node.node_type == exact_kernel::NodeType::Image && node.style.mask.has(StyleId::TintColor))
        .then(|| node.props.str(PropId::ImageSource))
        .flatten()
        .filter(|s| !s.starts_with("symbol:"))
}

/// Populates the tinted mark, symbol attributes and the authored-sizing mark for an `Image` node.
/// The sizing mark keeps the zero-specificity default symbol box (`1em * scale`)
/// from overriding single-axis sizing, `aspect-ratio`, `border-box` padding,
/// inset stretching, or flex/grid sizing.
pub(super) fn image_marks(out: &mut SortedMap<String, String>, node: &super::NodeFacts<'_>) {
    if tinted_raster(node).is_some() {
        out.insert("data-exact-tinted".into(), String::new());
        // CSS fetches a mask in CORS mode. The picture is fetched in it too, so
        // that one response answers both: WebKit shares none between the two
        // modes, and would fetch the file twice.
        out.get_or_insert_with("crossorigin".into(), String::new);
    }
    let source = node.props.str(PropId::ImageSource);
    let may_be_symbol = source.is_none() || source.is_some_and(|s| s.starts_with("symbol:"));
    if may_be_symbol && has_authored_sizing(&node.style.written) {
        out.insert("data-symbol-sized".into(), String::new());
    }
    let Some(role) = source.and_then(|s| s.strip_prefix("symbol:")) else {
        return;
    };
    // A role, an icon token's form, or `sf/` a role's Apple name (LLP 1121 D10).
    let symbol = exact_kernel::symbol_path(role);
    out.insert("data-symbol-source".into(), format!("symbol:{role}"));
    match exact_kernel::Icon::parse(role).filter(|i| i.path.is_empty() && !i.svg.is_empty()) {
        // An icon's SVG that is no template: the page draws the file.
        Some(icon) => {
            out.insert("src".into(), format!("assets/{}", icon.svg));
            out.insert("data-symbol-file".into(), String::new());
        }
        None => {
            out.insert(
                "data-symbol-path".into(),
                symbol.map(|s| s.d).unwrap_or("").into(),
            );
        }
    }
    fill_marks(out, role, symbol);
    // Decorative unless the author named it (`alt`, `aria-label`).
    if !out.contains_key("alt") {
        out.insert("alt".into(), String::new());
    }
}

fn has_authored_sizing(written: &exact_kernel::StyleMask) -> bool {
    use StyleId::{
        AlignSelf, AspectRatio, Bottom, BoxSizing, FlexBasis, FlexGrow, Height, Left, Right, Top,
        Width,
    };
    [
        Width,
        Height,
        AspectRatio,
        BoxSizing,
        Top,
        Right,
        Bottom,
        Left,
        FlexGrow,
        FlexBasis,
        AlignSelf,
    ]
    .iter()
    .any(|&id| written.has(id))
}

/// A filled path is a silhouette, drawn filled, not stroked: a role's
/// even-odd, an icon's paths each by its rule (`d`s joined by `;`): nonzero,
/// or even-odd where its SVG says so (`data-symbol-evenodd`; glue.js writes
/// each `<path>`'s `fill-rule` from it). A nonzero icon's attributes are as
/// before. `role`: the source after `symbol:`; `symbol`: its path.
fn fill_marks(
    out: &mut SortedMap<String, String>,
    role: &str,
    symbol: Option<exact_kernel::SymbolPath<'_>>,
) {
    if symbol.is_some_and(|s| s.filled) {
        out.insert("data-symbol-fill".into(), String::new());
    }
    if symbol.is_some_and(|s| s.mirror) {
        out.insert("data-symbol-mirror".into(), String::new());
    }
    if let Some(s) = symbol.filter(|s| s.filled && !s.even_odd) {
        out.insert("data-symbol-nonzero".into(), String::new());
        out.insert("data-symbol-viewbox".into(), s.view_box.into());
    } else if let Some(s) =
        symbol.filter(|s| s.filled && s.even_odd && exact_kernel::Icon::parse(role).is_some())
    {
        out.insert("data-symbol-evenodd".into(), String::new());
        out.insert("data-symbol-viewbox".into(), s.view_box.into());
    }
}
