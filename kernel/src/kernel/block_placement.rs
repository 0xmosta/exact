//! Where an owner's root lies in its block by its own placement with nothing cleared (LLP 1123 D3, "A
//! root its own placement sets in"), which its clearance and its subtree's reach leave alone.
use super::{is_owner, BlockAxis, Held};
use crate::arena::NodeArena;

/// How far in from each edge of its block `held`'s root lies by its own placement with nothing cleared, top
/// right bottom left (D3, "A root its own placement sets in"), at least 0: on an edge its own rows pin (an
/// absolutely positioned root's inset with its margin there, an in-flow root's margin, and the far edge of a
/// root its own size fixes, pinned at the near one), how far in; 0 on an edge nothing pins, which follows its
/// content root's edge, on an axis its block does not size (a maximum, a region, its content), and for a row
/// that reads its containing block (a percentage, a container unit). An over-constrained root's end inset is ignored as CSS ignores it (CSS 2
/// §10.3.7, §10.6.4), and centring `auto` margins pin neither edge.
pub(crate) fn own_offset(arena: &NodeArena, held: &Held) -> [f32; 4] {
    use crate::style::Placing;
    let sizes = |axis: BlockAxis| {
        matches!(
            axis,
            BlockAxis::Is(_) | BlockAxis::Fill(_) | BlockAxis::Stretch(_)
        )
    };
    let axes = [sizes(held.block.width), sizes(held.block.height)];
    // A root whose own rows set no inset and no margin, as most do, is placed by none; one whose rows read a
    // container unit, an observation or its own local insets, each of which moves with what its host clears,
    // places nothing by them
    use crate::generated::StyleId::{
        Bottom, Left, MarginBottom, MarginLeft, MarginRight, MarginTop, Right, Top,
    };
    let mask = &arena.style(held.slot).mask;
    let rows = [
        Top,
        Right,
        Bottom,
        Left,
        MarginTop,
        MarginRight,
        MarginBottom,
        MarginLeft,
    ];
    let readers = &arena.readers;
    if !axes.contains(&true)
        || !rows.iter().any(|&r| mask.has(r))
        || readers.container.contains(held.slot)
        || readers.observed.contains_key(&held.slot)
        || readers.local.contains(held.slot)
    {
        return [0.0; 4];
    }
    let rows = crate::style::placement_rows(arena, held.slot);
    let lengths = [held.block.width.length(), held.block.height.length()];
    let rtl = crate::kernel::owner::rtl(arena, held.slot);
    let px = |p: Placing| match p {
        Placing::Length(v) => Some(v),
        _ => None,
    };
    let mut out = [0.0f32; 4];
    let blocks = [held.block.width, held.block.height];
    for axis in (0..2).filter(|&a| axes[a]) {
        let (start, end) = if axis == 0 { (3, 1) } else { (0, 2) };
        // An axis any of whose rows reads its containing block places nothing on either edge
        let rows_here = [
            rows.inset[start],
            rows.inset[end],
            rows.margin[start],
            rows.margin[end],
            rows.size[axis],
        ];
        if rows_here.contains(&Placing::Reads) {
            continue;
        }
        // A block that sizes the root itself (`Fill`, and `Stretch` for an automatic size) leaves its start pin
        // alone to place it, its own size and end inset given way (`apply`)
        let given = match blocks[axis] {
            BlockAxis::Fill(_) => true,
            BlockAxis::Stretch(_) => rows.size[axis] == Placing::Auto,
            _ => false,
        };
        let (block, size) = (lengths[axis], px(rows.size[axis]).filter(|_| !given));
        let auto = |e: usize| rows.margin[e] == Placing::Auto;
        let margin = |e: usize| {
            if auto(e) {
                Some(0.0)
            } else {
                px(rows.margin[e])
            }
        };
        let pin = |e: usize| px(rows.inset[e]).zip(margin(e)).map(|(i, m)| i + m);
        let (near, far) = match rows.out_of_flow {
            true => match (px(rows.inset[start]), px(rows.inset[end]), size) {
                (Some(_), Some(_), Some(_)) if auto(start) || auto(end) => (None, None),
                (Some(_), Some(_), Some(_)) if axis == 0 && rtl => (None, pin(end)),
                (Some(_), Some(_), Some(_)) => (pin(start), None),
                _ => (pin(start), pin(end)),
            },
            // In flow, margins place it, and an automatic width stretches between them; a fixed width sits at
            // the start edge of its direction, and `auto` margins centre it
            false => match (axis, rows.size[axis]) {
                (0, Placing::Auto) => (margin(start), margin(end)),
                (0, Placing::Length(_)) if auto(start) || auto(end) => (None, None),
                (0, Placing::Length(_)) if rtl => (None, margin(end)),
                (0, Placing::Length(_)) => (margin(start), None),
                (1, _) => (margin(start), None),
                _ => (None, None),
            },
        };
        let far = far.filter(|_| !given);
        let (near, far) = match (near, far, size) {
            (Some(n), None, Some(w)) => (Some(n), Some(block - n - w)),
            (None, Some(f), Some(w)) => (Some(block - f - w), Some(f)),
            (near, far, _) => (near, far),
        };
        out[start] = near.map_or(0.0, |v: f32| v.max(0.0));
        out[end] = far.map_or(0.0, |v: f32| v.max(0.0));
        // A pair of offsets that crosses the block places nothing a band could clear
        if out[start] + out[end] > block {
            (out[start], out[end]) = (0.0, 0.0);
        }
    }
    out
}

