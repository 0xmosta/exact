//! Width media rule helpers on [`MediaRow`] and [`Plan`] (LLP 1048.003 D3).
use crate::{MediaRow, NodesId, Plan};

/// Flag bit: the query has a lower width bound.
pub const MEDIA_HAS_MIN: u8 = 1 << 0;
/// Flag bit: the lower width bound is inclusive (`>=` / `min-width`).
pub const MEDIA_MIN_INCLUSIVE: u8 = 1 << 1;
/// Flag bit: the query has an upper width bound.
pub const MEDIA_HAS_MAX: u8 = 1 << 2;
/// Flag bit: the upper width bound is inclusive (`<=` / `max-width`).
pub const MEDIA_MAX_INCLUSIVE: u8 = 1 << 3;

const MEDIA_ALL_FLAGS: u8 =
    MEDIA_HAS_MIN | MEDIA_MIN_INCLUSIVE | MEDIA_HAS_MAX | MEDIA_MAX_INCLUSIVE;

impl MediaRow {
    /// Whether this row's flags and bounds describe a valid, satisfiable width interval.
    pub fn is_valid(&self) -> bool {
        if self.flags & !MEDIA_ALL_FLAGS != 0 {
            return false;
        }
        let has_min = self.flags & MEDIA_HAS_MIN != 0;
        let has_max = self.flags & MEDIA_HAS_MAX != 0;
        if !has_min && !has_max {
            return false;
        }
        if !self.min_px.is_finite() || !self.max_px.is_finite() {
            return false;
        }
        if has_min && self.min_px < 0.0 {
            return false;
        }
        if has_max {
            if self.max_px < 0.0 {
                return false;
            }
            if self.max_px == 0.0 && (self.flags & MEDIA_MAX_INCLUSIVE == 0) {
                return false;
            }
        }
        if has_min && has_max {
            if self.min_px > self.max_px {
                return false;
            }
            if self.min_px == self.max_px
                && ((self.flags & MEDIA_MIN_INCLUSIVE == 0)
                    || (self.flags & MEDIA_MAX_INCLUSIVE == 0))
            {
                return false;
            }
        }
        true
    }

    /// Whether a viewport of `width` CSS pixels satisfies this width media rule.
    pub fn matches(&self, width: f64) -> bool {
        let min_ok = self.flags & MEDIA_HAS_MIN == 0
            || if self.flags & MEDIA_MIN_INCLUSIVE != 0 {
                width >= self.min_px
            } else {
                width > self.min_px
            };
        let max_ok = self.flags & MEDIA_HAS_MAX == 0
            || if self.flags & MEDIA_MAX_INCLUSIVE != 0 {
                width <= self.max_px
            } else {
                width < self.max_px
            };
        min_ok && max_ok
    }

    /// Canonical CSS media condition (without leading `@media `).
    pub fn to_css(&self) -> String {
        let has_min = self.flags & MEDIA_HAS_MIN != 0;
        let min_inc = self.flags & MEDIA_MIN_INCLUSIVE != 0;
        let has_max = self.flags & MEDIA_HAS_MAX != 0;
        let max_inc = self.flags & MEDIA_MAX_INCLUSIVE != 0;
        if has_min && has_max && self.min_px == self.max_px && min_inc && max_inc {
            return format!("(width:{}px)", fmt_px(self.min_px));
        }
        let min_part = has_min.then(|| {
            if min_inc {
                format!("(min-width:{}px)", fmt_px(self.min_px))
            } else {
                format!("(width > {}px)", fmt_px(self.min_px))
            }
        });
        let max_part = has_max.then(|| {
            if max_inc {
                format!("(max-width:{}px)", fmt_px(self.max_px))
            } else {
                format!("(width < {}px)", fmt_px(self.max_px))
            }
        });
        match (min_part, max_part) {
            (Some(lo), Some(hi)) => format!("{lo} and {hi}"),
            (Some(lo), None) => lo,
            (None, Some(hi)) => hi,
            (None, None) => String::new(),
        }
    }
}

fn fmt_px(px: f64) -> String {
    let v = if px == 0.0 { 0.0 } else { px };
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl Plan {
    /// Width media rules attached to `node`, in source cascade order.
    pub fn media_for(&self, node: NodesId) -> &[MediaRow] {
        let start = self.media.partition_point(|m| m.node.0 < node.0);
        let len = self.media[start..]
            .iter()
            .take_while(|m| m.node == node)
            .count();
        &self.media[start..start + len]
    }

    /// Whether any width media rule in this plan changes match state between `old_width` and `new_width`.
    pub fn media_matches_differ(&self, old_width: f64, new_width: f64) -> bool {
        self.media
            .iter()
            .any(|m| m.matches(old_width) != m.matches(new_width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_does_not_match_a_width_bound() {
        for bounds in [MEDIA_HAS_MIN, MEDIA_HAS_MAX, MEDIA_HAS_MIN | MEDIA_HAS_MAX] {
            for inclusivity in [
                0,
                MEDIA_MIN_INCLUSIVE,
                MEDIA_MAX_INCLUSIVE,
                MEDIA_MIN_INCLUSIVE | MEDIA_MAX_INCLUSIVE,
            ] {
                let mut rule = MediaRow {
                    node: NodesId(0),
                    flags: bounds | inclusivity,
                    min_px: 100.0,
                    max_px: 200.0,
                    bindings: crate::BindingsRange { start: 0, len: 0 },
                };
                assert!(rule.matches(150.0));
                assert!(!rule.matches(f64::NAN), "flags={:#06b}", rule.flags);
                rule.min_px = f64::NAN;
                assert_eq!(rule.matches(150.0), bounds & MEDIA_HAS_MIN == 0);
                rule.min_px = 100.0;
                rule.max_px = f64::NAN;
                assert_eq!(rule.matches(150.0), bounds & MEDIA_HAS_MAX == 0);
            }
        }
    }
}
