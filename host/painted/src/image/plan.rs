//! Decode sizing and resize thresholds for painted image views.
use super::{png_decode, svg_picture, View};
use exact_raster::{PixelSize, Refusal, SESSION_BYTES};

/// `EXACT_PICTURE_PARTS=0`: every picture is decoded whole, to compare.
pub(super) static PARTS: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var("EXACT_PICTURE_PARTS").map_or(true, |v| v != "0"));

/// The plan for a view's box: a raster's, or an SVG picture's at the box's
/// own pixels (LLP 1011.001 D1). `scale` is the view's: the device's times
/// the zooms above it.
pub(super) fn plan_view(
    header: png_decode::Header,
    view: &View,
    scale: f32,
    available: u64,
) -> Result<png_decode::DecodePlan, Refusal> {
    if header.is_svg() {
        return svg_picture::plan(header, view.desired, svg_ask(view, scale), available);
    }
    if view.rendering != exact_kernel::ImageRendering::Auto {
        let natural = header.metadata.natural;
        if let Ok(decode) = png_decode::DecodePlan::new(header, (natural.width, natural.height)) {
            if decode.peak_bytes() <= available {
                return Ok(decode);
            }
        }
    }
    plan(
        header,
        drawn_size(header, view.desired, view.object_fit, scale),
        available,
    )
}

// Resolve in points: object-fit:none and scale-down compare intrinsic CSS
// dimensions, then the view's scale determines the raster's pixel demand.
pub(super) fn drawn_size(
    header: png_decode::Header,
    desired: (f32, f32),
    fit: exact_kernel::ObjectFit,
    scale: f32,
) -> (f32, f32) {
    drawn_pixels(header.metadata.natural, desired, fit, scale)
}

/// The pixels a picture of `natural` size covers in a box of `desired`.
pub(super) fn drawn_pixels(
    natural: PixelSize,
    desired: (f32, f32),
    fit: exact_kernel::ObjectFit,
    scale: f32,
) -> (f32, f32) {
    crate::paint::object_fit(
        (natural.width, natural.height),
        fit,
        &exact_kernel::object::Position::default(),
        (0., 0., desired.0 / scale, desired.1 / scale),
        &exact_kernel::Env::default(),
    )
    .map_or(desired, |(_, _, w, h)| (w * scale, h * scale))
}

fn svg_ask(view: &View, scale: f32) -> svg_picture::Ask {
    svg_picture::Ask {
        fit: view.object_fit,
        scale,
    }
}

pub(super) fn plan(
    header: png_decode::Header,
    desired: (f32, f32),
    available: u64,
) -> Result<png_decode::DecodePlan, Refusal> {
    let natural = header.metadata.natural;
    let scale = if desired.0 > 0. || desired.1 > 0. {
        (desired.0 / natural.width as f32)
            .max(desired.1 / natural.height as f32)
            .min(1.)
    } else {
        1.
    }
    .min(2048. / natural.width.max(natural.height) as f32);
    let longest = natural.width.max(natural.height);
    let wanted = (longest as f32 * scale).ceil().max(1.) as u32;
    let bucket = if header.snaps() {
        wanted.div_ceil(32).saturating_mul(32)
    } else {
        wanted.div_ceil(128).saturating_mul(128)
    }
    .min(longest);
    let mut pixels = (
        (u64::from(natural.width) * u64::from(bucket)).div_ceil(u64::from(longest)) as u32,
        (u64::from(natural.height) * u64::from(bucket)).div_ceil(u64::from(longest)) as u32,
    );
    // If even the smallest decode (1x1) exceeds `available`, halving `pixels`
    // can never make it fit; return the requested size so a larger session
    // budget accepts real resolution and a smaller one refuses cleanly as
    // `TooLarge` instead of crushing a photo to 1x1. When scratch shrinks with
    // `pixels` (e.g. macOS thumbnails), keep halving to find a size that fits.
    if png_decode::DecodePlan::new(header, (1, 1)).is_ok_and(|min| min.peak_bytes() > available) {
        return png_decode::DecodePlan::new(header, pixels);
    }
    loop {
        let candidate = png_decode::DecodePlan::new(header, pixels);
        if candidate
            .as_ref()
            .is_ok_and(|p| p.peak_bytes() <= available)
            || pixels == (1, 1)
        {
            return candidate;
        }
        pixels = (pixels.0.div_ceil(2), pixels.1.div_ceil(2));
    }
}

/// Whether a node's box is nothing but its content: no padding and no
/// border, so the box a picture is clipped to is the node's frame.
pub(super) fn plain_box(style: &exact_kernel::StyleProps) -> bool {
    use exact_kernel::Dimension;
    let none = |d: &Dimension| matches!(d, Dimension::Points(p) if *p == 0.0);
    style.object_position == exact_kernel::object::Position::default()
        && style.border_widths() == [0.0; 4]
        && none(&style.padding_top)
        && none(&style.padding_right)
        && none(&style.padding_bottom)
        && none(&style.padding_left)
}

/// Whether a view's box, resized, wants another decode: a raster's by its
/// longest side, an SVG picture's by either axis.
pub(super) fn resize_changes_view(
    header: png_decode::Header,
    view: &View,
    device_scale: f32,
) -> bool {
    let (previous, next) = (view.requested_for, view.desired);
    if header.is_svg() {
        if view.requested_device_scale != device_scale {
            return true;
        }
        let prev_ask = svg_picture::Ask {
            fit: view.requested_fit,
            scale: view.requested_scale,
        };
        return svg_picture::resize_changes(
            header,
            prev_ask,
            previous,
            svg_ask(view, view.scale),
            next,
        );
    }
    if view.rendering != view.requested_rendering {
        return true;
    }
    // The source's own samples serve every size; a thumbnail the budget
    // forced follows the box as `auto`'s does.
    let natural = header.metadata.natural;
    if view.rendering != exact_kernel::ImageRendering::Auto
        && view
            .request
            .is_some_and(|(_, full)| (full.width, full.height) == (natural.width, natural.height))
    {
        return false;
    }
    resize_changes_decode(
        header,
        drawn_size(header, previous, view.requested_fit, view.requested_scale),
        drawn_size(header, next, view.object_fit, view.scale),
    )
}

pub(super) fn resize_changes_decode(
    header: png_decode::Header,
    previous: (f32, f32),
    next: (f32, f32),
) -> bool {
    if previous == next {
        return false;
    }
    let (Ok(before), Ok(after)) = (
        plan(header, previous, SESSION_BYTES),
        plan(header, next, SESSION_BYTES),
    ) else {
        return false;
    };
    let before = before.pixels.width.max(before.pixels.height);
    let after = after.pixels.width.max(after.pixels.height);
    u64::from(after) * 4 > u64::from(before) * 5 || u64::from(after) * 2 < u64::from(before)
}
