//! SVG islands on Linux (LLP 1055.000 D2, D7, D10): what vello and a clip
//! stack cannot express is painted by a child painter over tiny-skia into
//! pixels, worked on by `exact-svg-raster`, and composited back through
//! [`Backend::surface_image`]: the same path on the CPU and GPU painters.
//! tiny-skia is already this host's; the module is linked in-process here
//! (§8 ruling 4 keeps it out of the Apple core only).

use super::{Painter, Rect4, Shape};
use exact_kernel::svg::filter::Filter;
use exact_kernel::svg::scene::{Item, Mask, ShapePaint};
use exact_kernel::svg::transform as tf;
use std::sync::Arc;
use tiny_skia::{Pixmap, Transform};

/// The largest island side, in device pixels.
const MAX_SIDE: u32 = 4096;

/// The largest island area, in device pixels (matching Apple's `FilterExtent.cap`).
const MAX_PIXELS: u64 = (MAX_SIDE as u64) * (MAX_SIDE as u64);

/// Peak working memory a single filter island may hold at once (128 MiB,
/// matching Apple's `FilterExtent.budget`, LLP 1055.000 §0).
pub(super) const FILTER_BUDGET: u64 = 128 << 20;

/// `r` (x, y, w, h) mapped by `ts`: its bounds.
pub(super) fn bounds(ts: Transform, r: (f32, f32, f32, f32)) -> Rect4 {
    let mut pts = [
        tiny_skia::Point::from_xy(r.0, r.1),
        tiny_skia::Point::from_xy(r.0 + r.2, r.1),
        tiny_skia::Point::from_xy(r.0, r.1 + r.3),
        tiny_skia::Point::from_xy(r.0 + r.2, r.1 + r.3),
    ];
    ts.map_points(&mut pts);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    (x0, y0, x1 - x0, y1 - y0)
}

/// Conservative paint bounds in the recording's space, independent of the
/// window. Text uses the same shaped glyphs and placement as the painter.
pub(super) fn blend_bounds(
    painter: &mut Painter,
    items: &[Item],
    ts: Transform,
    origin: Transform,
) -> Option<Rect4> {
    use exact_kernel::svg::scene::Kind;
    let mut area: Option<Rect4> = None;
    for item in items {
        let own = item
            .transform
            .as_ref()
            .map_or(ts, |t| ts.pre_concat(super::affine(t.affine())));
        let mut rect = if let Some(filter) = &item.filter {
            bounds(own, filter.region)
        } else if let Some(mask) = &item.mask {
            bounds(own, mask.region)
        } else {
            match &item.kind {
                Kind::Group(children) => blend_bounds(painter, children, own, origin)?,
                Kind::Viewport {
                    rect,
                    view,
                    clip,
                    children,
                } => {
                    let Some(view) = view else { continue };
                    if *clip {
                        bounds(own, *rect)
                    } else {
                        blend_bounds(
                            painter,
                            children,
                            own.pre_concat(super::affine(*view)),
                            origin,
                        )?
                    }
                }
                Kind::Shape(shape) => {
                    let mut rect = shape.path.bounds().unwrap_or_default();
                    let mut space = own;
                    if shape.stroke.is_some() {
                        if shape.non_scaling {
                            rect = bounds(super::affine(item.ctm), rect);
                            space = origin;
                        }
                        // Square caps can reach sqrt(2) half-widths from an
                        // endpoint, independently of the join's miter limit.
                        let pad = shape.width * shape.miter.max(std::f32::consts::SQRT_2) / 2.0;
                        rect = (
                            rect.0 - pad,
                            rect.1 - pad,
                            rect.2 + 2.0 * pad,
                            rect.3 + 2.0 * pad,
                        );
                    }
                    let mut rect = bounds(space, rect);
                    if shape.stroke.is_some() {
                        // A stroke under a device pixel wide is drawn as a hairline,
                        // whose antialiasing reaches the next pixel.
                        let px = painter.scale.recip();
                        rect = (rect.0 - px, rect.1 - px, rect.2 + 2. * px, rect.3 + 2. * px);
                    }
                    if !shape.markers.is_empty() {
                        rect = union(rect, blend_bounds(painter, &shape.markers, own, origin)?);
                    }
                    rect
                }
                Kind::Text(text) => bounds(own, painter.svg_text_bounds(text)?),
            }
        };
        if let Some(clip) = &item.clip {
            // Each on whole device pixels first: a fill and a clip that meet
            // inside a pixel both cover it.
            let s = painter.scale;
            rect = intersect(outward(rect, s), outward(clip_bounds(clip, own), s));
        }
        if rect.2 > 0. && rect.3 > 0. {
            area = Some(area.map_or(rect, |a| union(a, rect)));
        }
    }
    Some(area.unwrap_or_default())
}

