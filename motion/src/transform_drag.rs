//! Axis confinement and range bounds for 1-axis transform drags
//! (LLP 1057.001 §4, expo/exact#2534).

use crate::length::parse_length_percentage;
use crate::parse::split_top_level;
use crate::property::Value;

/// Which translate axes a `transformDragFor` binding permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransformDragAxis {
    /// Free two-axis pan and pinch (the default photo binding).
    #[default]
    Both,
    /// Horizontal drag only; vertical pan is rejected and pinch is disabled.
    X,
    /// Vertical drag only; horizontal pan is rejected and pinch is disabled.
    Y,
}

impl TransformDragAxis {
    /// Parse a `transformDragAxis` attribute value (`"both"`, `"x"`, or `"y"`).
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "both" => Some(Self::Both),
            "x" => Some(Self::X),
            "y" => Some(Self::Y),
            _ => None,
        }
    }

    /// Canonical wire/attribute spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::X => "x",
            Self::Y => "y",
        }
    }

    /// Whether this binding is confined to a single axis (`X` or `Y`).
    pub fn is_confined(self) -> bool {
        !matches!(self, Self::Both)
    }
}

fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// One CSS `<length-percentage>` bound term stored as canonical `px + pct%` bits
/// so `TransformDragBounds` stays `Copy + PartialEq + Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundTerm {
    px_bits: u64,
    pct_bits: u64,
}

impl BoundTerm {
    /// Construct a canonical bound term from finite pixel and percentage parts.
    pub fn new(px: f64, pct: f64) -> Option<Self> {
        (px.is_finite() && pct.is_finite()).then(|| Self {
            px_bits: canonical_bits(px),
            pct_bits: canonical_bits(pct),
        })
    }

    /// Pixel component in logical points.
    pub fn px(self) -> f64 {
        f64::from_bits(self.px_bits)
    }

    /// Percentage component (`100.0` means `100%` of the target's axis extent).
    pub fn pct(self) -> f64 {
        f64::from_bits(self.pct_bits)
    }

    /// Resolve against the target's border-box `extent` along the drag axis.
    pub fn resolve(self, extent: f64) -> Option<f64> {
        if !extent.is_finite() || extent < 0.0 {
            return None;
        }
        let v = self.px() + (self.pct() / 100.0) * extent;
        v.is_finite().then_some(v)
    }
}

/// Authored `<min> <max>` CSS `<length-percentage>` bounds for a 1-axis transform drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformDragBounds {
    /// Minimum translate along the active axis.
    pub min: BoundTerm,
    /// Maximum translate along the active axis.
    pub max: BoundTerm,
}

impl TransformDragBounds {
    /// Parse `"<min> <max>"`, two CSS `<length-percentage>` values separated by
    /// top-level whitespace (`0`, `px`, `%`, or `calc()` of them).
    pub fn parse(text: &str) -> Option<Self> {
        let normalized: String = text
            .chars()
            .map(|c| if c.is_ascii_whitespace() { ' ' } else { c })
            .collect();
        let parts: Vec<&str> = split_top_level(&normalized, ' ')
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        let [lo_s, hi_s] = parts[..] else {
            return None;
        };
        let (lo_px, lo_pct) = parse_length_percentage(lo_s)?;
        let (hi_px, hi_pct) = parse_length_percentage(hi_s)?;
        // Static order checks whenever both bounds share the same unit basis.
        if lo_pct == 0.0 && hi_pct == 0.0 && lo_px > hi_px {
            return None;
        }
        if lo_px == 0.0 && hi_px == 0.0 && lo_pct > hi_pct {
            return None;
        }
        Some(Self {
            min: BoundTerm::new(lo_px, lo_pct)?,
            max: BoundTerm::new(hi_px, hi_pct)?,
        })
    }

    /// Resolve `[min, max]` in points against the target's border-box `extent`
    /// along the active axis at hold begin; returns `None` if `min > max`.
    pub fn resolve(self, extent: f64) -> Option<[f64; 2]> {
        let lo = self.min.resolve(extent)?;
        let hi = self.max.resolve(extent)?;
        (lo <= hi).then_some([lo, hi])
    }
}

