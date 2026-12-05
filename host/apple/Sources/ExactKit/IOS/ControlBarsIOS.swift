// Content under a fixed control (LLP 1131): a scroller whose neighbours
// between it and its route's or page's edge are control bars (a segmented
// switcher, a composer, a row of buttons) is drawn through them, inset by
// them, and they draw over its content with UIKit's scroll edge effect, as a
// hand-built iOS 26 screen's list runs under a `safeAreaBar`. Layout does not
// change: the bands are its scroll view's (`PageEdgesIOS.swift`).
#if os(iOS) || os(tvOS)
import UIKit

/// One pass's answers (`Presenter.reachPageEdges`), so sibling scrollers share
/// their parent's children and each box is judged once.
package final class ControlBars {
    unowned let presenter: Presenter
    package init(_ presenter: Presenter) { self.presenter = presenter }
    private var bars: [ObjectIdentifier: Bool] = [:]
    /// A parent's shown in-flow children (nil: one drawn as a layer, `FlatLeaves`, never a bar), where each
    /// is, and whether every one before and after each is a bar.
    private struct Kids { var all: [NodeView?] = [], at: [ObjectIdentifier: Int] = [:], barsBefore: [Bool] = [], barsAfter: [Bool] = [] }
    private var kids: [ObjectIdentifier: Kids] = [:]

    private func children(of p: NodeView) -> Kids {
        if let known = kids[ObjectIdentifier(p)] { return known }
        var k = Kids()
        let shown = { (v: NodeView) in !v.isHidden && RouteGeometry.inFlow(v) }
        if let ids = presenter.flats.children(of: p.id) {
            // The saved ids keep a child that has left the box (a dialog up in its sheet), which its subviews do not.
            let here = { (v: NodeView) in shown(v) && v.isDescendant(of: p.container) }
            k.all = ids.compactMap { id in presenter.flats.leaves[id] != nil ? .some(nil) : presenter.views[id].flatMap { here($0) ? .some($0) : nil } }
        } else { k.all = p.container.subviews.compactMap { $0 as? NodeView }.filter(shown) }
        for (i, v) in k.all.enumerated() { if let v { k.at[ObjectIdentifier(v)] = i } }
        let bar = k.all.map { $0.map(isBar) ?? false }
        var before = true, after = true
        k.barsBefore = bar.map { b in defer { before = before && b }; return before }
        k.barsAfter = bar.reversed().map { b in defer { after = after && b }; return after }.reversed()
        kids[ObjectIdentifier(p)] = k
        return k
    }

    /// Where layout put `node`, before a transform: a riding control bar's ride, or an authored one.
    package static func laid(_ node: NodeView) -> CGRect {
        CGRect(x: node.center.x - node.bounds.width / 2, y: node.center.y - node.bounds.height / 2,
               width: node.bounds.width, height: node.bounds.height)
    }
    static func onlyRide(_ node: NodeView) -> Bool {
        let a = node.transform, b = CGAffineTransform(translationX: 0, y: node.controlRide)
        return CATransform3DIsAffine(node.layer.transform) && zip([a.a, a.b, a.c, a.d, a.tx, a.ty], [b.a, b.b, b.c, b.d, b.tx, b.ty]).allSatisfy { abs($0 - $1) < 0.00001 }
    }

    /// D1: a shown, in-flow box with only its bar ride as a transform, with no
    /// background of the author's, holding at least one control and nothing
    /// else but wrappers, captions and `progress`es. A control is taken whole,
    /// unless it scrolls or holds a shown scroller; that control, or an image
    /// (one among a caption's runs too), a picture, a native view, a scroller
    /// or a painted wrapper outside a control, makes the box no bar.
    func isBar(_ box: NodeView) -> Bool {
        if let known = bars[ObjectIdentifier(box)] { return known }
        let placed = !box.isHidden && RouteGeometry.inFlow(box) && Self.onlyRide(box)
            && ["static", "relative"].contains(box.layoutPosition) && !box.wrote("background_color")
        let answer = placed && contents(box).map { $0 > 0 } == true
        bars[ObjectIdentifier(box)] = answer
        return answer
    }

    /// What a box inside a bar holds: how many controls, or nil when it holds
    /// anything else (a bar's box is checked for its own background first,
    /// `isBar`; a control may have one). Each box is judged once a pass.
    private var held: [ObjectIdentifier: Int?] = [:]
    private func contents(_ n: NodeView) -> Int? {
        if let known = held[ObjectIdentifier(n)] { return known }
        func painted(_ style: NodeStyle) -> Bool {
            if case .array(let rows)? = style["written"] { return rows.contains(.string("background_color")) }
            return false
        }
        // A child drawn as a layer (`FlatLeaves`) is a wrapper: one the author painted is no bar's.
        func leaf(_ id: UInt32) -> Int? {
            if let l = presenter.flats.leaves[id] {
                if painted(l.style) { return nil }
                return (presenter.flats.children(of: id) ?? []).reduce(0) { sum, id in sum.flatMap { s in leaf(id).map { s + $0 } } }
            }
            // A child no longer here (a dialog in its sheet) is not the box's.
            guard let view = presenter.views[id], view.isDescendant(of: n.container) else { return 0 }
            return contents(view)
        }
        let answer: Int?
        if Self.hidden(n) { answer = 0 }
        // A control that scrolls or holds a shown scroller is content scrolled on its own, not a bar's control.
        // UIKit's segmented control or tab bar is one control, whatever the tablist behind it says.
        else if isControl(n) { answer = !presenter.segments.projects(n.id) && (Self.scrolls(n) || holdsScroller(n)) ? nil : 1 }
        // A `progress` shows the state of a control's work, as a caption does: allowed beside one, and none
        // itself. Its background is its own, as a control's is (a progress bar's tints its track).
        else if Self.isProgress(n) { answer = Self.scrolls(n) ? nil : 0 }
        // A wrapper is a plain box with no paint of its own: an image, a picture, a canvas, a native view or a
        // scroller is not.
        else if n.wrote("background_color") || Self.scrolls(n) { answer = nil }
        // A text holds what stands among its runs, each image there a view of its own (LLP 1011.002).
        else if n.kind != "view", !n.isParagraph { answer = nil }
        else if let ids = presenter.flats.children(of: n.id) { answer = ids.reduce(0) { sum, id in sum.flatMap { s in leaf(id).map { s + $0 } } } }
        else { answer = n.container.subviews.reduce(0) { sum, v in sum.flatMap { s in (v as? NodeView).map { contents($0).map { s + $0 } } ?? s } } }
        held[ObjectIdentifier(n)] = answer
        return answer
    }

    /// Not shown, or not laid out: a closed `dialog` or popover mounted in this batch is still shown when the
    /// edges are reached, as the menus hide it after them (`MenuHost.sync`).
    private static func hidden(_ n: NodeView) -> Bool { n.isHidden || !RouteGeometry.laidOut(n) }

    /// Whether `n` is a scroller. A text's scroll view with nothing to scroll is its text, as a touch on it
    /// is (`ScrollView.hitTest`): CSS makes one beside every `overflow-x: hidden`, so a truncating label
    /// has one.
    private static func scrolls(_ n: NodeView) -> Bool {
        guard let sv = n.scrollView else { return false }
        return !(n.isParagraph && (sv as? ScrollView)?.hasRange == false)
    }

    private func holdsScroller(_ n: NodeView) -> Bool {
        NodeView.structural(n.container.subviews).contains { !Self.hidden($0) && (Self.scrolls($0) || holdsScroller($0)) }
    }

    /// A button, a link, a field, a `select`, a switch or a checkbox, a tab,
    /// or a group UIKit draws as its segmented control (taken whole: its own
    /// tabs are hidden behind it). A `progress` takes no press, so it is none.
    func isControl(_ n: NodeView) -> Bool {
        n.actsAsButton || n.props["href"] != nil || presenter.segments.projects(n.id)
            || ["button", "control", "input", "textarea", "radio", "switch", "range", "date", "time", "select"].contains(n.kind) && !Self.isProgress(n)
            || n.props["accessibilityRole"] == "tab"
    }

    /// The platform's activity indicator or progress bar, which lowers to the host kind of the controls.
    private static func isProgress(_ n: NodeView) -> Bool { n.kind == "control" && n.props["type"] == "progress" }

    /// The control bars between `s` and `c`'s edge on one side (D2): at each
    /// level from `s` up to `c`, the box's shown in-flow siblings on that
    /// side, every one a bar placed wholly beyond it, which spans its parent's
    /// width and fills what they leave; a box with none is at its parent's
    /// edge. No parent transforms, scrolls or hides, and none below `c` clips. Empty
    /// when nothing is between them; nil when anything else is, when a bar is ranked
    /// under the sibling it would be lifted over (D3, `over`), or when `s` hides its
    /// edge effect on that side, as content must not run sharp under a bar there
    /// (LLP 1123 D14, `edgeEffectHidden`).
    package func bars(of s: NodeView, in c: NodeView, top: Bool) -> [NodeView]? { lifts(of: s, in: c, top: top)?.map(\.bar) }

    /// A bar and the sibling it is lifted over (D3).
    package typealias Lift = (bar: NodeView, over: NodeView)

    /// Those bars, each with the sibling it is lifted over (D3): `s`, or, for a
    /// bar found a level up, the box at that level holding `s`. `s`'s own rank
    /// means nothing in the bar's parent, so it cannot place the bar there.
    func lifts(of s: NodeView, in c: NodeView, top: Bool) -> [Lift]? {
        if s.edgeEffectHidden(top ? .top : .bottom) { return nil }
        var x = s, found: [Lift] = []
        while x !== c {
            var up = x.superview
            // Between nodes, a host view that clips (a clip box) or scrolls cuts the band off.
            while let v = up, !(v is NodeView) { if v is UIScrollView || v.clipsToBounds || v.layer.boxMask != nil { return nil }; up = v.superview }
            // The container clipping to its own box cuts nothing off: no band reaches past it (a route
            // written `overflow="hidden"` at `inset=0`, which looks the same on the web).
            guard let p = up as? NodeView, !p.isHidden, !p.clipsToBounds || p === c, p.clipPath == nil, p.layer.boxMask == nil, p.transform.isIdentity,
                  p.scrollView == nil || p === c else { return nil }
            let k = children(of: p)
            guard let i = k.at[ObjectIdentifier(x)] else { return nil }
            let room = available(p)
            if !(top ? k.barsBefore[i] : k.barsAfter[i]) { return nil }
            let side = (top ? k.all[..<i] : k.all[(i + 1)...]).compactMap { $0 }
            // The host is not told the flex direction: the frames say which side a bar is on.
            guard side.allSatisfy({ top ? Self.laid($0).maxY <= x.frame.minY + 0.5 : Self.laid($0).minY >= x.frame.maxY - 0.5 }) else { return nil }
            if side.isEmpty {
                // Nothing between them: open only where it reaches its parent's edge.
                if !reaches(x, room, top: top) { return nil }
            } else {
                // It spans its parent and takes the room its bars leave (the host's `flexGrows`: an item
                // of a column growing by 1 or more, with no `max-height`), as a hand-built screen's list
                // does; so does a box holding it beside its own neighbours (a chat's thread and its
                // floating button, over a composer).
                guard abs(x.frame.minX - room.minX) <= 0.5, abs(x.frame.maxX - room.maxX) <= 0.5, x.props["flexGrows"] == "true" else { return nil }
            }
            found += side.map { ($0, x) }
            // A box between the scroller and the container has no padding or border at that edge: a gap.
            if p !== c {
                let content = p.contentBox()
                if top ? content.minY > 0.5 : p.bounds.height - content.maxY > 0.5 { return nil }
            }
            x = p
        }
        return Self.over(found) ? found : nil
    }

    /// A bar ranked under the sibling it is lifted over by a nonzero `z-index`
    /// written on either cannot be over it (D3). A scroller inside that sibling
    /// is ranked only among its own siblings.
    private static func over(_ lifts: [Lift]) -> Bool {
        let orders = { (n: NodeView) in n.wrote("z_index") && (n.style["z_index"]?.number ?? 0) != 0 }
        return lifts.allSatisfy { $0.bar.paintRank >= $0.over.paintRank || !orders($0.bar) && !orders($0.over) }
    }

    /// `p`'s content box less the cover a route's containers give it, as
    /// layout pads it: the whole cover on an edge the route keeps; none on an
    /// edge it opts out of (`-exact-safe-area`, LLP 1123 D4), which its
    /// content reaches; and on an edge whose padding clears its own inset,
    /// what the cover adds beyond that padding, as layout pads such an edge by
    /// the larger of the two (D3).
    private func available(_ p: NodeView) -> CGRect {
        var room = p.contentBox()
        if case .edges(let e)? = presenter.navigation.covers[p.id] {
            let kept = { (edge: Int, inset: CGFloat) in RouteGeometry.clearancePadding(p, edge: edge, inset: inset) }
            room = room.inset(by: UIEdgeInsets(top: kept(0, e.top), left: kept(3, e.left), bottom: kept(2, e.bottom), right: kept(1, e.right)))
        }
        return room
    }

    /// `x`, with its margin, at that edge of `room`.
    private func reaches(_ x: NodeView, _ room: CGRect, top: Bool) -> Bool {
        top ? x.frame.minY - x.number("margin_top") - room.minY <= 0.5 : room.maxY - x.frame.maxY - x.number("margin_bottom") <= 0.5
    }

    /// Lift each bar over its sibling that holds its scroller (`lifts`) and give
    /// it UIKit's edge effect over the scroller (D3, D4); a bar no longer one,
    /// removed from the tree included, goes back. A bar an authored `edge-effect` registers
    /// (LLP 1123 D12) takes that registration instead, one with no scroller too.
    static func sync(_ wanted: [(bar: NodeView, scroller: NodeView, over: NodeView, edge: UIRectEdge)], in presenter: Presenter) {
        guard let viewport = presenter.viewport as? Viewport else { return }
        var kept = Set<ObjectIdentifier>(), edges: [ObjectIdentifier: Edge] = [:]
        for w in wanted {
            kept.insert(ObjectIdentifier(w.bar))
            viewport.controlBars[ObjectIdentifier(w.bar)] = Weak(w.bar)
            if w.bar.bandOver !== w.over { w.bar.bandOver = w.over; if let p = w.bar.superview { PaintOrder.changed(p) } }
            edges[ObjectIdentifier(w.bar)] = Edge(bar: w.bar, scrollView: w.scroller.scrollView, edge: w.edge)
        }
        for (key, held) in viewport.controlBars where !kept.contains(key) {
            viewport.controlBars[key] = nil
            guard let bar = held.value else { continue }
            bar.bandOver = nil
            if let p = bar.superview { PaintOrder.changed(p) }
        }
        // A flat bar takes a view to hold the interaction, mounted at once, which it keeps while it is registered
        // (`FlatLeaves.demote`)
        let flat = viewport.authoredBars.keys.filter { presenter.flats.isFlat($0) }
        if !flat.isEmpty {
            for id in flat { presenter.flats.promote(id) }
            presenter.flats.flush()
        }
        for (id, a) in viewport.authoredBars {
            guard let bar = presenter.views[id] else { continue }
            edges[ObjectIdentifier(bar)] = Edge(bar: bar, scrollView: a.scroller.flatMap { presenter.views[$0]?.scrollView }, edge: a.edge)
        }
        register(edges, in: viewport)
    }

    /// Replaces the authored `edge-effect` registrations (LLP 1123 D12), each a bar by id, its physical
    /// edge and the scroller beneath it, `nil` for none, and syncs the bars: activation supplies them
    /// from `Kernel::bar_edge_effect` (stage 5), and tests set them directly.
    package static func setBarEdgeEffects(_ wanted: [(bar: UInt32, edge: UIRectEdge, scroller: UInt32?)], in presenter: Presenter) {
        guard let viewport = presenter.viewport as? Viewport else { return }
        viewport.authoredBars = Dictionary(wanted.map { ($0.bar, (edge: $0.edge, scroller: $0.scroller)) }) { _, last in last }
        presenter.reachPageEdges()
    }

    struct Edge { let bar: NodeView, scrollView: UIScrollView?, edge: UIRectEdge }

    /// The one writer of the bars' `UIScrollEdgeElementContainerInteraction`s (iOS 26), which UIKit
    /// gives one scroll view: each bar in `edges` holds one with its scroll view on its edge where
    /// both are in one window, and every other bar view loses its own. One that already names them
    /// is kept.
    private static func register(_ edges: [ObjectIdentifier: Edge], in viewport: Viewport) {
        #if os(iOS)
        guard #available(iOS 26.0, *) else { return }
        let drop = { (bar: NodeView) in
            detach(bar)
            viewport.edgeBars[ObjectIdentifier(bar)] = nil
        }
        for (key, held) in viewport.edgeBars where edges[key] == nil {
            viewport.edgeBars[key] = nil
            held.value.map(drop)
        }
        for (key, e) in edges {
            guard let sv = e.scrollView, let window = e.bar.window, sv.window === window else { drop(e.bar); continue }
            let i = (e.bar.edgeInteraction as? UIScrollEdgeElementContainerInteraction) ?? {
                let made = UIScrollEdgeElementContainerInteraction()
                made.scrollView = sv
                made.edge = e.edge
                e.bar.addInteraction(made); e.bar.edgeInteraction = made
                return made
            }()
            if i.scrollView !== sv { i.scrollView = sv }
            if i.edge != e.edge { i.edge = e.edge }
            viewport.edgeBars[key] = Weak(e.bar)
        }
        #endif
    }

    /// Runs the reach pass again once `view`, a scroller, a bar holding an interaction or one an authored
    /// registration names, moved into or out of a window, so that none holds an interaction across windows
    /// and each, inferred or authored, comes back with its bar or scroller: once the batch that moved it
    /// ends, or on the run loop's next turn outside one, so that the pass reads the settled tree once however
    /// many views moved. An inferred bar that comes back alone, its scroller staying, has its interaction at
    /// the next reach pass.
    static func moved(_ view: NodeView) {
        #if os(iOS)
        guard #available(iOS 26.0, *), let presenter = view.presenter, let viewport = presenter.viewport as? Viewport,
              !viewport.edgesOwed, view.scrollView != nil || view.edgeInteraction != nil || viewport.authoredBars[view.id] != nil
        else { return }
        viewport.edgesOwed = true
        let pass = { [weak presenter] in
            viewport.edgesOwed = false
            presenter?.reachPageEdges()
        }
        if presenter.applying { presenter.afterBatch(pass) } else { DispatchQueue.main.async(execute: pass) }
        #endif
    }

    /// `node` is destroyed, or parked for another node to take its view (`NodeView.forget`, `recycle`): from
    /// now it is no bar, no bar is lifted over it, and no bands held for an unsettled route name it
    /// (`Presenter.routeBandsRead`). The next reach pass would find another node in its view.
    static func left(_ node: NodeView) {
        if node.bandOver == nil, let presenter = node.presenter, let viewport = presenter.viewport as? Viewport,
           viewport.controlBars.isEmpty, viewport.edgeBars.isEmpty, presenter.routeBandsRead.isEmpty {
            return
        }
        detach(node)
        if node.bandOver != nil {
            node.bandOver = nil
            if let p = node.superview { PaintOrder.changed(p) }
        }
        guard let presenter = node.presenter, let viewport = presenter.viewport as? Viewport else { return }
        viewport.controlBars[ObjectIdentifier(node)] = nil
        viewport.edgeBars[ObjectIdentifier(node)] = nil
        for held in viewport.controlBars.values {
            guard let bar = held.value, bar.bandOver === node else { continue }
            bar.bandOver = nil
            if let p = bar.superview { PaintOrder.changed(p) }
        }
        let names = { (lifts: [Lift]) in lifts.contains { $0.bar === node || $0.over === node } }
        for (scroller, read) in presenter.routeBandsRead where names(read.topLifts) || names(read.bottomLifts) {
            presenter.routeBandsRead[scroller] = nil
        }
    }

    /// Takes `bar`'s scroll edge element interaction away: the next sync gives it one again where it is a bar then.
    static func detach(_ bar: NodeView) {
        guard let i = bar.edgeInteraction as? UIInteraction else { return }
        bar.removeInteraction(i)
        bar.edgeInteraction = nil
    }

    /// A bar, held weakly: a view the pool keeps is cleaned when it is no bar.
    final class Weak { weak var value: NodeView?; init(_ value: NodeView) { self.value = value } }
}
#endif
