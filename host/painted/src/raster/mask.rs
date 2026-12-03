//! Clip intersections and CSS `mask-image` for the CPU painter (LLP 1077 D2).

use super::{reach, rounded_rect, Raster, Target};
use crate::paint::{Backend, GradientPaint, Shape};
use std::cell::OnceCell;
use std::ops::Range;
use std::rc::Rc;
use tiny_skia::{
    FillRule, Mask, MaskType, Path, PathBuilder, Pixmap, PixmapPaint, Point, Rect, Transform,
};

pub(super) struct PooledMask {
    pub(super) mask: Mask,
    pub(super) dirty: Range<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct RoundedCore {
    pub(super) bounds: Rect,
    pub(super) raw: [f32; 4],
    pub(super) radii: [(f32, f32); 4],
}

impl RoundedCore {
    fn contains(&self, l: f32, t: f32, r: f32, b: f32) -> bool {
        if l < self.bounds.left()
            || t < self.bounds.top()
            || r > self.bounds.right()
            || b > self.bounds.bottom()
        {
            return false;
        }
        let [rl, rt, rr, rb] = self.raw;
        let [tl, tr, br, bl] = self.radii;
        let corner = |dx: f32, dy: f32, rx: f32, ry: f32| {
            if rx <= 0.0 || ry <= 0.0 {
                return true;
            }
            if rx <= 2.0 || ry <= 2.0 {
                return false;
            }
            let x = dx + 2.0;
            let y = dy + 2.0;
            x <= rx && y <= ry && (x / rx) * (x / rx) + (y / ry) * (y / ry) <= 1.0
        };
        let tl_ok = (l >= rl + tl.0 + 1.0)
            || (t >= rt + tl.1 + 1.0)
            || corner(
                (rl + tl.0 - l).max(0.0),
                (rt + tl.1 - t).max(0.0),
                tl.0,
                tl.1,
            );
        let tr_ok = (r <= rr - tr.0 - 1.0)
            || (t >= rt + tr.1 + 1.0)
            || corner(
                (r - (rr - tr.0)).max(0.0),
                (rt + tr.1 - t).max(0.0),
                tr.0,
                tr.1,
            );
        let br_ok = (r <= rr - br.0 - 1.0)
            || (b <= rb - br.1 - 1.0)
            || corner(
                (r - (rr - br.0)).max(0.0),
                (b - (rb - br.1)).max(0.0),
                br.0,
                br.1,
            );
        let bl_ok = (l >= rl + bl.0 + 1.0)
            || (b <= rb - bl.1 - 1.0)
            || corner(
                (rl + bl.0 - l).max(0.0),
                (b - (rb - bl.1)).max(0.0),
                bl.0,
                bl.1,
            );
        tl_ok && tr_ok && br_ok && bl_ok
    }
}

#[derive(Clone, Copy)]
pub(super) struct ClipCore {
    pub(super) primary: Rect,
    pub(super) secondary: Option<Rect>,
    pub(super) rounded: Option<RoundedCore>,
}

impl ClipCore {
    pub(super) fn single(rect: Rect) -> Self {
        Self {
            primary: rect,
            secondary: None,
            rounded: None,
        }
    }

    pub(super) fn contains(&self, l: f32, t: f32, r: f32, b: f32) -> bool {
        let inside = |c: Rect| l >= c.left() && t >= c.top() && r <= c.right() && b <= c.bottom();
        inside(self.primary)
            || self.secondary.is_some_and(inside)
            || self.rounded.is_some_and(|rc| rc.contains(l, t, r, b))
    }

    pub(super) fn intersect_rect(&self, l: f32, t: f32, r: f32, b: f32) -> Option<Rect> {
        let one = |c: Rect| {
            Rect::from_ltrb(
                l.max(c.left()),
                t.max(c.top()),
                r.min(c.right()),
                b.min(c.bottom()),
            )
        };
        match (one(self.primary), self.secondary.and_then(one)) {
            (Some(a), Some(b)) => Some(if a.width() * a.height() >= b.width() * b.height() {
                a
            } else {
                b
            }),
            (a, b) => a.or(b),
        }
    }
}

pub(super) enum LazyClipKind {
    Empty,
    IntegerRect(Rect),
    DeviceRect(Rect),
    Shape {
        shape: Shape,
        ts: Transform,
        dirty: Range<usize>,
    },
}

pub(super) struct LazyClip {
    pub(super) kind: LazyClipKind,
    pub(super) mask: OnceCell<Rc<Mask>>,
}

pub(super) enum RectClipTest {
    Outside,
    Inside,
    Crosses,
}

impl Raster {
    pub(super) fn has_active_clip(&self) -> bool {
        let Some(idx) = self.clips.len().checked_sub(1) else {
            return false;
        };
        self.clips[idx].is_some() || self.lazy_rect_clips.get(idx).is_some_and(Option::is_some)
    }

    pub(super) fn active_rect_clip(&self) -> Option<Rect> {
        self.rectangular_clip
            .filter(|(depth, _)| *depth == self.clips.len())
            .map(|(_, rect)| rect)
    }

    pub(super) fn pure_rect_clip(&self) -> Option<Rect> {
        self.clips
            .last()
            .is_some_and(Option::is_none)
            .then(|| self.active_rect_clip())
            .flatten()
    }

    pub(super) fn has_unmaterialized_lazy_clip(&self) -> bool {
        let Some(idx) = self.clips.len().checked_sub(1) else {
            return false;
        };
        self.clips[idx].is_none()
            && self
                .lazy_rect_clips
                .get(idx)
                .and_then(Option::as_ref)
                .is_some_and(|lazy| lazy.mask.get().is_none())
    }

