// The kernel's reach and scroll terms on AppKit (LLP 1123 D13, D14): a box's reach as the batch
// gives it, and each scroller's terms, written through D14's writer (`ScrollInsetsMac`) once the batch's frames stand.
#if os(macOS)
import AppKit

package final class OwnerTermsMac {
    private unowned let presenter: Presenter
    /// Each scroller's terms as the kernel last gave them, by node.
    package private(set) var terms: [UInt32: ScrollTerms] = [:]
    /// Each native view's safe-area terms (`nativeTerms` ops; LLP 1123 D15), by node.
    package private(set) var nativeTerms: [UInt32: ScrollTerms] = [:]
    private var nativeTermsTouched: Set<UInt32> = []
    /// Each owner root's own `additionalSafeAreaInsets` writes (`ownerWrites` ops; LLP 1123 D11), by node.
    private var ownerWrites: [UInt32: (additional: NSEdgeInsets, padding: NSEdgeInsets)] = [:]
    private final class WeakView { weak var value: NSView?; init(_ value: NSView) { self.value = value } }
    private var ownerWriteViews: [UInt32: WeakView] = [:]
    private var ownerWritesDirty = false
    /// The scrollers whose terms the batch brought or withdrew, to write once its frames stand (`writeScrollers`).
    private var queued: [UInt32] = [], queuedSet: Set<UInt32> = []
    /// Each claimed scroller's last written band, paired with `ScrollInsetsMac.Claim.owner` so geometry and chrome
    /// changes rewrite only scrollers whose owner or band moved.
    private var lastBand: [UInt32: [CGFloat]] = [:]

    init(_ presenter: Presenter) { self.presenter = presenter }

    /// A batch's `reach` op, a box's reach, which it takes at once (`NodeView.setReach`), or its `scrollTerms` op, a
    /// scroller's terms or their withdrawal, which wait for the batch's frames.
    func applied(_ op: BatchOp) {
        switch op.payload["op"] as? String {
        case "reach":
            let r = (op.payload["reach"] as? [Any])?.compactMap { ($0 as? NSNumber).map { CGFloat($0.doubleValue) } }
            presenter.setReach(op.id, r?.count == 4 ? Self.edgeInsets(r ?? []) : NSEdgeInsetsZero)
        case "scrollTerms":
            terms[op.id] = ScrollTerms(reply: op.payload)
            if queuedSet.insert(op.id).inserted { queued.append(op.id) }
        case "nativeTerms":
            nativeTerms[op.id] = ScrollTerms(reply: op.payload)
            nativeTermsTouched.insert(op.id)
        case "ownerWrites":
            let a = (op.payload["additional"] as? [Any])?.compactMap { ($0 as? NSNumber).map { CGFloat($0.doubleValue) } }
            let p = (op.payload["padding"] as? [Any])?.compactMap { ($0 as? NSNumber).map { CGFloat($0.doubleValue) } }
            let add = a?.count == 4 ? Self.edgeInsets(a ?? []) : NSEdgeInsetsZero
            let pad = p?.count == 4 ? Self.edgeInsets(p ?? []) : NSEdgeInsetsZero
            let zero = add.top == 0 && add.left == 0 && add.bottom == 0 && add.right == 0
                && pad.top == 0 && pad.left == 0 && pad.bottom == 0 && pad.right == 0
            ownerWrites[op.id] = zero ? nil : (add, pad)
            ownerWritesDirty = true
        case "scrollportBars":
            let ids = (op.payload["bars"] as? [Any])?.compactMap { ($0 as? NSNumber)?.uint32Value } ?? []
            ScrollportBars.set(Set(ids), in: presenter)
        default:
            return
        }
    }

    /// A scroller whose authored inset rows changed without new kernel terms is queued to write again at batch end.
    func styleChanged(_ id: UInt32, from old: NodeStyle, to next: NodeStyle) {
        guard terms[id] != nil, ScrollInsetsMac.Rows(style: old) != ScrollInsetsMac.Rows(style: next) else { return }
        if queuedSet.insert(id).inserted { queued.append(id) }
    }

    /// Writes `id` immediately if the kernel has already given it terms (e.g. when it first enters a window),
    /// or queues it for batch end if `Presenter.apply` is mid-batch.
    func writeIfHeld(_ id: UInt32) {
        guard terms[id] != nil else { return }
        if presenter.applying {
            if queuedSet.insert(id).inserted { queued.append(id) }
        } else {
            write(id)
        }
    }

    /// Writes the scrollers whose terms or authored rows the batch changed, and when `geometryChanged` or any scroller
    /// was queued checks every other held scroller shallowest-first (after shallower scrollers have updated their
    /// reach/insets) and rewrites those whose owner or band moved.
    func writeScrollers(geometryChanged: @autoclosure () -> Bool = false) {
        let forced = queuedSet
        let hasQueued = !queued.isEmpty
        (queued, queuedSet) = ([], [])
        let checkAll = !terms.isEmpty && (hasQueued || geometryChanged())
        let candidates: Set<UInt32> = checkAll ? forced.union(terms.keys) : forced
        if !candidates.isEmpty {
            for id in depthOrdered(candidates) {
                if forced.contains(id) || needsRewrite(id) { write(id) }
            }
        }
        syncOwnerWrites()
        syncEmbeddedSafeAreas()
    }

    /// Rewrites every claimed scroller inside `owner` whose owner or band moved, ancestors first.
    func rewrite(in owner: NSView) {
        if !terms.isEmpty {
            let ids = terms.keys.filter { presenter.views[$0]?.isDescendant(of: owner) == true }
            for id in depthOrdered(ids) where needsRewrite(id) { write(id) }
        }
        syncOwnerWrites()
        syncEmbeddedSafeAreas(in: owner)
    }

    /// Rewrites every claimed scroller whose owner or band moved, ancestors first.
    func rewriteAll() {
        if !terms.isEmpty {
            for id in depthOrdered(terms.keys) where needsRewrite(id) { write(id) }
        }
        syncOwnerWrites()
        syncEmbeddedSafeAreas()
    }

    private func syncOwnerWrites() {
        guard ownerWritesDirty || !ownerWrites.isEmpty else { return }
        ownerWritesDirty = false
        let ids = Set(ownerWrites.keys).union(ownerWriteViews.keys)
        for id in ids {
            let wanted = ownerWrites[id]
            let prev = ownerWriteViews[id]?.value
            let target: NSView? = wanted != nil ? presenter.views[id].flatMap { node in
                (node.superview as? BlockView) ?? (node === presenter.root.subviews.first ? presenter.session?.view : nil)
            } : nil
            if let prev, prev !== target {
                ContributionsMac.existing(on: prev)?.writeRoot(id, additional: NSEdgeInsetsZero, padding: NSEdgeInsetsZero)
                ownerWriteViews[id] = nil
            }
            if let wanted, let target {
                ContributionsMac.of(target).writeRoot(id, additional: wanted.additional, padding: wanted.padding)
                ownerWriteViews[id] = WeakView(target)
            } else if wanted == nil {
                ownerWriteViews[id] = nil
            }
        }
    }

    private func syncEmbeddedSafeAreas(in scope: NSView? = nil) {
        for node in presenter.views.values where node.web != nil {
            if let scope, !node.isDescendant(of: scope) { continue }
            node.syncWebObscured()
        }
        guard let natives = presenter.session?.natives else { return }
        let ids = Set(nativeTerms.keys).union(nativeTermsTouched)
        if scope == nil { nativeTermsTouched.removeAll(keepingCapacity: true) }
        for id in ids {
            guard let node = presenter.views[id] else { continue }
            if let scope, !node.isDescendant(of: scope) { continue }
            natives.syncSafeArea(node, terms: nativeTerms[id])
        }
    }

    /// A released or exiting node drops its stored terms immediately so exits do not leak and a reused id starts clean.
    func forget(_ id: UInt32) {
        terms.removeValue(forKey: id)
        nativeTerms.removeValue(forKey: id)
        nativeTermsTouched.remove(id)
        if ownerWrites.removeValue(forKey: id) != nil || ownerWriteViews[id] != nil {
            if let prev = ownerWriteViews.removeValue(forKey: id)?.value {
                ContributionsMac.existing(on: prev)?.writeRoot(id, additional: NSEdgeInsetsZero, padding: NSEdgeInsetsZero)
            }
        }
        lastBand.removeValue(forKey: id)
        if queuedSet.remove(id) != nil { queued.removeAll { $0 == id } }
    }

    /// Bulk-retired nodes drop any stored terms so reused ids start clean.
    func forget(all ids: Set<UInt32>) {
        guard !ids.isEmpty else { return }
        for id in ids {
            terms.removeValue(forKey: id)
            nativeTerms.removeValue(forKey: id)
            nativeTermsTouched.remove(id)
            if ownerWrites.removeValue(forKey: id) != nil || ownerWriteViews[id] != nil {
                if let prev = ownerWriteViews.removeValue(forKey: id)?.value {
                    ContributionsMac.existing(on: prev)?.writeRoot(id, additional: NSEdgeInsetsZero, padding: NSEdgeInsetsZero)
                }
            }
            lastBand.removeValue(forKey: id)
            queuedSet.remove(id)
        }
        queued.removeAll { ids.contains($0) }
    }

    private func depthOrdered<C: Collection>(_ ids: C) -> [UInt32] where C.Element == UInt32 {
        var depths: [UInt32: Int] = [:]
        depths.reserveCapacity(ids.count)
        for id in ids {
            if let view = presenter.views[id] {
                depths[id] = sequence(first: view as NSView, next: { $0.superview }).reduce(0) { n, _ in n + 1 }
            } else {
                depths[id] = 0
            }
        }
        return ids.sorted { (depths[$0] ?? 0) < (depths[$1] ?? 0) }
    }

    private func needsRewrite(_ id: UInt32) -> Bool {
        guard let node = presenter.views[id], let sv = node.scroll, sv.window != nil,
              let owner = ownerView(of: node), sv.isDescendant(of: owner) else { return false }
        let band = ScrollInsetsMac.band(of: sv, in: owner)
        let claim = ScrollInsetsMac.claim(of: sv)
        return claim == nil || claim?.owner !== owner || lastBand[id] != band
    }

    /// Scroller `id`'s scroll view reaches as its terms say and the writer writes its insets in its owner's view; with
    /// its terms withdrawn it reaches nothing and the writer gives it back as it found it.
    private func write(_ id: UInt32) {
        guard let node = presenter.views[id] else {
            lastBand.removeValue(forKey: id)
            return
        }
        guard let t = terms[id] else {
            lastBand.removeValue(forKey: id)
            node.setReach(NSEdgeInsetsZero)
            if let sv = node.scroll { ScrollInsetsMac.release(sv) }
            return
        }
        guard let sv = node.scroll else { return }
        node.setReach(Self.edgeInsets(t.reach))
        guard let owner = ownerView(of: node) else { return }
        if sv.window != nil, sv.isDescendant(of: owner) {
            lastBand[id] = ScrollInsetsMac.band(of: sv, in: owner)
        }
        ScrollInsetsMac.write(sv, in: owner, terms: t, rows: .init(style: node.style))
    }

    /// The view of the owner `node` lies in: the container its block shows in, else the session view.
    package func ownerView(of node: NodeView) -> NSView? {
        sequence(first: node as NSView, next: { $0.superview }).first { $0 is BlockView } ?? presenter.session?.view
    }

    /// The runtime is replaced: no terms carry over.
    func reset() {
        for (id, held) in ownerWriteViews {
            if let view = held.value {
                ContributionsMac.existing(on: view)?.writeRoot(id, additional: NSEdgeInsetsZero, padding: NSEdgeInsetsZero)
            }
        }
        (terms, nativeTerms, nativeTermsTouched, ownerWrites, ownerWriteViews, ownerWritesDirty, queued, queuedSet, lastBand) = ([:], [:], [], [:], [:], false, [], [], [:])
        ScrollportBars.reset(in: presenter)
    }

    static func edgeInsets(_ e: [CGFloat]) -> NSEdgeInsets { NSEdgeInsets(top: e[0], left: e[3], bottom: e[2], right: e[1]) }
}
#endif
