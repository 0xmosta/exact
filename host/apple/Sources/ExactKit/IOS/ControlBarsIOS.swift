// Authored `edge-effect` bar registrations (LLP 1123 D12): registers each authored
// `-exact-safe-area-bar="... edge-effect"` bar's `UIScrollEdgeElementContainerInteraction`
// with the scroller beneath it as resolved by `Kernel::bar_edge_effect`.
#if os(iOS) || os(tvOS)
import UIKit

package enum ControlBars {
    /// Where layout put `node`, before any transform.
    package static func laid(_ node: NodeView) -> CGRect {
        CGRect(x: node.center.x - node.bounds.width / 2, y: node.center.y - node.bounds.height / 2,
               width: node.bounds.width, height: node.bounds.height)
    }

    /// Syncs UIKit's scroll-edge interactions for all authored `edge-effect` bars (LLP 1123 D12).
    static func sync(in presenter: Presenter) {
        guard let viewport = presenter.viewport as? Viewport else { return }
        var edges: [ObjectIdentifier: Edge] = [:]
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
    /// edge and the scroller beneath it, `nil` for none, and syncs the bars when outside a batch
    /// (inside a batch, `Presenter.apply` runs `reachPageEdges()` once all frames and scroll views stand).
    package static func setBarEdgeEffects(_ wanted: [(bar: UInt32, edge: UIRectEdge, scroller: UInt32?)], in presenter: Presenter) {
        guard let viewport = presenter.viewport as? Viewport else { return }
        viewport.authoredBars = Dictionary(wanted.map { ($0.bar, (edge: $0.edge, scroller: $0.scroller)) }) { _, last in last }
        if !presenter.applying { presenter.reachPageEdges() }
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
    /// and each comes back with its bar or scroller.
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

    /// `node` is destroyed, or parked for another node to take its view (`NodeView.forget`, `recycle`).
    static func left(_ node: NodeView) {
        detach(node)
        guard let presenter = node.presenter, let viewport = presenter.viewport as? Viewport else { return }
        viewport.edgeBars[ObjectIdentifier(node)] = nil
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