    pub(super) fn shape_can_be_lazy(&self, shape: &Shape, ts: Transform) -> Option<Range<usize>> {
        if shape.rect.2 <= 0.0 || shape.rect.3 <= 0.0 {
            return None;
        }
        let path = rounded_rect(shape)?;
        let dev = self.device(ts);
        if !reach::within(path.bounds(), dev) {
            return None;
        }
        if self.has_active_clip() {
            let core = self.active_clip_core()?;
            if self.width > 8191
                || self.height > 8191
                || !dev.is_finite()
                || dev.kx != 0.0
                || dev.ky != 0.0
                || dev.sx <= 0.0
                || dev.sy <= 0.0
            {
                return None;
            }
            let b = path.bounds();
            let mut corners = [
                Point::from_xy(b.left(), b.top()),
                Point::from_xy(b.right(), b.bottom()),
            ];
            dev.map_points(&mut corners);
            let [x0, y0, x1, y1] = [corners[0].x, corners[0].y, corners[1].x, corners[1].y];
            if ![x0, y0, x1, y1]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 8191.0)
            {
                return None;
            }
            let slack = if shape.rounded() || shape.corners.is_some() {
                1.0
            } else {
                0.0
            };
            let left = (x0.floor() - slack).max(0.0);
            let top = (y0.floor() - slack).max(0.0);
            let right = (x1.ceil() + slack).min(self.width as f32);
            let bottom = (y1.ceil() + slack).min(self.height as f32);
            if !core.contains(left, top, right, bottom) {
                return None;
            }
        }
        let dirty = path
            .clone()
            .transform(dev)
            .map(|p| {
                let b = p.bounds();
                let top = (b.top().floor() - 2.0).clamp(0.0, self.height as f32) as usize;
                let bottom = (b.bottom().ceil() + 2.0).clamp(0.0, self.height as f32) as usize;
                top..bottom.max(top)
            })
            .unwrap_or(0..self.height as usize);
        Some(dirty)
    }

    pub(super) fn push_lazy_shape_clip(
        &mut self,
        shape: Shape,
        ts: Transform,
        dirty: Range<usize>,
        core: Option<ClipCore>,
    ) {
        self.lazy_rect_clips.resize_with(self.clips.len(), || None);
        self.lazy_rect_clips.push(Some(LazyClip {
            kind: LazyClipKind::Shape { shape, ts, dirty },
            mask: OnceCell::new(),
        }));
        self.clips.push(None);
        self.set_clip_core(core);
        self.remember_integer_clip(None);
    }

    pub(super) fn is_empty_clip(&self) -> bool {
        let Some(idx) = self.clips.len().checked_sub(1) else {
            return false;
        };
        self.clips[idx].is_none()
            && self
                .lazy_rect_clips
                .get(idx)
                .and_then(Option::as_ref)
                .is_some_and(|lazy| matches!(lazy.kind, LazyClipKind::Empty))
    }

    pub(super) fn push_empty_clip(&mut self) {
        self.lazy_rect_clips.resize_with(self.clips.len(), || None);
        self.lazy_rect_clips.push(Some(LazyClip {
            kind: LazyClipKind::Empty,
            mask: OnceCell::new(),
        }));
        self.clips.push(None);
        self.set_clip_core(None);
        self.remember_integer_clip(None);
        self.text_clips.push((0.0, 0.0, 0.0, 0.0));
    }

    fn active_device_rect_clip(&self) -> Option<Rect> {
        if !self.has_active_clip() {
            return Rect::from_xywh(0.0, 0.0, self.width as f32, self.height as f32);
        }
        let idx = self.clips.len() - 1;
        if self.clips[idx].is_some() {
            return self.active_rect_clip();
        }
        match self.lazy_rect_clips.get(idx)?.as_ref()?.kind {
            LazyClipKind::IntegerRect(rect) | LazyClipKind::DeviceRect(rect) => Some(rect),
            LazyClipKind::Empty | LazyClipKind::Shape { .. } => None,
        }
    }

    fn push_lazy_device_rect_clip(&mut self, rect: Rect) {
        let l = if rect.left().fract() == 0.0 {
            rect.left()
        } else {
            rect.left().ceil() + 1.0
        };
        let t = if rect.top().fract() == 0.0 {
            rect.top()
        } else {
            rect.top().ceil() + 1.0
        };
        let r = if rect.right().fract() == 0.0 {
            rect.right()
        } else {
            rect.right().floor() - 1.0
        };
        let b = if rect.bottom().fract() == 0.0 {
            rect.bottom()
        } else {
            rect.bottom().floor() - 1.0
        };
        let core = Rect::from_ltrb(l, t, r, b);
        self.lazy_rect_clips.resize_with(self.clips.len(), || None);
        self.lazy_rect_clips.push(Some(LazyClip {
            kind: LazyClipKind::DeviceRect(rect),
            mask: OnceCell::new(),
        }));
        self.clips.push(None);
        self.set_clip_core(core.map(ClipCore::single));
        self.remember_integer_clip(None);
    }

