//! The safe-area forms the browser has no counterpart for, which the web writes nothing for (LLP 1123 D17).

use exact_kernel::StyleId;

/// Why the web writes nothing for a form the browser has no counterpart for
/// (LLP 1123 D17).
pub const NO_BROWSER_FORM: &str =
    "the browser has no counterpart for this safe-area form, so the web writes none (LLP 1123 D17)";

/// The authored form of a row the browser has no counterpart for (LLP 1123
/// D17), which the web writes nothing for; `None` for any other row.
pub fn browserless_form(id: StyleId) -> Option<&'static str> {
    use StyleId as S;
    Some(match id {
        S::SafeAreaIgnore | S::SafeAreaIgnoreAlign => "-exact-safe-area-ignore",
        // Both margin forms set the top and bottom rows, so a row names them together
        S::LayoutMarginTop
        | S::LayoutMarginRight
        | S::LayoutMarginBottom
        | S::LayoutMarginLeft
        | S::LayoutMarginLeading
        | S::LayoutMarginTrailing => "-exact-layout-margins or -exact-directional-layout-margins",
        S::LayoutMarginsPreserved => "-exact-preserves-superview-layout-margins",
        S::LayoutMarginsFromSafeArea => "-exact-insets-layout-margins-from-safe-area",
        S::LayoutMarginsMinimum => "-exact-respects-system-minimum-layout-margins",
        S::SafeAreaTrack => "-exact-safe-area-track",
        S::AdditionalSafeAreaTop
        | S::AdditionalSafeAreaRight
        | S::AdditionalSafeAreaBottom
        | S::AdditionalSafeAreaLeft => "-exact-additional-safe-area",
        S::SafeAreaPaddingTop
        | S::SafeAreaPaddingRight
        | S::SafeAreaPaddingBottom
        | S::SafeAreaPaddingLeft => "-exact-safe-area-padding",
        S::SafeAreaBar => "-exact-safe-area-bar",
        S::SafeAreaReach | S::SafeAreaReachEdges => "-exact-safe-area-reach",
        S::SafeAreaExtend => "-exact-safe-area-extend",
        S::SafeAreaExtendBoundsTop
        | S::SafeAreaExtendBoundsRight
        | S::SafeAreaExtendBoundsBottom
        | S::SafeAreaExtendBoundsLeft => "-exact-safe-area-extend-bounds",
        S::ScrollContentInsetTop
        | S::ScrollContentInsetRight
        | S::ScrollContentInsetBottom
        | S::ScrollContentInsetLeft => "-exact-scroll-content-inset",
        S::ScrollInsetAdjustment => "-exact-scroll-inset-adjustment",
        S::ScrollVerticalIndicatorInsetsTop
        | S::ScrollVerticalIndicatorInsetsRight
        | S::ScrollVerticalIndicatorInsetsBottom
        | S::ScrollVerticalIndicatorInsetsLeft => "-exact-scroll-vertical-indicator-insets",
        S::ScrollHorizontalIndicatorInsetsTop
        | S::ScrollHorizontalIndicatorInsetsRight
        | S::ScrollHorizontalIndicatorInsetsBottom
        | S::ScrollHorizontalIndicatorInsetsLeft => "-exact-scroll-horizontal-indicator-insets",
        S::ScrollIndicatorAdjustment => "-exact-scroll-indicator-adjustment",
        S::ScrollEdgeEffectSoft | S::ScrollEdgeEffectHard => "-exact-scroll-edge-effect-style",
        S::ScrollEdgeEffectHidden => "-exact-scroll-edge-effect-hidden",
        S::ListInsetsReference => "-exact-list-insets-reference",
        S::ListSectionInsetsReference => "-exact-list-section-insets-reference",
        S::ListSupplementaryInsetsReference => "-exact-list-supplementary-insets-reference",
        S::ListCellMarginsTop
        | S::ListCellMarginsRight
        | S::ListCellMarginsBottom
        | S::ListCellMarginsLeft => "-exact-list-cell-margins",
        S::ListCellMarginsFollowReadableWidth => "-exact-list-cell-margins-follow-readable-width",
        S::ListBackgroundInsetsTop
        | S::ListBackgroundInsetsRight
        | S::ListBackgroundInsetsBottom
        | S::ListBackgroundInsetsLeft => "-exact-list-background-insets",
        S::SafeAreaAspectFit => "-exact-safe-area-aspect-fit",
        S::KeyboardDismissPadding => "-exact-keyboard-dismiss-padding",
        S::ListInsetsContentToSafeArea => "-exact-list-insets-content-to-safe-area",
        _ => return None,
    })
}
