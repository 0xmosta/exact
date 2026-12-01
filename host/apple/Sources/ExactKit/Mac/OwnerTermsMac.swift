// Under the owner layout, the kernel's reach and scroll terms on AppKit (LLP 1123 D13, D14): a box's reach as the batch
// gives it, and each scroller's terms, written through D14's writer (`ScrollInsetsMac`) once the batch's frames stand.
#if os(macOS)
import AppKit

package final class OwnerTermsMac {
    private unowned let presenter: Presenter
    /// Each scroller's terms as the kernel last gave them, by node.
    package private(set) var terms: [UInt32: ScrollTerms] = [:]
    /// The scrollers whose terms the batch brought or withdrew, to write once its frames stand (`writeScrollers`).
    private var queued: [UInt32] = [], queuedSet: Set<UInt32> = []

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
        default:
            return
        }
    }

    /// Writes the scrollers whose terms the batch changed, ancestors first, since a scroller's band is read in the view
    /// its ancestors' writes have placed.
    func writeScrollers() {
        guard !queued.isEmpty else { return }
        let ids = queued
        (queued, queuedSet) = ([], [])
        let depth = { (id: UInt32) -> Int in
            guard let view = self.presenter.views[id] else { return 0 }
            return sequence(first: view as NSView, next: { $0.superview }).reduce(0) { n, _ in n + 1 }
        }
        for id in ids.sorted(by: { depth($0) < depth($1) }) { write(id) }
    }

    /// Scroller `id`'s scroll view reaches as its terms say and the writer writes its insets in its owner's view; with
    /// its terms withdrawn it reaches nothing and the writer gives it back as it found it.
    private func write(_ id: UInt32) {
        guard let node = presenter.views[id], let sv = node.scroll else { return }
        guard let t = terms[id] else {
            node.setReach(NSEdgeInsetsZero)
            ScrollInsetsMac.release(sv)
            return
        }
        node.setReach(Self.edgeInsets(t.reach))
        guard let owner = ownerView(of: node) else { return }
        ScrollInsetsMac.write(sv, in: owner, terms: t, rows: .init(style: node.style))
    }

    /// The view of the owner `node` lies in: the container its block shows in, else the session view.
    private func ownerView(of node: NodeView) -> NSView? {
        sequence(first: node as NSView, next: { $0.superview }).first { $0 is BlockView } ?? presenter.session?.view
    }

    /// The runtime is replaced: no terms carry over.
    func reset() { (terms, queued, queuedSet) = ([:], [], []) }

    static func edgeInsets(_ e: [CGFloat]) -> NSEdgeInsets { NSEdgeInsets(top: e[0], left: e[3], bottom: e[2], right: e[1]) }
}
#endif