/// `r` grown to whole device pixels at `scale`.
fn outward(r: Rect4, scale: f32) -> Rect4 {
    let (x, y) = ((r.0 * scale).floor() / scale, (r.1 * scale).floor() / scale);
    let (right, bottom) = (r.0 + r.2, r.1 + r.3);
    (
        x,
        y,
        (right * scale).ceil() / scale - x,
        (bottom * scale).ceil() / scale - y,
    )
}

fn intersect(a: Rect4, b: Rect4) -> Rect4 {
    let x = a.0.max(b.0);
    let y = a.1.max(b.1);
    (
        x,
        y,
        ((a.0 + a.2).min(b.0 + b.2) - x).max(0.),
        ((a.1 + a.3).min(b.1 + b.3) - y).max(0.),
    )
}

pub(super) fn clip_bounds(clip: &exact_kernel::svg::scene::Clip, ts: Transform) -> Rect4 {
    let area = clip
        .shapes
        .iter()
        .filter_map(|s| s.path.bounds())
        .map(|r| bounds(ts, r))
        .reduce(union)
        .unwrap_or_default();
    clip.then
        .as_ref()
        .map_or(area, |next| intersect(area, clip_bounds(next, ts)))
}

pub(super) fn union(a: Rect4, b: Rect4) -> Rect4 {
    let x = a.0.min(b.0);
    let y = a.1.min(b.1);
    (
        x,
        y,
        (a.0 + a.2).max(b.0 + b.2) - x,
        (a.1 + a.3).max(b.1 + b.3) - y,
    )
}

/// Planned filter island in the element's user space (`rect`) and device
/// pixels (`w`, `h`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FilterIsland {
    pub(super) rect: Rect4,
    pub(super) w: u32,
    pub(super) h: u32,
}

/// Fit desired pixel dimensions `(fw, fh)` within `max_side` per axis and
/// `pixel_limit` total pixels, scaling uniformly while keeping both sides at
/// least one pixel and guaranteeing `w * h <= pixel_limit` even on slivers.
pub(super) fn fit_dimensions(
    fw: f64,
    fh: f64,
    max_side: u32,
    pixel_limit: u64,
) -> Option<(u32, u32)> {
    if !(fw.is_finite() && fh.is_finite() && fw > 0.0 && fh > 0.0) || max_side == 0 {
        return None;
    }
    let limit = pixel_limit
        .min(u64::from(max_side) * u64::from(max_side))
        .max(1);
    let mut w = fw.round().max(1.0);
    let mut h = fh.round().max(1.0);
    let max_s = f64::from(max_side);
    let limit_f = limit as f64;
    let s_side = (max_s / w).min(max_s / h).min(1.0);
    let s_area = if w > limit_f / h {
        (limit_f / w / h).sqrt()
    } else {
        1.0
    };
    let s = s_side.min(s_area);
    if s < 1.0 {
        w = (w * s).floor().max(1.0);
        h = (h * s).floor().max(1.0);
    }
    let mut pw = (w as u32).clamp(1, max_side);
    let mut ph = (h as u32).clamp(1, max_side);
    // Clamping the short side up to 1 can push `pw * ph` past `limit` on
    // long thin slivers; clamp the long side so `pw * ph <= limit` holds.
    if u64::from(pw) * u64::from(ph) > limit {
        if pw >= ph {
            pw = (limit / u64::from(ph)).clamp(1, u64::from(max_side)) as u32;
        } else {
            ph = (limit / u64::from(pw)).clamp(1, u64::from(max_side)) as u32;
        }
    }
    debug_assert!(pw >= 1 && pw <= max_side);
    debug_assert!(ph >= 1 && ph <= max_side);
    debug_assert!(u64::from(pw) * u64::from(ph) <= limit);
    Some((pw, ph))
}

