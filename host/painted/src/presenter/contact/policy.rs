//! CSS `touch-action` direction set and per-axis ancestor walk
//! (LLP 1057.001 §1 rule 2, §2).
use crate::paint::effective_overflow;
use exact_kernel::{Kernel, NodeKey, Overflow, TouchAction};

/// Four physical scroll directions permitted to platform panning.
///
/// Directions follow Pointer Events physical scroll semantics and do not mirror
/// in right-to-left layouts:
/// - `LEFT` (`pan-left`): finger moves right (`dx > 0`), `scrollLeft` decreases.
/// - `RIGHT` (`pan-right`): finger moves left (`dx < 0`), `scrollLeft` increases.
/// - `UP` (`pan-up`): finger moves down (`dy > 0`), `scrollTop` decreases.
/// - `DOWN` (`pan-down`): finger moves up (`dy < 0`), `scrollTop` increases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::presenter) struct PanSet(u8);

impl PanSet {
    pub(in crate::presenter) const NONE: Self = Self(0);
    pub(in crate::presenter) const LEFT: Self = Self(1 << 0);
    pub(in crate::presenter) const RIGHT: Self = Self(1 << 1);
    pub(in crate::presenter) const UP: Self = Self(1 << 2);
    pub(in crate::presenter) const DOWN: Self = Self(1 << 3);
    pub(in crate::presenter) const X: Self = Self(Self::LEFT.0 | Self::RIGHT.0);
    pub(in crate::presenter) const Y: Self = Self(Self::UP.0 | Self::DOWN.0);
    pub(in crate::presenter) const ALL: Self = Self(Self::X.0 | Self::Y.0);

    pub(in crate::presenter) const fn union(self, other: Self) -> Self {
        debug_assert!((self.0 | other.0) & !Self::ALL.0 == 0);
        Self(self.0 | other.0)
    }

    pub(in crate::presenter) const fn intersect(self, other: Self) -> Self {
        debug_assert!((self.0 | other.0) & !Self::ALL.0 == 0);
        Self(self.0 & other.0)
    }

    /// Undirected axis booleans: an axis is given when either of its directions is.
    pub(in crate::presenter) const fn axes(self) -> (bool, bool) {
        debug_assert!(self.0 & !Self::ALL.0 == 0);
        (self.0 & Self::X.0 != 0, self.0 & Self::Y.0 != 0)
    }

    /// Axes kept from platform panning: kept when neither direction is given.
    pub(in crate::presenter) const fn kept_axes(self) -> (bool, bool) {
        let (x, y) = self.axes();
        (!x, !y)
    }
}

/// Result of one per-axis `touch-action` ancestor walk (LLP 1057.001 §1 rule 2).
///
/// `allowed` intersects the four physical directions along each axis's path.
/// `axis_allowed` intersects each visited node's undirected axis permissions
/// along that same path so current two-bit consumers keep directional keywords
/// acting as their axis whenever the walk boundaries coincide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::presenter) struct Walk {
    pub(in crate::presenter) allowed: PanSet,
    axis_allowed: (bool, bool),
}

impl Walk {
    const NONE: Self = Self {
        allowed: PanSet::NONE,
        axis_allowed: (false, false),
    };
    const ALL: Self = Self {
        allowed: PanSet::ALL,
        axis_allowed: (true, true),
    };

    const fn keep_open_axes(self, open: (bool, bool)) -> Self {
        let mut closed = PanSet::NONE;
        if !open.0 {
            closed = closed.union(PanSet::X);
        }
        if !open.1 {
            closed = closed.union(PanSet::Y);
        }
        Self {
            allowed: self.allowed.intersect(closed),
            axis_allowed: (
                self.axis_allowed.0 && !open.0,
                self.axis_allowed.1 && !open.1,
            ),
        }
    }

    /// Undirected axes kept from platform panning for current two-bit consumers.
    pub(in crate::presenter) const fn axis_kept(self) -> (bool, bool) {
        // Every direction surviving four-way intersection also survives per-node
        // axis intersection along the same path.
        debug_assert!(
            (!self.allowed.axes().0 || self.axis_allowed.0)
                && (!self.allowed.axes().1 || self.axis_allowed.1)
        );
        (!self.axis_allowed.0, !self.axis_allowed.1)
    }
}

