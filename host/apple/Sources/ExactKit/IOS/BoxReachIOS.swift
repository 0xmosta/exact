// LLP 1123 D13: a box that does not scroll reaches past its laid-out border box into the area that
// reaches it, as a UIKit view's background colour fills it to the screen's edge: its native view is
// outset on the pixel grid and its bounds origin shifted by as much, so its children stay where
// layout put them while its background, border and touches fill the reached frame. Its layout, its
// observations, its geometry and its accessibility frame keep the laid-out box. A scroller's reach
// grows its scroll view instead (`PageEdgesIOS.swift`).
#if os(iOS) || os(tvOS)
import UIKit

extension NodeView {
    /// Whether this box paints chrome tied to `bounds` that must not expand into a safe-area band for pass-through.
    private var paintsOnOwnBounds: Bool {
        boxDrawn || boxBorder != nil || layer.borderWidth > 0 || layer.cornerRadius > 0
            || materialView != nil || glassBody != nil || vibrancyView != nil
            || paintExtras != nil || imageLayer != nil || boxExtension != nil
            || clipBox != nil || layer.mask != nil || layer.shadowOpacity > 0
            || surface != nil || transform != .identity
    }

    /// Whether a non-scrolling ancestor can expand its frame over a reaching descendant's band without painting there.
    var canCoverBandAsAncestor: Bool {
        guard scrollView == nil, !clipsToBounds, !paintsOnOwnBounds, layer.backgroundColor == nil else { return false }
        if presenter?.groupedLists?.carriesRows == true, let place = grid, presenter?.groupedLists?.cellFrame(of: self, at: place) != nil { return false }
        return true
    }

    /// Whether a scroller's own node can expand its frame to its scroll view's reach so UIKit propagates real
    /// `safeAreaInsets` into `scrollView`.
    var canCoverBandAsScroller: Bool {
        guard scrollView != nil, !paintsOnOwnBounds else { return false }
        if presenter?.groupedLists?.carriesRows == true, let place = grid, presenter?.groupedLists?.cellFrame(of: self, at: place) != nil { return false }
        return true
    }

    /// The reach applied to this node's own `frame` and `bounds.origin`: for a scroller, its reach when its view can
    /// cover the band (vertical edges only for a grouped list, whose side clearance is managed through layout margins);
    /// for a non-scroller, its own reach combined with any transparent ancestor pass-through reach.
    var effectiveBoxReach: UIEdgeInsets {
        if scrollView != nil {
            guard canCoverBandAsScroller else { return .zero }
            return groupedOwner ? UIEdgeInsets(top: reach.top, left: 0, bottom: reach.bottom, right: 0) : reach
        }
        let pt = canCoverBandAsAncestor ? passThroughReach : .zero
        guard pt != .zero else { return reach }
        return UIEdgeInsets(top: max(reach.top, pt.top), left: max(reach.left, pt.left),
                            bottom: max(reach.bottom, pt.bottom), right: max(reach.right, pt.right))
    }

    /// Its laid-out border box in its own coordinates: where reach draws it past its frame on the
    /// pixel grid, the box at its origin, as the grid drew it; else its bounds.
    package var laidOutBox: CGRect {
        guard effectiveBoxReach != .zero, let place = grid else { return bounds }
        return CGRect(origin: .zero, size: place.drawn.size)
    }

    /// Its frame as placed on the pixel grid, less what reach draws past it.
    package var placedFrame: CGRect {
        guard effectiveBoxReach != .zero, let place = grid else { return frame }
        return unreachedFrame(at: place)
    }

    /// A box that does not scroll drawn past its laid-out frame by `reach` (`setReach`).
    func reachBox(_ reach: UIEdgeInsets) {
        guard reach != self.reach || !reachGiven else { return }
        more.reachGiven = true
        more.reach = reach
        applyEffectiveBoxReach()
    }

    /// Updates transparent pass-through reach for an ancestor of a reaching scroller (LLP 1123 D13).
    func setPassThroughReach(_ reach: UIEdgeInsets) {
        guard reach != passThroughReach else { return }
        if reach != .zero || extras != nil { more.passThroughReach = reach }
        applyEffectiveBoxReach()
    }

