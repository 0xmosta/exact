// LLP 1083.001 D4: `position: fixed` on UIKit. Fixed views mount in a pass-through
// holder pinned to their containing block (the viewport, a host-given block, or a CSS
// fixed containing block ancestor), ordered by CSS paint rank while bubbling events to
// their authored parent.
#if os(iOS) || os(tvOS)
import UIKit

/// Pass-through overlay view holding `position: fixed` views for one containing block.
package final class FixedHolder: UIView {
    final class Entry {
        weak var view: NodeView?
        let order: UInt64
        init(_ view: NodeView, order: UInt64) { (self.view, self.order) = (view, order) }
    }
    var entries: [Entry] = []

    package override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
    }

    @available(*, unavailable)
    package required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    package override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard !isHidden, isUserInteractionEnabled, self.point(inside: point, with: event) else { return nil }
        return NodeView.hitChildren(in: self, at: point, with: event)
    }
}

package final class FixedOverlay {
    private final class WeakNode {
        weak var view: NodeView?
        init(_ view: NodeView) { self.view = view }
    }

    package let viewportHolder = FixedHolder(frame: .zero)
    private var blockHolders: [ObjectIdentifier: FixedHolder] = [:]
    private var cbHolders: [ObjectIdentifier: FixedHolder] = [:]
    private var holderOwners: [ObjectIdentifier: WeakNode] = [:]
    private var authoredParents: [UInt32: WeakNode] = [:]
    private var mountedIn: [UInt32: FixedHolder] = [:]
    private var pending: Set<UInt32> = []
    private var seq: UInt64 = 0

    package func authoredParent(of node: NodeView) -> NodeView? {
        guard mountedIn[node.id] != nil else { return nil }
        return authoredParents[node.id]?.view
    }

    package func isLifted(_ view: NodeView) -> Bool { mountedIn[view.id] != nil }

    package func gridOrigin(above holder: UIView) -> GridOrigin? {
        if holder === viewportHolder { return .zero }
        guard let owner = holderOwners[ObjectIdentifier(holder)]?.view else { return nil }
        return owner.grid?.origin ?? .zero
    }

    package func covers(_ scroller: UIView, via holder: FixedHolder) -> Bool {
        if holder === viewportHolder { return true }
        guard let owner = holderOwners[ObjectIdentifier(holder)]?.view else { return false }
        return scroller.isDescendant(of: owner)
    }

    /// Whether `view` is a holder this overlay mounted: the viewport's under no node, or a
    /// containing block's under its node `owner`.
    package func inspectionOwns(_ view: UIView, under owner: NodeView?) -> Bool {
        guard let owner else { return view === viewportHolder }
        return holderOwners[ObjectIdentifier(view)]?.view === owner
    }

    func noteHost(_ id: UInt32) { pending.insert(id) }
    func noteRank(_ id: UInt32) { if mountedIn[id] != nil { pending.insert(id) } }

    /// Records authored parents for fixed children and keeps them out of `parent.container`.
    func place(_ parent: NodeView, _ ids: [UInt32], in presenter: Presenter) -> [UInt32] {
        var kept: [UInt32]?
        for (i, id) in ids.enumerated() {
            guard let view = presenter.views[id], view.props["fixedHost"] != nil else {
                kept?.append(id)
                continue
            }
            if kept == nil { kept = Array(ids[..<i]) }
            authoredParents[id] = WeakNode(parent)
            pending.insert(id)
        }
        return kept ?? ids
    }

    /// Mounts, moves, reorders, or restores any fixed view whose `fixedHost` or rank changed.
    func sync(in presenter: Presenter) {
        guard !pending.isEmpty else { return }
        let ids = Array(pending)
        pending.removeAll(keepingCapacity: true)
        var dirtyHolders: [ObjectIdentifier: FixedHolder] = [:]
        for id in ids {
            guard let view = presenter.views[id] else { forget(id); continue }
            guard let host = view.props["fixedHost"] else {
                restore(view, in: presenter, dirty: &dirtyHolders)
                continue
            }
            guard let (target, parentID) = resolve(host, in: presenter) else { continue }
            if let parent = presenter.views[parentID] { authoredParents[id] = WeakNode(parent) }
            if let old = mountedIn[id], old !== target {
                remove(view, from: old)
                dirtyHolders[ObjectIdentifier(old)] = old
            }
            mountedIn[id] = target
            if !target.entries.contains(where: { $0.view === view }) {
                seq &+= 1
                target.entries.append(FixedHolder.Entry(view, order: seq))
            }
            dirtyHolders[ObjectIdentifier(target)] = target
            presenter.regrid(view)
        }
        for holder in dirtyHolders.values {
            reorder(holder)
        }
    }

    /// Keeps any block/CB holder attached to `parent` sized and raised above its scroll view.
    package func raise(in parent: NodeView) {
        let key = ObjectIdentifier(parent)
        if let holder = blockHolders[key] {
            let frame = parent.laidOutBox
            if holder.frame != frame { holder.frame = frame }
            parent.bringSubviewToFront(holder)
        }
        if let holder = cbHolders[key] {
            let container = parent.container
            let frame = container.bounds
            if holder.frame != frame { holder.frame = frame }
            container.bringSubviewToFront(holder)
        }
    }

    func forget(_ id: UInt32) {
        pending.remove(id)
        authoredParents.removeValue(forKey: id)
        if let holder = mountedIn.removeValue(forKey: id) {
            holder.entries.removeAll { $0.view == nil || $0.view?.id == id }
        }
    }

    func reset() {
        pending.removeAll()
        authoredParents.removeAll()
        mountedIn.removeAll()
        for entry in viewportHolder.entries { entry.view?.removeFromSuperview() }
        viewportHolder.entries.removeAll()
        for holder in blockHolders.values { holder.removeFromSuperview() }
        for holder in cbHolders.values { holder.removeFromSuperview() }
        blockHolders.removeAll()
        cbHolders.removeAll()
        holderOwners.removeAll()
    }

    private func resolve(_ spec: String, in presenter: Presenter) -> (FixedHolder, UInt32)? {
        let parts = spec.split(separator: ":")
        if parts.count == 2, parts[0] == "viewport", let parent = UInt32(parts[1]) {
            return (viewportHolder, parent)
        }
        if parts.count == 3, parts[0] == "block", let id = UInt32(parts[1]), let parent = UInt32(parts[2]), let owner = presenter.views[id] {
            let key = ObjectIdentifier(owner)
            if let existing = blockHolders[key] { raise(in: owner); return (existing, parent) }
            let made = FixedHolder(frame: owner.laidOutBox)
            owner.addSubview(made)
            blockHolders[key] = made
            holderOwners[ObjectIdentifier(made)] = WeakNode(owner)
            raise(in: owner)
            return (made, parent)
        }
        if parts.count == 3, parts[0] == "cb", let id = UInt32(parts[1]), let parent = UInt32(parts[2]), let owner = presenter.views[id] {
            let key = ObjectIdentifier(owner)
            if let existing = cbHolders[key] { raise(in: owner); return (existing, parent) }
            let container = owner.container
            let made = FixedHolder(frame: container.bounds)
            made.clipsToBounds = false
            container.addSubview(made)
            cbHolders[key] = made
            holderOwners[ObjectIdentifier(made)] = WeakNode(owner)
            raise(in: owner)
            return (made, parent)
        }
        return nil
    }

    private func restore(_ view: NodeView, in presenter: Presenter, dirty: inout [ObjectIdentifier: FixedHolder]) {
        guard let old = mountedIn.removeValue(forKey: view.id) else { return }
        remove(view, from: old)
        dirty[ObjectIdentifier(old)] = old
        if let parent = authoredParents.removeValue(forKey: view.id)?.view,
           presenter.views[parent.id] === parent,
           view.superview !== parent.container {
            parent.container.addSubview(view)
            presenter.regrid(view)
        }
    }

    private func remove(_ view: NodeView, from holder: FixedHolder) {
        holder.entries.removeAll { $0.view == nil || $0.view === view }
        if view.superview === holder { view.removeFromSuperview() }
    }

    private func reorder(_ holder: FixedHolder) {
        holder.entries.removeAll { $0.view == nil }
        holder.entries.sort { a, b in
            let ra = a.view?.rank ?? 0, rb = b.view?.rank ?? 0
            return ra != rb ? ra < rb : a.order < b.order
        }
        for (i, entry) in holder.entries.enumerated() {
            guard let view = entry.view else { continue }
            if view.superview !== holder {
                holder.insertSubview(view, at: min(i, holder.subviews.count))
            } else if i < holder.subviews.count, holder.subviews[i] !== view {
                holder.insertSubview(view, at: i)
            }
        }
    }
}
#endif
