// `-exact-hit-slop` (Charlie, 2026-11-10; issues/20261021-scroll-drag-events-and-hit-slop.md):
// a node takes a pointer past its box, as a UIKit `point(inside:with:)`
// override or React Native's `hitSlop` does. Its children are asked first
// and the front sibling before it, so where boxes overlap the front one wins,
// slop and all; a clipping ancestor stops the walk before it is asked.
// Layout, paint and accessibility keep `bounds`.
#if os(macOS)
import AppKit
#else
import UIKit
#endif

extension NodeView {
    /// `bounds` grown by the hit slop: where a point reaches this node itself.
    /// A transparent ancestor covering a safe-area band for a reaching descendant takes no touches of its own
    /// outside its own box and reach (LLP 1123 D13).
    var hitBounds: CGRect {
        #if os(iOS) || os(tvOS)
        if scrollView == nil, passThroughReach != .zero {
            let own = reach == .zero ? laidOutBox
                : laidOutBox.inset(by: UIEdgeInsets(top: -reach.top, left: -reach.left, bottom: -reach.bottom, right: -reach.right))
            return slopped(own)
        }
        #endif
        return slopped(bounds)
    }

    /// `box`, a rectangle of this node, grown by the node's hit slop. A node
    /// that clips its overflow cuts the result at its own edges, as the
    /// browser clips the pseudo-element the web draws the slop with.
    func slopped(_ box: CGRect) -> CGRect {
        let sides = ["top", "right", "bottom", "left"].map { max(0, style["hit_slop_\($0)"]?.length(basis: 0) ?? 0) }
        let grown = CGRect(x: box.minX - sides[3], y: box.minY - sides[0],
                           width: box.width + sides[1] + sides[3], height: box.height + sides[0] + sides[2])
        guard grown != bounds, [style["overflow_x"], style["overflow_y"]].contains(where: { ($0?.string ?? "visible") != "visible" }) else { return grown }
        return grown.intersection(bounds)
    }

    #if os(macOS)
    /// This node at `point` (its superview's space) when only what reaches
    /// past its frame holds it: its slop, or a row's bezel that ends past
    /// the row (`FormRowsMac.swift`). AppKit's own walk refuses a point
    /// outside the frame. It is flipped, so the top slop is toward a smaller `y`.
    func slopHit(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        return !bounds.contains(local) && (rowBezelHitRect ?? hitBounds).contains(local) ? self : nil
    }
    #endif
}