/// Physical scroll directions an authored `touch-action` gives to platform panning.
///
/// Exhaustive over [`TouchAction`] so a newly added kernel value fails to compile
/// until placed here.
pub(in crate::presenter) const fn gives(action: TouchAction) -> PanSet {
    use TouchAction as T;
    match action {
        T::Auto | T::Manipulation | T::PanXPanY | T::PanXPanYPinchZoom => PanSet::ALL,
        T::None | T::PinchZoom => PanSet::NONE,
        T::PanX | T::PanXPinchZoom => PanSet::X,
        T::PanY | T::PanYPinchZoom => PanSet::Y,
        T::PanLeft | T::PanLeftPinchZoom => PanSet::LEFT,
        T::PanRight | T::PanRightPinchZoom => PanSet::RIGHT,
        T::PanUp | T::PanUpPinchZoom => PanSet::UP,
        T::PanDown | T::PanDownPinchZoom => PanSet::DOWN,
        T::PanLeftPanY | T::PanLeftPanYPinchZoom => PanSet::LEFT.union(PanSet::Y),
        T::PanRightPanY | T::PanRightPanYPinchZoom => PanSet::RIGHT.union(PanSet::Y),
        T::PanXPanUp | T::PanXPanUpPinchZoom => PanSet::X.union(PanSet::UP),
        T::PanXPanDown | T::PanXPanDownPinchZoom => PanSet::X.union(PanSet::DOWN),
        T::PanLeftPanUp | T::PanLeftPanUpPinchZoom => PanSet::LEFT.union(PanSet::UP),
        T::PanLeftPanDown | T::PanLeftPanDownPinchZoom => PanSet::LEFT.union(PanSet::DOWN),
        T::PanRightPanUp | T::PanRightPanUpPinchZoom => PanSet::RIGHT.union(PanSet::UP),
        T::PanRightPanDown | T::PanRightPanDownPinchZoom => PanSet::RIGHT.union(PanSet::DOWN),
    }
}

const fn scrolls(overflow: Overflow) -> bool {
    matches!(overflow, Overflow::Auto | Overflow::Scroll)
}

/// Physical scroll directions and per-node axis permissions permitted to
/// platform panning for a contact on `hit` (LLP 1057.001 §1 rule 2).
///
/// Intersects each axis independently from `hit` up to and including the nearest
/// ancestor whose effective overflow on that axis is `auto` or `scroll`, whether
/// or not its content overflows; `hidden` and `clip` do not end the walk.
/// One-sided: if `hit` or an ancestor link is missing, or the walk reaches the
/// live-node bound, every still-open axis is kept for the page.
pub(in crate::presenter) fn walk(kernel: &Kernel, hit: NodeKey) -> Walk {
    let Some(mut node) = kernel.node_by_key(hit) else {
        return Walk::NONE;
    };
    let mut result = Walk::ALL;
    let mut open = (true, true);
    let bound = kernel.live_count();
    debug_assert!(bound > 0);
    for _ in 0..bound {
        let own = gives(node.style.touch_action);
        let own_axes = own.axes();
        if open.0 {
            result.allowed = result.allowed.intersect(own.union(PanSet::Y));
            result.axis_allowed.0 &= own_axes.0;
        }
        if open.1 {
            result.allowed = result.allowed.intersect(own.union(PanSet::X));
            result.axis_allowed.1 &= own_axes.1;
        }
        let (ox, oy) = effective_overflow(&node);
        if scrolls(ox) {
            open.0 = false;
        }
        if scrolls(oy) {
            open.1 = false;
        }
        if !open.0 && !open.1 {
            return result;
        }
        let Some(parent_id) = node.parent else {
            return result;
        };
        let Some(parent) = kernel.node(parent_id) else {
            debug_assert!(
                false,
                "dangling parent {parent_id} during touch-action walk"
            );
            return result.keep_open_axes(open);
        };
        node = parent;
    }
    debug_assert!(false, "touch-action walk exceeded {bound} live nodes");
    result.keep_open_axes(open)
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