    pub(super) fn try_push_lazy_clip(
        &mut self,
        shape: &Shape,
        ts: Transform,
        bounds: crate::paint::Rect4,
        core: Option<ClipCore>,
    ) -> bool {
        if shape.rect.2 <= 0.0 || shape.rect.3 <= 0.0 {
            return false;
        }
        let dev = self.device(ts);
        let Some(path) = rounded_rect(shape) else {
            return false;
        };
        if !reach::within(path.bounds(), dev) {
            return false;
        }
        // Axis-aligned device rectangle clipping under an empty stack or
        // another axis-aligned device rectangle: detect disjoint empty clips
        // and combine non-overlapping edges into a single lazy rectangle.
        if self.width <= 8191
            && self.height <= 8191
            && dev.is_finite()
            && dev.kx == 0.0
            && dev.ky == 0.0
            && dev.sx > 0.0
            && dev.sy > 0.0
        {
            let b = path.bounds();
            let mut corners = [
                Point::from_xy(b.left(), b.top()),
                Point::from_xy(b.right(), b.bottom()),
            ];
            dev.map_points(&mut corners);
            let [x0, y0, x1, y1] = [corners[0].x, corners[0].y, corners[1].x, corners[1].y];
            if [x0, y0, x1, y1]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 8191.0)
            {
                let (w, h) = (self.width as f32, self.height as f32);
                if let Some(parent) = self.active_device_rect_clip() {
                    let slack = if shape.rounded() || shape.corners.is_some() {
                        1.0
                    } else {
                        0.0
                    };
                    if x1.ceil() + slack <= parent.left().floor().max(0.0)
                        || x0.floor() - slack >= parent.right().ceil().min(w)
                        || y1.ceil() + slack <= parent.top().floor().max(0.0)
                        || y0.floor() - slack >= parent.bottom().ceil().min(h)
                    {
                        self.push_empty_clip();
                        return true;
                    }
                    if !shape.rounded() && shape.corners.is_none() {
                        let cx0 = x0.max(0.0);
                        let cy0 = y0.max(0.0);
                        let cx1 = x1.min(w);
                        let cy1 = y1.min(h);
                        let l = cx0.max(parent.left());
                        let t = cy0.max(parent.top());
                        let r = cx1.min(parent.right());
                        let b = cy1.min(parent.bottom());
                        if l >= r || t >= b {
                            self.push_empty_clip();
                            return true;
                        }
                        let parent_int =
                            [parent.left(), parent.top(), parent.right(), parent.bottom()]
                                .iter()
                                .all(|v| v.fract() == 0.0);
                        let child_int = [cx0, cy0, cx1, cy1].iter().all(|v| v.fract() == 0.0);
                        let result_int = [l, t, r, b].iter().all(|v| v.fract() == 0.0);
                        let left_ok = cx0.min(parent.left()).ceil() <= l.floor();
                        let top_ok = cy0.min(parent.top()).ceil() <= t.floor();
                        let right_ok = r.ceil() <= cx1.max(parent.right()).floor();
                        let bottom_ok = b.ceil() <= cy1.max(parent.bottom()).floor();
                        let separate_axes = l.ceil() <= r.floor() && t.ceil() <= b.floor();
                        if left_ok
                            && top_ok
                            && right_ok
                            && bottom_ok
                            && separate_axes
                            && (result_int || parent_int || child_int)
                        {
                            if let Some(rect) = Rect::from_ltrb(l, t, r, b) {
                                if result_int {
                                    self.push_lazy_rect_clip(rect);
                                    self.text_clips.push(bounds);
                                    self.remember_integer_clip(Some(rect));
                                } else {
                                    self.push_lazy_device_rect_clip(rect);
                                    self.text_clips.push(bounds);
                                }
                                return true;
                            }
                        }
                    }
                }
            }
        }
        if let Some(dirty) = self.shape_can_be_lazy(shape, ts) {
            self.push_lazy_shape_clip(*shape, ts, dirty, core);
            self.text_clips.push(bounds);
            return true;
        }
        false
    }

    pub(super) fn build_lazy_mask(&self, lazy: &LazyClip) -> Mask {
        match &lazy.kind {
            LazyClipKind::Empty => self.new_clip_mask().expect("valid frame dimensions"),
            LazyClipKind::IntegerRect(rect) => self.build_rect_mask(*rect),
            LazyClipKind::DeviceRect(rect) => {
                let mut mask = self.new_clip_mask().expect("valid frame dimensions");
                mask.fill_path(
                    &PathBuilder::from_rect(*rect),
                    FillRule::Winding,
                    true,
                    Transform::identity(),
                );
                mask
            }
            LazyClipKind::Shape { shape, ts, .. } => {
                let mut mask = self.new_clip_mask().expect("valid frame dimensions");
                if let Some(path) = rounded_rect(shape) {
                    mask.fill_path(&path, FillRule::Winding, true, self.device(*ts));
                }
                mask
            }
        }
    }

    pub(super) fn paint_text(
        &mut self,
        text: &mut crate::text::TextEngine,
        paragraph: &crate::text::Paragraph,
        palette: &[crate::text::RunPaint],
        origin: (f32, f32),
        ts: Transform,
    ) {
        if self.is_empty_clip() {
            return;
        }
        let dev = self.device(ts);
        let scale = self.scale;
        let rect_clip = if dev.pre_scale(1.0 / scale, 1.0 / scale).is_identity() {
            self.pure_rect_clip().map(|r| {
                [
                    r.left() as i32,
                    r.top() as i32,
                    r.right() as i32,
                    r.bottom() as i32,
                ]
            })
        } else {
            None
        };
        let clip_core = if rect_clip.is_some() {
            None
        } else {
            self.active_clip_core().map(|c| {
                let r = c.primary;
                [
                    r.left() as i32,
                    r.top() as i32,
                    r.right() as i32,
                    r.bottom() as i32,
                ]
            })
        };
        let clip = self.text_clips.last().copied().unwrap_or((
            0.0,
            0.0,
            self.width as f32,
            self.height as f32,
        ));
        if rect_clip.is_none() && self.has_unmaterialized_lazy_clip() {
            let mut target = std::mem::take(&mut self.target);
            let mut resolve = || self.active_clip().cloned();
            target.draw_rows(|t| {
                text.paint_clipped_lazy(
                    t,
                    paragraph,
                    palette,
                    origin,
                    scale,
                    dev,
                    rect_clip,
                    clip_core,
                    clip,
                    &mut resolve,
                )
            });
            self.target = target;
            return;
        }
        let mask = if rect_clip.is_some() {
            None
        } else {
            self.active_clip().cloned()
        };
        self.target.draw_rows(|t| {
            text.paint_clipped_rect(
                t,
                paragraph,
                palette,
                origin,
                scale,
                dev,
                mask.as_deref(),
                rect_clip,
                clip_core,
                clip,
            )
        });
    }

    pub(super) fn active_clip_core(&self) -> Option<ClipCore> {
        if !self.has_active_clip() {
            return Rect::from_xywh(0.0, 0.0, self.width as f32, self.height as f32)
                .map(ClipCore::single);
        }
        let idx = self.clips.len() - 1;
        if let Some(core) = self.clip_cores.get(idx).copied().flatten() {
            return Some(core);
        }
        self.pure_rect_clip().map(ClipCore::single)
    }

    pub(super) fn set_clip_core(&mut self, core: Option<ClipCore>) {
        if let Some(len) = self.clips.len().checked_sub(1) {
            self.clip_cores.resize_with(len, || None);
            if self.clip_cores.len() == len {
                self.clip_cores.push(core);
            } else {
                self.clip_cores[len] = core;
            }
        }
    }

    pub(super) fn shape_clip_core(&self, shape: &Shape, ts: Transform) -> Option<ClipCore> {
        if shape.corners.is_some() || self.width > 8191 || self.height > 8191 {
            return None;
        }
        let dev = self.device(ts);
        if !dev.is_finite() || dev.kx != 0.0 || dev.ky != 0.0 || dev.sx <= 0.0 || dev.sy <= 0.0 {
            return None;
        }
        let (x, y, w, h) = shape.rect;
        if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let parent = self.active_clip_core()?;
        let left = x * dev.sx + dev.tx;
        let right = (x + w) * dev.sx + dev.tx;
        let top = y * dev.sy + dev.ty;
        let bottom = (y + h) * dev.sy + dev.ty;
        if ![left, right, top, bottom]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 8191.0)
        {
            return None;
        }
        let intersect_parent = |l: f32, t: f32, r: f32, b: f32| parent.intersect_rect(l, t, r, b);
        if !shape.rounded() {
            let l = if left.fract() == 0.0 {
                left
            } else {
                left.ceil() + 1.0
            };
            let t = if top.fract() == 0.0 {
                top
            } else {
                top.ceil() + 1.0
            };
            let r = if right.fract() == 0.0 {
                right
            } else {
                right.floor() - 1.0
            };
            let b = if bottom.fract() == 0.0 {
                bottom
            } else {
                bottom.floor() - 1.0
            };
            return intersect_parent(l, t, r, b).map(ClipCore::single);
        }
        if !shape.radii.iter().all(|&(rx, ry)| {
            rx.is_finite()
                && ry.is_finite()
                && rx >= 0.0
                && ry >= 0.0
                && rx <= w / 2.0
                && ry <= h / 2.0
        }) {
            return None;
        }
        let [tl, tr, br, bl] = shape.radii;
        let l_in = if left.fract() == 0.0 {
            left
        } else {
            left.ceil() + 1.0
        };
        let t_in = if top.fract() == 0.0 {
            top
        } else {
            top.ceil() + 1.0
        };
        let r_in = if right.fract() == 0.0 {
            right
        } else {
            right.floor() - 1.0
        };
        let b_in = if bottom.fract() == 0.0 {
            bottom
        } else {
            bottom.floor() - 1.0
        };
        let rounded = if parent.rounded.is_none() && parent.secondary.is_none() {
            intersect_parent(l_in, t_in, r_in, b_in).map(|bounds| RoundedCore {
                bounds,
                raw: [left, top, right, bottom],
                radii: shape.radii.map(|(rx, ry)| (rx * dev.sx, ry * dev.sy)),
            })
        } else {
            None
        };
        let vert = intersect_parent(
            l_in,
            (top + tl.1.max(tr.1) * dev.sy + 1.0).ceil(),
            r_in,
            (bottom - bl.1.max(br.1) * dev.sy - 1.0).floor(),
        );
        let horiz = intersect_parent(
            (left + tl.0.max(bl.0) * dev.sx + 1.0).ceil(),
            t_in,
            (right - tr.0.max(br.0) * dev.sx - 1.0).floor(),
            b_in,
        );
        match (vert, horiz) {
            (Some(a), Some(b)) => {
                if a.width() * a.height() >= b.width() * b.height() {
                    Some(ClipCore {
                        primary: a,
                        secondary: Some(b),
                        rounded,
                    })
                } else {
                    Some(ClipCore {
                        primary: b,
                        secondary: Some(a),
                        rounded,
                    })
                }
            }
            (Some(a), None) | (None, Some(a)) => Some(ClipCore {
                primary: a,
                secondary: None,
                rounded,
            }),
            (None, None) => None,
        }
    }

    pub(super) fn push_lazy_rect_clip(&mut self, rect: Rect) {
        self.lazy_rect_clips.resize_with(self.clips.len(), || None);
        self.lazy_rect_clips.push(Some(LazyClip {
            kind: LazyClipKind::IntegerRect(rect),
            mask: OnceCell::new(),
        }));
        self.clips.push(None);
        self.set_clip_core(Some(ClipCore::single(rect)));
    }

    pub(super) fn push_duplicate_clip(&mut self) {
        let Some(idx) = self.clips.len().checked_sub(1) else {
            self.clips.push(None);
            return;
        };
        let parent_core = self.clip_cores.get(idx).copied().flatten();
        if let Some(mask) = self.clips[idx].as_ref() {
            self.clips.push(Some(mask.clone()));
            self.set_clip_core(parent_core);
            return;
        }
        if let Some(Some(lazy)) = self.lazy_rect_clips.get(idx) {
            if let Some(mask) = lazy.mask.get() {
                let fallback = match &lazy.kind {
                    LazyClipKind::IntegerRect(rect) => Some(ClipCore::single(*rect)),
                    LazyClipKind::Empty
                    | LazyClipKind::DeviceRect(_)
                    | LazyClipKind::Shape { .. } => None,
                };
                self.clips.push(Some(mask.clone()));
                self.set_clip_core(parent_core.or(fallback));
            } else {
                match &lazy.kind {
                    LazyClipKind::Empty => {
                        self.lazy_rect_clips.resize_with(self.clips.len(), || None);
                        self.lazy_rect_clips.push(Some(LazyClip {
                            kind: LazyClipKind::Empty,
                            mask: OnceCell::new(),
                        }));
                        self.clips.push(None);
                        self.set_clip_core(None);
                    }
                    LazyClipKind::IntegerRect(rect) => self.push_lazy_rect_clip(*rect),
                    LazyClipKind::DeviceRect(rect) => self.push_lazy_device_rect_clip(*rect),
                    LazyClipKind::Shape { shape, ts, dirty } => {
                        self.push_lazy_shape_clip(*shape, *ts, dirty.clone(), parent_core)
                    }
                }
            }
            return;
        }
        self.clips.push(None);
        self.set_clip_core(parent_core);
    }

    pub(super) fn build_rect_mask(&self, rect: Rect) -> Mask {
        let mut mask = self.new_clip_mask().expect("valid frame dimensions");
        let width = self.width as usize;
        let height = self.height as usize;
        let left = (rect.left() as usize).min(width);
        let right = (rect.right() as usize).min(width);
        let top = (rect.top() as usize).min(height);
        let bottom = (rect.bottom() as usize).min(height);
        if left < right && top < bottom {
            let data = mask.data_mut();
            for row in data[top * width..bottom * width].chunks_exact_mut(width) {
                row[left..right].fill(255);
            }
        }
        mask
    }

    pub(super) fn test_rect_clip(&self, bounds: Rect, dev: Transform, clip: Rect) -> RectClipTest {
        if self.width > 8191
            || self.height > 8191
            || !dev.is_finite()
            || dev.kx != 0.0
            || dev.ky != 0.0
            || dev.sx <= 0.0
            || dev.sy <= 0.0
        {
            return RectClipTest::Crosses;
        }
        let mut corners = [
            Point::from_xy(bounds.left(), bounds.top()),
            Point::from_xy(bounds.right(), bounds.bottom()),
        ];
        dev.map_points(&mut corners);
        let [x0, y0, x1, y1] = [corners[0].x, corners[0].y, corners[1].x, corners[1].y];
        if ![x0, y0, x1, y1]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 8191.0)
        {
            return RectClipTest::Crosses;
        }
        let left = x0.floor() - 2.0;
        let top = y0.floor() - 2.0;
        let right = x1.ceil() + 2.0;
        let bottom = y1.ceil() + 2.0;
        if right <= clip.left()
            || bottom <= clip.top()
            || left >= clip.right()
            || top >= clip.bottom()
        {
            RectClipTest::Outside
        } else if left >= clip.left()
            && top >= clip.top()
            && right <= clip.right()
            && bottom <= clip.bottom()
        {
            RectClipTest::Inside
        } else {
            RectClipTest::Crosses
        }
    }

    pub(super) fn fill_rect_under_clip(&mut self, original: [f32; 4], color: [u8; 4]) -> bool {
        let Some((depth, damage)) = self.rectangular_clip else {
            return false;
        };
        if depth != self.clips.len() {
            return false;
        }
        let Some(rect) = Rect::from_ltrb(
            original[0].max(damage.left()),
            original[1].max(damage.top()),
            original[2].min(damage.right()),
            original[3].min(damage.bottom()),
        ) else {
            return true;
        };
        if color[3] == 255 {
            let pixel = tiny_skia::Color::from_rgba8(color[0], color[1], color[2], 255)
                .premultiply()
                .to_color_u8();
            self.target.draw_rows(|target| {
                let width = target.width() as usize;
                let top = rect.top() as usize;
                let bottom = rect.bottom() as usize;
                for row in target.pixels_mut()[top * width..bottom * width].chunks_exact_mut(width)
                {
                    row[rect.left() as usize..rect.right() as usize].fill(pixel);
                }
                top as u32..bottom as u32
            });
            return true;
        }
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            let c =
                tiny_skia::Color::from_rgba8(color[0], color[1], color[2], color[3]).premultiply();
            let rgba = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| (v * 255. + 0.5) as u16);
            self.target.draw_rows(|target| {
                let stride = target.width() as usize * 4;
                let left = rect.left() as usize * 4;
                let right = rect.right() as usize * 4;
                let top = rect.top() as usize;
                let bottom = rect.bottom() as usize;
                for row in target.data_mut()[top * stride..bottom * stride].chunks_exact_mut(stride)
                {
                    super::solid_rect::blend(&mut row[left..right], rgba);
                }
                top as u32..bottom as u32
            });
            true
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        false
    }

    pub(super) fn pop_clip_entry(&mut self) {
        let popped_depth = self.clips.len();
        let mask = self.clips.pop().flatten();
        let lazy = if self.lazy_rect_clips.len() == popped_depth {
            self.lazy_rect_clips.pop().flatten()
        } else {
            None
        };
        if self.clip_cores.len() == popped_depth {
            self.clip_cores.pop();
        }
        if let Some(mask) = mask {
            self.recycle_clip_mask(Some(mask));
        } else if let Some(lazy) = lazy {
            if let Some(mask) = lazy.mask.into_inner() {
                let dirty = match lazy.kind {
                    LazyClipKind::Empty => 0..0,
                    LazyClipKind::IntegerRect(rect) => {
                        let top = (rect.top() as usize).min(self.height as usize);
                        let bottom = (rect.bottom() as usize).min(self.height as usize);
                        top..bottom
                    }
                    LazyClipKind::DeviceRect(rect) => {
                        let top = (rect.top().floor() as usize).min(self.height as usize);
                        let bottom = (rect.bottom().ceil() as usize).min(self.height as usize);
                        top..bottom
                    }
                    LazyClipKind::Shape { dirty, .. } => dirty,
                };
                self.recycle_clip_mask_rows(Some(mask), dirty);
            }
        }
        if self.rectangular_clips.len() == popped_depth {
            self.rectangular_clips.pop();
        }
        self.rectangular_clip = self
            .clips
            .len()
            .checked_sub(1)
            .and_then(|idx| self.rectangular_clips.get(idx).copied().flatten())
            .map(|rect| (self.clips.len(), rect));
        self.text_clips.pop();
    }

    pub(super) fn recycle_clip_mask(&self, mask: Option<Rc<Mask>>) {
        self.recycle_clip_mask_rows(mask, 0..self.height as usize);
    }

    pub(super) fn recycle_clip_mask_rows(&self, mask: Option<Rc<Mask>>, dirty: Range<usize>) {
        let Some(mask) = mask else { return };
        if mask.width() != self.width || mask.height() != self.height {
            return;
        }
        // Only released coverage is reusable. Active and cached masks keep
        // their own Rc owners and must remain immutable.
        let Ok(mask) = Rc::try_unwrap(mask) else {
            return;
        };
        if mask.data().len() <= super::CLIP_CACHE_BYTES && self.spare_clip.borrow().is_none() {
            *self.spare_clip.borrow_mut() = Some(mask);
            return;
        }
        let mut pool = self.frame_clips.borrow_mut();
        if pool.len() < 4 {
            let h = self.height as usize;
            let start = dirty.start.min(h);
            let end = dirty.end.min(h).max(start);
            pool.push(PooledMask {
                mask,
                dirty: start..end,
            });
        }
    }

    pub(super) fn pop_masked(
        &mut self,
        shape: &Shape,
        mask: &Result<GradientPaint, [u8; 4]>,
        ts: Transform,
    ) {
        let Some((mut below, alpha)) = self.layers.pop() else {
            return;
        };
        let Some(layer) = self.target.take() else {
            self.target = Target::painted(below);
            return;
        };
        // The mask's pixels: the gradient (or its one colour) over the
        // border box, drawn as any fill is, then read as alpha.
        let alpha_mask = Pixmap::new(layer.width(), layer.height()).and_then(|blank| {
            self.target = Target::painted(blank);
            let clips = std::mem::take(&mut self.clips);
            let lazy_rect_clips = std::mem::take(&mut self.lazy_rect_clips);
            let clip_cores = std::mem::take(&mut self.clip_cores);
            let rectangular_clip = self.rectangular_clip.take();
            let rectangular_clips = std::mem::take(&mut self.rectangular_clips);
            let text_clips = std::mem::take(&mut self.text_clips);
            match mask {
                Ok(gradient) => self.fill_gradient(shape, gradient, ts),
                Err(color) => self.fill(shape, *color, ts),
            }
            self.clips = clips;
            self.lazy_rect_clips = lazy_rect_clips;
            self.clip_cores = clip_cores;
            self.rectangular_clip = rectangular_clip;
            self.rectangular_clips = rectangular_clips;
            self.text_clips = text_clips;
            self.target
                .take()
                .map(|p| Mask::from_pixmap(p.as_ref(), MaskType::Alpha))
        });
        let paint = PixmapPaint {
            opacity: alpha,
            ..PixmapPaint::default()
        };
        below.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            Transform::identity(),
            alpha_mask.as_ref(),
        );
        self.target = Target::painted(below);
    }
}

