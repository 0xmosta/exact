// Subtree-once detachment for UIKit `op.destroy` batches (#3285): records
// released views during the op loop and calls `removeFromSuperview()` once
// per leaving subtree root instead of once per destroyed descendant.
#if os(iOS) || os(tvOS)
import UIKit

struct DeferredDetaches {
    private var views: [NodeView] = []
    private var ids: Set<ObjectIdentifier> = []

    #if DEBUG
    /// Optional per-root detach observer used by unit tests to count `removeFromSuperview()` calls.
    nonisolated(unsafe) static var onDetachForTests: ((NodeView) -> Void)?
    /// Disables subtree coalescing to measure baseline per-node detachment in tests.
    nonisolated(unsafe) static var enabled = true
    #endif

    var isEmpty: Bool { views.isEmpty }

    func contains(_ view: UIView) -> Bool {
        ids.contains(ObjectIdentifier(view))
    }

    mutating func record(_ view: NodeView) {
        #if DEBUG
        if !Self.enabled {
            Self.onDetachForTests?(view)
            view.removeFromSuperview()
            return
        }
        #endif
        if ids.insert(ObjectIdentifier(view)).inserted {
            views.append(view)
        }
    }

    mutating func flush() {
        guard !views.isEmpty else { return }
        // Resign any destroyed view or embedded field still holding first responder
        // before detaching subtree roots, after every destroyed view has left `Presenter.views`.
        for view in views {
            if view.isFirstResponder { _ = view.resignFirstResponder() }
            if let field = view.field, field.isFirstResponder { _ = field.resignFirstResponder() }
            if let textArea = view.textArea, textArea.isFirstResponder { _ = textArea.resignFirstResponder() }
        }
        for view in views {
            guard view.superview != nil, !hasLeavingAncestor(view) else { continue }
            #if DEBUG
            Self.onDetachForTests?(view)
            #endif
            view.removeFromSuperview()
        }
        views.removeAll(keepingCapacity: false)
        ids.removeAll(keepingCapacity: false)
    }

    /// Walks raw `UIView.superview` links so intermediate wrappers (`UIScrollView`,
    /// `UIVisualEffectView.contentView`, clip boxes) under a destroyed ancestor still coalesce.
    private func hasLeavingAncestor(_ view: UIView) -> Bool {
        var ancestor = view.superview
        while let current = ancestor {
            if ids.contains(ObjectIdentifier(current)) { return true }
            ancestor = current.superview
        }
        return false
    }
}
#endif