/// How far in from each edge of its block `slot`'s root lies by its own placement ([`own_offset`]), 0 for a
/// box that is no content owner's root.
pub(crate) fn root_offset(arena: &NodeArena, slot: u32) -> [f32; 4] {
    match arena.blocks.held(slot).filter(|b| is_owner(arena, b)) {
        Some(held) => own_offset(arena, held),
        None => [0.0; 4],
    }
}

/// A `Content` axis's root percentages, which its answer would decide, as
/// CSS takes a cyclic percentage (CSS Sizing 3 §5.2.1): `auto` for a
/// preferred size and `none` for a maximum that holds one, and a minimum's
/// percentage terms resolved against zero. A length and a sizing keyword
/// keep theirs.
pub(super) fn cyclic(block: super::HostBlock, s: &mut taffy::style::Style) {
    use crate::style::{calc_has_percent, resolve_calc};
    use taffy::style::CompactLength;
    use taffy::util::MaybeResolve;
    let is_cyclic = |d: taffy::Dimension| {
        let raw = d.into_raw();
        raw.tag() == CompactLength::PERCENT_TAG
            || (raw.has_calc() && calc_has_percent(raw.calc_value()))
    };
    let clear =
        |size: &mut taffy::Dimension, min: &mut taffy::Dimension, max: &mut taffy::Dimension| {
            if is_cyclic(*size) {
                *size = taffy::Dimension::auto();
            }
            if is_cyclic(*min) {
                // A length, zero included: `auto` would let an aspect ratio's automatic minimum grow the box to its content
                let floor = min.maybe_resolve(Some(0.0), resolve_calc).unwrap_or(0.0);
                *min = taffy::Dimension::length(floor.max(0.0));
            }
            if is_cyclic(*max) {
                *max = taffy::Dimension::auto();
            }
        };
    if let BlockAxis::Content(_) = block.width {
        clear(
            &mut s.size.width,
            &mut s.min_size.width,
            &mut s.max_size.width,
        );
    }
    if let BlockAxis::Content(_) = block.height {
        clear(
            &mut s.size.height,
            &mut s.min_size.height,
            &mut s.max_size.height,
        );
    }
}

impl crate::Kernel {
    /// Under the owner layout, the allocation rectangle of `view`'s block in its layout space
    /// (`origin` and `used` size) when `view` is a content owner (LLP 1123 D2, D3). Returns `None`
    /// when the owner layout is off, `view` is not an owner (including top-layer and bar-item
    /// boxes), its block is hidden, or its block has zero size.
    pub fn owner_block(&self, view: crate::ViewId) -> Option<crate::Frame> {
        if !self.owner_layout() {
            return None;
        }
        let slot = self.arena.slot_of(view)?;
        let held = self.arena.blocks.held(slot)?;
        if !is_owner(&self.arena, held)
            || held.bar_item
            || held.hidden
            || held.used.0 <= 0.0
            || held.used.1 <= 0.0
        {
            return None;
        }
        Some(crate::Frame {
            x: held.origin.0,
            y: held.origin.1,
            width: held.used.0,
            height: held.used.1,
        })
    }
}