/// Size a filter island in the element's user space: clipped to what can show
/// plus the chain's read reach (when bounded), snapped to device pixels when
/// unrotated, and scaled down uniformly so peak `exact-svg-raster` working
/// memory never exceeds `budget` (LLP 1055.000 §0).
pub(super) fn filter_island(
    filter: &Filter,
    own: Transform,
    scale: f32,
    clip: Option<Rect4>,
    budget: u64,
) -> Option<FilterIsland> {
    let (mut rx, mut ry, mut rw, mut rh) = filter.region;
    if filter.primitives.is_empty()
        || !(rx.is_finite()
            && ry.is_finite()
            && rw.is_finite()
            && rh.is_finite()
            && rw > 0.0
            && rh > 0.0)
    {
        return None;
    }
    let det = (own.sx * own.sy - own.kx * own.ky).abs().sqrt();
    let k = det * scale;
    if !(k.is_finite() && k > 0.0 && scale.is_finite() && scale > 0.0) {
        return None;
    }
    if let Some(clip) = clip {
        if !(clip.2 > 0.0 && clip.3 > 0.0) {
            return None;
        }
        let visible = intersect(bounds(own, filter.region), clip);
        if !(visible.2 > 0.0 && visible.3 > 0.0) {
            return None;
        }
        // Cut to the visible clip widened by how far the chain reads; chains
        // that can read anywhere (`feTile`, wrapping convolution) stay uncut.
        if let (Some((reach_units, reach_px)), Some(inv)) = (filter.reach(), own.invert()) {
            let seen = bounds(inv, clip);
            let sx_min = k.min(own.sx.hypot(own.ky) * scale).max(1e-6);
            let sy_min = k.min(own.kx.hypot(own.sy) * scale).max(1e-6);
            let pad_x = f64::from(reach_units) + (f64::from(reach_px) + 2.0) / f64::from(sx_min);
            let pad_y = f64::from(reach_units) + (f64::from(reach_px) + 2.0) / f64::from(sy_min);
            if pad_x.is_finite() && pad_y.is_finite() {
                let x0 = f64::from(rx).max(f64::from(seen.0) - pad_x);
                let y0 = f64::from(ry).max(f64::from(seen.1) - pad_y);
                let x1 = (f64::from(rx) + f64::from(rw))
                    .min(f64::from(seen.0) + f64::from(seen.2) + pad_x);
                let y1 = (f64::from(ry) + f64::from(rh))
                    .min(f64::from(seen.1) + f64::from(seen.3) + pad_y);
                if !(x1 > x0 && y1 > y0) {
                    return None;
                }
                let (nx, ny, nw, nh) = (x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
                if !(nx.is_finite()
                    && ny.is_finite()
                    && nw.is_finite()
                    && nh.is_finite()
                    && nw > 0.0
                    && nh > 0.0)
                {
                    return None;
                }
                (rx, ry, rw, rh) = (nx, ny, nw, nh);
            }
        }
    }
    // Unrotated, the island snaps outward to device pixels, as Chrome lays a
    // filter's pixels on the device's.
    if own.kx == 0.0 && own.ky == 0.0 && own.sx > 0.0 && own.sy > 0.0 {
        let (dx, dy) = (
            f64::from(own.tx) * f64::from(scale),
            f64::from(own.ty) * f64::from(scale),
        );
        let (ax, ay) = (
            f64::from(own.sx) * f64::from(scale),
            f64::from(own.sy) * f64::from(scale),
        );
        let x0 = (f64::from(rx) * ax + dx).floor();
        let y0 = (f64::from(ry) * ay + dy).floor();
        let x1 = ((f64::from(rx) + f64::from(rw)) * ax + dx).ceil();
        let y1 = ((f64::from(ry) + f64::from(rh)) * ay + dy).ceil();
        let (nx, ny, nw, nh) = (
            ((x0 - dx) / ax) as f32,
            ((y0 - dy) / ay) as f32,
            ((x1 - x0) / ax) as f32,
            ((y1 - y0) / ay) as f32,
        );
        if nx.is_finite()
            && ny.is_finite()
            && nw.is_finite()
            && nh.is_finite()
            && nw > 0.0
            && nh > 0.0
        {
            (rx, ry, rw, rh) = (nx, ny, nw, nh);
        }
    }
    let per_pixel = exact_svg_raster::filter::working_bytes_per_pixel(filter) as u64;
    let pixel_limit = (budget / per_pixel.max(1)).clamp(1, MAX_PIXELS);
    let (w, h) = fit_dimensions(
        f64::from(rw) * f64::from(k),
        f64::from(rh) * f64::from(k),
        MAX_SIDE,
        pixel_limit,
    )?;
    let (sx, sy) = (w as f32 / rw, h as f32 / rh);
    if !(sx.is_finite()
        && sy.is_finite()
        && sx / scale > 0.0
        && sy / scale > 0.0
        && (sx / scale).is_finite()
        && (sy / scale).is_finite())
    {
        return None;
    }
    Some(FilterIsland {
        rect: (rx, ry, rw, rh),
        w,
        h,
    })
}

/// An island for part of an SVG (LLP 1055.000 D10, D19).
pub(super) struct SvgIsland {
    /// What it covers in the painter's space, whole device pixels there.
    pub(super) rect: Rect4,
    /// Its pixmap in points: smaller than `rect` when it is scaled down.
    raster_rect: Rect4,
    /// The painter's space to the pixmap's.
    map: Transform,
}

impl SvgIsland {
    /// Its pixels, `paint` given the map from the painter's space into them.
    pub(super) fn paint(
        &self,
        painter: &mut Painter,
        paint: impl FnOnce(&mut Painter, Transform),
    ) -> Option<Pixmap> {
        painter.island(self.raster_rect, |p, _| paint(p, self.map))
    }
}

impl Painter {
    /// Paint into a transparent island covering `rect` (points in the
    /// frame's space, whole device pixels), `paint` given the shift that
    /// maps frame points to island points. `None` when it has no area.
    pub(in crate::paint) fn island(
        &mut self,
        rect: Rect4,
        paint: impl FnOnce(&mut Painter, Transform),
    ) -> Option<Pixmap> {
        let scale = self.scale;
        let mut child = Painter::new(
            self.text.clone(),
            scale,
            Box::new(crate::raster::Raster::transparent()),
        );
        child.dark = self.dark;
        child.symbols = self.symbols;
        child.viewport = (rect.2, rect.3);
        child.backend.begin(rect.2, rect.3, scale);
        paint(&mut child, Transform::from_translate(-rect.0, -rect.1));
        child.backend.finish().ok()
    }

    /// The viewport, where the walk is not recorded: a kept row or drawing is
    /// drawn again elsewhere, so nothing of the frame cuts it.
    fn frame_cut(&self) -> Option<Rect4> {
        let (vw, vh) = self.viewport;
        let live = !self.row_recording() && self.recording().is_none();
        (live && vw > 0.0 && vh > 0.0).then_some((0.0, 0.0, vw, vh))
    }

    /// Current clip bounds in the painter's coordinate space (points): the
    /// active SVG clip, intersected with the viewport whenever not recording
    /// a retained row or tape.
    pub(super) fn active_svg_clip(&self) -> Option<Rect4> {
        match (self.svg_clip, self.frame_cut()) {
            (Some(clip), Some(port)) => Some(intersect(clip, port)),
            (clip, port) => clip.or(port),
        }
    }

    /// A mask's island over `rect`: the scene's budget counts it at
    /// [`MAX_PIXELS`] (`exact_kernel::svg::scene::budget`).
    fn mask_island(&self, rect: Rect4) -> Option<SvgIsland> {
        self.svg_island(rect, MAX_PIXELS as f64)
    }

    /// A blended element's island over `rect`. It may take the frame's own
    /// pixels: the frame is what it is blended onto, and the scene's budget
    /// does not count it.
    pub(super) fn blended_island(&self, rect: Rect4) -> Option<SvgIsland> {
        let s = f64::from(self.scale);
        let (fw, fh) = (f64::from(self.viewport.0), f64::from(self.viewport.1));
        self.svg_island(
            rect,
            (MAX_PIXELS as f64).max((fw * s).ceil() * (fh * s).ceil()),
        )
    }

    /// The island for `rect` (the painter's space): cut to the active SVG
    /// clip, on whole device pixels, and its pixmap kept within the backend's
    /// side cap and `pixels` by scaling it down uniformly. `None` when
    /// nothing of `rect` can show.
    fn svg_island(&self, rect: Rect4, pixels: f64) -> Option<SvgIsland> {
        let s = f64::from(self.scale);
        if !(s.is_finite() && s > 0.0) {
            return None;
        }
        // Left, top, right and bottom in device pixels, snapped outward. Each
        // rect is snapped before they meet: a fill and a clip that meet
        // inside a pixel both cover it.
        let grid = |r: Rect4| {
            let edges = [
                (f64::from(r.0) * s).floor(),
                (f64::from(r.1) * s).floor(),
                ((f64::from(r.0) + f64::from(r.2)) * s).ceil(),
                ((f64::from(r.1) + f64::from(r.3)) * s).ceil(),
            ];
            edges.iter().all(|e| e.is_finite()).then_some(edges)
        };
        let meet = |a: [f64; 4], b: [f64; 4]| {
            [
                a[0].max(b[0]),
                a[1].max(b[1]),
                a[2].min(b[2]),
                a[3].min(b[3]),
            ]
        };
        let frame = match self.frame_cut() {
            Some(frame) => Some(grid(frame)?),
            None => None,
        };
        let mut area = grid(rect)?;
        if let Some(clip) = self.svg_clip {
            area = meet(area, grid(clip)?);
        }
        if let Some(frame) = frame {
            area = meet(area, frame);
        }
        let (pw, ph) = (area[2] - area[0], area[3] - area[1]);
        if !(pw > 0.0 && ph > 0.0) {
            return None;
        }
        // The island is painted into a raster of its own, whatever the backend takes.
        let max_side = self
            .backend
            .max_island_side()
            .min(crate::raster::MAX_FRAME_SIDE);
        let cap = f64::from(max_side);
        let (w, h) = if pw <= cap && ph <= cap && pw <= pixels / ph {
            // At device resolution, a pixel more on each side that has room
            // for it: the rasterizer draws a hairline's antialiasing only
            // where it also has the pixel the stroke lies in. The frame has
            // none past its own edge.
            let mut grown = [area[0] - 1.0, area[1] - 1.0, area[2] + 1.0, area[3] + 1.0];
            if let Some(frame) = frame {
                grown = meet(grown, frame);
            }
            if grown[2] - grown[0] > cap {
                (grown[0], grown[2]) = (area[0], area[2]);
            }
            if grown[3] - grown[1] > cap {
                (grown[1], grown[3]) = (area[1], area[3]);
            }
            if grown[2] - grown[0] <= pixels / (grown[3] - grown[1]) {
                area = grown;
            }
            ((area[2] - area[0]) as u32, (area[3] - area[1]) as u32)
        } else {
            fit_dimensions(pw, ph, MAX_SIDE.min(max_side), MAX_PIXELS)?
        };
        let snapped = (
            (area[0] / s) as f32,
            (area[1] / s) as f32,
            ((area[2] - area[0]) / s) as f32,
            ((area[3] - area[1]) / s) as f32,
        );
        if !(snapped.0.is_finite()
            && snapped.1.is_finite()
            && snapped.2.is_finite()
            && snapped.3.is_finite()
            && snapped.2 > 0.0
            && snapped.3 > 0.0)
        {
            return None;
        }
        let (x, y, width, height) = snapped;
        let scale = self.scale;
        let (sx, sy) = (w as f32 / (width * scale), h as f32 / (height * scale));
        if !(sx > 0.0 && sy > 0.0 && sx.is_finite() && sy.is_finite()) {
            return None;
        }
        Some(SvgIsland {
            rect: snapped,
            raster_rect: (0.0, 0.0, w as f32 / scale, h as f32 / scale),
            map: Transform::from_scale(sx, sy).pre_translate(-x, -y),
        })
    }

    /// A masked item (LLP 1055.000 D10): the element and the mask's content
    /// each rendered to an island over the mask region, the content turned
    /// into coverage by luminance or alpha, the element scaled by it.
    pub(super) fn svg_masked(
        &mut self,
        item: &Item,
        mask: &Mask,
        own: Transform,
        origin: Transform,
    ) {
        let Some(island) = self.mask_island(bounds(own, mask.region)) else {
            return;
        };
        let Some(mut element) = island.paint(self, |p, map| {
            p.svg_effects(item, map.pre_concat(own), map.pre_concat(origin));
        }) else {
            return;
        };
        let Some(mut content) = island.paint(self, |p, map| {
            let at = map.pre_concat(own);
            let origin = map.pre_concat(origin);
            p.backend.push_clip(&Shape::rect(mask.region), at);
            for m in &mask.items {
                p.svg_item(m, at, origin);
            }
            p.backend.pop_clip();
        }) else {
            return;
        };
        exact_svg_raster::mask_coverage(content.data_mut(), mask.luminance);
        exact_svg_raster::apply_coverage(element.data_mut(), content.data(), 4);
        self.backend.surface_image(Arc::new(element), island.rect);
    }

    /// A filtered item (LLP 1055.000 D14): what it draws, rendered into an
    /// island over the visible part of its filter region within the byte
    /// budget (LLP 1055.000 §0), run through the chain, and drawn back.
    pub(super) fn svg_filtered(
        &mut self,
        item: &Item,
        filter: &Filter,
        own: Transform,
        origin: Transform,
    ) {
        let Some(plan) = filter_island(
            filter,
            own,
            self.scale,
            self.active_svg_clip(),
            FILTER_BUDGET,
        ) else {
            return;
        };
        let (rx, ry, rw, rh) = plan.rect;
        let scale = self.scale;
        let (pw, ph) = (plan.w as f32, plan.h as f32);
        let (sx, sy) = (pw / rw, ph / rh);
        let Some(mut pixels) = self.island((0.0, 0.0, pw / scale, ph / scale), |p, _| {
            // User space to island points: the region's corner at 0.
            let at = Transform::from_scale(sx / scale, sy / scale).pre_translate(-rx, -ry);
            // A non-scaling stroke draws in `origin`'s space: carry the
            // same mapping from the element's user space.
            let inv = own.invert().unwrap_or_default();
            p.svg_kind(item, at, at.pre_concat(inv).pre_concat(origin));
        }) else {
            return;
        };
        let (w, h) = (pixels.width() as usize, pixels.height() as usize);
        exact_svg_raster::filter::run(
            filter,
            pixels.data_mut(),
            w,
            h,
            exact_svg_raster::filter::Space {
                origin: (rx, ry),
                scale: (w as f32 / rw, h as f32 / rh),
            },
        );
        self.backend
            .island_image(Arc::new(pixels), (rx, ry, rw, rh), own, 0);
    }

    /// What an item draws, through its filter when it has one.
    pub(super) fn svg_effects(&mut self, item: &Item, own: Transform, origin: Transform) {
        match &item.filter {
            Some(f) => self.svg_filtered(item, f, own, origin),
            None => self.svg_kind(item, own, origin),
        }
    }

    /// A pattern paint as an ink (LLP 1055.000 D7): its tile rendered at the
    /// scale it shows at in `space` (points), repeated from the tile's
    /// origin in pattern space.
    pub(super) fn pattern_ink(
        &mut self,
        p: &ShapePaint,
        space: Transform,
        to_path: [f32; 6],
    ) -> Option<super::Ink<'static>> {
        let pat = p.pattern.as_ref()?;
        let (tx, ty, tw, th) = pat.tile;
        // Pattern space to the path's space, then to frame points.
        let m = tf::mul(to_path, pat.transform);
        let d = space.pre_concat(Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]));
        let k = (d.sx * d.sy - d.kx * d.ky).abs().sqrt() * self.scale;
        if !(k.is_finite() && k > 0.0) {
            return None;
        }
        let pw = (tw * k).ceil().clamp(1.0, MAX_SIDE as f32);
        let ph = (th * k).ceil().clamp(1.0, MAX_SIDE as f32);
        let scale = self.scale;
        let tile = self.island((0.0, 0.0, pw / scale, ph / scale), |child, _| {
            let ts =
                Transform::from_scale(pw / scale / tw, ph / scale / th).pre_translate(-tx, -ty);
            for item in &pat.items {
                child.svg_item(item, ts, ts);
            }
        })?;
        let (w, h) = (tile.width() as f32, tile.height() as f32);
        let pixel = [tw / w, 0.0, 0.0, th / h, tx, ty];
        Some(super::Ink::Pattern {
            tile: Arc::new(tile),
            transform: tf::mul(m, pixel),
            opacity: p.opacity,
        })
    }
}

#[cfg(test)]
#[test]
fn a_blended_island_takes_the_frames_pixels_and_a_masks_keeps_to_its_budget() {
    let backend = Box::new(crate::raster::Raster::transparent());
    let mut painter = Painter::new(crate::text::fixtures::shared(), 1.0, backend);
    painter.viewport = (5000.0, 4000.0);
    let past = (-10.0, -10.0, 9000.0, 9000.0);
    let frame = (0.0, 0.0, 5000.0, 4000.0);
    let blended = painter.blended_island(past).unwrap();
    assert_eq!((blended.rect, blended.raster_rect), (frame, frame));
    let mask = painter.mask_island(past).unwrap();
    assert_eq!(mask.rect, frame);
    let (_, _, w, h) = mask.raster_rect;
    assert!(w < 5000.0 && (w * h) as u64 <= MAX_PIXELS, "{w} by {h}");
    // Inside the frame an island has a pixel more around it.
    let inner = painter.blended_island((10.2, 10.2, 5.0, 5.0)).unwrap();
    assert_eq!(inner.rect, (9.0, 9.0, 8.0, 8.0));
}
