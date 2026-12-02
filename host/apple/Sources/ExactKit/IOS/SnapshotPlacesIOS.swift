// Scroll offsets through the system's snapshots: the layouts UIKit makes while a scene is in the background are no one's.
#if os(iOS) || os(tvOS)
import UIKit

/// A scroller's offset as its scene entered the background, the size of its content then, and the app's count of
/// scroll asks then (`scrollAskCount`)
struct SnapshotPlace {
    let offset: CGPoint, content: CGSize, asks: UInt64
}

extension Presenter {
    /// The scene entered the background. UIKit then lays the window out for the system's snapshots, at other sizes and
    /// in the other appearance: an iPhone Duo's at the cover display's size, 466 × 678 points, where a scroller at its
    /// end is clamped to the shorter range (iOS 27.1 simulator). No one sees those layouts, so each scroller in the
    /// window keeps its offset now, to take back as the scene returns, as UIKit keeps `contentOffset`.
    func holdScrollPlaces() {
        snapshotPlaces.removeAll()
        for id in scrollers {
            guard let sv = views[id]?.scrollView, sv.window != nil else { continue }
            snapshotPlaces[id] = SnapshotPlace(offset: sv.contentOffset, content: sv.contentSize, asks: scrollAskCount)
        }
    }

    /// The scene is entering the foreground, laid out at its own size again: each scroller takes its offset back,
    /// within its range, unanimated inside any animation UIKit has open, as nothing showed it lost. Not where the app
    /// asked it to move while away (a `scrollTop` write, a reveal), nor where its content changed size meanwhile: a
    /// batch's anchoring already placed the reader in that content.
    func putScrollPlacesBack() {
        guard !snapshotPlaces.isEmpty else { return }
        let places = snapshotPlaces
        snapshotPlaces.removeAll()
        UIView.performWithoutAnimation {
            for (id, place) in places {
                guard let node = views[id], node.lastScrollAsk <= place.asks, let sv = node.scrollView, sv.window != nil else { continue }
                sv.layoutIfNeeded()
                guard abs(sv.contentSize.width - place.content.width) < 0.5, abs(sv.contentSize.height - place.content.height) < 0.5 else { continue }
                let i = sv.adjustedContentInset
                let x = min(max(place.offset.x, -i.left), max(-i.left, sv.contentSize.width + i.right - sv.bounds.width))
                let y = min(max(place.offset.y, -i.top), max(-i.top, sv.contentSize.height + i.bottom - sv.bounds.height))
                let target = PixelGrid.offset(CGPoint(x: x, y: y), in: sv)
                if !PixelGrid.same(target, sv.contentOffset, in: sv) { sv.setContentOffset(target, animated: false) }
            }
        }
    }
}
#endif
