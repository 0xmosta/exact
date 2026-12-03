//! A 2D canvas node's style as its draws read it (LLP 1056 D3, D8).

use exact_canvas::Rgba;
use exact_kernel::ViewId;

/// A canvas's node `color` and `direction` (LLP 1056 D3, D8):
/// `currentColor` and `direction = "inherit"` resolve to them. The colour is
/// its scheme's: the nearest `color-scheme`, else the page's (`dark`).
pub(super) fn canvas_node_style(
    kernel: &exact_kernel::Kernel,
    view: ViewId,
    dark: bool,
) -> (Option<Rgba>, bool) {
    let Some(node) = kernel.node(view) else {
        return (None, false);
    };
    let c = node
        .text_color()
        .resolve(node.color_scheme_dark().unwrap_or(dark))
        .0;
    let [r, g, b, a] = c.to_be_bytes();
    let rtl = node
        .computed_style(exact_kernel::StyleMask::INHERITED)
        .direction
        == exact_kernel::Direction::Rtl;
    (
        Some(Rgba {
            r,
            g,
            b,
            a: a as f64 / 255.0,
        }),
        rtl,
    )
}