    /// Synchronises `frame` and `bounds.origin` with `effectiveBoxReach` on the pixel grid.
    func applyEffectiveBoxReach() {
        guard let place = grid else { return }
        let r = reached(place)
        let targetFrame = r?.frame ?? unreachedFrame(at: place)
        let targetOrigin = r?.origin ?? .zero
        guard frame != targetFrame || bounds.origin != targetOrigin else { return }
        moveOrPlace {
            let t = transform
            transform = .identity
            if frame != targetFrame { frame = targetFrame }
            if bounds.origin != targetOrigin { bounds.origin = targetOrigin }
            transform = t
            if let sv = scrollView {
                let sf = scrollFrame
                if sv.frame != sf { sv.frame = sf }
            }
            placeExtension()
            web?.frame = bounds
            syncWebObscured()
            fitArrangement()
        }
    }

    /// The frame of a box drawn without reach. A grouped list's cell places the row it carries.
    func unreachedFrame(at place: GridPlace) -> CGRect {
        let lists = presenter?.groupedLists
        return lists?.carriesRows == true ? lists?.cellFrame(of: self, at: place) ?? place.drawn : place.drawn
    }

    /// Lays the arrangement UIKit holds in the box over its bounds, which reach outsets and shifts (LLP 1123 D13,
    /// "A box that holds an owner"): UIKit resizes a subview with its superview's size and leaves it where it was
    /// as the bounds' origin moves.
    func fitArrangement() {
        #if os(iOS)
        if #available(iOS 27.1, *) { presenter?.arrangements.fitReachedBox(self) }
        #endif
    }

    /// Syncs an iframe's obscured insets against its enclosing owner controller's view (LLP 1123 D15).
    package func syncWebObscured() {
        guard web != nil, let controller = ViewPresentation.controller(for: self, layout: true),
              let owner = controller.viewIfLoaded else { return }
        writeObscured(in: owner, configuration: OwnerUpdateIOS.configuration(of: controller, view: owner, tabs: controller.tabBarController))
    }

    /// LLP 1123 D15: tell an iframe's guest how much of its web view lies in the unsafe area of its
    /// owner's view, `owner`, the view of the nearest controller above it, as UIKit gives that view
    /// (`ScrollInsetsIOS.band`), so WebKit keeps the page's fixed and sticky content clear of the bars
    /// and band its reach draws it under, as a web view pinned under them does, and the range that
    /// has moved through in the owner's `configuration` (`OwnerUpdateIOS.configuration`), which
    /// WebKit's small and large viewports take; WebKit gives the page its `env()`. Out of a window, or
    /// out of `owner`, nothing is written. Called as its reach and the band move.
    package func writeObscured(in owner: UIView, configuration: UInt64?) {
        guard let web, web.window != nil, web.isDescendant(of: owner), let presenter else { return }
        let b = ScrollInsetsIOS.band(of: web, in: owner)
        presenter.session?.webviews.obscure(self, top: b[0], left: b[3], bottom: b[2], right: b[1], configuration: configuration)
    }

    /// Its frame drawn past `place` by its reach on the grid it is placed on, and the bounds origin
    /// that keeps its children where layout put them. `nil` where it draws no reach: a scroller,
    /// whose scroll view reaches; a row a grouped list carries into its cell, which the cell places;
    /// a box a surface paints at its own size; and one that reaches nothing.
    func reached(_ place: GridPlace) -> (frame: CGRect, origin: CGPoint)? {
        let r = effectiveBoxReach
        guard r != .zero, surface == nil, let presenter else { return nil }
        if presenter.groupedLists?.carriesRows == true, presenter.groupedLists?.cellFrame(of: self, at: place) != nil { return nil }
        let origin = presenter.gridOrigin(above: self)
        let outset = UIEdgeInsets(top: -r.top, left: -r.left, bottom: -r.bottom, right: -r.right)
        let drawn = PixelGrid.place(place.layout.inset(by: outset), in: origin, scale: presenter.gridScale(under: origin)).drawn
        return (drawn, CGPoint(x: drawn.minX - place.drawn.minX, y: drawn.minY - place.drawn.minY))
    }
}

extension Presenter {
    /// Gives the box `id` its reach (LLP 1123 D13), each edge's distance past its laid-out border box: a
    /// scroller's grows its scroll view, another's its own view, a flat box first taking a view to be
    /// drawn past its box. The runtime's `reach` and `holderReach` ops supply it, and a scroller's comes with its
    /// terms (`OwnerBlocks.applyReach`).
    package func setReach(_ id: UInt32, _ reach: UIEdgeInsets) {
        if flats.isFlat(id), reach != .zero {
            flats.promote(id)
            flats.flush()
        }
        views[id]?.setReach(reach)
    }
}
#endif