impl Raster {
    pub(super) fn integer_clip(&self, shape: &Shape, ts: Transform) -> Option<tiny_skia::Rect> {
        if self.width > 8191 || self.height > 8191 || shape.rounded() || shape.corners.is_some() {
            return None;
        }
        let [left, top, right, bottom] = super::image::integer_bounds(shape.rect, self.device(ts))?;
        let parent = if self.has_active_clip() {
            if let Some(rect) = self
                .rectangular_clip
                .filter(|(depth, _)| *depth == self.clips.len())
                .map(|(_, rect)| rect)
            {
                rect
            } else {
                let core = self.active_clip_core()?;
                let l = left.max(0.0);
                let t = top.max(0.0);
                let r = right.min(self.width as f32);
                let b = bottom.min(self.height as f32);
                if core.contains(l, t, r, b) {
                    tiny_skia::Rect::from_xywh(0., 0., self.width as f32, self.height as f32)?
                } else {
                    return None;
                }
            }
        } else {
            tiny_skia::Rect::from_xywh(0., 0., self.width as f32, self.height as f32)?
        };
        tiny_skia::Rect::from_ltrb(
            left.max(parent.left()),
            top.max(parent.top()),
            right.min(parent.right()),
            bottom.min(parent.bottom()),
        )
    }

