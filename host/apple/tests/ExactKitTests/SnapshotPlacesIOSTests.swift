#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit

/// The places scrollers hold through the background (`holdScrollPlaces`, `putScrollPlacesBack`), around the layout at the
/// cover display's compact size UIKit makes for the system's snapshots on an iPhone Duo. No test can send its app to the
/// background, so these call the scene's two moments themselves; the Duo smoke's `search-background` leg sends it there.
extension SearchLevelsIOSTests {
    func testAPageAtItsEndComesBackToItsEndThroughTheSnapshotsLayout() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "the split lays its columns out in a window scene") }
        let (fixture, scroll) = try longDetail()
        let i = scroll.adjustedContentInset
        scroll.setContentOffset(CGPoint(x: 0, y: scroll.contentSize.height + i.bottom - scroll.bounds.height), animated: false)
        let last = try lastLine(fixture)
        try snapshotLayout(fixture)
        XCTAssertEqual(try lastLine(fixture), last, accuracy: 0.5, "the last line where it was, offset \(scroll.contentOffset.y)")
    }

    func testAPageInItsMiddleComesBackWithItsLineInPlace() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "the split lays its columns out in a window scene") }
        let (fixture, scroll) = try longDetail()
        scroll.setContentOffset(CGPoint(x: 0, y: 600), animated: false)
        let line = try XCTUnwrap((0..<40).compactMap { try? fixture.node("line-\($0)") }.first { line in
            let rect = line.convert(line.bounds, to: scroll)
            return rect.minY >= scroll.contentOffset.y + scroll.adjustedContentInset.top
        })
        let place = { line.convert(line.bounds, to: scroll).minY - scroll.contentOffset.y }
        let before = place()
        try snapshotLayout(fixture)
        XCTAssertEqual(place(), before, accuracy: 0.5, "the first whole line where it was")
    }

    /// The app's own scroll while the scene is away, a `scrollTop` write as a batch makes it, is where it comes back to
    func testAScrollTheAppWritesWhileAwayStays() throws {
        guard UIApplication.shared.connectedScenes.first is UIWindowScene else { throw missing("scene", "the split lays its columns out in a window scene") }
        let (fixture, scroll) = try longDetail()
        let i = scroll.adjustedContentInset
        scroll.setContentOffset(CGPoint(x: 0, y: scroll.contentSize.height + i.bottom - scroll.bounds.height), animated: false)
        let node = try fixture.node("detail-scroll")
        fixture.session.presenter.holdScrollPlaces()
        node.pendingScrollTop = 200
        node.askedToScroll()
        node.applyPendingScroll()
        fixture.session.presenter.putScrollPlacesBack()
        XCTAssertEqual(scroll.contentOffset.y + node.scrollTopInset(scroll), 200, accuracy: 0.5)
    }

    /// The split's book with a page longer than the window, and that page's scroller
    private func longDetail() throws -> (Fixture, UIScrollView) {
        let fixture = try boot(regular: true)
        try fixture.navigate("/long-detail")
        try fixture.navigate("/book/a")
        let scroll = try XCTUnwrap(try fixture.node("detail-scroll").scrollView)
        scroll.layoutIfNeeded()
        XCTAssertGreaterThan(scroll.contentSize.height, scroll.bounds.height, "the page is longer than its port")
        return (fixture, scroll)
    }

    private func lastLine(_ fixture: Fixture) throws -> CGFloat {
        let line = try fixture.node("line-39"), window = try XCTUnwrap(window)
        return line.convert(line.bounds, to: window).maxY
    }

    /// The scene's stay in the background: its places held, the window laid out at the cover display's compact size and
    /// back, as UIKit does for the system's snapshots, and the places taken back as it enters the foreground
    private func snapshotLayout(_ fixture: Fixture) throws {
        fixture.session.presenter.holdScrollPlaces()
        resize(regular: false)
        fixture.settle("the cover display's compact layout")
        resize(regular: true)
        fixture.settle("the window's own layout again")
        fixture.session.presenter.putScrollPlacesBack()
    }
}
#endif
