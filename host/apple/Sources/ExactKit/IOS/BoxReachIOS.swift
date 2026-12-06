// LLP 1123 D13: a box that does not scroll reaches past its laid-out border box into the area that
// reaches it, as a UIKit view's background colour fills it to the screen's edge: its native view is
// outset on the pixel grid and its bounds origin shifted by as much, so its children stay where
// layout put them while its background, border and touches fill the reached frame. Its layout, its
// observations, its geometry and its accessibility frame keep the laid-out box. A scroller's reach
// grows its scroll view instead (`PageEdgesIOS.swift`).
#if os(iOS) || os(tvOS)
import UIKit

extension NodeView {
    /// Its laid-out border box in its own coordinates: where reach draws it past its frame on the
    /// pixel grid, the box at its origin, as the grid drew it; else its bounds.
    package var laidOutBox: CGRect {
        guard scrollView == nil, reach != .zero, let place = grid else { return bounds }
        return CGRect(origin: .zero, size: place.drawn.size)
    }

    /// Its frame as placed on the pixel grid, less what reach draws past it.
    package var placedFrame: CGRect {
        guard scrollView == nil, reach != .zero, let place = grid else { return frame }
        return unreachedFrame(at: place)
    }

    /// A box that does not scroll drawn past its laid-out frame by `reach` (`setReach`).
    func reachBox(_ reach: UIEdgeInsets) {
        guard reach != self.reach || !reachGiven else { return }
        let hadReach = self.reach != .zero
        more.reachGiven = true
        more.reach = reach
        guard let place = grid else { return }
        moveOrPlace {
            let r = reached(place)
            guard r != nil || hadReach || bounds.origin != .zero else { return }
            let t = transform
            transform = .identity
            frame = r?.frame ?? unreachedFrame(at: place)
            bounds.origin = r?.origin ?? .zero
            transform = t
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
        guard scrollView == nil, reach != .zero, surface == nil, let presenter else { return nil }
        if presenter.groupedLists?.carriesRows == true, presenter.groupedLists?.cellFrame(of: self, at: place) != nil { return nil }
        let r = reach, origin = presenter.gridOrigin(above: self)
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