/// Resolved confinement passed to [`crate::Engine::begin_transform_hold_confined`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformClamp {
    /// Active drag axis (`X` or `Y`; `Both` is unconfined).
    pub axis: TransformDragAxis,
    /// Optional resolved `[min, max]` range in points along `axis` (`min <= max`).
    pub range: Option<[f64; 2]>,
}

impl TransformClamp {
    /// Build a confinement descriptor for `axis` and optional resolved `range`.
    pub fn new(axis: TransformDragAxis, range: Option<[f64; 2]>) -> Option<Self> {
        if !axis.is_confined() {
            return range.is_none().then_some(Self { axis, range: None });
        }
        if let Some([lo, hi]) = range {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return None;
            }
        }
        Some(Self { axis, range })
    }

    /// Clamp a live translate sample, locking the perpendicular axis to `origin`.
    pub fn clamp_translate(self, origin: Value, mut value: Value) -> Value {
        match self.axis {
            TransformDragAxis::Both => value,
            TransformDragAxis::X => {
                if let Some([lo, hi]) = self.range {
                    value.x = value.x.clamp(lo, hi);
                }
                value.y = origin.y;
                value
            }
            TransformDragAxis::Y => {
                if let Some([lo, hi]) = self.range {
                    value.y = value.y.clamp(lo, hi);
                }
                value.x = origin.x;
                value
            }
        }
    }

    /// Clamp translate release velocity: zero the perpendicular axis and zero
    /// outward velocity when resting at a bound.
    pub fn clamp_velocity(self, current: Value, mut velocity: Value) -> Value {
        match self.axis {
            TransformDragAxis::Both => velocity,
            TransformDragAxis::X => {
                velocity.y = 0.0;
                if let Some([lo, hi]) = self.range {
                    if current.x <= lo && velocity.x < 0.0 || current.x >= hi && velocity.x > 0.0 {
                        velocity.x = 0.0;
                    }
                }
                velocity
            }
            TransformDragAxis::Y => {
                velocity.x = 0.0;
                if let Some([lo, hi]) = self.range {
                    if current.y <= lo && velocity.y < 0.0 || current.y >= hi && velocity.y > 0.0 {
                        velocity.y = 0.0;
                    }
                }
                velocity
            }
        }
    }

    /// Return-motion clamp for a returning translate curve, if range-bounded.
    pub fn return_clamp(self) -> Option<ReturnClamp> {
        if !self.axis.is_confined() {
            return None;
        }
        let [min, max] = self.range?;
        Some(ReturnClamp {
            axis: self.axis,
            min,
            max,
        })
    }
}

/// Range clamp carried by a returning translate curve so spring or easing
/// overshoot never crosses the confined drag bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReturnClamp {
    /// Clamped axis (`X` or `Y`).
    pub axis: TransformDragAxis,
    /// Lower bound in points.
    pub min: f64,
    /// Upper bound in points.
    pub max: f64,
}

impl ReturnClamp {
    /// Clamp a sampled translate value along `self.axis`.
    pub fn clamp_value(self, mut value: Value) -> Value {
        match self.axis {
            TransformDragAxis::X => value.x = value.x.clamp(self.min, self.max),
            TransformDragAxis::Y => value.y = value.y.clamp(self.min, self.max),
            TransformDragAxis::Both => {}
        }
        value
    }

    /// Clamp a sampled `(value, velocity)` pair along `self.axis`, zeroing
    /// outward velocity against a clamped wall.
    pub fn clamp_sample(self, mut value: Value, mut velocity: Value) -> (Value, Value) {
        match self.axis {
            TransformDragAxis::X => {
                if value.x < self.min {
                    value.x = self.min;
                    if velocity.x < 0.0 {
                        velocity.x = 0.0;
                    }
                } else if value.x > self.max {
                    value.x = self.max;
                    if velocity.x > 0.0 {
                        velocity.x = 0.0;
                    }
                }
            }
            TransformDragAxis::Y => {
                if value.y < self.min {
                    value.y = self.min;
                    if velocity.y < 0.0 {
                        velocity.y = 0.0;
                    }
                } else if value.y > self.max {
                    value.y = self.max;
                    if velocity.y > 0.0 {
                        velocity.y = 0.0;
                    }
                }
            }
            TransformDragAxis::Both => {}
        }
        (value, velocity)
    }
}