    pub(super) fn remember_integer_clip(&mut self, rect: Option<tiny_skia::Rect>) {
        if let Some(len) = self.clips.len().checked_sub(1) {
            self.rectangular_clips.resize_with(len, || None);
            if self.rectangular_clips.len() == len {
                self.rectangular_clips.push(rect);
            } else {
                self.rectangular_clips[len] = rect;
            }
            self.rectangular_clip = rect.map(|r| (self.clips.len(), r));
        }
    }

    /// The current clip intersected with more shapes, as a mask of its own.
    pub(super) fn mask_with(&self, shapes: &[Shape], ts: Transform) -> Option<Mask> {
        if shapes.iter().any(|s| s.rect.2 <= 0.0 || s.rect.3 <= 0.0) {
            return self.new_clip_mask();
        }
        let dev = self.device(ts);
        // A clip tiny-skia cannot reach (an SVG viewport's or mask region's)
        // shows nothing.
        if shapes
            .iter()
            .filter_map(rounded_rect)
            .any(|p| !reach::within(p.bounds(), dev))
        {
            return self.new_clip_mask();
        }
        if let Some((depth, rect)) = self.rectangular_clip {
            if depth == self.clips.len() {
                let mut paths = shapes.iter().filter_map(rounded_rect);
                if let Some(first) = paths.next() {
                    // A proven integer clip rectangle has only 0/255
                    // coverage. Build the child once and clear outside it.
                    let mut mask = self.new_clip_mask()?;
                    mask.fill_path(&first, FillRule::Winding, true, dev);
                    let width = self.width as usize;
                    let (left, top, right, bottom) = (
                        rect.left() as usize,
                        rect.top() as usize,
                        rect.right() as usize,
                        rect.bottom() as usize,
                    );
                    let data = mask.data_mut();
                    data[..top * width].fill(0);
                    data[bottom * width..].fill(0);
                    for row in data[top * width..bottom * width].chunks_exact_mut(width) {
                        row[..left].fill(0);
                        row[right..].fill(0);
                    }
                    for path in paths {
                        mask.intersect_path(&path, FillRule::Winding, true, dev);
                    }
                    return Some(mask);
                }
            }
        }
        let mut m =
            match self.active_clip() {
                Some(c) => {
                    let mut paths = shapes.iter().filter_map(rounded_rect);
                    if let Some(first) = paths.next() {
                        let mut mask = self.new_clip_mask()?;
                        mask.fill_path(&first, FillRule::Winding, true, dev);
                        // Multiplication commutes for this first intersection. The
                        // new mask is zero outside the child's path bounds.
                        intersect(&mut mask, c, &first, dev, true);
                        for path in paths {
                            mask.intersect_path(&path, FillRule::Winding, true, dev);
                        }
                        return Some(mask);
                    }
                    (**c).clone()
                }
                None => {
                    let mut m = self.new_clip_mask()?;
                    if !self.clips.is_empty() {
                        m.data_mut().fill(255);
                        for path in shapes.iter().filter_map(rounded_rect) {
                            m.intersect_path(&path, FillRule::Winding, true, dev);
                        }
                        return Some(m);
                    }
                    let first = rounded_rect(shapes.first()?)?;
                    m.fill_path(&first, FillRule::Winding, true, dev);
                    return Some(shapes[1..].iter().filter_map(rounded_rect).fold(
                        m,
                        |mut m, p| {
                            m.intersect_path(&p, FillRule::Winding, true, dev);
                            m
                        },
                    ));
                }
            };
        for p in shapes.iter().filter_map(rounded_rect) {
            m.intersect_path(&p, FillRule::Winding, true, dev);
        }
        Some(m)
    }
}

