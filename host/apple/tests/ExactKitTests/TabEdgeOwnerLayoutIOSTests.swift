#if os(iOS)
import UIKit
import XCTest
@testable import ExactKit
@testable import ExactNavigation

/// LLP 1123 D3 over `scripts/fixtures/tab-edge.contract`, under the owner layout.
extension TabEdgeIOSTests {
    /// Under the owner layout a route's root lies inside its block, at what the container's clearance leaves of it (LLP
    /// 1123 D3), so the clearance of a row above the panels reaches where the route's block begins and stays there
    /// through the layout a reselected tab's scroll to the top runs.
    func testUnderTheOwnerLayoutARowAboveThePanelsClearsTheContainerOnce() throws {
        guard hostedWindowScene() != nil else { throw missing("scene", "on iOS 26.5 UIKit finishes an animated tab selection only in a connected scene's window") }
        let session = try fixture(wholeScreen: true, ownerLayout: true), navigation = session.presenter.navigationHost
        try tap("tab-grid", route: "grid")
        try press("show-rows", route: "grid")
        let top = try node("top-row"), owner = try XCTUnwrap(navigation.primaryOwner), nav = try XCTUnwrap(navigation.primaryNavigation)
        waitFor("the navigation bar starts below the row") { navigation.siblings.holds(top) && abs(self.box(nav.navigationBar).minY - self.box(top).maxY) < 0.5 }
        let inset = owner.additionalSafeAreaInsets
        XCTAssertGreaterThan(inset.top, 0.5, "the row insets the container")
        try tap("tab-grid", route: "grid")
        XCTAssertEqual(owner.additionalSafeAreaInsets, inset, "the reselected tab leaves the clearance as it was")
        XCTAssertEqual(box(nav.navigationBar).minY, box(top).maxY, accuracy: 0.5, "with the bar below the row")
    }
}
#endif
