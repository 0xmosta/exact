#if os(iOS) || os(tvOS)
import UIKit

extension ScrollView {
    /// The side bands its content's layout clears (`crossClearance`), top right bottom left.
    package var consumedBand: [CGFloat] { crossAxisX ? [0, crossClearance.right, 0, crossClearance.left] : [0, 0, 0, 0] }
    /// Whether it clears side bands in its content's layout: as the kernel's terms say, unless it zooms.
    func acceptsCrossAxisX(terms: ScrollTerms) -> Bool {
        content != nil && terms.crossAxisX && scrollingNode?.extras?.zoom == nil
    }
    /// Sets cross-axis mode and the side clearance its content's bounds origin applies (`fitContent`). The content's
    /// width follows the mode (`NodeView.scrollContentWidth(for:)`): in a batch it is fitted as the batch writes the
    /// scroller's terms, else at once.
    package func setCrossAxis(_ enabled: Bool, left: CGFloat, right: CGFloat, batched: Bool = false) {
        let mode = enabled && content != nil
        crossClearance = mode ? (max(0, left), max(0, right)) : (0, 0)
        guard crossAxisX != mode else { return }
        crossAxisX = mode
        guard let node = scrollingNode else { return }
        if batched, let presenter = node.presenter {
            if !presenter.collections.owns(node.id) { presenter.scrollFitOwed.insert(node.id) }
        } else {
            refitCrossAxisWidth(for: node, force: true)
        }
    }
    /// Refits `contentSize.width` when cross-axis mode or horizontal insets change (plain scrollers via `fitScroll()`,
    /// collections via width only). With `force == false`, plain scrollers refit only when the target width changed.
    func refitCrossAxisWidth(for node: NodeView, force: Bool = false) {
        if let snap = node.presenter?.collections.snapshot(node.id) {
            let width: CGFloat
            if snap.horizontal {
                let content = node.laidOutContentBox(), origin = node.contentGridOrigin
                let right = node.layoutBounds.width - content.maxX
                width = max(node.scrollFloorWidth(self), PixelGrid.length(max(CGFloat(snap.extent) + content.minX + right, node.content.width), from: origin, vertical: false, scale: node.presenter?.gridScale ?? 1))
            } else {
                width = node.scrollContentWidth(for: self)
            }
            let size = CGSize(width: width, height: contentSize.height)
            if !node.holdsSize(self, for: size), contentSize != size { contentSize = size }
        } else if node.presenter?.collections.owns(node.id) != true {
            if force || abs(contentSize.width - node.scrollContentWidth(for: self)) > 0.01 { node.fitScroll() }
        }
    }
}

extension UIScrollView {
    /// Side clearance consumed in layout by a cross-passing `ScrollView` or a native `BandConsumer`.
    var layoutConsumedBand: [CGFloat]? { (self as? ScrollView)?.consumedBand ?? (self as? BandConsumer)?.consumedBand }
}
#endif