pub(super) fn intersect_mask(mask: &mut Mask, parent: &Mask, path: &Path, dev: Transform) {
    intersect(mask, parent, path, dev, false);
}

fn intersect(mask: &mut Mask, parent: &Mask, path: &Path, dev: Transform, round: bool) {
    // A new path mask is zero outside its control bounds. Include AA slack;
    // tiny-skia tiles above 8191 pixels, where the full-mask path stays in use.
    let (width, height) = (mask.width() as usize, mask.height() as usize);
    let bounds = if width <= 8191 && height <= 8191 {
        path.clone().transform(dev).and_then(|p| {
            let b = p.bounds();
            let edges = [b.left(), b.top(), b.right(), b.bottom()];
            edges
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 8191.0)
                .then(|| {
                    [
                        (b.left().floor() - 2.0).clamp(0.0, width as f32) as usize,
                        (b.top().floor() - 2.0).clamp(0.0, height as f32) as usize,
                        (b.right().ceil() + 2.0).clamp(0.0, width as f32) as usize,
                        (b.bottom().ceil() + 2.0).clamp(0.0, height as f32) as usize,
                    ]
                })
        })
    } else {
        None
    };
    let [left, top, right, bottom] = bounds.unwrap_or([0, 0, width, height]);
    for y in top..bottom {
        let span = y * width + left..y * width + right;
        for (a, b) in mask.data_mut()[span.clone()]
            .iter_mut()
            .zip(&parent.data()[span])
        {
            *a = ((u16::from(*a) * u16::from(*b) + if round { 127 } else { 0 }) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::FillRule;

    #[test]
    fn empty_clip_hides_pixels_and_pop_restores_parent() {
        let identity = Transform::identity();
        let fill = Shape::rect((0., 0., 60., 60.));
        for parent in [
            None,
            Some(fill),
            Some(Shape::rect((5., 5., 40., 40.))),
            Some(Shape::new((5., 5., 40., 40.), [8.; 4])),
        ] {
            for (width, height) in [(20., 0.), (0., 20.), (0., 0.), (-1., 20.), (20., -1.)] {
                let mut r = Raster::transparent();
                r.begin(60., 60., 1.);
                if let Some(parent) = parent {
                    r.push_clip(&parent, identity);
                }
                let parent_mask = r.active_clip().cloned();
                r.push_clip(&Shape::rect((10., 10., width, height)), identity);
                r.fill(&fill, [255, 0, 0, 255], identity);
                assert!(
                    r.target.pixels().unwrap().data().iter().all(|b| *b == 0),
                    "parent={parent:?} empty={width}x{height}"
                );
                assert_eq!(r.text_clips.last(), Some(&(0., 0., 0., 0.)));
                r.pop_clip();
                assert_eq!(
                    r.active_clip().map(|m| m.data()),
                    parent_mask.as_ref().map(|m| m.data())
                );
                r.fill(&fill, [255, 0, 0, 255], identity);
                assert!(r.target.pixels().unwrap().data().iter().any(|b| *b != 0));
            }
        }
    }

    #[test]
    fn released_mask_storage_is_cleared_reused_and_bounded() {
        for scale in [1., 1.25, 1.5, 2.] {
            let mut r = Raster::new();
            r.begin(64., 56., scale);
            let identity = Transform::identity();
            let parent_shape = Shape::new((2.25, 4.5, 58., 48.), [5.; 4]);
            r.push_clip(&parent_shape, identity);
            let parent = r.active_clip().unwrap().clone();
            for shape in [
                Shape::new((4.25, 5.75, 28., 36.), [6.; 4]),
                Shape::rect((40., 8., 12., 12.)),
                Shape::new((10.125, 15.25, 35., 28.), [9.; 4]),
            ] {
                let mut expected = (*parent).clone();
                expected.intersect_path(
                    &rounded_rect(&shape).unwrap(),
                    FillRule::Winding,
                    true,
                    r.device(identity),
                );
                r.push_clip(&shape, identity);
                assert_eq!(r.active_clip().unwrap().data(), expected.data());
                assert_eq!(r.clip_allocations.get(), 2);
                r.pop_clip();
                assert!(r.spare_clip.borrow().is_some());
                assert_eq!(r.active_clip().unwrap().data(), parent.data());
            }
            r.pop_clip();
            assert_eq!(parent.data(), r.cached_clip.as_ref().unwrap().1.data());
            let blank = r.new_clip_mask().unwrap();
            assert!(blank.data().iter().all(|byte| *byte == 0));
            r.recycle_clip_mask(Some(std::rc::Rc::new(blank)));
            r.begin(65., 56., scale);
            assert!(r.spare_clip.borrow().is_none());
            let oversize = Mask::new(1025, 1024).unwrap();
            r.recycle_clip_mask(Some(std::rc::Rc::new(oversize)));
            assert!(r.spare_clip.borrow().is_none());
        }
    }

    #[test]
    fn integer_pane_clips_keep_fills_exact_across_nested_clips_and_pop() {
        use super::super::{solid, Color};
        for scale in [1., 1.25, 1.5, 2.] {
            for case in 0..5 {
                let mut r = Raster::new();
                r.begin(64., 56., scale);
                for (i, p) in r
                    .target
                    .pixels()
                    .unwrap()
                    .pixels_mut()
                    .iter_mut()
                    .enumerate()
                {
                    *p = Color::from_rgba8(31, (i * 37) as u8, 193, (i * 19) as u8)
                        .premultiply()
                        .to_color_u8();
                }
                let mut expected = r.target.pixels().unwrap().clone();
                let mut outer = Shape::rect((8., 12., 44., 36.));
                let mut transform = Transform::identity();
                match case {
                    1 => outer.rect.0 += 0.125,
                    2 => outer.radii = [(5., 7.); 4],
                    3 => transform = Transform::from_rotate_at(7., 30., 28.),
                    4 => transform = Transform::from_scale(-1., 1.).post_translate(64., 0.),
                    _ => {}
                }
                let mut masks = Vec::new();
                for (shape, ts) in [
                    (outer, transform),
                    (Shape::rect((16., 8., 40., 36.)), Transform::identity()),
                    (
                        Shape::new((20.25, 15.5, 30., 28.), [4.; 4]),
                        Transform::identity(),
                    ),
                ] {
                    let mut mask = masks.last().cloned().unwrap_or_else(|| {
                        let mut mask = Mask::new(r.width, r.height).unwrap();
                        mask.data_mut().fill(255);
                        mask
                    });
                    mask.intersect_path(
                        &rounded_rect(&shape).unwrap(),
                        FillRule::Winding,
                        true,
                        r.device(ts),
                    );
                    masks.push(mask);
                    r.push_clip(&shape, ts);
                    assert_eq!(
                        r.active_clip().unwrap().data(),
                        masks.last().unwrap().data()
                    );
                    if case == 0 && masks.len() < 3 {
                        assert_eq!(r.rectangular_clip.unwrap().0, r.clips.len());
                    }
                    for alpha in [0, 1, 127, 254, 255] {
                        for bounds in [
                            (-4., 0., 72., 60.),
                            (20., 24., 12., 8.),
                            (17., 17., 1., 1.),
                            (56., 48., 4., 4.),
                        ] {
                            let fill = Shape::rect(bounds);
                            let color = [83, 215, 151, alpha];
                            r.fill(&fill, color, Transform::identity());
                            expected.fill_path(
                                &rounded_rect(&fill).unwrap(),
                                &solid(color),
                                FillRule::Winding,
                                r.device(Transform::identity()),
                                masks.last(),
                            );
                            assert_eq!(
                                r.target.pixels().unwrap().data(),
                                expected.data(),
                                "scale={scale} case={case} depth={} alpha={alpha} fill={bounds:?}",
                                masks.len()
                            );
                        }
                    }
                }
                while !masks.is_empty() {
                    masks.pop();
                    r.pop_clip();
                    let fill = Shape::rect((0.25, 0.5, 63., 55.));
                    r.fill(&fill, [117, 43, 201, 255], Transform::identity());
                    expected.fill_path(
                        &rounded_rect(&fill).unwrap(),
                        &solid([117, 43, 201, 255]),
                        FillRule::Winding,
                        r.device(Transform::identity()),
                        masks.last(),
                    );
                    assert_eq!(
                        r.target.pixels().unwrap().data(),
                        expected.data(),
                        "pop scale={scale} case={case} depth={}",
                        masks.len()
                    );
                }
            }
        }
    }

    #[test]
    fn bounded_child_intersection_preserves_parent_coverage_and_order() {
        for scale in [1., 1.25, 1.5, 2.] {
            for transform in [
                Transform::identity(),
                Transform::from_translate(-3.75, 5.125),
                Transform::from_rotate_at(17., 25., 25.),
            ] {
                let mut r = Raster::new();
                r.begin(60., 60., scale);
                let mut parent = Shape::rect((2.25, 1.125, 45.5, 42.75));
                parent.radii = [(8.25, 11.5); 4];
                r.push_clip(&parent, Transform::identity());
                let mut child = Shape::rect((4.5, -2.25, 38.125, 32.75));
                child.radii = [(7.125, 9.25); 4];
                for shapes in [
                    vec![],
                    vec![child],
                    vec![child, parent],
                    vec![Shape::rect((0., 0., 0., 0.)), child, parent],
                    vec![child, Shape::rect((10., 10., 20., 0.)), parent],
                    vec![child, parent, Shape::rect((10., 10., 0., 20.))],
                    vec![Shape::rect((100., 100., 10., 10.))],
                ] {
                    let mut reference = (**r.active_clip().unwrap()).clone();
                    for shape in &shapes {
                        let Some(path) = rounded_rect(shape) else {
                            reference.data_mut().fill(0);
                            break;
                        };
                        reference.intersect_path(
                            &path,
                            FillRule::Winding,
                            true,
                            r.device(transform),
                        );
                    }
                    let actual = r.mask_with(&shapes, transform).unwrap();
                    assert_eq!(
                        actual.data(),
                        reference.data(),
                        "scale={scale} transform={transform:?} shapes={shapes:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn nested_rounded_parent_and_inset_content_clip_matches_reference_without_mask_alloc() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0, 3.0] {
            for dy in [0.0_f32, 0.25, 0.375] {
                let mut r = Raster::new();
                // Oversize (> 1 MiB at scale >= 2, or second parentless clip) so lazy shape applies.
                r.begin(260., 96., scale);
                let id = Transform::identity();
                // Consume first-clip slot with a non-viewport integer rect so the rounded parent uses the lazy shape path.
                r.push_clip(&Shape::rect((1., 1., 258., 94.)), id);
                r.pop_clip();
                let parent = Shape::new((13., 15. + dy, 220., 38.), [9.; 4]);
                let child = Shape::rect((23., 25. + dy, 200., 18.));
                let fill = Shape::rect((26., 28. + dy, 120., 12.));
                let dev = r.device(id);
                let mut expected_mask = Mask::new(r.width, r.height).unwrap();
                expected_mask.fill_path(
                    &rounded_rect(&parent).unwrap(),
                    FillRule::Winding,
                    true,
                    dev,
                );
                expected_mask.intersect_path(
                    &rounded_rect(&child).unwrap(),
                    FillRule::Winding,
                    true,
                    dev,
                );
                let mut expected = r.target.pixels().unwrap().clone();
                let color = [23, 40, 63, 220];
                expected.fill_path(
                    &rounded_rect(&fill).unwrap(),
                    &super::super::solid(color),
                    FillRule::Winding,
                    dev,
                    Some(&expected_mask),
                );
                r.push_clip(&parent, id);
                r.push_clip(&child, id);
                r.fill(&fill, color, id);
                r.pop_clip();
                r.pop_clip();
                assert_eq!(
                    r.target.pixels().unwrap().data(),
                    expected.data(),
                    "scale={scale} dy={dy}"
                );
                if scale >= 2.0 {
                    assert_eq!(
                        r.clip_allocations.get(),
                        0,
                        "scale={scale} dy={dy} should not allocate masks"
                    );
                }
            }
        }
    }
}
