#if os(iOS) || os(tvOS)
import UIKit
#else
import AppKit
#endif

extension PlatformView {
    /// The canvas directly owning this view, even when an overflow clip box wraps it.
    private func canvasDirectOwner(_ matches: (NodeView) -> Bool) -> NodeView? {
        if let node = superview as? NodeView, matches(node) { return node }
        if let box = superview, let node = box.superview as? NodeView,
           node.clipBox === box, matches(node) { return node }
        return nil
    }

    /// A canvas keeps its overlay's children directly in the overlay, even
    /// when a one-axis overflow clip wraps it.
    var canvasOverlayOwner: NodeView? { canvasDirectOwner { $0.overlay === self } }

    /// The canvas owning this Metal view, even when an overflow clip box wraps it.
    package var canvasMetalOwner: NodeView? { canvasDirectOwner { $0.metal === self } }
}

#if os(macOS)
extension NSView {
    /// Its subviews less its extension view, which the host adds behind a box's children and which no reader of what a
    /// box holds counts (LLP 1123 D13, `ExtensionMac.swift`).
    package var heldSubviews: [NSView] {
        guard let mirror = NodeView.extensionStates.object(forKey: self)?.made?.view else { return subviews }
        return subviews.filter { $0 !== mirror }
    }
}
#endif

extension NodeView {
    #if os(iOS) || os(tvOS)
    static let canvasOverlays = NSHashTable<PlainView>.weakObjects()
    #else
    static let canvasOverlays = NSHashTable<FlippedView>.weakObjects()
    #endif

    static let placedViews = NSHashTable<NodeView>(options: [.weakMemory, .objectPointerPersonality])

    /// The node whose surface placement maps this subtree.
    package var placedAncestor: NodeView? {
        guard Self.placedViews.count > 0 else { return nil }
        var view: PlatformView? = self
        while let current = view {
            if let node = current as? NodeView, node.placement != nil || node.placementHidden { return node }
            if current.superview?.canvasOverlayOwner != nil { return nil }
            view = current.superview
        }
        return nil
    }

    /// The nearest canvas whose overlay holds this node. With no live
    /// overlays, text and input need no ancestor walk.
    package var canvasAbove: NodeView? {
        guard Self.canvasOverlays.count > 0 else { return nil }
        var view = superview
        while let current = view {
            if let canvas = current.canvasOverlayOwner { return canvas }
            view = current.superview
        }
        return nil
    }

    #if os(iOS) || os(tvOS)
    /// Something under a canvas repainted outside a batch (LLP 1014 D4 b, c).
    package func repaintThrough() {
        guard !Capture.capturing, let canvas = canvasAbove, !canvas.paintedThisTurn else { return }
        canvas.needsCapture = true
        canvases?.scheduleCapture()
    }
    #endif
}
