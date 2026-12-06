import ExactKit
#if os(iOS) || os(tvOS)
import UIKit

/// A grouped list's layout: UIKit's list layout, keeping the height each row and header gave at each width it was
/// measured at, as UIKit's table keeps its rows'. UIKit's list layout drops every height its cells gave at a change of
/// its width or a whole invalidation and lays the list out again from its estimate: on the iPhone Duo simulator (iOS
/// 27.1), 60 rows of 80 points, 4,855 points of content, were 3,427 after either, and the offset at the end moved from
/// 4,355 to 2,737, where a hand-built table keeps its offset and its content's height. While a scene is in the
/// background UIKit lays it out at other widths for the system's snapshots, so a list came back moved. The collection
/// gives the heights back in the pass that dropped them, and its offset with them
/// (`GroupedCollectionView.layoutSubviews`). A height answers only for the width it was measured at: a row whose text
/// wraps is taller in a narrower column, so at a width it was never measured at it takes UIKit's estimate until its
/// cell is measured, as a self-sizing cell is.
final class GroupedLayout: UICollectionViewCompositionalLayout {
    /// What an element shows: a row's id, or a section's id and its header's or footer's kind.
    enum Key: Hashable { case row(UInt32), section(UInt32, String) }
    /// The key of the element at `attributes`; nil for one the list does not know.
    var key: (UICollectionViewLayoutAttributes) -> Key? = { _ in nil }
    /// Each element's heights, by the width it was measured at (`widthKey`)
    private var heights: [Key: [Int: CGFloat]] = [:]
    /// The count of heights past which those of elements the list no longer holds go.
    private var pruneAt = 256

    /// Each height a cell or header gives, whichever it is.
    override func shouldInvalidateLayout(forPreferredLayoutAttributes preferred: UICollectionViewLayoutAttributes,
                                         withOriginalAttributes original: UICollectionViewLayoutAttributes) -> Bool {
        if let key = key(preferred) {
            heights[key, default: [:]][Self.widthKey(preferred)] = preferred.size.height
            if heights.count > pruneAt { prune() }
        }
        return super.shouldInvalidateLayout(forPreferredLayoutAttributes: preferred, withOriginalAttributes: original)
    }

    override func invalidationContext(forBoundsChange newBounds: CGRect) -> UICollectionViewLayoutInvalidationContext {
        if let view = collectionView as? GroupedCollectionView, newBounds.width != view.bounds.width { view.heightsDropped() }
        return super.invalidationContext(forBoundsChange: newBounds)
    }

    override func invalidateLayout() {
        (collectionView as? GroupedCollectionView)?.heightsDropped()
        super.invalidateLayout()
    }

    override func invalidateLayout(with context: UICollectionViewLayoutInvalidationContext) {
        if context.invalidateEverything { (collectionView as? GroupedCollectionView)?.heightsDropped() }
        super.invalidateLayout(with: context)
    }

    /// Gives back each kept height the laid-out elements no longer have at their width, as their cells give one
    /// (UIKit's own self-sizing invalidation), which UIKit takes for an element with no cell too; whether it gave any.
    /// An element never measured at its width keeps UIKit's estimate.
    func giveHeights() -> Bool {
        guard !heights.isEmpty else { return false }
        var gave = false
        each { original in
            guard let key = key(original), let height = heights[key]?[Self.widthKey(original)],
                  abs(original.size.height - height) > 0.25 else { return }
            let preferred = original.copy() as! UICollectionViewLayoutAttributes
            preferred.size.height = height
            // Asked first, as UIKit asks for a cell's: the layout takes the size there
            guard shouldInvalidateLayout(forPreferredLayoutAttributes: preferred, withOriginalAttributes: original) else { return }
            invalidateLayout(with: invalidationContext(forPreferredLayoutAttributes: preferred, withOriginalAttributes: original))
            gave = true
        }
        return gave
    }

    /// An element's width in quarter points, by which its heights are kept.
    private static func widthKey(_ attributes: UICollectionViewLayoutAttributes) -> Int {
        Int((attributes.size.width * 4).rounded())
    }

    /// The attributes of each row, header and footer the list holds.
    private func each(_ body: (UICollectionViewLayoutAttributes) -> Void) {
        guard let view = collectionView else { return }
        for section in 0..<view.numberOfSections {
            let first = IndexPath(item: 0, section: section)
            for kind in [UICollectionView.elementKindSectionHeader, UICollectionView.elementKindSectionFooter] {
                layoutAttributesForSupplementaryView(ofKind: kind, at: first).map(body)
            }
            for item in 0..<view.numberOfItems(inSection: section) {
                layoutAttributesForItem(at: IndexPath(item: item, section: section)).map(body)
            }
        }
    }

    /// Only the heights of elements the list holds, each kept once more before the next pruning.
    private func prune() {
        var held = Set<Key>()
        each { key($0).map { held.insert($0) } }
        heights = heights.filter { held.contains($0.key) }
        pruneAt = max(256, 2 * heights.count)
    }
}

extension GroupedListView {
    /// What the element at `attributes` shows, by which its layout keeps its height (`GroupedLayout`).
    func heightKey(_ attributes: UICollectionViewLayoutAttributes) -> GroupedLayout.Key? {
        switch attributes.representedElementCategory {
        case .cell:
            return source.itemIdentifier(for: attributes.indexPath).map { .row($0) }
        case .supplementaryView:
            guard let kind = attributes.representedElementKind, let section = source.sectionIdentifier(for: attributes.indexPath.section) else { return nil }
            return .section(section, kind)
        default:
            return nil
        }
    }
}
#endif
